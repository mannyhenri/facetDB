// AC-2: a watermark advance trims before advance_watermark returns.
// Table t(k Int key, v Int), SyncMode::Fsync, one layout A, commits 1..=40 each inserting (i, i), no
// open transaction. advance_watermark(A, 30) → trim_point(t) = 30, delta_versions(t) = 10. A read
// transaction R1 (S = 40) builds column_view(t, Lsn(0)): keys 31..=40; R1 is dropped.
// advance_watermark(A, 35) → at once trim_point(t) = 35 and delta_versions(t) = 5. A read transaction
// begun now (S = 40): column_view(t, Lsn(0)) holds keys 36..=40 only (a view cached before the trim
// must not be served), and get(t, 36..=40) finds them. advance_watermark(A, 35) again → Ok, nothing
// changes.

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

fn r(k: i64) -> Row {
    Row::new(vec![Value::Int(k), Value::Int(k)])
}

fn state(db: &Database) -> (Lsn, usize) {
    (db.trim_point("t").unwrap(), db.delta_versions("t").unwrap())
}

fn view_keys(db: &Database) -> Vec<i64> {
    let read = db.begin_read();
    let view = read.column_view("t", Lsn(0)).unwrap_or_else(|e| panic!("column_view: {e:?}"));
    let mut keys: Vec<i64> = view
        .rows
        .to_rows()
        .iter()
        .map(|row| match row.values()[0] {
            Value::Int(k) => k,
            _ => panic!("key is Int"),
        })
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn ac_2_every_advance_trims_before_it_returns() {
    let db = open("dt-ac2");
    for i in 1..=40 {
        let mut w = db.begin_write();
        w.insert("t", r(i)).unwrap();
        assert_eq!(w.commit().unwrap(), Lsn(i as u64));
    }
    let a: LayoutId = db.register_layout("t").unwrap();
    assert_eq!(state(&db), (Lsn(0), 40));

    db.advance_watermark(a.clone(), Lsn(30)).expect("A to 30");
    assert_eq!(state(&db), (Lsn(30), 10));
    assert_eq!(view_keys(&db), (31..=40).collect::<Vec<_>>(), "view after the trim to 30");

    db.advance_watermark(a.clone(), Lsn(35)).expect("A to 35");
    assert_eq!(state(&db), (Lsn(35), 5), "trimmed before advance_watermark returned");
    assert_eq!(view_keys(&db), (36..=40).collect::<Vec<_>>(), "view after the trim to 35");
    let read = db.begin_read();
    for k in 36..=40 {
        assert_eq!(read.get("t", &Value::Int(k)).unwrap(), Some(r(k)));
    }
    drop(read);

    db.advance_watermark(a.clone(), Lsn(35)).expect("A to 35 again");
    assert_eq!(state(&db), (Lsn(35), 5), "an advance to the same LSN changes nothing");
    assert_eq!(view_keys(&db), (36..=40).collect::<Vec<_>>());
}
