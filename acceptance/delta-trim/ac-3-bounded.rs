// AC-3: with commits arriving and a layout advancing behind them, the delta stays bounded.
// Table t(k Int key, v Int), SyncMode::Fsync, one layout A. 10,000 commits: commit n writes
// (n % 100, n), as an update when the writer reads the key and an insert otherwise; then
// advance_watermark(A, max(0, n − 50)). After every commit delta_versions(t) ≤ 51; after every
// advance it is min(n, 50) and trim_point(t) = max(0, n − 50); after the last it is 50.
// Then a read transaction R is held (S = 10,000) while 1,000 more commits run with the same advances:
// delta_versions(t) ≤ 1,051 throughout, trim_point(t) = min(n − 50, 10,000), so it stays at S once
// n − 50 ≥ S, and it never passes S. After R is dropped, one more commit and advance:
// delta_versions(t) ≤ 51 (exactly 50) and trim_point(t) = 10,951.

use std::path::PathBuf;

use facet_core::{ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_engine::{Database, DbError, LayoutId};
use facet_log::{CommitOptions, SyncMode};

fn open(name: &str) -> Database {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let options = CommitOptions { sync: SyncMode::Fsync, ..CommitOptions::default() };
    let cols = vec![Column::new("k", DataType::Int, false), Column::new("v", DataType::Int, false)];
    let tables = vec![("t".to_string(), Schema::new(cols, ColId(0)).unwrap())];
    let opened: Result<Database, DbError> = Database::open(&dir, options, tables);
    opened.unwrap_or_else(|e| panic!("open {name}: {e:?}"))
}

/// Commit `n`: writes (n % 100, n) and returns delta_versions(t) right after the commit.
fn commit(db: &Database, n: u64) -> usize {
    let key = Value::Int((n % 100) as i64);
    let row = Row::new(vec![key.clone(), Value::Int(n as i64)]);
    let mut w = db.begin_write();
    if w.get("t", &key).unwrap().is_some() {
        w.update("t", row).unwrap();
    } else {
        w.insert("t", row).unwrap();
    }
    assert_eq!(w.commit().unwrap(), Lsn(n), "commit {n}");
    db.delta_versions("t").unwrap()
}

#[test]
fn ac_3_the_delta_stays_bounded_behind_a_lagging_layout() {
    let db = open("dt-ac3");
    let a: LayoutId = db.register_layout("t").unwrap();
    for n in 1..=10_000u64 {
        let held = commit(&db, n);
        assert!(held <= 51, "after commit {n}: {held} versions");
        let w = n.saturating_sub(50);
        db.advance_watermark(a.clone(), Lsn(w)).unwrap_or_else(|e| panic!("advance to {w}: {e:?}"));
        assert_eq!(db.delta_versions("t"), Some(n.min(50) as usize), "after advance {n}");
        assert_eq!(db.trim_point("t"), Some(Lsn(w)), "after advance {n}");
    }
    assert_eq!(db.delta_versions("t"), Some(50));

    let reader = db.begin_read();
    let s = 10_000u64;
    let mut most = 0;
    for n in 10_001..=11_000u64 {
        let held = commit(&db, n);
        most = most.max(held);
        assert!(held <= 1_051, "after commit {n} with a reader at {s}: {held} versions");
        db.advance_watermark(a.clone(), Lsn(n - 50)).unwrap();
        let p = db.trim_point("t").unwrap();
        assert_eq!(p, Lsn((n - 50).min(s)), "trim point after advance {n} with a reader at {s}");
        assert!(p <= Lsn(s), "the trim point passed the live snapshot");
        most = most.max(db.delta_versions("t").unwrap());
    }
    assert_eq!(db.trim_point("t"), Some(Lsn(s)), "held at S");
    assert_eq!(db.delta_versions("t"), Some(1_000), "every version after S is kept");
    assert!(most <= 1_051);
    drop(reader);

    let held = commit(&db, 11_001);
    assert!(held <= 1_051);
    db.advance_watermark(a.clone(), Lsn(10_951)).unwrap();
    assert_eq!(db.trim_point("t"), Some(Lsn(10_951)));
    let after = db.delta_versions("t").unwrap();
    assert!(after <= 51, "after the reader is gone: {after} versions");
    assert_eq!(after, 50);
}
