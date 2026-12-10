// AC-3: orders schema (Int primary key order_id). Batches appended, in this order: insert k=3,1,2;
// update k=2 (new price); delete k=1; delete k=9 (missing) → facet_check::replay(&log, &schema)
// returns exactly [row k=2 with the new price, row k=3], sorted by key, and check_same_rows against
// that expectation is Ok. A replay of a fresh log returns [].

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::invariants::check_same_rows;
use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_log::{CommitOptions, GroupCommitLog, SyncMode};

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        TempDir(std::env::temp_dir().join(format!("facet-la-{tag}-{}-{nanos}", std::process::id())))
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn orders_schema() -> Schema {
    let columns = vec![
        Column::new("order_id", DataType::Int, false),
        Column::new("customer_id", DataType::Int, false),
        Column::new("product_id", DataType::Int, false),
        Column::new("quantity", DataType::Int, false),
        Column::new("price", DataType::Float, false),
        Column::new("status", DataType::Str, false),
    ];
    Schema::new(columns, ColId(0)).expect("orders schema")
}

fn order(k: i64, price: f64, status: &str) -> Row {
    Row::new(vec![
        Value::Int(k),
        Value::Int(100 + k),
        Value::Int(200 + k),
        Value::Int(k + 1),
        Value::Float(price),
        Value::Str(status.into()),
    ])
}

fn open(tag: &str) -> (TempDir, GroupCommitLog) {
    let dir = TempDir::new(tag);
    let options = CommitOptions { sync: SyncMode::Fsync, ..Default::default() };
    let log = GroupCommitLog::open(&dir.0, options).expect("open");
    (dir, log)
}

#[test]
fn replay_rebuilds_the_live_rows_in_lsn_order() {
    let schema = orders_schema();
    let (_dir, log) = open("ac3");

    let mut inserts = ChangeBatch::new(Lsn(0));
    inserts.inserts = vec![order(3, 30.0, "paid"), order(1, 10.0, "paid"), order(2, 20.0, "paid")];
    let mut update = ChangeBatch::new(Lsn(0));
    update.updates = vec![order(2, 99.5, "shipped")];
    let mut delete = ChangeBatch::new(Lsn(0));
    delete.deletes = vec![Value::Int(1)];
    let mut delete_missing = ChangeBatch::new(Lsn(0));
    delete_missing.deletes = vec![Value::Int(9)];
    for (i, b) in [inserts, update, delete, delete_missing].iter().enumerate() {
        assert_eq!(log.append(b).expect("append"), Lsn(i as u64 + 1));
    }

    let replayed = facet_check::replay(&log, &schema).expect("replay");
    let expected = vec![order(2, 99.5, "shipped"), order(3, 30.0, "paid")];
    assert_eq!(replayed, expected, "live rows after insert 3,1,2; update 2; delete 1; delete 9 (missing)");
    check_same_rows(&schema, &replayed, &expected).expect("check_same_rows agrees");

    log.close().expect("close");
}

#[test]
fn replay_of_a_fresh_log_is_empty() {
    let schema = orders_schema();
    let (_dir, log) = open("ac3-empty");
    let replayed = facet_check::replay(&log, &schema).expect("replay");
    assert_eq!(replayed, Vec::<Row>::new());
    log.close().expect("close");
}
