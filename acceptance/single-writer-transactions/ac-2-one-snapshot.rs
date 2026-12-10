// AC-2: a transaction sees one snapshot for its whole duration.
// Tables district(d_id, next_o_id) and orders(o_id, d_id, lines), all Int, SyncMode::Fsync.
// Committed: district (1, 3001) and orders 1..=3 as (i, 1, i). Read transaction R begins. A writer
// then commits, in one transaction: district 1 -> 3002, insert orders 4, delete orders 2.
// R: get(district, 1) -> next_o_id 3001; get(orders, 4) -> None; get(orders, 2) -> found;
// column_view(orders, Lsn(0)) rows have o_id {1, 2, 3}.
// A read transaction begun after that commit: 3002, orders 4 found, orders 2 None, column_view
// o_id {1, 3, 4}.
// Another thread then commits 100 more transactions (district 1 -> 4000 + j, insert orders 100 + j)
// while R keeps reading; every repetition, and a final one after the thread ends, equals R's first.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use facet_core::{ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_engine::{Database, DbError};
use facet_log::{CommitOptions, SyncMode};

fn table(cols: &[&str]) -> Schema {
    Schema::new(cols.iter().map(|c| Column::new(*c, DataType::Int, false)).collect(), ColId(0)).unwrap()
}

fn open(name: &str) -> Database {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let options = CommitOptions { sync: SyncMode::Fsync, ..CommitOptions::default() };
    let tables = vec![
        ("district".to_string(), table(&["d_id", "next_o_id"])),
        ("orders".to_string(), table(&["o_id", "d_id", "lines"])),
    ];
    let opened: Result<Database, DbError> = Database::open(&dir, options, tables);
    opened.unwrap_or_else(|e| panic!("open {name}: {e:?}"))
}

fn district(next: i64) -> Row {
    Row::new(vec![Value::Int(1), Value::Int(next)])
}

fn order(i: i64) -> Row {
    Row::new(vec![Value::Int(i), Value::Int(1), Value::Int(i)])
}

fn int(v: &Value) -> i64 {
    match v {
        Value::Int(n) => *n,
        other => panic!("expected an Int, got {other:?}"),
    }
}

/// What a transaction's reads return: district 1, orders 1..=4 and 101..=200, and the sorted o_id
/// of the orders column view from LSN 0.
#[derive(Debug, PartialEq)]
struct Seen {
    district: Option<Row>,
    orders: Vec<Option<Row>>,
    view_o_ids: Vec<i64>,
}

macro_rules! look {
    ($t:expr) => {{
        let t = &$t;
        let view = t.column_view("orders", Lsn(0)).unwrap_or_else(|e| panic!("column_view: {e:?}"));
        let mut view_o_ids: Vec<i64> = view.rows.to_rows().iter().map(|r| int(&r.values()[0])).collect();
        view_o_ids.sort_unstable();
        Seen {
            district: t.get("district", &Value::Int(1)).unwrap(),
            orders: (1..=4).chain(101..=200).map(|i| t.get("orders", &Value::Int(i)).unwrap()).collect(),
            view_o_ids,
        }
    }};
}

#[test]
fn ac_2_a_read_transaction_keeps_its_snapshot_while_others_commit() {
    let db = Arc::new(open("swt-ac2"));
    let mut w = db.begin_write();
    w.insert("district", district(3001)).unwrap();
    for i in 1..=3 {
        w.insert("orders", order(i)).unwrap();
    }
    let base = w.commit().unwrap();

    let r = db.begin_read();

    let mut w = db.begin_write();
    w.update("district", district(3002)).unwrap();
    w.insert("orders", order(4)).unwrap();
    w.delete("orders", Value::Int(2)).unwrap();
    let lsn = w.commit().unwrap();
    assert_eq!(lsn, Lsn(base.0 + 1));

    let first = look!(r);
    assert_eq!(first.district, Some(district(3001)), "R reads district 1 at its snapshot");
    assert_eq!(first.orders[3], None, "R does not see orders 4, committed after it began");
    assert_eq!(first.orders[1], Some(order(2)), "R still sees orders 2, deleted after it began");
    assert_eq!(first.orders[0], Some(order(1)));
    assert_eq!(first.orders[2], Some(order(3)));
    assert!(first.orders[4..].iter().all(Option::is_none));
    assert_eq!(first.view_o_ids, vec![1, 2, 3], "R's column view");

    let later = look!(db.begin_read());
    assert_eq!(later.district, Some(district(3002)));
    assert_eq!(later.orders[3], Some(order(4)));
    assert_eq!(later.orders[1], None);
    assert_eq!(later.view_o_ids, vec![1, 3, 4], "a later reader's column view");

    let done = Arc::new(AtomicBool::new(false));
    let writer = {
        let (db, done) = (Arc::clone(&db), Arc::clone(&done));
        std::thread::spawn(move || {
            for j in 1..=100i64 {
                let mut w = db.begin_write();
                w.update("district", district(4000 + j)).unwrap();
                w.insert("orders", order(100 + j)).unwrap();
                assert_eq!(w.commit().unwrap(), Lsn(lsn.0 + j as u64));
            }
            done.store(true, Ordering::SeqCst);
        })
    };
    let mut rounds = 0;
    while !done.load(Ordering::SeqCst) {
        assert_eq!(look!(r), first, "R changed during the further commits (round {rounds})");
        rounds += 1;
    }
    writer.join().expect("writer thread");
    assert_eq!(look!(r), first, "R changed after 100 further commits");
    let last = look!(db.begin_read());
    assert_eq!(last.district, Some(district(4100)));
    assert_eq!(last.orders[103], Some(order(200)));
    println!("R read {rounds} times while the writer committed");
}
