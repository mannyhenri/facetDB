// AC-2: the same (W, S) requested again is served from the cache.
// Store as in AC-1 (batches @1..@25). column_view(10, 20) twice -> the same Arc (Arc::ptr_eq);
// column_view(10, 21) -> a different Arc whose rows are (11,11) .. (21,21), (100,18); after applying
// a batch @26 inserting (26, 26), column_view(10, 20) still returns the first Arc, with the same rows,
// and column_view(10, 21) still returns its own Arc.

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

fn expected(s: i64) -> Vec<Row> {
    let mut rows: Vec<Row> = (11..=s).map(|k| r(k, k)).collect();
    rows.push(r(100, 18));
    rows
}

#[test]
fn ac_2_same_w_s_returns_the_cached_arc() {
    let mut store = store_1_to_25();
    let first = view(&store, 10, 20).expect("column_view(10, 20)");
    assert_eq!(first.rows.to_rows(), expected(20), "column_view(10, 20): rows");
    let again = view(&store, 10, 20).expect("column_view(10, 20) again");
    assert!(Arc::ptr_eq(&first, &again), "column_view(10, 20) twice must return the same Arc");

    let wider = view(&store, 10, 21).expect("column_view(10, 21)");
    assert!(!Arc::ptr_eq(&first, &wider), "column_view(10, 21) must not reuse the (10, 20) view");
    assert!(wider.rows.to_rows().contains(&r(21, 21)), "column_view(10, 21): rows include (21, 21)");
    assert_eq!(wider.rows.to_rows(), expected(21), "column_view(10, 21): rows");
    assert_eq!(wider.deleted, vec![Value::Int(5)], "column_view(10, 21): deleted keys");

    let mut b = ChangeBatch::new(Lsn(26));
    b.inserts.push(r(26, 26));
    store.apply(&b).expect("apply @26");

    let after = view(&store, 10, 20).expect("column_view(10, 20) after @26");
    assert!(Arc::ptr_eq(&first, &after), "column_view(10, 20) after @26 must return the first Arc");
    assert_eq!(after.rows.to_rows(), expected(20), "column_view(10, 20) after @26: rows unchanged");
    assert_eq!(after.deleted, vec![Value::Int(5)], "column_view(10, 20) after @26: deleted unchanged");
    let wider_after = view(&store, 10, 21).expect("column_view(10, 21) after @26");
    assert!(Arc::ptr_eq(&wider, &wider_after), "column_view(10, 21) after @26 must return its first Arc");
}
