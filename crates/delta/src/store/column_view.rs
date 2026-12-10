//! The delta's changes in a range of LSNs as one column batch, cached per range.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::{Arc, MutexGuard, PoisonError};

use facet_core::{ColumnBatch, Lsn, Value};

use super::{DeltaError, DeltaStore, Key, Version};

/// The net change per key in (W, S]: each key's newest version in the range, as a row in `rows`
/// or, when that version is a delete, as its key in `deleted`. Both are in primary-key order.
#[derive(Debug)]
pub struct ColumnView {
    /// One batch for the whole range, however many rows.
    pub rows: ColumnBatch,
    pub deleted: Vec<Value>,
}

impl DeltaStore {
    /// The changes in (W, S] as one [`ColumnView`]. The first request for a (W, S) builds the view;
    /// later ones return the same `Arc`. W == S is an empty view; W above S, or S above the last
    /// applied LSN, is an error and caches nothing.
    pub fn column_view(&self, w: Lsn, s: Lsn) -> Result<Arc<ColumnView>, DeltaError> {
        self.check_range(w, s)?;
        if let Some(view) = self.cached().get(&(w, s)) {
            return Ok(Arc::clone(view));
        }
        // Built without the lock, so other ranges stay readable meanwhile. Two threads building
        // the same range race to insert, and both return the winner's view.
        let view = Arc::new(self.build_view(w, s));
        Ok(Arc::clone(self.cached().entry((w, s)).or_insert(view)))
    }

    /// W above S, or S above the last applied LSN, is refused before anything is built.
    pub(super) fn check_range(&self, w: Lsn, s: Lsn) -> Result<(), DeltaError> {
        if w > s {
            return Err(DeltaError::RangeReversed { w, s });
        }
        if s > self.last {
            return Err(DeltaError::SnapshotNotApplied { s, last: self.last });
        }
        Ok(())
    }

