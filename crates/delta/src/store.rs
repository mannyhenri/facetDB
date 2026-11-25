//! The versioned delta store: every change since the layouts' watermark, as versions per key.
//!
//! Versions live in one ordered map keyed by (primary key, LSN descending), so the versions of a
//! key sit together, newest first, and a read at snapshot S seeks to (key, S) and takes the first
//! entry it lands on, provided that entry still belongs to the key. A delete is a version too (a
//! tombstone), so a read can tell "deleted at or before S" from "not in the delta at all".
//!
//! [`DeltaStore::column_view`] (in the `column_view` submodule) turns the changes in a range of
//! LSNs into one column batch for the column layout and caches it per range;
//! [`DeltaStore::vector_search`] (in `vector_view`) brute-forces that batch's vector column.

use std::cmp::{Ordering, Reverse};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use facet_core::{cmp_values, ChangeBatch, ColId, Lsn, Row, RowError, Schema, Value};

mod column_view;
mod trim;
mod vector_view;
pub use column_view::ColumnView;
pub use vector_view::VectorHits;

/// A primary-key value ordered by [`cmp_values`], the one total order on values.
#[derive(Clone, Debug)]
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

/// One version of a key: its full row as of that LSN, or its deletion.
#[derive(Clone, Debug)]
enum Version {
    Row(Row),
    Tombstone,
}

/// What the delta knows about a key at a snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DeltaRead<'a> {
    /// The row of the newest version at or below the snapshot.
    Found(&'a Row),
    /// The newest version at or below the snapshot is a delete: the key must read as absent, even
    /// if a base layout still holds it.
    Deleted,
    /// The delta has no version of the key at or below the snapshot: the base layout decides.
    NotInDelta,
}

/// Why [`DeltaStore::apply`] rejected a batch (a rejected batch changes nothing), or why
/// [`DeltaStore::column_view`] refused a range (a refused range caches nothing), or why
/// [`DeltaStore::vector_search`] refused a search (a refused search caches nothing).
#[derive(Clone, Debug, PartialEq)]
pub enum DeltaError {
    /// The batch's LSN is not above the last applied one (every LSN is above [`Lsn::ZERO`]).
    LsnNotAfter { lsn: Lsn, last: Lsn },
    /// The batch inserts, updates or deletes this key more than once.
    DuplicateKey(Value),
    /// An inserted or updated row does not fit the schema (wrong arity, missing or mistyped key).
    InvalidRow(RowError),
    /// A deleted key is not a value of the primary-key type.
    InvalidDeleteKey(Value),
    /// A column view was asked for (W, S] with W above S.
    RangeReversed { w: Lsn, s: Lsn },
    /// A column view was asked for a snapshot S above the last applied LSN, whose changes the
    /// store may not have yet.
    SnapshotNotApplied { s: Lsn, last: Lsn },
    /// A vector search named a column that is not a vector column, or no column at all.
    NotVectorColumn(ColId),
    /// A vector search named a nullable vector column, whose null slots hold placeholder zeros.
    NullableVectorColumn(ColId),
    /// A vector search query does not have the column's dimension.
    QueryDimMismatch { dim: usize, len: usize },
    /// A trim was asked for a point above the last applied LSN, which no layout can have absorbed.
    TrimAboveApplied { w: Lsn, last: Lsn },
}

impl fmt::Display for DeltaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeltaError::LsnNotAfter { lsn, last } => write!(
                f,
                "batch LSN {} is not above the last applied LSN {}",
                lsn.0, last.0
            ),
            DeltaError::DuplicateKey(k) => write!(f, "batch changes key {k:?} more than once"),
            DeltaError::InvalidRow(e) => write!(f, "invalid row: {e}"),
            DeltaError::InvalidDeleteKey(k) => {
                write!(f, "deleted key {k:?} does not fit the primary-key type")
            }
            DeltaError::RangeReversed { w, s } => {
                write!(f, "range ({}, {}] is reversed: W is above S", w.0, s.0)
            }
            DeltaError::SnapshotNotApplied { s, last } => write!(
                f,
                "snapshot {} is above the last applied LSN {}",
                s.0, last.0
            ),
            DeltaError::NotVectorColumn(c) => write!(f, "column {} is not a vector column", c.0),
            DeltaError::NullableVectorColumn(c) => {
                write!(
                    f,
                    "vector column {} is nullable and cannot be searched",
                    c.0
                )
            }
            DeltaError::QueryDimMismatch { dim, len } => write!(
                f,
                "query has {len} dimensions but the vector column has {dim}"
            ),
            DeltaError::TrimAboveApplied { w, last } => write!(
                f,
                "trim point {} is above the last applied LSN {}",
                w.0, last.0
            ),
        }
    }
}

