// AC-4: an invalid write is refused with a typed error and leaves the transaction unchanged and
// usable.
// Table orders(o_id Int key, d_id Int, lines Int), SyncMode::Fsync. Committed: orders (1, 1, 1).
// In one write transaction: insert orders 1 -> DuplicateKey; update orders 9 -> KeyNotFound;
// delete orders 9 -> KeyNotFound; insert a 2-value row, and a row with Str in an Int column ->
// a schema error (none of the three named variants); insert, update, delete or get on table
// "nope" -> UnknownTable. After each refusal the transaction still reads orders 1 unchanged and
// orders 2 as None. Then insert (2, 2, 2) -> Ok; delete 2 -> Ok; insert (2, 7, 7) -> Ok; insert
// (2, 8, 8) -> DuplicateKey, and it reads (2, 7, 7). Commit -> Ok(previous LSN + 1); a read
// transaction sees orders 1 and (2, 7, 7) only among 1..=9, and its column view holds o_id {1, 2}.
// A write transaction whose only writes failed commits Ok and last_durable() is unchanged.

use std::path::PathBuf;

use facet_core::{ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_engine::{Database, DbError, TxnError};
use facet_log::{CommitOptions, SyncMode};

fn open(name: &str) -> Database {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let options = CommitOptions { sync: SyncMode::Fsync, ..CommitOptions::default() };
    let orders = Schema::new(
        ["o_id", "d_id", "lines"].iter().map(|c| Column::new(*c, DataType::Int, false)).collect(),
        ColId(0),
    )
    .unwrap();
    let opened: Result<Database, DbError> = Database::open(&dir, options, vec![("orders".to_string(), orders)]);
    opened.unwrap_or_else(|e| panic!("open {name}: {e:?}"))
}

fn r(vals: &[i64]) -> Row {
    Row::new(vals.iter().map(|v| Value::Int(*v)).collect())
}

fn is_schema_error(e: &TxnError) -> bool {
    !matches!(e, TxnError::DuplicateKey { .. } | TxnError::KeyNotFound { .. } | TxnError::UnknownTable { .. })
}

#[test]
fn ac_4_invalid_writes_are_refused_and_change_nothing() {
    let db = open("swt-ac4");
    let mut setup = db.begin_write();
    setup.insert("orders", r(&[1, 1, 1])).unwrap();
    let base = setup.commit().unwrap();

    let mut w = db.begin_write();
    macro_rules! unchanged {
        ($what:expr) => {
            assert_eq!(w.get("orders", &Value::Int(1)).unwrap(), Some(r(&[1, 1, 1])), "after {}", $what);
            assert_eq!(w.get("orders", &Value::Int(2)).unwrap(), None, "after {}", $what);
            assert_eq!(w.get("orders", &Value::Int(9)).unwrap(), None, "after {}", $what);
        };
    }

    let e = w.insert("orders", r(&[1, 5, 5])).unwrap_err();
    assert!(matches!(e, TxnError::DuplicateKey { .. }), "insert of existing key 1: {e:?}");
    unchanged!("duplicate insert");
    let e = w.update("orders", r(&[9, 9, 9])).unwrap_err();
    assert!(matches!(e, TxnError::KeyNotFound { .. }), "update of missing key 9: {e:?}");
    unchanged!("update of a missing key");
    let e = w.delete("orders", Value::Int(9)).unwrap_err();
    assert!(matches!(e, TxnError::KeyNotFound { .. }), "delete of missing key 9: {e:?}");
    unchanged!("delete of a missing key");
    let e = w.insert("orders", r(&[2, 2])).unwrap_err();
    assert!(is_schema_error(&e), "insert of a 2-value row: {e:?}");
    unchanged!("a short row");
    let e = w.insert("orders", Row::new(vec![Value::Int(2), Value::Str("x".into()), Value::Int(2)])).unwrap_err();
    assert!(is_schema_error(&e), "insert of Str into an Int column: {e:?}");
    unchanged!("a mistyped row");
    let e = w.update("orders", Row::new(vec![Value::Int(1), Value::Null, Value::Int(1)])).unwrap_err();
    assert!(is_schema_error(&e), "update with Null in a non-nullable column: {e:?}");
    unchanged!("a null in a non-nullable column");
    for e in [
        w.insert("nope", r(&[3, 3, 3])).unwrap_err(),
        w.update("nope", r(&[1, 1, 1])).unwrap_err(),
        w.delete("nope", Value::Int(1)).unwrap_err(),
        w.get("nope", &Value::Int(1)).unwrap_err(),
    ] {
        assert!(matches!(e, TxnError::UnknownTable { .. }), "table \"nope\": {e:?}");
    }
    unchanged!("unknown table");

    w.insert("orders", r(&[2, 2, 2])).expect("insert orders 2");
    assert_eq!(w.get("orders", &Value::Int(2)).unwrap(), Some(r(&[2, 2, 2])));
    w.delete("orders", Value::Int(2)).expect("delete orders 2 inserted in this transaction");
    assert_eq!(w.get("orders", &Value::Int(2)).unwrap(), None);
    w.insert("orders", r(&[2, 7, 7])).expect("insert orders 2 again after deleting it");
    let e = w.insert("orders", r(&[2, 8, 8])).unwrap_err();
    assert!(matches!(e, TxnError::DuplicateKey { .. }), "third insert of key 2: {e:?}");
    assert_eq!(w.get("orders", &Value::Int(2)).unwrap(), Some(r(&[2, 7, 7])));
    assert_eq!(db.last_durable(), base, "nothing is logged before commit");
    let lsn = w.commit().expect("commit after refused writes");
    assert_eq!(lsn, Lsn(base.0 + 1));
    assert_eq!(db.last_durable(), lsn);

    let read = db.begin_read();
    let seen: Vec<Option<Row>> = (1..=9).map(|k| read.get("orders", &Value::Int(k)).unwrap()).collect();
    let mut want = vec![None; 9];
    want[0] = Some(r(&[1, 1, 1]));
    want[1] = Some(r(&[2, 7, 7]));
    assert_eq!(seen, want, "only orders 1 and 2 exist, with their last written values");
    let view = read.column_view("orders", Lsn(0)).unwrap();
    let mut rows = view.rows.to_rows();
    rows.sort_by_key(|row| match row.values()[0] {
        Value::Int(k) => k,
        _ => panic!("o_id is Int"),
    });
    assert_eq!(rows, vec![r(&[1, 1, 1]), r(&[2, 7, 7])], "column view of orders");

    let mut failed = db.begin_write();
    assert!(failed.insert("orders", r(&[1, 0, 0])).is_err());
    assert!(failed.update("orders", r(&[9, 0, 0])).is_err());
    assert!(failed.delete("orders", Value::Int(9)).is_err());
    failed.commit().expect("a transaction whose writes all failed commits Ok");
    assert_eq!(db.last_durable(), lsn, "a transaction with no successful write logs nothing");
    let read = db.begin_read();
    assert_eq!(read.get("orders", &Value::Int(1)).unwrap(), Some(r(&[1, 1, 1])));
}
