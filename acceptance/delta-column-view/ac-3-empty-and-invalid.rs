// AC-3: an empty range gives an empty view; an invalid range is an error and caches nothing.
// Store as in AC-1 (last applied @25). column_view(20, 20) -> 0 rows, deleted empty;
// column_view(21, 20) -> Err (W > S); column_view(10, 30) -> Err (S above the last applied LSN).
// After applying batches @26..@30 inserting (n, n), column_view(10, 30) succeeds with every change in
// (10, 30]: (11,11), (12,22), (13,13) .. (30,30), (100,18), deleted = [5]. A view clamped to @25 and
// cached by the failed request would miss keys 26..30.

use std::sync::Arc;

use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_delta::{ColumnView, DeltaError, DeltaStore};

fn int_schema() -> Schema {
    Schema::new(
        vec![Column::new("id", DataType::Int, false), Column::new("v", DataType::Int, false)],
        ColId(0),
    )
    .unwrap()
}

fn r(k: i64, v: i64) -> Row {
    Row::new(vec![Value::Int(k), Value::Int(v)])
}

/// The criterion's store: batch @n for n = 1..=25 inserts (n, n); @12 also inserts (100, 12);
/// @18 updates (100, 18); @15 deletes key 5; @22 updates (12, 22). Last applied LSN: 25.
fn store_1_to_25() -> DeltaStore {
    let mut store = DeltaStore::new(int_schema());
    for n in 1..=25 {
        store.apply(&batch_at(n)).unwrap_or_else(|e| panic!("apply @{n}: {e:?}"));
    }
    store
}

fn batch_at(n: u64) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(n));
    b.inserts.push(r(n as i64, n as i64));
    match n {
        12 => b.inserts.push(r(100, 12)),
        15 => b.deletes.push(Value::Int(5)),
        18 => b.updates.push(r(100, 18)),
        22 => b.updates.push(r(12, 22)),
        _ => {}
    }
    b
}

/// column_view(w, s), with its signature pinned: Result<Arc<ColumnView>, DeltaError>.
fn view(store: &DeltaStore, w: u64, s: u64) -> Result<Arc<ColumnView>, DeltaError> {
    store.column_view(Lsn(w), Lsn(s))
}

#[test]
fn ac_3_empty_range_is_empty_and_invalid_ranges_are_errors_that_cache_nothing() {
    let mut store = store_1_to_25();

    let empty = view(&store, 20, 20).expect("column_view(20, 20)");
    assert_eq!(empty.rows.len(), 0, "column_view(20, 20): rows");
    assert!(empty.rows.to_rows().is_empty(), "column_view(20, 20): rows");
    assert!(empty.deleted.is_empty(), "column_view(20, 20): deleted, got {:?}", empty.deleted);

    assert!(view(&store, 21, 20).is_err(), "column_view(21, 20): W > S must be an error");
    assert!(view(&store, 10, 30).is_err(), "column_view(10, 30) with last applied @25 must be an error");
    assert!(view(&store, 10, 26).is_err(), "column_view(10, 26) with last applied @25 must be an error");
    assert!(view(&store, 10, 30).is_err(), "column_view(10, 30) asked again must still be an error");

    for n in 26..=30 {
        let mut b = ChangeBatch::new(Lsn(n));
        b.inserts.push(r(n as i64, n as i64));
        store.apply(&b).unwrap_or_else(|e| panic!("apply @{n}: {e:?}"));
    }

    let v = view(&store, 10, 30).expect("column_view(10, 30) after @26..@30");
    let rows = v.rows.to_rows();
    for k in 26..=30 {
        assert!(rows.contains(&r(k, k)), "column_view(10, 30): rows include ({k}, {k})");
    }
    let mut expected: Vec<Row> = (11..=30).map(|k| if k == 12 { r(12, 22) } else { r(k, k) }).collect();
    expected.push(r(100, 18));
    assert_eq!(rows, expected, "column_view(10, 30): rows");
    assert_eq!(v.deleted, vec![Value::Int(5)], "column_view(10, 30): deleted keys");
}
