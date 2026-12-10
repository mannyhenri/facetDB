// AC-1: a trim drops only the versions at or below min(lowest layout watermark of the table, oldest
// live snapshot), and a table without a layout is never trimmed.
// Tables t(k Int key, v Int) and u(k Int key, v Int), SyncMode::Fsync. Commits 1..=60: commit i
// inserts (i, i) into t and into u. A read transaction R begins after commit 40 (S = 40). Layouts A
// and B on t; none on u. advance_watermark(A, 30), then advance_watermark(B, 50): trim_point(t) = 30,
// delta_versions(t) = 30 (keys 31..=60), R.get(t, 35) found, delta_versions(u) = 60 and
// trim_point(u) = 0. advance_watermark(B, 45) → Backwards, advance_watermark(A, 61) → PastDurable,
// register_layout("nope") → UnknownTable, and nothing changes. advance_watermark(A, 50): trim_point(t)
// = 40 (held by R; a second reader at 60 is newer), delta_versions(t) = 20. R dropped; advance_watermark(A, 55): trim_point(t) = 50
// (B's watermark), delta_versions(t) = 10. Table u is still untouched.

use std::path::PathBuf;

use facet_core::{ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_engine::{Database, DbError, LayoutId, WatermarkError};
use facet_log::{CommitOptions, SyncMode};

fn table(name: &str) -> (String, Schema) {
    let cols = vec![Column::new("k", DataType::Int, false), Column::new("v", DataType::Int, false)];
    (name.to_string(), Schema::new(cols, ColId(0)).unwrap())
}

fn open(name: &str) -> Database {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let options = CommitOptions { sync: SyncMode::Fsync, ..CommitOptions::default() };
    let opened: Result<Database, DbError> = Database::open(&dir, options, vec![table("t"), table("u")]);
    opened.unwrap_or_else(|e| panic!("open {name}: {e:?}"))
}

fn r(k: i64) -> Row {
    Row::new(vec![Value::Int(k), Value::Int(k)])
}

fn commit(db: &Database, i: i64) {
    let mut w = db.begin_write();
    w.insert("t", r(i)).unwrap();
    w.insert("u", r(i)).unwrap();
    assert_eq!(w.commit().unwrap(), Lsn(i as u64));
}

/// (trim_point, delta_versions) of `table`.
fn state(db: &Database, table: &str) -> (Lsn, usize) {
    let p: Option<Lsn> = db.trim_point(table);
    let n: Option<usize> = db.delta_versions(table);
    (p.expect("trim_point of a known table"), n.expect("delta_versions of a known table"))
}

fn advance(db: &Database, id: &LayoutId, lsn: u64) -> Result<(), WatermarkError> {
    db.advance_watermark(id.clone(), Lsn(lsn))
}

#[test]
fn ac_1_trim_drops_only_up_to_the_lowest_watermark_and_the_oldest_snapshot() {
    let db = open("dt-ac1");
    for i in 1..=40 {
        commit(&db, i);
    }
    let reader = db.begin_read();
    for i in 41..=60 {
        commit(&db, i);
    }
    assert_eq!(db.last_durable(), Lsn(60));
    // A second reader at S = 60: the oldest live snapshot, not the newest, bounds the trim.
    let newest = db.begin_read();
    let a: LayoutId = db.register_layout("t").expect("register A on t");
    let b: LayoutId = db.register_layout("t").expect("register B on t");
    assert_eq!(state(&db, "t"), (Lsn(0), 60), "registering layouts trims nothing");

    advance(&db, &a, 30).expect("A to 30");
    assert_eq!(state(&db, "t"), (Lsn(0), 60), "B still at 0 holds the trim point at 0");
    advance(&db, &b, 50).expect("B to 50");
    assert_eq!(state(&db, "t"), (Lsn(30), 30), "min(A 30, B 50, oldest snapshot 40) = 30");
    for k in 31..=40 {
        assert_eq!(reader.get("t", &Value::Int(k)).unwrap(), Some(r(k)), "R reads t {k} above the trim point");
    }
    assert_eq!(reader.get("t", &Value::Int(35)).unwrap(), Some(r(35)), "R still reads t 35");
    assert_eq!(state(&db, "u"), (Lsn(0), 60), "u has no layout: untouched");

    let e = advance(&db, &b, 45).unwrap_err();
    assert!(matches!(e, WatermarkError::Backwards { .. }), "B 50 → 45: {e:?}");
    let e = advance(&db, &a, 61).unwrap_err();
    assert!(matches!(e, WatermarkError::PastDurable { .. }), "A → 61 past last_durable 60: {e:?}");
    let e = db.register_layout("nope").unwrap_err();
    assert!(matches!(e, WatermarkError::UnknownTable { .. }), "register on table \"nope\": {e:?}");
    assert_eq!(db.trim_point("nope"), None);
    assert_eq!(db.delta_versions("nope"), None);
    assert_eq!(state(&db, "t"), (Lsn(30), 30), "refusals change nothing");
    advance(&db, &b, 50).expect("B to 50 again is accepted");
    assert_eq!(state(&db, "t"), (Lsn(30), 30));

    advance(&db, &a, 50).expect("A to 50");
    assert_eq!(state(&db, "t"), (Lsn(40), 20), "R at S = 40 holds the trim point at 40");
    assert_eq!(reader.get("t", &Value::Int(41)).unwrap(), None, "R does not see t 41");
    drop(reader);
    advance(&db, &a, 55).expect("A to 55");
    assert_eq!(newest.get("t", &Value::Int(60)).unwrap(), Some(r(60)));
    drop(newest);
    assert_eq!(state(&db, "t"), (Lsn(50), 10), "B at 50 is now the lowest");
    assert_eq!(state(&db, "u"), (Lsn(0), 60), "u is still untouched");
    let after = db.begin_read();
    for k in 51..=60 {
        assert_eq!(after.get("t", &Value::Int(k)).unwrap(), Some(r(k)), "t {k} above the trim point");
        assert_eq!(after.get("u", &Value::Int(k)).unwrap(), Some(r(k)));
    }
}
