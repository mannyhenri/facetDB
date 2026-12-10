// AC-1: column_view(W, S) is one ColumnBatch holding exactly the newest row version of each key
// changed in (W, S], sorted by primary key, and `deleted` lists the keys whose newest version in
// (W, S] is a tombstone.
// Store: batch @n for n = 1..=25 inserts (n, n); @12 also inserts (100, 12); @18 updates (100, 18);
// @15 deletes key 5; @22 updates (12, 22). column_view(10, 20) -> rows exactly (11,11) .. (20,20),
// (100,18) in that order (not (10,10): W is exclusive; (20,20): S is inclusive; (12,12) not (12,22):
// versions above S are ignored; (100,18) not (100,12): newest in range wins; 100 last: sorted by key,
// not by LSN) and deleted = [5]. A store with 2,000 keys (even keys @1, odd keys @2) ->
// column_view(0, 2) is one ColumnBatch of 2,000 rows in key order.

use std::sync::Arc;

use facet_core::{ChangeBatch, ColId, Column, ColumnBatch, DataType, Lsn, Row, Schema, Value};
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
fn ac_1_newest_row_per_key_in_w_s_sorted_with_deleted_keys() {
    let store = store_1_to_25();
    let v = view(&store, 10, 20).expect("column_view(10, 20)");
    let rows: &ColumnBatch = &v.rows;
    let mut expected: Vec<Row> = (11..=20).map(|k| r(k, k)).collect();
    expected.push(r(100, 18));
    assert_eq!(rows.len(), 11, "column_view(10, 20): row count");
    assert_eq!(rows.to_rows(), expected, "column_view(10, 20): rows");
    let deleted: &Vec<Value> = &v.deleted;
    assert_eq!(deleted, &vec![Value::Int(5)], "column_view(10, 20): deleted keys");
}

#[test]
fn ac_1_two_thousand_keys_are_one_batch_of_2000_rows() {
    let mut store = DeltaStore::new(int_schema());
    for (lsn, parity) in [(1u64, 0i64), (2, 1)] {
        let mut b = ChangeBatch::new(Lsn(lsn));
        b.inserts = (0..2000).filter(|k| k % 2 == parity).map(|k| r(k, k * 3)).collect();
        assert_eq!(b.inserts.len(), 1000);
        store.apply(&b).unwrap_or_else(|e| panic!("apply @{lsn}: {e:?}"));
    }
    let v = view(&store, 0, 2).expect("column_view(0, 2)");
    assert_eq!(v.rows.len(), 2000, "column_view(0, 2): one ColumnBatch of 2,000 rows");
    let expected: Vec<Row> = (0..2000).map(|k| r(k, k * 3)).collect();
    assert_eq!(v.rows.to_rows(), expected, "column_view(0, 2): rows in key order");
    assert!(v.deleted.is_empty(), "column_view(0, 2): no deleted keys, got {:?}", v.deleted);
}
