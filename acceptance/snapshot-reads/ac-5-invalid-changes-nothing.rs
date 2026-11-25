// AC-5: an invalid trim or commit is refused and changes nothing.
// The shared 50-commit history, no live snapshot: trim(51) -> Err, versions() stays 50. A batch
// inserting key 7 twice -> Err(CommitError::Delta(_)); a row with 1 value (schema has 2) ->
// Err(CommitError::Delta(_)). After both, last_durable() == Lsn(50) and a new snapshot has
// S == 50. The next valid commit returns Lsn(51). Nothing panics.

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

fn open(name: &str) -> SharedDelta {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let options = CommitOptions { sync: SyncMode::Fsync, ..CommitOptions::default() };
    let opened: Result<SharedDelta, CommitError> = SharedDelta::open(&dir, options, schema());
    opened.unwrap_or_else(|e| panic!("open {name}: {e:?}"))
}

fn r(k: i64, v: i64) -> Row {
    Row::new(vec![Value::Int(k), Value::Int(v)])
}

/// Batch n of the shared 50-commit history: filler insert (1000 + n, n), except @10 insert (1, 10),
/// @20 insert (2, 20), @30 update (1, 30), @35 delete 2, @38 insert (3, 38), @45 update (1, 45),
/// @48 update (3, 48).
fn batch(n: i64) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    match n {
        10 => b.inserts.push(r(1, 10)),
        20 => b.inserts.push(r(2, 20)),
        30 => b.updates.push(r(1, 30)),
        35 => b.deletes.push(Value::Int(2)),
        38 => b.inserts.push(r(3, 38)),
        45 => b.updates.push(r(1, 45)),
        48 => b.updates.push(r(3, 48)),
        _ => b.inserts.push(r(1000 + n, n)),
    }
    b
}

/// Commits batches `from..=to`, checking each gets LSN n.
fn commit_range(shared: &SharedDelta, from: i64, to: i64) {
    for n in from..=to {
        let lsn = shared.commit(&batch(n)).unwrap_or_else(|e| panic!("commit @{n}: {e:?}"));
        assert_eq!(lsn, Lsn(n as u64), "commit @{n}");
    }
}

/// Some(Some(row)) = Row, Some(None) = Deleted, None = NotInDelta.
fn read(snap: &Snapshot, k: i64) -> Option<Option<Row>> {
    match snap.get(&Value::Int(k)) {
        SnapshotRead::Row(row) => Some(Some(row)),
        SnapshotRead::Deleted => Some(None),
        SnapshotRead::NotInDelta => None,
    }
}

/// trim with its signature pinned: Result<(), DeltaError>.
fn trim(shared: &SharedDelta, w: u64) {
    let trimmed: Result<(), facet_delta::DeltaError> = shared.trim(Lsn(w));
    trimmed.unwrap_or_else(|e| panic!("trim({w}): {e:?}"));
}

fn assert_delta_refusal(got: Result<Lsn, CommitError>, case: &str) {
    match got {
        Err(CommitError::Delta(_)) => {}
        Err(other) => panic!("{case}: expected Err(CommitError::Delta(_)), got Err({other:?})"),
        Ok(lsn) => panic!("{case}: expected Err(CommitError::Delta(_)), got Ok({lsn:?})"),
    }
}

#[test]
fn ac_5_invalid_trim_and_commits_change_nothing() {
    let shared = open("ac5");
    commit_range(&shared, 1, 50);
    assert_eq!(shared.versions(), 50);

    let too_far: Result<(), facet_delta::DeltaError> = shared.trim(Lsn(51));
    assert!(too_far.is_err(), "trim(51) with last applied @50 must be an error");
    assert_eq!(shared.versions(), 50, "versions after the refused trim(51)");
    let max: Result<(), facet_delta::DeltaError> = shared.trim(Lsn(u64::MAX));
    assert!(max.is_err(), "trim(u64::MAX) must be an error");
    assert_eq!(shared.versions(), 50, "versions after the refused trim(u64::MAX)");

    let mut dup = ChangeBatch::new(Lsn(0));
    dup.inserts.push(r(7, 7));
    dup.inserts.push(r(7, 8));
    assert_delta_refusal(shared.commit(&dup), "batch inserting key 7 twice");

    let mut short = ChangeBatch::new(Lsn(0));
    short.inserts.push(Row::new(vec![Value::Int(9)]));
    assert_delta_refusal(shared.commit(&short), "row with 1 value");

    let mut bad_delete = ChangeBatch::new(Lsn(0));
    bad_delete.deletes.push(Value::Str("x".into()));
    assert_delta_refusal(shared.commit(&bad_delete), "delete of a Str key on an Int key column");

    assert_eq!(shared.last_durable(), Lsn(50), "last_durable after the refused commits");
    assert_eq!(shared.versions(), 50, "versions after the refused commits");
    let snap = shared.snapshot();
    assert_eq!(snap.lsn(), Lsn(50), "snapshot S after the refused commits");
    assert_eq!(read(&snap, 7), None, "get(7) after the refused commits");
    assert_eq!(read(&snap, 9), None, "get(9) after the refused commits");

    let mut ok = ChangeBatch::new(Lsn(0));
    ok.inserts.push(r(7, 7));
    assert_eq!(shared.commit(&ok).expect("the next valid commit"), Lsn(51), "the next valid commit");
    let snap = shared.snapshot();
    assert_eq!(snap.lsn(), Lsn(51));
    assert_eq!(read(&snap, 7), Some(Some(r(7, 7))), "S=51: get(7)");
}
