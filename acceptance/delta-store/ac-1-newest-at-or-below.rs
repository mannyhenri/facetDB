// AC-1: a read at snapshot S returns the row of the newest version at or below S.
// Int key: key 3 inserted @1 (a neighbour after key 1), key 1 inserted @3 as (1,'a') and updated @7
// as (1,'b'): get(1,5) -> (1,'a'); get(1,7) -> (1,'b'); get(1,100) -> (1,'b'); get(1,2) ->
// NotInDelta; get(2,7) -> NotInDelta. Key 3 must not leak into reads of keys 1 or 2.
// Str key, primary key in column 1 (not 0): the same sequence with keys "k1" and "k3".
// API pinned here: facet_delta::{DeltaStore, DeltaRead}; DeltaStore::new(Schema);
// apply(&ChangeBatch) -> Result; get(&Value, Lsn) -> DeltaRead { Found(&Row), Deleted, NotInDelta }.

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
            let row: &Row = row; // a reference into the store, not a clone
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
fn ac_1_newest_version_at_or_below_s() {
    // Int primary key in column 0.
    let schema = Schema::new(
        vec![Column::new("id", DataType::Int, false), Column::new("v", DataType::Str, false)],
        ColId(0),
    )
    .unwrap();
    let r = |k: i64, v: &str| Row::new(vec![Value::Int(k), Value::Str(v.into())]);
    let mut store = DeltaStore::new(schema);
    assert!(store.apply(&batch(1, vec![r(3, "x")], vec![], vec![])).is_ok(), "apply @1");
    assert!(store.apply(&batch(3, vec![r(1, "a")], vec![], vec![])).is_ok(), "apply @3");
    assert!(store.apply(&batch(7, vec![], vec![r(1, "b")], vec![])).is_ok(), "apply @7");

    let k1 = Value::Int(1);
    assert_eq!(read(&store, &k1, 5), Got::Row(r(1, "a")), "Int: get(1, S=5)");
    assert_eq!(read(&store, &k1, 7), Got::Row(r(1, "b")), "Int: get(1, S=7)");
    assert_eq!(read(&store, &k1, 100), Got::Row(r(1, "b")), "Int: get(1, S=100)");
    assert_eq!(read(&store, &k1, 3), Got::Row(r(1, "a")), "Int: get(1, S=3)");
    assert_eq!(read(&store, &k1, 6), Got::Row(r(1, "a")), "Int: get(1, S=6)");
    assert_eq!(read(&store, &k1, 2), Got::NotInDelta, "Int: get(1, S=2)");
    assert_eq!(read(&store, &Value::Int(2), 7), Got::NotInDelta, "Int: get(2, S=7)");
    assert_eq!(read(&store, &Value::Int(3), 7), Got::Row(r(3, "x")), "Int: get(3, S=7)");
    assert_eq!(read(&store, &Value::Int(3), 0), Got::NotInDelta, "Int: get(3, S=0)");

    // Str primary key in column 1, so the key is not simply the first value of the row.
    let schema = Schema::new(
        vec![Column::new("v", DataType::Str, false), Column::new("k", DataType::Str, false)],
        ColId(1),
    )
    .unwrap();
    let r = |k: &str, v: &str| Row::new(vec![Value::Str(v.into()), Value::Str(k.into())]);
    let mut store = DeltaStore::new(schema);
    assert!(store.apply(&batch(1, vec![r("k3", "x")], vec![], vec![])).is_ok(), "Str: apply @1");
    assert!(store.apply(&batch(3, vec![r("k1", "a")], vec![], vec![])).is_ok(), "Str: apply @3");
    assert!(store.apply(&batch(7, vec![], vec![r("k1", "b")], vec![])).is_ok(), "Str: apply @7");

    let k1 = Value::Str("k1".into());
    assert_eq!(read(&store, &k1, 5), Got::Row(r("k1", "a")), "Str: get(k1, S=5)");
    assert_eq!(read(&store, &k1, 7), Got::Row(r("k1", "b")), "Str: get(k1, S=7)");
    assert_eq!(read(&store, &k1, 100), Got::Row(r("k1", "b")), "Str: get(k1, S=100)");
    assert_eq!(read(&store, &k1, 2), Got::NotInDelta, "Str: get(k1, S=2)");
    assert_eq!(read(&store, &Value::Str("k2".into()), 7), Got::NotInDelta, "Str: get(k2, S=7)");
    assert_eq!(read(&store, &Value::Str("a".into()), 7), Got::NotInDelta, "Str: get(a, S=7) (a value, not a key)");
    assert_eq!(read(&store, &Value::Str("k3".into()), 7), Got::Row(r("k3", "x")), "Str: get(k3, S=7)");
}