impl std::error::Error for DeltaError {}

/// Recent changes of one table, as versions per primary key. See the module docs.
pub struct DeltaStore {
    schema: Schema,
    versions: BTreeMap<(Key, Reverse<Lsn>), Version>,
    /// The LSN of the last applied batch; [`Lsn::ZERO`] before the first.
    last: Lsn,
    /// Column views by (W, S). Only ranges with S <= `last` get in, and later batches all have
    /// LSNs above `last`, so a cached view never goes stale. Unbounded until delta trim.
    views: Mutex<BTreeMap<(Lsn, Lsn), Arc<ColumnView>>>,
    /// The highest point trimmed so far; see [`DeltaStore::trimmed`].
    trimmed: Lsn,
}

impl DeltaStore {
    /// An empty store for rows of `schema`.
    pub fn new(schema: Schema) -> DeltaStore {
        DeltaStore {
            schema,
            versions: BTreeMap::new(),
            last: Lsn::ZERO,
            views: Mutex::new(BTreeMap::new()),
            trimmed: Lsn::ZERO,
        }
    }

    /// Records `batch` at its LSN: each inserted or updated row as a row version, each deleted key
    /// as a tombstone. The whole batch is checked first, so a rejected batch changes nothing.
    pub fn apply(&mut self, batch: &ChangeBatch) -> Result<(), DeltaError> {
        if batch.lsn <= self.last {
            return Err(DeltaError::LsnNotAfter {
                lsn: batch.lsn,
                last: self.last,
            });
        }
        let staged = self.stage(batch)?;
        let lsn = Reverse(batch.lsn);
        self.versions.extend(
            staged
                .into_iter()
                .map(|(key, version)| ((Key(key), lsn), version)),
        );
        self.last = batch.lsn;
        Ok(())
    }

    /// Checks `batch` as [`DeltaStore::apply`] would, except for its LSN, and changes nothing.
    pub(crate) fn validate(&self, batch: &ChangeBatch) -> Result<(), DeltaError> {
        self.stage(batch).map(|_| ())
    }

    /// The batch's versions keyed by primary key, sorted, after checking every row and deleted
    /// key against the schema and that no key appears twice.
    fn stage(&self, batch: &ChangeBatch) -> Result<Vec<(Value, Version)>, DeltaError> {
        let pk = self.schema.primary_key().index();
        let key_column = &self.schema.columns()[pk];
        let mut staged =
            Vec::with_capacity(batch.inserts.len() + batch.updates.len() + batch.deletes.len());
        for row in batch.inserts.iter().chain(&batch.updates) {
            self.schema.validate(row).map_err(DeltaError::InvalidRow)?;
            staged.push((row.values()[pk].clone(), Version::Row(row.clone())));
        }
        for key in &batch.deletes {
            if !key.fits(key_column.data_type, key_column.nullable) {
                return Err(DeltaError::InvalidDeleteKey(key.clone()));
            }
            staged.push((key.clone(), Version::Tombstone));
        }
        staged.sort_by(|a, b| cmp_values(&a.0, &b.0));
        if let Some(pair) = staged
            .windows(2)
            .find(|p| cmp_values(&p[0].0, &p[1].0) == Ordering::Equal)
        {
            return Err(DeltaError::DuplicateKey(pair[0].0.clone()));
        }
        Ok(staged)
    }

