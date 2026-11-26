//! The reference layout: the simplest correct implementation of the layout contract, rows in a
//! sorted map keyed by primary key. It is the yardstick for the conformance suite, not a fast
//! layout. One instance holds one table.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use facet_core::{cmp_values, ChangeBatch, Fragment, Lsn, Row, Schema, Stats, Value};

use crate::contract::{BatchStream, Bid, Layout, LayoutError, Result};

/// A primary key ordered by [`cmp_values`], so it can key a `BTreeMap` (`Value` has no `Ord`).
struct Key(Value);

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Key {}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        cmp_values(&self.0, &other.0)
    }
}

/// Rows of one table in a sorted map keyed by primary key, with the LSN they were applied up to.
pub struct ReferenceLayout {
    schema: Schema,
    rows: BTreeMap<Key, Row>,
    watermark: Lsn,
}

impl ReferenceLayout {
    /// An empty layout of `schema`, at watermark `Lsn(0)`.
    pub fn new(schema: Schema) -> ReferenceLayout {
        ReferenceLayout {
            schema,
            rows: BTreeMap::new(),
            watermark: Lsn(0),
        }
    }

    fn key(&self, row: &Row) -> Key {
        Key(row.values()[self.schema.primary_key().index()].clone())
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.rows.len()
    }
}

// Section 2 writes `-> Result<BatchStream>`; the stream borrows the layout, which this lint flags.
#[allow(mismatched_lifetime_syntaxes)]
impl Layout for ReferenceLayout {
    /// Applies inserts and updates (each the full row), then deletes. The batch is checked whole
    /// first, so a refused batch changes nothing.
    fn apply(&mut self, batch: &ChangeBatch) -> Result<Lsn> {
        if batch.lsn <= self.watermark {
            return Err(LayoutError::Stale {
                watermark: self.watermark,
                batch: batch.lsn,
            });
        }
        for row in batch.inserts.iter().chain(&batch.updates) {
            self.schema.validate(row).map_err(LayoutError::BadRow)?;
        }
        for row in batch.inserts.iter().chain(&batch.updates) {
            self.rows.insert(self.key(row), row.clone());
        }
        for key in &batch.deletes {
            self.rows.remove(&Key(key.clone()));
        }
        self.watermark = batch.lsn;
        Ok(batch.lsn)
    }

    fn scan(&self, _frag: &Fragment) -> Result<BatchStream> {
        Err(LayoutError::Unsupported)
    }

    fn bid(&self, _frag: &Fragment, _stats: &Stats) -> Option<Bid> {
        None
    }

    fn watermark(&self) -> Lsn {
        self.watermark
    }
}

#[cfg(test)]
mod tests {
    use facet_core::{ColId, RowError};

    use super::*;
    use crate::conformance::{self, row, schema};
    use crate::contract::{Layout, LayoutError};

    #[test]
    fn the_reference_layout_passes_the_suites_watermark_rules() {
        let make = |schema| -> Box<dyn Layout> { Box::new(ReferenceLayout::new(schema)) };
        assert_eq!(conformance::run(&make, &[], &[], &[]), Ok(()));
    }

    #[test]
    fn a_batch_with_a_bad_row_is_refused_and_changes_nothing() {
        let mut layout = ReferenceLayout::new(schema());
        let mut first = ChangeBatch::new(Lsn(1));
        first.inserts = vec![row(1, 10, None), row(2, 20, Some("x"))];
        assert_eq!(layout.apply(&first), Ok(Lsn(1)));

        let mut bad = ChangeBatch::new(Lsn(2));
        bad.deletes = vec![Value::Int(1)];
        bad.inserts = vec![row(3, 30, None)];
        bad.updates = vec![
            row(2, 22, None),
            facet_core::Row::new(vec![Value::Int(4), Value::Str("no".into()), Value::Null]),
        ];
        let refused = layout.apply(&bad);
        assert!(
            matches!(
                refused,
                Err(LayoutError::BadRow(RowError::Mismatch {
                    column: ColId(1),
                    ..
                }))
            ),
            "{refused:?}"
        );
        assert_eq!(layout.watermark(), Lsn(1));
        assert_eq!(
            layout.len(),
            2,
            "no insert, update or delete of the refused batch applied"
        );

        let mut deletes = ChangeBatch::new(Lsn(5));
        deletes.deletes = vec![Value::Int(1), Value::Int(99)];
        assert_eq!(
            layout.apply(&deletes),
            Ok(Lsn(5)),
            "deleting an absent key is not an error"
        );
        assert_eq!(layout.len(), 1);
    }
}