    pub(super) fn cached(&self) -> MutexGuard<'_, BTreeMap<(Lsn, Lsn), Arc<ColumnView>>> {
        // The map is valid even if a holder panicked: every insert is a single call.
        self.views.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One pass over the (key, LSN descending) map: per key, the first version at or below S is
    /// its newest there, and it is in the range only if it is above W.
    fn build_view(&self, w: Lsn, s: Lsn) -> ColumnView {
        let mut rows = Vec::new();
        let mut deleted = Vec::new();
        let mut done: Option<&Key> = None;
        for ((key, Reverse(lsn)), version) in &self.versions {
            if *lsn > s || done == Some(key) {
                continue;
            }
            done = Some(key);
            if *lsn <= w {
                continue;
            }
            match version {
                Version::Row(row) => rows.push(row.clone()),
                Version::Tombstone => deleted.push(key.0.clone()),
            }
        }
        let rows = ColumnBatch::from_rows(&self.schema, &rows)
            .expect("apply validated every row against the schema");
        ColumnView { rows, deleted }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{batch, key, layouts, row, schema};
    use super::*;
    use facet_core::{ChangeBatch, ColId, Column, DataType, Row, Schema, BATCH_ROWS};

    /// Keys 0..=3 of type `t` with key in column `pk`; last applied LSN 12. Key 1 is inserted @3,
    /// updated @7, deleted @9 and re-inserted @12; key 2 inserted @2, deleted @10; key 3 inserted
    /// @1 (first by LSN, last by key); key 0 inserted @5.
    fn history(t: DataType, pk: u32) -> DeltaStore {
        let mut s = DeltaStore::new(schema(t, pk));
        let batches = [
            batch(1, vec![row(t, pk, 3, "x")], vec![], vec![]),
            batch(2, vec![row(t, pk, 2, "p")], vec![], vec![]),
            batch(3, vec![row(t, pk, 1, "a")], vec![], vec![]),
            batch(5, vec![row(t, pk, 0, "z")], vec![], vec![]),
            batch(7, vec![], vec![row(t, pk, 1, "b")], vec![]),
            batch(9, vec![], vec![], vec![key(t, 1)]),
            batch(10, vec![], vec![], vec![key(t, 2)]),
            batch(12, vec![row(t, pk, 1, "c")], vec![], vec![]),
        ];
        for b in &batches {
            s.apply(b).unwrap();
        }
        s
    }

    fn rows_of(view: &ColumnView) -> Vec<Row> {
        assert_eq!(view.rows.len(), view.rows.to_rows().len());
        view.rows.to_rows()
    }

    #[test]
    fn holds_the_newest_version_in_w_s_per_key_for_every_key_type() {
        type Case = (u64, u64, Vec<(u8, &'static str)>, Vec<u8>);
        let cases: Vec<Case> = vec![
            (0, 0, vec![], vec![]),
            (0, 1, vec![(3, "x")], vec![]),
            (1, 2, vec![(2, "p")], vec![]),
            (2, 3, vec![(1, "a")], vec![]),
            (1, 5, vec![(0, "z"), (1, "a"), (2, "p")], vec![]),
            (3, 8, vec![(0, "z"), (1, "b")], vec![]),
            (5, 5, vec![], vec![]),
            (5, 6, vec![], vec![]),
            (7, 9, vec![], vec![1]),
            (8, 11, vec![], vec![1, 2]),
            (9, 12, vec![(1, "c")], vec![2]),
            // Key 1 is deleted @9 and re-inserted @12, both inside the range: a row, not deleted.
            (8, 12, vec![(1, "c")], vec![2]),
            (0, 12, vec![(0, "z"), (1, "c"), (3, "x")], vec![2]),
            (12, 12, vec![], vec![]),
        ];
        for (t, pk) in layouts() {
            let s = history(t, pk);
            for (w, at, rows, deleted) in &cases {
                let v = s.column_view(Lsn(*w), Lsn(*at)).unwrap();
                let want: Vec<Row> = rows.iter().map(|(i, x)| row(t, pk, *i, x)).collect();
                let gone: Vec<Value> = deleted.iter().map(|i| key(t, *i)).collect();
                assert_eq!(rows_of(&v), want, "{t:?} pk@{pk}: rows of ({w}, {at}]");
                assert_eq!(v.deleted, gone, "{t:?} pk@{pk}: deleted in ({w}, {at}]");
            }
        }
    }

    #[test]
    fn refuses_reversed_ranges_and_unapplied_snapshots_and_caches_nothing() {
        let empty = DeltaStore::new(schema(DataType::Int, 0));
        assert_eq!(
            empty.column_view(Lsn(0), Lsn(1)).unwrap_err(),
            DeltaError::SnapshotNotApplied {
                s: Lsn(1),
                last: Lsn(0)
            }
        );
        let v = empty.column_view(Lsn(0), Lsn(0)).unwrap();
        assert!(v.rows.is_empty() && v.deleted.is_empty());

        for (t, pk) in layouts() {
            let mut s = history(t, pk);
            let refused = [
                (
                    6,
                    5,
                    DeltaError::RangeReversed {
                        w: Lsn(6),
                        s: Lsn(5),
                    },
                ),
                (
                    13,
                    12,
                    DeltaError::RangeReversed {
                        w: Lsn(13),
                        s: Lsn(12),
                    },
                ),
                (
                    0,
                    13,
                    DeltaError::SnapshotNotApplied {
                        s: Lsn(13),
                        last: Lsn(12),
                    },
                ),
                (
                    13,
                    13,
                    DeltaError::SnapshotNotApplied {
                        s: Lsn(13),
                        last: Lsn(12),
                    },
                ),
                (
                    0,
                    u64::MAX,
                    DeltaError::SnapshotNotApplied {
                        s: Lsn(u64::MAX),
                        last: Lsn(12),
                    },
                ),
            ];
            for (w, at, err) in &refused {
                assert_eq!(
                    s.column_view(Lsn(*w), Lsn(*at)).unwrap_err(),
                    *err,
                    "{t:?} pk@{pk}: ({w}, {at}]"
                );
            }
            assert!(
                s.views.lock().unwrap().is_empty(),
                "{t:?} pk@{pk}: a refused range cached a view"
            );

            // Once @13 is applied, the range refused before is built from every change in it.
            s.apply(&batch(13, vec![], vec![], vec![key(t, 0)]))
                .unwrap();
            let v = s.column_view(Lsn(0), Lsn(13)).unwrap();
            assert_eq!(
                rows_of(&v),
                vec![row(t, pk, 1, "c"), row(t, pk, 3, "x")],
                "{t:?} pk@{pk}"
            );
            assert_eq!(v.deleted, vec![key(t, 0), key(t, 2)], "{t:?} pk@{pk}");
            let v = s.column_view(Lsn(12), Lsn(13)).unwrap();
            assert!(v.rows.is_empty(), "{t:?} pk@{pk}");
            assert_eq!(v.deleted, vec![key(t, 0)], "{t:?} pk@{pk}");
            assert_eq!(
                s.column_view(Lsn(6), Lsn(5)).unwrap_err(),
                DeltaError::RangeReversed {
                    w: Lsn(6),
                    s: Lsn(5)
                }
            );
        }
    }

    #[test]
    fn the_same_range_returns_the_cached_view_also_after_later_batches() {
        let pairs = [(0, 0), (0, 12), (8, 12), (9, 12), (0, 1), (1, 5)];
        for (t, pk) in layouts() {
            let mut s = history(t, pk);
            let first: Vec<Arc<ColumnView>> = pairs
                .iter()
                .map(|(w, at)| s.column_view(Lsn(*w), Lsn(*at)).unwrap())
                .collect();
            let contents: Vec<(Vec<Row>, Vec<Value>)> = first
                .iter()
                .map(|v| (rows_of(v), v.deleted.clone()))
                .collect();
            for (i, a) in first.iter().enumerate() {
                for b in &first[i + 1..] {
                    assert!(!Arc::ptr_eq(a, b), "{t:?} pk@{pk}: two ranges share a view");
                }
            }
            let cached: Vec<(Lsn, Lsn)> = s.views.lock().unwrap().keys().copied().collect();
            let mut want: Vec<(Lsn, Lsn)> =
                pairs.iter().map(|(w, at)| (Lsn(*w), Lsn(*at))).collect();
            want.sort();
            assert_eq!(cached, want, "{t:?} pk@{pk}: cached ranges");

            s.apply(&batch(
                13,
                vec![row(t, pk, 4, "n")],
                vec![row(t, pk, 0, "u")],
                vec![key(t, 3)],
            ))
            .unwrap();
            for (((w, at), a), (rows, deleted)) in pairs.iter().zip(&first).zip(&contents) {
                let b = s.column_view(Lsn(*w), Lsn(*at)).unwrap();
                assert!(Arc::ptr_eq(a, &b), "{t:?} pk@{pk}: ({w}, {at}] after @13");
                assert_eq!(
                    &rows_of(&b),
                    rows,
                    "{t:?} pk@{pk}: ({w}, {at}] rows after @13"
                );
                assert_eq!(
                    &b.deleted, deleted,
                    "{t:?} pk@{pk}: ({w}, {at}] deleted after @13"
                );
            }
        }
    }

    #[test]
    fn concurrent_requests_for_one_range_share_one_view() {
        let s = history(DataType::Str, 1);
        let views: Vec<Arc<ColumnView>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| s.column_view(Lsn(0), Lsn(12)).unwrap()))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for v in &views[1..] {
            assert!(Arc::ptr_eq(&views[0], v));
        }
    }

    #[test]
    fn a_view_is_one_batch_however_many_rows() {
        let int = |k: i64, v: i64| Row::new(vec![Value::Int(k), Value::Int(v)]);
        let mut s = DeltaStore::new(
            Schema::new(
                vec![
                    Column::new("id", DataType::Int, false),
                    Column::new("v", DataType::Int, false),
                ],
                ColId(0),
            )
            .unwrap(),
        );
        // Three batches, each holding every third key, newest-LSN batch first in key order.
        let n = 3 * BATCH_ROWS as i64 + 5;
        for lsn in 1..=3u64 {
            let mut b = ChangeBatch::new(Lsn(lsn));
            b.inserts = (0..n)
                .filter(|k| k % 3 == 3 - lsn as i64)
                .map(|k| int(k, -k))
                .collect();
            s.apply(&b).unwrap();
        }
        let v = s.column_view(Lsn(0), Lsn(3)).unwrap();
        assert_eq!(v.rows.len(), n as usize);
        assert_eq!(
            v.rows.to_rows(),
            (0..n).map(|k| int(k, -k)).collect::<Vec<_>>()
        );
        assert!(v.deleted.is_empty());
    }

    /// The locked acceptance store: batch @n for n = 1..=25 inserts (n, n); @12 also inserts
    /// (100, 12); @18 updates (100, 18); @15 deletes key 5; @22 updates (12, 22).
    #[test]
    fn the_acceptance_cases() {
        let int = |k: i64, v: i64| Row::new(vec![Value::Int(k), Value::Int(v)]);
        let mut s = DeltaStore::new(
            Schema::new(
                vec![
                    Column::new("id", DataType::Int, false),
                    Column::new("v", DataType::Int, false),
                ],
                ColId(0),
            )
            .unwrap(),
        );
        let at = |n: i64| {
            let mut b = ChangeBatch::new(Lsn(n as u64));
            b.inserts.push(int(n, n));
            match n {
                12 => b.inserts.push(int(100, 12)),
                15 => b.deletes.push(Value::Int(5)),
                18 => b.updates.push(int(100, 18)),
                22 => b.updates.push(int(12, 22)),
                _ => {}
            }
            b
        };
        for n in 1..=25 {
            s.apply(&at(n)).unwrap();
        }
        let upto = |hi: i64, twelve: i64| {
            let mut rows: Vec<Row> = (11..=hi)
                .map(|k| int(k, if k == 12 { twelve } else { k }))
                .collect();
            rows.push(int(100, 18));
            rows
        };
        let v20 = s.column_view(Lsn(10), Lsn(20)).unwrap();
        assert_eq!(v20.rows.to_rows(), upto(20, 12));
        assert_eq!(v20.deleted, vec![Value::Int(5)]);
        assert!(Arc::ptr_eq(&v20, &s.column_view(Lsn(10), Lsn(20)).unwrap()));
        let v21 = s.column_view(Lsn(10), Lsn(21)).unwrap();
        assert!(!Arc::ptr_eq(&v20, &v21));
        assert_eq!(v21.rows.to_rows(), upto(21, 12));
        let v = s.column_view(Lsn(20), Lsn(20)).unwrap();
        assert!(v.rows.is_empty() && v.deleted.is_empty());
        assert!(s.column_view(Lsn(21), Lsn(20)).is_err());
        assert!(s.column_view(Lsn(10), Lsn(30)).is_err());
        for n in 26..=30 {
            s.apply(&at(n)).unwrap();
        }
        assert!(Arc::ptr_eq(&v20, &s.column_view(Lsn(10), Lsn(20)).unwrap()));
        assert_eq!(v20.rows.to_rows(), upto(20, 12));
        let v30 = s.column_view(Lsn(10), Lsn(30)).unwrap();
        assert_eq!(v30.rows.to_rows(), upto(30, 22));
        assert_eq!(v30.deleted, vec![Value::Int(5)]);
    }
}
