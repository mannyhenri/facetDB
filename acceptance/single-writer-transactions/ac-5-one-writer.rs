// AC-5: a second begin_write() blocks until the open writer commits or is dropped; readers proceed.
// Table district(d_id Int key, next_o_id Int), SyncMode::Fsync. Committed: district (1, 3001).
// Round 1: thread A begins a write and updates district 1 to 3002, then holds the transaction
// until told to commit. Thread B then calls begin_write(): it has not returned 200 ms later, and
// meanwhile begin_read() plus get(district, 1) on another thread return 3001 within 50 ms. A
// commits; B's begin_write() returns, B reads 3002, updates to 3003 and commits at A's LSN + 1.
// Round 2: thread C begins a write and updates district 1 to 9999; thread D's begin_write() has
// not returned 200 ms later; C is dropped; D's begin_write() returns, D reads 3003, and nothing was
// logged (last_durable() is still B's LSN).
// Waits use channel timeouts, not sleeps.

use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use facet_core::{ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_engine::{Database, DbError};
use facet_log::{CommitOptions, SyncMode};

const LONG: Duration = Duration::from_secs(10);

fn open(name: &str) -> Database {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let options = CommitOptions { sync: SyncMode::Fsync, ..CommitOptions::default() };
    let district = Schema::new(
        vec![Column::new("d_id", DataType::Int, false), Column::new("next_o_id", DataType::Int, false)],
        ColId(0),
    )
    .unwrap();
    let opened: Result<Database, DbError> = Database::open(&dir, options, vec![("district".to_string(), district)]);
    opened.unwrap_or_else(|e| panic!("open {name}: {e:?}"))
}

fn district(next: i64) -> Row {
    Row::new(vec![Value::Int(1), Value::Int(next)])
}

/// Starts a writer thread that begins a write, updates district 1 to `next`, reports it holds the
/// slot, and then commits (true) or drops (false) the transaction when told. It sends back the
/// commit's LSN, or None when it dropped.
fn holder(db: &Arc<Database>, next: i64) -> (mpsc::Sender<bool>, mpsc::Receiver<Option<Lsn>>) {
    let (go_tx, go_rx) = mpsc::channel::<bool>();
    let (held_tx, held_rx) = mpsc::channel::<()>();
    let (done_tx, done_rx) = mpsc::channel::<Option<Lsn>>();
    let db = Arc::clone(db);
    std::thread::spawn(move || {
        let mut w = db.begin_write();
        w.update("district", district(next)).unwrap();
        held_tx.send(()).unwrap();
        let commit = go_rx.recv().unwrap();
        let out = if commit { Some(w.commit().unwrap()) } else { drop(w); None };
        let _ = done_tx.send(out);
    });
    held_rx.recv_timeout(LONG).expect("the first writer never got the writer slot");
    (go_tx, done_rx)
}

/// Starts a second writer thread. It reports when it calls begin_write(), then what it reads for
/// district 1 once begin_write() returns; if `then` is Some, it updates district 1 to that value and
/// sends the commit's LSN.
fn waiter(db: &Arc<Database>, then: Option<i64>) -> (mpsc::Receiver<Option<Row>>, mpsc::Receiver<Lsn>) {
    let (calling_tx, calling_rx) = mpsc::channel::<()>();
    let (got_tx, got_rx) = mpsc::channel::<Option<Row>>();
    let (lsn_tx, lsn_rx) = mpsc::channel::<Lsn>();
    let db = Arc::clone(db);
    std::thread::spawn(move || {
        calling_tx.send(()).unwrap();
        let mut w = db.begin_write();
        let _ = got_tx.send(w.get("district", &Value::Int(1)).unwrap());
        if let Some(next) = then {
            w.update("district", district(next)).unwrap();
            let _ = lsn_tx.send(w.commit().unwrap());
        }
    });
    calling_rx.recv_timeout(LONG).expect("the second writer thread did not start");
    (got_rx, lsn_rx)
}

/// Runs begin_read() + get(district, 1) on another thread, so a reader that wrongly waits for the
/// writer fails the test instead of hanging it.
fn assert_reader_is_not_blocked(db: &Arc<Database>, want: i64) {
    let (tx, rx) = mpsc::channel::<(Option<Row>, Duration)>();
    let db = Arc::clone(db);
    std::thread::spawn(move || {
        let t = Instant::now();
        let r = db.begin_read();
        let got = r.get("district", &Value::Int(1)).unwrap();
        let _ = tx.send((got, t.elapsed()));
    });
    let (got, took) = rx.recv_timeout(LONG).expect("begin_read + get blocked while a writer was open");
    assert_eq!(got, Some(district(want)), "a reader sees the last committed value");
    assert!(took < Duration::from_millis(50), "begin_read + get took {took:?} while a writer was open");
}

#[test]
fn ac_5_one_writer_at_a_time_and_readers_never_wait() {
    let db = Arc::new(open("swt-ac5"));
    let mut setup = db.begin_write();
    setup.insert("district", district(3001)).unwrap();
    let base = setup.commit().unwrap();

    // Round 1: A commits.
    let (go_a, done_a) = holder(&db, 3002);
    let (got_b, lsn_b) = waiter(&db, Some(3003));
    assert_reader_is_not_blocked(&db, 3001);
    assert_eq!(
        got_b.recv_timeout(Duration::from_millis(200)),
        Err(RecvTimeoutError::Timeout),
        "B's begin_write() returned while A's write transaction was open"
    );
    assert_reader_is_not_blocked(&db, 3001);
    assert_eq!(db.last_durable(), base);
    go_a.send(true).unwrap();
    let lsn_a = done_a.recv_timeout(LONG).expect("A did not commit").expect("A commits");
    assert_eq!(lsn_a, Lsn(base.0 + 1));
    assert_eq!(got_b.recv_timeout(LONG).expect("B still blocked after A committed"), Some(district(3002)));
    let lsn_b = lsn_b.recv_timeout(LONG).expect("B did not commit");
    assert_eq!(lsn_b, Lsn(lsn_a.0 + 1), "B commits right after A");
    assert_eq!(db.begin_read().get("district", &Value::Int(1)).unwrap(), Some(district(3003)));

    // Round 2: C is dropped.
    let (go_c, done_c) = holder(&db, 9999);
    let (got_d, _) = waiter(&db, None);
    assert_reader_is_not_blocked(&db, 3003);
    assert_eq!(
        got_d.recv_timeout(Duration::from_millis(200)),
        Err(RecvTimeoutError::Timeout),
        "D's begin_write() returned while C's write transaction was open"
    );
    go_c.send(false).unwrap();
    assert_eq!(done_c.recv_timeout(LONG).expect("C did not finish"), None);
    assert_eq!(got_d.recv_timeout(LONG).expect("D still blocked after C was dropped"), Some(district(3003)));
    assert_eq!(db.last_durable(), lsn_b, "a dropped writer logs nothing");
}
