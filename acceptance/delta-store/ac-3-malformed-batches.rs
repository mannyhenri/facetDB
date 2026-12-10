// AC-3: a malformed change batch is rejected with an error and leaves the store unchanged.
// Store: key 1 inserted @5 as (1,'a'). Each batch below also carries a valid insert of key 2, so a
// partly applied batch would show up as key 2 being readable:
//   @5 (not above the last applied LSN) -> Err;  @0 -> Err;  @4 (below) -> Err;
//   @6 inserting key 2 and deleting key 2 -> Err;  @6 inserting key 2 and updating key 2 -> Err;
//   @6 inserting key 2 twice -> Err;  @6 whose second row has a Str where the Int key belongs -> Err;
//   @6 whose second row is empty (no key) -> Err;  @6 deleting key 1 with a Str key -> Err.
// After each: get(1,100) -> (1,'a') and get(2,100) -> NotInDelta. Finally a valid batch @6 is
// accepted (rejections did not advance the last applied LSN) and key 2 reads (2,'b') at 6.

use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_delta::{DeltaRead, DeltaStore};

#[derive(Debug, PartialEq)]
enum Got {
    Row(Row),
    Deleted,
    NotInDelta,
}

fn read(store: &DeltaStore, key: &Value, s: u64) -> Got {
    match store.get(key, Lsn(s)) {
        DeltaRead::Found(row) => {
            let row: &Row = row;
            Got::Row(row.clone())
        }
        DeltaRead::Deleted => Got::Deleted,
        DeltaRead::NotInDelta => Got::NotInDelta,
    }
}

fn batch(lsn: u64, inserts: Vec<Row>, updates: Vec<Row>, deletes: Vec<Value>) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(lsn));
    b.inserts = inserts;
    b.updates = updates;
    b.deletes = deletes;
    b
}

#[test]
fn ac_3_malformed_batches_are_rejected_whole() {
    let schema = Schema::new(
        vec![Column::new("id", DataType::Int, false), Column::new("v", DataType::Str, false)],
        ColId(0),
    )
    .unwrap();
    let r = |k: i64, v: &str| Row::new(vec![Value::Int(k), Value::Str(v.into())]);
    let mut store = DeltaStore::new(schema);
    assert!(store.apply(&batch(5, vec![r(1, "a")], vec![], vec![])).is_ok(), "apply @5");

    let bad_key = Row::new(vec![Value::Str("2".into()), Value::Str("x".into())]);
    let cases: Vec<(&str, ChangeBatch)> = vec![
        ("LSN equal to the last applied (@5)", batch(5, vec![r(2, "b")], vec![], vec![])),
        ("LSN zero (@0)", batch(0, vec![r(2, "b")], vec![], vec![])),
        ("LSN below the last applied (@4)", batch(4, vec![r(2, "b")], vec![], vec![])),
        ("insert and delete of key 2 (@6)", batch(6, vec![r(2, "b")], vec![], vec![Value::Int(2)])),
        ("insert and update of key 2 (@6)", batch(6, vec![r(2, "b")], vec![r(2, "c")], vec![])),
        ("key 2 inserted twice (@6)", batch(6, vec![r(2, "b"), r(2, "c")], vec![], vec![])),
        ("Str where the Int key belongs (@6)", batch(6, vec![r(2, "b"), bad_key], vec![], vec![])),
        ("row with no key (@6)", batch(6, vec![r(2, "b"), Row::new(vec![])], vec![], vec![])),
        ("delete with a Str key (@6)", batch(6, vec![r(2, "b")], vec![], vec![Value::Str("1".into())])),
    ];
    for (what, b) in &cases {
        assert!(store.apply(b).is_err(), "{what}: apply must return Err");
        assert_eq!(read(&store, &Value::Int(1), 100), Got::Row(r(1, "a")), "{what}: get(1, S=100) after the rejected batch");
        assert_eq!(read(&store, &Value::Int(2), 100), Got::NotInDelta, "{what}: get(2, S=100) after the rejected batch");
        assert_eq!(read(&store, &Value::Int(1), 4), Got::NotInDelta, "{what}: get(1, S=4) after the rejected batch");
    }

    assert!(store.apply(&batch(6, vec![r(2, "b")], vec![], vec![])).is_ok(), "a valid batch @6 after the rejections");
    assert_eq!(read(&store, &Value::Int(2), 6), Got::Row(r(2, "b")), "get(2, S=6)");
    assert_eq!(read(&store, &Value::Int(2), 5), Got::NotInDelta, "get(2, S=5)");
    assert_eq!(read(&store, &Value::Int(1), 100), Got::Row(r(1, "a")), "get(1, S=100)");
}
