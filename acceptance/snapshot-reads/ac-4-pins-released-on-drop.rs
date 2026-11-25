// AC-4: with several snapshots live, trim keeps what each reads; dropping a snapshot releases its
// pin (pins are a multiset).
// The shared 50-commit history. A right after @20 (S == 20); B1 and B2 right after @40 (S == 40).
// trim(50) -> versions() == 40; A: get(1) -> (1, 10), get(2) -> (2, 20), get(3) -> NotInDelta;
// B1: get(1) -> (1, 30). Drop A, trim(50) -> 38. Drop B1, trim(50) -> 38 (B2 pins S = 40); B2:
// get(1) -> (1, 30). Drop B2, trim(50) -> 0. Commit insert (1, 51) -> Lsn(51); a new snapshot has
// S == 51, get(1) -> (1, 51), versions() == 1; trim(50) then keeps @51 (above w).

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
fn ac_4_each_live_snapshot_pins_what_it_reads_until_dropped() {
    let shared = open("ac4");
    commit_range(&shared, 1, 20);
    let a = shared.snapshot();
    commit_range(&shared, 21, 40);
    let b1 = shared.snapshot();
    let b2 = shared.snapshot();
    commit_range(&shared, 41, 50);
    assert_eq!((a.lsn(), b1.lsn(), b2.lsn()), (Lsn(20), Lsn(40), Lsn(40)), "snapshot S values");
    assert_eq!(shared.versions(), 50, "versions before trim");

    trim(&shared, 50);
    assert_eq!(shared.versions(), 40, "trim(50) with S = 20, 40, 40 live");
    assert_eq!(read(&a, 1), some(1, 10), "A (S=20): get(1)");
    assert_eq!(read(&a, 2), some(2, 20), "A (S=20): get(2)");
    assert_eq!(read(&a, 3), None, "A (S=20): get(3)");
    assert_eq!(read(&a, 1019), some(1019, 19), "A (S=20): get(1019)");
    assert_eq!(read(&b1, 1), some(1, 30), "B1 (S=40): get(1)");
    assert_eq!(read(&b1, 2), Some(None), "B1 (S=40): get(2) is Deleted");

    drop(a);
    trim(&shared, 50);
    assert_eq!(shared.versions(), 38, "trim(50) after dropping A");
    assert_eq!(read(&b1, 1), some(1, 30), "B1 (S=40): get(1) after dropping A");

    drop(b1);
    trim(&shared, 50);
    assert_eq!(shared.versions(), 38, "trim(50) after dropping B1: B2 still pins S = 40");
    assert_eq!(read(&b2, 1), some(1, 30), "B2 (S=40): get(1)");
    assert_eq!(read(&b2, 3), some(3, 38), "B2 (S=40): get(3)");

    drop(b2);
    trim(&shared, 50);
    assert_eq!(shared.versions(), 0, "trim(50) with no snapshot live");

    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts.push(r(1, 51));
    assert_eq!(shared.commit(&b).expect("commit @51"), Lsn(51), "commit @51");
    let snap = shared.snapshot();
    assert_eq!(snap.lsn(), Lsn(51), "new snapshot S");
    assert_eq!(read(&snap, 1), some(1, 51), "S=51: get(1)");
    assert_eq!(read(&snap, 3), None, "S=51: get(3)");
    assert_eq!(shared.versions(), 1, "versions after @51");

    // Versions above w are never dropped, also with no snapshot pinning them: trim(50) keeps @51.
    drop(snap);
    trim(&shared, 50);
    assert_eq!(shared.versions(), 1, "trim(50) after @51 keeps the version above w");
    let snap = shared.snapshot();
    assert_eq!(read(&snap, 1), some(1, 51), "S=51: get(1) after trim(50)");
}
