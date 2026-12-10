// AC-3: an invalid range, column or query is an error (with no hits) and never a panic.
// AC-1 store (last applied @25): (21, 20) -> Err(RangeReversed); (10, 30) -> Err(SnapshotNotApplied);
// ColId(0) (the Int key) -> Err; ColId(9) (past the schema) -> Err; query [0,0,0] on the dim-2
// column -> Err; a store whose emb column is nullable -> Err for any search. After the errors, a
// valid search still returns the AC-1 result.

use std::panic::{catch_unwind, AssertUnwindSafe};

use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_delta::{DeltaError, DeltaStore, VectorHits};

fn schema(nullable: bool) -> Schema {
    Schema::new(
        vec![
            Column::new("id", DataType::Int, false),
            Column::new("emb", DataType::Vector { dim: 2 }, nullable),
        ],
        ColId(0),
    )
    .unwrap()
}

fn r(k: i64, v: [f32; 2]) -> Row {
    Row::new(vec![Value::Int(k), Value::Vector(v.to_vec())])
}

/// The AC-1 store over a schema whose emb column is nullable or not.
fn ac1_store(nullable: bool) -> DeltaStore {
    let mut store = DeltaStore::new(schema(nullable));
    let mut apply = |lsn: u64, f: &dyn Fn(&mut ChangeBatch)| {
        let mut b = ChangeBatch::new(Lsn(lsn));
        f(&mut b);
        store.apply(&b).unwrap_or_else(|e| panic!("apply @{lsn}: {e:?}"));
    };
    apply(5, &|b| b.inserts.push(r(1, [0.0, 0.0])));
    apply(12, &|b| b.inserts.push(r(4, [3.0, 4.0])));
    apply(14, &|b| b.inserts.push(r(5, [0.0, 0.0])));
    apply(15, &|b| b.inserts.push(r(2, [1.0, 0.0])));
    apply(16, &|b| b.deletes.push(Value::Int(5)));
    apply(18, &|b| b.updates.push(r(4, [0.0, 1.0])));
    apply(25, &|b| b.inserts.push(r(3, [0.0, 0.0])));
    store
}

/// vector_search with its signature pinned: Result<VectorHits, DeltaError>; a panic fails the test
/// with the case named.
fn search(store: &DeltaStore, w: u64, s: u64, col: u32, q: &[f32], k: usize) -> Result<VectorHits, DeltaError> {
    catch_unwind(AssertUnwindSafe(|| store.vector_search(Lsn(w), Lsn(s), ColId(col), q, k)))
        .unwrap_or_else(|_| panic!("vector_search({w}, {s}, ColId({col}), {q:?}, {k}) panicked instead of returning Err"))
}

/// An error that is about the column or query, not about the range.
fn assert_column_error(got: Result<VectorHits, DeltaError>, case: &str) {
    match got {
        Ok(h) => panic!("{case}: expected Err, got hits {:?} deleted {:?}", h.hits, h.deleted),
        Err(DeltaError::RangeReversed { .. }) | Err(DeltaError::SnapshotNotApplied { .. }) => {
            panic!("{case}: expected a column/query error, got a range error {got:?}", got = got.err())
        }
        Err(_) => {}
    }
}

#[test]
fn ac_3_invalid_range_column_or_query_is_an_error() {
    let store = ac1_store(false);

    match search(&store, 21, 20, 1, &[0.0, 0.0], 10) {
        Err(DeltaError::RangeReversed { .. }) => {}
        other => panic!("(21, 20): expected Err(RangeReversed), got {:?}", other.map(|h| h.hits)),
    }
    match search(&store, 10, 30, 1, &[0.0, 0.0], 10) {
        Err(DeltaError::SnapshotNotApplied { .. }) => {}
        other => panic!("(10, 30) with last @25: expected Err(SnapshotNotApplied), got {:?}", other.map(|h| h.hits)),
    }

    assert_column_error(search(&store, 10, 20, 0, &[0.0, 0.0], 10), "ColId(0), the Int key column");
    assert_column_error(search(&store, 10, 20, 9, &[0.0, 0.0], 10), "ColId(9), past the schema");
    assert_column_error(search(&store, 10, 20, 1, &[0.0, 0.0, 0.0], 10), "query [0,0,0] on a dim-2 column");
    assert_column_error(search(&store, 10, 20, 1, &[0.0], 10), "query [0] on a dim-2 column");
    assert_column_error(search(&store, 10, 20, 1, &[], 10), "empty query on a dim-2 column");

    let nullable = ac1_store(true);
    assert_column_error(search(&nullable, 10, 20, 1, &[0.0, 0.0], 10), "nullable emb column, (10, 20)");
    assert_column_error(search(&nullable, 0, 25, 1, &[0.0, 0.0], 0), "nullable emb column, (0, 25), k = 0");

    let got = search(&store, 10, 20, 1, &[0.0, 0.0], 10).expect("valid search after the errors");
    assert_eq!(got.hits, vec![(Value::Int(2), 1.0), (Value::Int(4), 1.0)], "valid search after the errors: hits");
    assert_eq!(got.deleted, vec![Value::Int(5)], "valid search after the errors: deleted");
}
