// AC-2: when the newest version at or below S is a tombstone, the key reads as Deleted, with no row.
// Key 1 inserted @3 as (1,'a'), deleted @6, re-inserted @9 as (1,'c'); key 2 inserted @3 and never
// deleted. get(1,6) -> Deleted; get(1,5) -> (1,'a'); get(1,8) -> Deleted; get(1,9) -> (1,'c');
// get(1,100) -> (1,'c'); get(1,2) -> NotInDelta (Deleted is not NotInDelta); key 2 stays (2,'z').
// A delete of a key the delta never saw is still a tombstone: key 5 deleted @6 reads Deleted at 6.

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

fn batch(lsn: u64, inserts: Vec<Row>, deletes: Vec<Value>) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(lsn));
    b.inserts = inserts;
    b.deletes = deletes;
    b
}

#[test]
fn ac_2_tombstone_reads_as_deleted() {
    let schema = Schema::new(
        vec![Column::new("id", DataType::Int, false), Column::new("v", DataType::Str, false)],
        ColId(0),
    )
    .unwrap();
    let r = |k: i64, v: &str| Row::new(vec![Value::Int(k), Value::Str(v.into())]);
    let k1 = Value::Int(1);
    let mut store = DeltaStore::new(schema);
    assert!(store.apply(&batch(3, vec![r(1, "a"), r(2, "z")], vec![])).is_ok(), "apply @3");
    assert!(store.apply(&batch(6, vec![], vec![Value::Int(1), Value::Int(5)])).is_ok(), "apply delete @6");

    assert_eq!(read(&store, &k1, 6), Got::Deleted, "get(1, S=6) after delete @6");
    assert_eq!(read(&store, &k1, 5), Got::Row(r(1, "a")), "get(1, S=5)");
    assert_eq!(read(&store, &k1, 100), Got::Deleted, "get(1, S=100) before re-insert");
    assert_eq!(read(&store, &k1, 2), Got::NotInDelta, "get(1, S=2)");
    assert_eq!(read(&store, &Value::Int(5), 6), Got::Deleted, "get(5, S=6): tombstone for a key never inserted");
    assert_eq!(read(&store, &Value::Int(5), 5), Got::NotInDelta, "get(5, S=5)");

    assert!(store.apply(&batch(9, vec![r(1, "c")], vec![])).is_ok(), "apply re-insert @9");
    assert_eq!(read(&store, &k1, 8), Got::Deleted, "get(1, S=8)");
    assert_eq!(read(&store, &k1, 9), Got::Row(r(1, "c")), "get(1, S=9)");
    assert_eq!(read(&store, &k1, 100), Got::Row(r(1, "c")), "get(1, S=100)");
    assert_eq!(read(&store, &k1, 6), Got::Deleted, "get(1, S=6) after re-insert");
    assert_eq!(read(&store, &k1, 5), Got::Row(r(1, "a")), "get(1, S=5) after re-insert");
    assert_eq!(read(&store, &Value::Int(2), 100), Got::Row(r(2, "z")), "get(2, S=100): key 2 untouched");
}
