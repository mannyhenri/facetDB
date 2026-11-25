// AC-3: a write transaction's changes to several tables become visible at once, to itself before
// commit, and not at all if it is dropped.
// Tables district(d_id, next_o_id), orders(o_id, d_id, lines), order_line(ol_id, o_id, qty),
// stock(s_id, qty), all Int, SyncMode::Fsync. Committed: district (1, 3001), stock 1..=5 qty 50.
// Write transaction W: get district 1 -> 3001; update to 3002; get -> 3002 (its own write); insert
// orders (3001, 1, 5); insert order_line 1..=5 as (n, 3001, n); update stock 1..=5 to qty 49;
// get stock 3 -> 49, get order_line 3 -> found, get orders 3001 -> found.
// While W is open a read transaction sees district 3001, no orders 3001, no order_line, stock 50.
// W.commit() -> Ok(lsn) with lsn == the LSN before W + 1 and last_durable() == lsn, so all 12
// changes are in one log record; a new read transaction sees every change, and after reopen too.
// W2 inserts orders 3002 and is dropped: orders 3002 -> None, last_durable() unchanged, and a new
// begin_write() returns (on another thread, within 10 s).

use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use facet_core::{ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_engine::{Database, DbError};
use facet_log::{CommitOptions, SyncMode};

fn table(cols: &[&str]) -> Schema {
    Schema::new(cols.iter().map(|c| Column::new(*c, DataType::Int, false)).collect(), ColId(0)).unwrap()
}

fn open(dir: &PathBuf) -> Database {
    let options = CommitOptions { sync: SyncMode::Fsync, ..CommitOptions::default() };
    let tables = vec![
        ("district".to_string(), table(&["d_id", "next_o_id"])),
        ("orders".to_string(), table(&["o_id", "d_id", "lines"])),
        ("order_line".to_string(), table(&["ol_id", "o_id", "qty"])),
        ("stock".to_string(), table(&["s_id", "qty"])),
    ];
    let opened: Result<Database, DbError> = Database::open(dir, options, tables);
    opened.unwrap_or_else(|e| panic!("open {}: {e:?}", dir.display()))
}

fn r(vals: &[i64]) -> Row {
    Row::new(vals.iter().map(|v| Value::Int(*v)).collect())
}

/// Everything AC-3 looks at, as one comparable value: district 1, orders 3001 and 3002,
/// order_line 1..=5, stock 1..=5.
macro_rules! state {
    ($t:expr) => {{
        let t = &$t;
        let get = |table: &str, k: i64| t.get(table, &Value::Int(k)).unwrap_or_else(|e| panic!("get {table} {k}: {e:?}"));
        (
            get("district", 1),
            vec![get("orders", 3001), get("orders", 3002)],
            (1..=5).map(|n| get("order_line", n)).collect::<Vec<_>>(),
            (1..=5).map(|n| get("stock", n)).collect::<Vec<_>>(),
        )
    }};
}

type State = (Option<Row>, Vec<Option<Row>>, Vec<Option<Row>>, Vec<Option<Row>>);

fn before() -> State {
    (Some(r(&[1, 3001])), vec![None, None], vec![None; 5], (1..=5).map(|n| Some(r(&[n, 50]))).collect())
}

fn after() -> State {
    (
        Some(r(&[1, 3002])),
        vec![Some(r(&[3001, 1, 5])), None],
        (1..=5).map(|n| Some(r(&[n, 3001, n]))).collect(),
        (1..=5).map(|n| Some(r(&[n, 49]))).collect(),
    )
}

#[test]
fn ac_3_a_multi_table_commit_is_all_or_nothing() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("swt-ac3");
    let _ = std::fs::remove_dir_all(&dir);
    let lsn;
    {
        let db = open(&dir);
        let mut setup = db.begin_write();
        setup.insert("district", r(&[1, 3001])).unwrap();
        for n in 1..=5 {
            setup.insert("stock", r(&[n, 50])).unwrap();
        }
        let base = setup.commit().unwrap();
        assert_eq!(db.last_durable(), base);
        assert_eq!(state!(db.begin_read()), before(), "after setup");

        let mut w = db.begin_write();
        assert_eq!(w.get("district", &Value::Int(1)).unwrap(), Some(r(&[1, 3001])));
        w.update("district", r(&[1, 3002])).unwrap();
        assert_eq!(w.get("district", &Value::Int(1)).unwrap(), Some(r(&[1, 3002])), "W reads its own update");
        w.insert("orders", r(&[3001, 1, 5])).unwrap();
        for n in 1..=5 {
            w.insert("order_line", r(&[n, 3001, n])).unwrap();
        }
        for n in 1..=5 {
            w.update("stock", r(&[n, 49])).unwrap();
        }
        assert_eq!(w.get("stock", &Value::Int(3)).unwrap(), Some(r(&[3, 49])), "W reads its own stock update");
        assert_eq!(state!(w), after(), "W sees all of its own writes before commit");

        assert_eq!(state!(db.begin_read()), before(), "a reader sees none of W while W is open");
        assert_eq!(db.last_durable(), base, "nothing is logged before commit");

        lsn = w.commit().unwrap();
        assert_eq!(lsn, Lsn(base.0 + 1), "W's 12 changes take one LSN");
        assert_eq!(db.last_durable(), lsn, "W's 12 changes are one log record");
        assert_eq!(state!(db.begin_read()), after(), "a new reader sees every change of W");
    }
    let db = Arc::new(open(&dir));
    assert_eq!(db.last_durable(), lsn, "after reopen");
    assert_eq!(state!(db.begin_read()), after(), "after reopen");

    let mut w2 = db.begin_write();
    w2.insert("orders", r(&[3002, 1, 1])).unwrap();
    assert_eq!(w2.get("orders", &Value::Int(3002)).unwrap(), Some(r(&[3002, 1, 1])));
    drop(w2);
    assert_eq!(db.begin_read().get("orders", &Value::Int(3002)).unwrap(), None, "a dropped W2 leaves no trace");
    assert_eq!(db.last_durable(), lsn, "a dropped W2 logs nothing");
    assert_eq!(state!(db.begin_read()), after());

    let (tx, rx) = mpsc::channel();
    let db2 = Arc::clone(&db);
    std::thread::spawn(move || {
        let w3 = db2.begin_write();
        let seen = w3.get("orders", &Value::Int(3002)).unwrap();
        drop(w3);
        let _ = tx.send(seen);
    });
    let seen = rx.recv_timeout(Duration::from_secs(10)).expect("begin_write() still blocked after W2 was dropped");
    assert_eq!(seen, None);
}