    /// The newest version of `key` at or below snapshot `at`, without copying its row. The seek
    /// bound owns a copy of `key` (one allocation for a Str or Bytes key, none for an Int key).
    pub fn get(&self, key: &Value, at: Lsn) -> DeltaRead<'_> {
        self.get_above(key, Lsn::ZERO, at)
    }

    /// The newest version of `key` in (`above`, `at`]: [`DeltaRead::NotInDelta`] when the newest
    /// version at or below `at` is at or below `above` too, which the base layout then answers.
    pub(crate) fn get_above(&self, key: &Value, above: Lsn, at: Lsn) -> DeltaRead<'_> {
        // Versions of one key run newest first, so the first entry at or after (key, at) is the
        // newest with LSN <= at, unless the key has none and the seek ran into the next key.
        let bound = (Key(key.clone()), Reverse(at));
        match self.versions.range(bound..).next() {
            Some(((found, Reverse(lsn)), version))
                if *lsn > above && cmp_values(&found.0, key) == Ordering::Equal =>
            {
                match version {
                    Version::Row(row) => DeltaRead::Found(row),
                    Version::Tombstone => DeltaRead::Deleted,
                }
            }
            _ => DeltaRead::NotInDelta,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use facet_core::{ColId, Column, DataType};

    /// Every primary-key type: the exhaustive match breaks the build when a type is added, so the
    /// table below has to be extended.
    pub(super) fn key_types() -> Vec<DataType> {
        let all = [
            DataType::Int,
            DataType::Float,
            DataType::Str,
            DataType::Bytes,
            DataType::Vector { dim: 2 },
        ];
        all.into_iter()
            .filter(|t| match t {
                DataType::Int | DataType::Str | DataType::Bytes => true,
                DataType::Float | DataType::Vector { .. } => false,
            })
            .collect()
    }

    /// The `i`-th key of type `t`; keys of one type sort in `i` order.
    pub(super) fn key(t: DataType, i: u8) -> Value {
        match t {
            DataType::Int => Value::Int(i as i64),
            DataType::Str => Value::Str(format!("k{i:03}")),
            DataType::Bytes => Value::Bytes(vec![0xAB, i]),
            DataType::Float | DataType::Vector { .. } => unreachable!("not a key type"),
        }
    }

    /// A table whose key of type `t` sits in column `pk` (0 or 1), next to a Str payload column.
    pub(super) fn schema(t: DataType, pk: u32) -> Schema {
        let mut cols = vec![Column::new("v", DataType::Str, false)];
        cols.insert(pk as usize, Column::new("k", t, false));
        Schema::new(cols, ColId(pk)).unwrap()
    }

    pub(super) fn row(t: DataType, pk: u32, i: u8, v: &str) -> Row {
        let mut values = vec![Value::Str(v.into())];
        values.insert(pk as usize, key(t, i));
        Row::new(values)
    }

    pub(super) fn batch(
        lsn: u64,
        inserts: Vec<Row>,
        updates: Vec<Row>,
        deletes: Vec<Value>,
    ) -> ChangeBatch {
        let mut b = ChangeBatch::new(Lsn(lsn));
        b.inserts = inserts;
        b.updates = updates;
        b.deletes = deletes;
        b
    }

    /// Every key type in both key positions.
    pub(super) fn layouts() -> Vec<(DataType, u32)> {
        key_types()
            .into_iter()
            .flat_map(|t| [(t, 0), (t, 1)])
            .collect()
    }

    #[test]
    fn key_types_are_exactly_the_schema_key_types() {
        assert_eq!(
            key_types(),
            vec![DataType::Int, DataType::Str, DataType::Bytes]
        );
        for t in key_types() {
            assert!(Schema::new(vec![Column::new("k", t, false)], ColId(0)).is_ok());
        }
    }

    #[test]
    fn reads_the_newest_version_at_or_below_s_for_every_key_type() {
        for (t, pk) in layouts() {
            let mut s = DeltaStore::new(schema(t, pk));
            // key 1: insert @3, update @7, delete @9, re-insert @12. key 3 @1 and key 0 @5 are
            // neighbours on both sides; key 2 never appears.
            s.apply(&batch(1, vec![row(t, pk, 3, "x")], vec![], vec![]))
                .unwrap();
            s.apply(&batch(3, vec![row(t, pk, 1, "a")], vec![], vec![]))
                .unwrap();
            s.apply(&batch(5, vec![row(t, pk, 0, "z")], vec![], vec![]))
                .unwrap();
            s.apply(&batch(7, vec![], vec![row(t, pk, 1, "b")], vec![]))
                .unwrap();
            s.apply(&batch(9, vec![], vec![], vec![key(t, 1)])).unwrap();
            s.apply(&batch(12, vec![row(t, pk, 1, "c")], vec![], vec![]))
                .unwrap();

            let (a, b, c) = (row(t, pk, 1, "a"), row(t, pk, 1, "b"), row(t, pk, 1, "c"));
            let (x, z) = (row(t, pk, 3, "x"), row(t, pk, 0, "z"));
            let expected: Vec<(u8, u64, DeltaRead<'_>)> = vec![
                (1, 0, DeltaRead::NotInDelta),
                (1, 2, DeltaRead::NotInDelta),
                (1, 3, DeltaRead::Found(&a)),
                (1, 6, DeltaRead::Found(&a)),
                (1, 7, DeltaRead::Found(&b)),
                (1, 8, DeltaRead::Found(&b)),
                (1, 9, DeltaRead::Deleted),
                (1, 11, DeltaRead::Deleted),
                (1, 12, DeltaRead::Found(&c)),
                (1, u64::MAX, DeltaRead::Found(&c)),
                (0, 4, DeltaRead::NotInDelta),
                (0, 5, DeltaRead::Found(&z)),
                (2, u64::MAX, DeltaRead::NotInDelta),
                (3, 0, DeltaRead::NotInDelta),
                (3, 1, DeltaRead::Found(&x)),
                (3, u64::MAX, DeltaRead::Found(&x)),
                (4, u64::MAX, DeltaRead::NotInDelta),
            ];
            for (i, at, want) in expected {
                assert_eq!(
                    s.get(&key(t, i), Lsn(at)),
                    want,
                    "{t:?} pk@{pk}: key {i} at {at}"
                );
            }
        }
    }

    #[test]
    fn a_read_returns_a_reference_into_the_store() {
        let t = DataType::Str;
        let mut s = DeltaStore::new(schema(t, 0));
        s.apply(&batch(1, vec![row(t, 0, 1, "a")], vec![], vec![]))
            .unwrap();
        let (DeltaRead::Found(first), DeltaRead::Found(second)) =
            (s.get(&key(t, 1), Lsn(1)), s.get(&key(t, 1), Lsn(1)))
        else {
            panic!("key 1 must be found");
        };
        assert!(
            std::ptr::eq(first, second),
            "both reads see the one stored row"
        );
    }

    #[test]
    fn a_key_of_another_type_is_not_in_delta() {
        let mut s = DeltaStore::new(schema(DataType::Int, 0));
        s.apply(&batch(
            1,
            vec![row(DataType::Int, 0, 1, "a")],
            vec![],
            vec![],
        ))
        .unwrap();
        for other in [
            Value::Str("1".into()),
            Value::Bytes(vec![1]),
            Value::Float(1.0),
            Value::Null,
        ] {
            assert_eq!(s.get(&other, Lsn(9)), DeltaRead::NotInDelta, "{other:?}");
        }
    }

    #[test]
    fn rejects_malformed_batches_and_changes_nothing() {
        for (t, pk) in layouts() {
            let other = if t == DataType::Int {
                Value::Str("1".into())
            } else {
                Value::Int(1)
            };
            let mut bad_key = row(t, pk, 2, "y");
            bad_key.0[pk as usize] = other.clone();
            let mut null_key = row(t, pk, 2, "y");
            null_key.0[pk as usize] = Value::Null;
            let short = Row::new(vec![key(t, 2)]);
            let ok = || row(t, pk, 2, "b");

            let mut s = DeltaStore::new(schema(t, pk));
            assert_eq!(
                s.apply(&batch(0, vec![ok()], vec![], vec![])),
                Err(DeltaError::LsnNotAfter {
                    lsn: Lsn(0),
                    last: Lsn(0)
                }),
                "{t:?} pk@{pk}: LSN 0 on an empty store"
            );
            s.apply(&batch(5, vec![row(t, pk, 1, "a")], vec![], vec![]))
                .unwrap();

            let dup = DeltaError::DuplicateKey(key(t, 2));
            let cases: Vec<(&str, ChangeBatch, DeltaError)> = vec![
                (
                    "LSN equal",
                    batch(5, vec![ok()], vec![], vec![]),
                    DeltaError::LsnNotAfter {
                        lsn: Lsn(5),
                        last: Lsn(5),
                    },
                ),
                (
                    "LSN below",
                    batch(4, vec![ok()], vec![], vec![]),
                    DeltaError::LsnNotAfter {
                        lsn: Lsn(4),
                        last: Lsn(5),
                    },
                ),
                (
                    "LSN zero",
                    batch(0, vec![ok()], vec![], vec![]),
                    DeltaError::LsnNotAfter {
                        lsn: Lsn(0),
                        last: Lsn(5),
                    },
                ),
                (
                    "insert twice",
                    batch(6, vec![ok(), ok()], vec![], vec![]),
                    dup.clone(),
                ),
                (
                    "insert and update",
                    batch(6, vec![ok()], vec![ok()], vec![]),
                    dup.clone(),
                ),
                (
                    "update twice",
                    batch(6, vec![], vec![ok(), ok()], vec![]),
                    dup.clone(),
                ),
                (
                    "insert and delete",
                    batch(6, vec![ok()], vec![], vec![key(t, 2)]),
                    dup.clone(),
                ),
                (
                    "update and delete",
                    batch(6, vec![], vec![ok()], vec![key(t, 2)]),
                    dup.clone(),
                ),
                (
                    "delete twice",
                    batch(6, vec![], vec![], vec![key(t, 2), key(t, 2)]),
                    dup,
                ),
                (
                    "mistyped key",
                    batch(6, vec![ok(), bad_key.clone()], vec![], vec![]),
                    DeltaError::InvalidRow(schema(t, pk).validate(&bad_key).unwrap_err()),
                ),
                (
                    "null key",
                    batch(6, vec![], vec![ok(), null_key.clone()], vec![]),
                    DeltaError::InvalidRow(schema(t, pk).validate(&null_key).unwrap_err()),
                ),
                (
                    "short row",
                    batch(6, vec![ok(), short.clone()], vec![], vec![]),
                    DeltaError::InvalidRow(schema(t, pk).validate(&short).unwrap_err()),
                ),
                (
                    "empty row",
                    batch(6, vec![ok(), Row::new(vec![])], vec![], vec![]),
                    DeltaError::InvalidRow(RowError::Arity {
                        expected: 2,
                        actual: 0,
                    }),
                ),
                (
                    "mistyped delete",
                    batch(6, vec![ok()], vec![], vec![other.clone()]),
                    DeltaError::InvalidDeleteKey(other.clone()),
                ),
                (
                    "null delete",
                    batch(6, vec![ok()], vec![], vec![Value::Null]),
                    DeltaError::InvalidDeleteKey(Value::Null),
                ),
            ];
            let a = row(t, pk, 1, "a");
            for (what, b, err) in cases {
                assert_eq!(s.apply(&b), Err(err), "{t:?} pk@{pk}: {what}");
                assert_eq!(
                    s.get(&key(t, 1), Lsn(u64::MAX)),
                    DeltaRead::Found(&a),
                    "{what}"
                );
                assert_eq!(
                    s.get(&key(t, 2), Lsn(u64::MAX)),
                    DeltaRead::NotInDelta,
                    "{what}"
                );
            }
            // Rejections did not move the last applied LSN.
            s.apply(&batch(6, vec![ok()], vec![], vec![key(t, 1)]))
                .unwrap();
            assert_eq!(s.get(&key(t, 2), Lsn(6)), DeltaRead::Found(&ok()));
            assert_eq!(s.get(&key(t, 1), Lsn(6)), DeltaRead::Deleted);
            assert_eq!(s.get(&key(t, 1), Lsn(5)), DeltaRead::Found(&a));
        }
    }

    #[test]
    fn an_empty_batch_advances_the_last_lsn() {
        let mut s = DeltaStore::new(schema(DataType::Int, 0));
        s.apply(&batch(4, vec![], vec![], vec![])).unwrap();
        assert_eq!(
            s.apply(&batch(4, vec![], vec![], vec![])),
            Err(DeltaError::LsnNotAfter {
                lsn: Lsn(4),
                last: Lsn(4)
            })
        );
    }

    #[test]
    fn errors_describe_the_problem() {
        let shown = [
            DeltaError::LsnNotAfter {
                lsn: Lsn(4),
                last: Lsn(5),
            }
            .to_string(),
            DeltaError::DuplicateKey(Value::Int(2)).to_string(),
            DeltaError::InvalidRow(RowError::Arity {
                expected: 2,
                actual: 0,
            })
            .to_string(),
            DeltaError::InvalidDeleteKey(Value::Null).to_string(),
            DeltaError::RangeReversed {
                w: Lsn(21),
                s: Lsn(20),
            }
            .to_string(),
            DeltaError::SnapshotNotApplied {
                s: Lsn(30),
                last: Lsn(25),
            }
            .to_string(),
            DeltaError::NotVectorColumn(ColId(9)).to_string(),
            DeltaError::NullableVectorColumn(ColId(1)).to_string(),
            DeltaError::QueryDimMismatch { dim: 2, len: 3 }.to_string(),
            DeltaError::TrimAboveApplied {
                w: Lsn(51),
                last: Lsn(50),
            }
            .to_string(),
        ];
        assert_eq!(
            shown,
            [
                "batch LSN 4 is not above the last applied LSN 5",
                "batch changes key Int(2) more than once",
                "invalid row: row has 0 values, schema has 2 columns",
                "deleted key Null does not fit the primary-key type",
                "range (21, 20] is reversed: W is above S",
                "snapshot 30 is above the last applied LSN 25",
                "column 9 is not a vector column",
                "vector column 1 is nullable and cannot be searched",
                "query has 3 dimensions but the vector column has 2",
                "trim point 51 is above the last applied LSN 50",
            ]
        );
    }
}
