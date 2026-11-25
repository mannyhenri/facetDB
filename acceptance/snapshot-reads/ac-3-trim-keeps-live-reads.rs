// AC-3: while a snapshot is live, trim keeps every version that snapshot reads and drops the rest
// of what is at or below w.
// The shared 50-commit history (see batch()). Snapshot taken right after @40 (S == 40); @41..@50
// committed; versions() == 50. trim(50) -> versions() == 38. Through S = 40: get(1) -> (1, 30),
// get(2) -> Deleted, get(3) -> (3, 38), get(1005) -> (1005, 5); column_view(0), first requested
// after the trim -> (1, 30), (3, 38) and the 35 fillers n in 1..=40 except 10, 20, 30, 35, 38,
// deleted [2]. A new snapshot (S == 50): get(1), get(3), get(1041) -> NotInDelta.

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

fn some(k: i64, v: i64) -> Option<Option<Row>> {
    Some(Some(r(k, v)))
}

#[test]
fn ac_3_trim_keeps_what_a_live_snapshot_reads() {
    let shared = open("ac3");
    commit_range(&shared, 1, 40);
    let snap = shared.snapshot();
    assert_eq!(snap.lsn(), Lsn(40), "snapshot S");
    commit_range(&shared, 41, 50);
    assert_eq!(shared.last_durable(), Lsn(50));
    assert_eq!(shared.versions(), 50, "versions before trim");

    trim(&shared, 50);
    assert_eq!(shared.versions(), 38, "versions after trim(50) with S = 40 live");

    assert_eq!(read(&snap, 1), some(1, 30), "S=40: get(1)");
    assert_eq!(read(&snap, 2), Some(None), "S=40: get(2) is Deleted");
    assert_eq!(read(&snap, 3), some(3, 38), "S=40: get(3)");
    assert_eq!(read(&snap, 1005), some(1005, 5), "S=40: get(1005)");
    assert_eq!(read(&snap, 1040), some(1040, 40), "S=40: get(1040)");
    assert_eq!(read(&snap, 1041), None, "S=40: get(1041), inserted @41");

    let view = snap.column_view(Lsn(0)).expect("column_view(0) at S = 40");
    let mut want = vec![r(1, 30), r(3, 38)];
    want.extend((1..=40).filter(|n| ![10, 20, 30, 35, 38].contains(n)).map(|n| r(1000 + n, n)));
    assert_eq!(want.len(), 37);
    assert_eq!(view.rows.to_rows(), want, "S=40: column_view(0) rows after trim");
    assert_eq!(view.deleted, vec![Value::Int(2)], "S=40: column_view(0) deleted after trim");

    let now = shared.snapshot();
    assert_eq!(now.lsn(), Lsn(50), "new snapshot S");
    for k in [1, 2, 3, 1005, 1041, 1050] {
        assert_eq!(read(&now, k), None, "S=50 after trim(50): get({k})");
    }
}
