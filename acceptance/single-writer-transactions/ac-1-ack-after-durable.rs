// AC-1: a commit is acknowledged only after its log record is durable.
// Tables district(d_id Int key, next_o_id Int) and orders(o_id Int key, d_id Int, lines Int),
// SyncMode::Fsync. 200 write transactions each insert orders (i, i % 10 + 1, i % 15 + 1),
// i in 1..=200. After every commit() -> Ok(lsn): lsn == previous lsn + 1 (the first is 1) and
// db.last_durable() >= lsn. The Database is dropped and the directory reopened with the same
// tables: last_durable() == 200 and a read transaction finds all 200 orders rows with their values.

use std::path::PathBuf;

use facet_core::{ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_engine::{Database, DbError, TxnError};
use facet_log::{CommitOptions, SyncMode};

fn table(cols: &[&str]) -> Schema {
    Schema::new(cols.iter().map(|c| Column::new(*c, DataType::Int, false)).collect(), ColId(0)).unwrap()
}

fn tables() -> Vec<(String, Schema)> {
    vec![
        ("district".to_string(), table(&["d_id", "next_o_id"])),
        ("orders".to_string(), table(&["o_id", "d_id", "lines"])),
    ]
}

fn open(dir: &PathBuf) -> Database {
    let options = CommitOptions { sync: SyncMode::Fsync, ..CommitOptions::default() };
    let opened: Result<Database, DbError> = Database::open(dir, options, tables());
    opened.unwrap_or_else(|e| panic!("open {}: {e:?}", dir.display()))
}

fn order(i: i64) -> Row {
    Row::new(vec![Value::Int(i), Value::Int(i % 10 + 1), Value::Int(i % 15 + 1)])
}

#[test]
fn ac_1_every_acknowledged_commit_is_durable_and_survives_reopen() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("swt-ac1");
    let _ = std::fs::remove_dir_all(&dir);
    {
        let db = open(&dir);
        assert_eq!(db.last_durable(), Lsn(0), "a new database has nothing durable");
        let mut previous = Lsn(0);
        for i in 1..=200i64 {
            let mut w = db.begin_write();
            let inserted: Result<(), TxnError> = w.insert("orders", order(i));
            inserted.unwrap_or_else(|e| panic!("insert orders {i}: {e:?}"));
            let lsn: Lsn = w.commit().unwrap_or_else(|e| panic!("commit {i}: {e:?}"));
            assert_eq!(lsn, Lsn(previous.0 + 1), "commit {i}: LSNs go up by one per commit");
            let durable = db.last_durable();
            assert!(durable >= lsn, "commit {i} acknowledged at {lsn:?} but last_durable() is {durable:?}");
            previous = lsn;
        }
        assert_eq!(previous, Lsn(200));
    }
    let db = open(&dir);
    assert_eq!(db.last_durable(), Lsn(200), "after reopen");
    let r = db.begin_read();
    for i in 1..=200i64 {
        let got: Result<Option<Row>, TxnError> = r.get("orders", &Value::Int(i));
        assert_eq!(got.unwrap_or_else(|e| panic!("get orders {i}: {e:?}")), Some(order(i)), "orders {i} after reopen");
    }
    assert_eq!(r.get("orders", &Value::Int(201)).unwrap(), None);
    assert_eq!(r.get("district", &Value::Int(1)).unwrap(), None);
}
