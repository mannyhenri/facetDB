//! Brute-force nearest-neighbour search over the vectors changed in a range of LSNs.
//!
//! The flat array searched is the column view's vector column: [`DeltaStore::column_view`] holds
//! each changed key's newest version in (W, S] as one batch, in key order, and a vector column of
//! that batch is one `Vec<f32>` of `rows × dim`. The search shares the view's (W, S) cache.

use std::cmp::Ordering;

use facet_core::{ColId, ColumnData, DataType, Lsn, Value};

use super::{DeltaError, DeltaStore};

/// The result of [`DeltaStore::vector_search`] over (W, S].
#[derive(Debug)]
pub struct VectorHits {
    /// (primary key, squared L2 distance to the query), nearest first, ties in key order.
    pub hits: Vec<(Value, f32)>,
    /// Keys whose newest version in (W, S] is a delete, in key order.
    pub deleted: Vec<Value>,
}

impl DeltaStore {
    /// The `k` keys whose newest vector in (W, S] (column `col`) is nearest to `query` by squared
    /// L2 distance, plus every key deleted in (W, S]. The range is checked first, as in
    /// [`DeltaStore::column_view`]; then `col` must be a non-nullable vector column and `query`
    /// must have its dimension. A refused search caches nothing.
    pub fn vector_search(
        &self,
        w: Lsn,
        s: Lsn,
        col: ColId,
        query: &[f32],
        k: usize,
    ) -> Result<VectorHits, DeltaError> {
        self.check_range(w, s)?;
        let column = self
            .schema
            .column(col)
            .ok_or(DeltaError::NotVectorColumn(col))?;
        let DataType::Vector { dim } = column.data_type else {
            return Err(DeltaError::NotVectorColumn(col));
        };
        if column.nullable {
            return Err(DeltaError::NullableVectorColumn(col));
        }
        if query.len() != dim {
            return Err(DeltaError::QueryDimMismatch {
                dim,
                len: query.len(),
            });
        }

        let view = self.column_view(w, s)?;
        let columns = view.rows.columns();
        let ColumnData::Vector { values, .. } = &columns[col.index()] else {
            unreachable!("the batch follows the schema, where {col:?} is a vector column");
        };
        let distance = |row: usize| -> f32 {
            let v = &values[row * dim..(row + 1) * dim];
            v.iter().zip(query).map(|(a, b)| (a - b) * (a - b)).sum()
        };
        let mut ranked: Vec<(f32, usize)> = (0..view.rows.len())
            .map(|row| (distance(row), row))
            .collect();
        // Rows are in key order, so the row index breaks distance ties by key.
        let order = |a: &(f32, usize), b: &(f32, usize)| -> Ordering {
            a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
        };
        if k < ranked.len() {
            if k > 0 {
                ranked.select_nth_unstable_by(k - 1, order);
            }
            ranked.truncate(k);
        }
        ranked.sort_unstable_by(order);

        let keys = &columns[self.schema.primary_key().index()];
        let hits = ranked
            .into_iter()
            .map(|(d, row)| (key_at(keys, row), d))
            .collect();
        Ok(VectorHits {
            hits,
            deleted: view.deleted.clone(),
        })
    }
}

