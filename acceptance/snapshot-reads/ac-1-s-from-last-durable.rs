// AC-1: a snapshot takes S from last_durable() and sees every commit acknowledged up to S.
// New log (SyncMode::Fsync: plain fsync, so 42 commits stay fast; nothing here measures speed),
// schema (id Int key, v Int). Commit i inserts (i, i) and returns Lsn(i), i = 1..=42; then
// last_durable() == Lsn(42), snapshot().lsn() == Lsn(42), get(42) -> Row (42, 42), get(43) ->
// NotInDelta. A freshly opened empty log gives snapshot().lsn() == Lsn(0), get(1) -> NotInDelta.
// Batches carry Lsn(0): commit ignores batch.lsn, the log assigns the LSN.

use std::path::PathBuf;

use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_delta::{CommitError, SharedDelta, Snapshot, SnapshotRead};
use facet_log::{CommitOptions, SyncMode};

fn schema() -> Schema {
    Schema::new(
        vec![Column::new("id", DataType::Int, false), Column::new("v", DataType::Int, false)],
        ColId(0),
    )
    .unwrap()
}

fn fresh_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// SharedDelta::open with its signature pinned: Result<SharedDelta, CommitError>.
fn open(name: &str) -> SharedDelta {
    let options = CommitOptions { sync: SyncMode::Fsync, ..CommitOptions::default() };
    let opened: Result<SharedDelta, CommitError> = SharedDelta::open(&fresh_dir(name), options, schema());
    opened.unwrap_or_else(|e| panic!("open {name}: {e:?}"))
}

fn insert(k: i64, v: i64) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts.push(Row::new(vec![Value::Int(k), Value::Int(v)]));
    b
}

/// The read as a comparable value: Some(Some(row)) = Row, Some(None) = Deleted, None = NotInDelta.
fn read(snap: &Snapshot, k: i64) -> Option<Option<Row>> {
    match snap.get(&Value::Int(k)) {
        SnapshotRead::Row(row) => Some(Some(row)),
        SnapshotRead::Deleted => Some(None),
        SnapshotRead::NotInDelta => None,
    }
}

#[test]
fn ac_1_snapshot_takes_s_from_last_durable() {
    let empty = open("ac1-empty");
    assert_eq!(empty.last_durable(), Lsn(0), "empty log: last_durable");
    let snap = empty.snapshot();
    assert_eq!(snap.lsn(), Lsn(0), "empty log: snapshot S");
    assert_eq!(read(&snap, 1), None, "empty log: get(1)");

    let shared = open("ac1-42");
    for i in 1..=42i64 {
        let lsn: Result<Lsn, CommitError> = shared.commit(&insert(i, i));
        assert_eq!(lsn.unwrap_or_else(|e| panic!("commit {i}: {e:?}")), Lsn(i as u64), "commit {i}");
    }
    assert_eq!(shared.last_durable(), Lsn(42), "last_durable after 42 commits");
    let snap = shared.snapshot();
    assert_eq!(snap.lsn(), Lsn(42), "snapshot S after 42 commits");
    assert_eq!(read(&snap, 42), Some(Some(Row::new(vec![Value::Int(42), Value::Int(42)]))), "get(42)");
    assert_eq!(read(&snap, 1), Some(Some(Row::new(vec![Value::Int(1), Value::Int(1)]))), "get(1)");
    assert_eq!(read(&snap, 43), None, "get(43)");
}