/// Row `row` of a primary-key column (never null: keys are non-nullable Int, Str or Bytes).
fn key_at(keys: &ColumnData, row: usize) -> Value {
    match keys {
        ColumnData::Int(a) => Value::Int(a[row]),
        ColumnData::Str(a) => Value::Str(a[row].clone()),
        ColumnData::Bytes(a) => Value::Bytes(a[row].clone()),
        ColumnData::Float(_) | ColumnData::Vector { .. } => {
            unreachable!("Schema::new only accepts Int, Str or Bytes primary keys")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{batch, key, layouts};
    use super::*;
    use facet_core::{Column, DataType, Row, Schema};

    /// A table with the key of type `t` in column `pk` (0 or 1) and a dim-2 vector in the other.
    fn schema(t: DataType, pk: u32, nullable: bool) -> Schema {
        let mut cols = vec![Column::new("emb", DataType::Vector { dim: 2 }, nullable)];
        cols.insert(pk as usize, Column::new("k", t, false));
        Schema::new(cols, ColId(pk)).unwrap()
    }

    fn emb(pk: u32) -> ColId {
        ColId(1 - pk)
    }

    fn row(t: DataType, pk: u32, i: u8, v: [f32; 2]) -> Row {
        let mut values = vec![Value::Vector(v.to_vec())];
        values.insert(pk as usize, key(t, i));
        Row::new(values)
    }

    fn hits(t: DataType, pairs: &[(u8, f32)]) -> Vec<(Value, f32)> {
        pairs.iter().map(|&(i, d)| (key(t, i), d)).collect()
    }

    /// Last applied LSN 12. Key 1: [3,4] @3, updated to [0,1] @7, deleted @9, re-inserted [2,0]
    /// @12. Key 2: [1,0] @2, deleted @10. Key 3: [0,0] @1. Key 0: [1,0] @5. Key 4: [0,2] @11.
    fn history(t: DataType, pk: u32) -> DeltaStore {
        let mut s = DeltaStore::new(schema(t, pk, false));
        let r = |i, v| row(t, pk, i, v);
        let batches = [
            batch(1, vec![r(3, [0.0, 0.0])], vec![], vec![]),
            batch(2, vec![r(2, [1.0, 0.0])], vec![], vec![]),
            batch(3, vec![r(1, [3.0, 4.0])], vec![], vec![]),
            batch(5, vec![r(0, [1.0, 0.0])], vec![], vec![]),
            batch(7, vec![], vec![r(1, [0.0, 1.0])], vec![]),
            batch(9, vec![], vec![], vec![key(t, 1)]),
            batch(10, vec![], vec![], vec![key(t, 2)]),
            batch(11, vec![r(4, [0.0, 2.0])], vec![], vec![]),
            batch(12, vec![r(1, [2.0, 0.0])], vec![], vec![]),
        ];
        for b in &batches {
            s.apply(b).unwrap();
        }
        s
    }

    #[test]
    fn ranks_the_newest_vector_per_key_in_w_s_for_every_key_type() {
        type Case = (u64, u64, Vec<(u8, f32)>, Vec<u8>);
        // Query [0,0], k = 10: every candidate.
        let cases: Vec<Case> = vec![
            (0, 0, vec![], vec![]),
            (0, 1, vec![(3, 0.0)], vec![]),
            // Keys 0 and 2 tie at 1.0: key order. Key 1 is searched with [3,4] (25).
            (0, 5, vec![(3, 0.0), (0, 1.0), (2, 1.0), (1, 25.0)], vec![]),
            // Key 1's update @7 replaces [3,4] with [0,1]; it ties key 0 and comes after it.
            (3, 8, vec![(0, 1.0), (1, 1.0)], vec![]),
            // Versions at or below W are not candidates, even when newer than S's other keys.
            (5, 8, vec![(1, 1.0)], vec![]),
            (7, 9, vec![], vec![1]),
            (8, 11, vec![(4, 4.0)], vec![1, 2]),
            // Deleted @9 and re-inserted @12 inside the range: a hit with the new vector.
            (8, 12, vec![(1, 4.0), (4, 4.0)], vec![2]),
            (0, 12, vec![(3, 0.0), (0, 1.0), (1, 4.0), (4, 4.0)], vec![2]),
            (12, 12, vec![], vec![]),
        ];
        for (t, pk) in layouts() {
            let s = history(t, pk);
            for (w, at, want, deleted) in &cases {
                let got = s
                    .vector_search(Lsn(*w), Lsn(*at), emb(pk), &[0.0, 0.0], 10)
                    .unwrap();
                let want = hits(t, want);
                let gone: Vec<Value> = deleted.iter().map(|i| key(t, *i)).collect();
                assert_eq!(got.hits, want, "{t:?} pk@{pk}: hits in ({w}, {at}]");
                assert_eq!(got.deleted, gone, "{t:?} pk@{pk}: deleted in ({w}, {at}]");
            }
        }
    }

    #[test]
    fn keeps_the_k_nearest_with_ties_in_key_order() {
        for (t, pk) in layouts() {
            let s = history(t, pk);
            let all = [(3, 0.0), (0, 1.0), (1, 4.0), (4, 4.0)];
            for k in 0..=6 {
                let got = s
                    .vector_search(Lsn(0), Lsn(12), emb(pk), &[0.0, 0.0], k)
                    .unwrap();
                let want = hits(t, &all[..k.min(all.len())]);
                assert_eq!(got.hits, want, "{t:?} pk@{pk}: k = {k}");
                // Deleted keys do not depend on k, also for k = 0.
                assert_eq!(got.deleted, vec![key(t, 2)], "{t:?} pk@{pk}: k = {k}");
            }
            let got = s
                .vector_search(Lsn(0), Lsn(12), emb(pk), &[0.0, 0.0], usize::MAX)
                .unwrap();
            assert_eq!(got.hits, hits(t, &all), "{t:?} pk@{pk}: k = usize::MAX");
        }
    }

    #[test]
    fn distance_is_squared_l2_in_f32() {
        let s = history(DataType::Int, 0);
        let got = s
            .vector_search(Lsn(0), Lsn(12), ColId(1), &[3.0, 4.0], 10)
            .unwrap();
        // From [3,4]: key 1 [2,0] is 1+16, key 4 [0,2] is 9+4, key 0 [1,0] is 4+16, key 3 is 25.
        assert_eq!(
            got.hits,
            hits(DataType::Int, &[(4, 13.0), (1, 17.0), (0, 20.0), (3, 25.0)])
        );
        // A fractional query: (2 - 0.5)² + (0 - 0.25)² = 2.25 + 0.0625, exact in f32.
        let got = s
            .vector_search(Lsn(11), Lsn(12), ColId(1), &[0.5, 0.25], 10)
            .unwrap();
        assert_eq!(got.hits, hits(DataType::Int, &[(1, 2.3125)]));
    }

    #[test]
    fn nan_distances_are_ranked_deterministically_and_never_panic() {
        let mut s = DeltaStore::new(schema(DataType::Int, 0, false));
        let r = |i, v| row(DataType::Int, 0, i, v);
        s.apply(&batch(
            1,
            vec![
                r(0, [f32::NAN, 0.0]),
                r(1, [1.0, 0.0]),
                r(2, [f32::NAN, 1.0]),
                r(3, [0.0, 0.0]),
            ],
            vec![],
            vec![],
        ))
        .unwrap();
        let search = || {
            s.vector_search(Lsn(0), Lsn(1), ColId(1), &[0.0, 0.0], 10)
                .unwrap()
        };
        let got = search();
        let keys = |h: &[(Value, f32)]| h.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        assert_eq!(
            keys(&got.hits),
            keys(&search().hits),
            "the order is deterministic"
        );
        // total_cmp puts a NaN above or below every number by its sign bit; among numbers and
        // among NaNs of one sign the order is distance, then key.
        let (finite, nan): (Vec<_>, Vec<_>) = got.hits.into_iter().partition(|(_, d)| !d.is_nan());
        assert_eq!(finite, [(Value::Int(3), 0.0), (Value::Int(1), 1.0)]);
        assert_eq!(keys(&nan), [Value::Int(0), Value::Int(2)]);
        // A NaN query makes every distance NaN: key order.
        let got = s
            .vector_search(Lsn(0), Lsn(1), ColId(1), &[f32::NAN, 0.0], 3)
            .unwrap();
        assert_eq!(
            keys(&got.hits),
            [Value::Int(0), Value::Int(1), Value::Int(2)]
        );
    }

    #[test]
    fn a_dim_0_column_puts_every_row_at_distance_0_in_key_order() {
        let cols = vec![
            Column::new("k", DataType::Int, false),
            Column::new("emb", DataType::Vector { dim: 0 }, false),
        ];
        let mut s = DeltaStore::new(Schema::new(cols, ColId(0)).unwrap());
        let r = |i: i64| Row::new(vec![Value::Int(i), Value::Vector(vec![])]);
        s.apply(&batch(1, vec![r(2), r(0), r(1)], vec![], vec![]))
            .unwrap();
        let got = s.vector_search(Lsn(0), Lsn(1), ColId(1), &[], 2).unwrap();
        assert_eq!(got.hits, hits(DataType::Int, &[(0, 0.0), (1, 0.0)]));
    }

    #[test]
    fn refuses_bad_ranges_columns_and_queries_and_caches_nothing() {
        for (t, pk) in layouts() {
            let s = history(t, pk);
            let search = |w, at, col, q: &[f32]| s.vector_search(Lsn(w), Lsn(at), col, q, 10);
            let refused = [
                (
                    6,
                    5,
                    emb(pk),
                    vec![0.0, 0.0],
                    DeltaError::RangeReversed {
                        w: Lsn(6),
                        s: Lsn(5),
                    },
                ),
                (
                    0,
                    13,
                    emb(pk),
                    vec![0.0, 0.0],
                    DeltaError::SnapshotNotApplied {
                        s: Lsn(13),
                        last: Lsn(12),
                    },
                ),
                // Range errors come first, whatever the column and query.
                (
                    6,
                    5,
                    ColId(9),
                    vec![],
                    DeltaError::RangeReversed {
                        w: Lsn(6),
                        s: Lsn(5),
                    },
                ),
                (
                    0,
                    13,
                    ColId(pk),
                    vec![0.0],
                    DeltaError::SnapshotNotApplied {
                        s: Lsn(13),
                        last: Lsn(12),
                    },
                ),
                (
                    0,
                    12,
                    ColId(pk),
                    vec![0.0, 0.0],
                    DeltaError::NotVectorColumn(ColId(pk)),
                ),
                (
                    0,
                    12,
                    ColId(2),
                    vec![0.0, 0.0],
                    DeltaError::NotVectorColumn(ColId(2)),
                ),
                (
                    0,
                    12,
                    ColId(u32::MAX),
                    vec![0.0, 0.0],
                    DeltaError::NotVectorColumn(ColId(u32::MAX)),
                ),
                (
                    0,
                    12,
                    emb(pk),
                    vec![],
                    DeltaError::QueryDimMismatch { dim: 2, len: 0 },
                ),
                (
                    0,
                    12,
                    emb(pk),
                    vec![0.0],
                    DeltaError::QueryDimMismatch { dim: 2, len: 1 },
                ),
                (
                    0,
                    12,
                    emb(pk),
                    vec![0.0; 3],
                    DeltaError::QueryDimMismatch { dim: 2, len: 3 },
                ),
            ];
            for (w, at, col, q, err) in &refused {
                assert_eq!(
                    search(*w, *at, *col, q).unwrap_err(),
                    *err,
                    "{t:?} pk@{pk}: ({w}, {at}] {col:?} {q:?}"
                );
            }
            assert!(
                s.views.lock().unwrap().is_empty(),
                "{t:?} pk@{pk}: a refused search cached a view"
            );

            let mut nullable = DeltaStore::new(schema(t, pk, true));
            nullable
                .apply(&batch(1, vec![row(t, pk, 0, [0.0, 0.0])], vec![], vec![]))
                .unwrap();
            for (w, at, k) in [(0, 1, 10), (0, 0, 0), (1, 1, 10)] {
                assert_eq!(
                    nullable
                        .vector_search(Lsn(w), Lsn(at), emb(pk), &[0.0, 0.0], k)
                        .unwrap_err(),
                    DeltaError::NullableVectorColumn(emb(pk)),
                    "{t:?} pk@{pk}: nullable, ({w}, {at}] k = {k}"
                );
            }
            assert!(nullable.views.lock().unwrap().is_empty(), "{t:?} pk@{pk}");
        }
    }

    #[test]
    fn searches_the_cached_column_view() {
        let s = history(DataType::Int, 0);
        s.vector_search(Lsn(0), Lsn(12), ColId(1), &[0.0, 0.0], 1)
            .unwrap();
        let cached: Vec<(Lsn, Lsn)> = s.views.lock().unwrap().keys().copied().collect();
        assert_eq!(cached, [(Lsn(0), Lsn(12))]);
        let view = s.column_view(Lsn(0), Lsn(12)).unwrap();
        s.vector_search(Lsn(0), Lsn(12), ColId(1), &[0.0, 0.0], 1)
            .unwrap();
        let again = s.column_view(Lsn(0), Lsn(12)).unwrap();
        assert!(std::sync::Arc::ptr_eq(&view, &again));
        assert_eq!(s.views.lock().unwrap().len(), 1);
    }
}
