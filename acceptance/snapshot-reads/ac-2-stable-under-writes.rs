// AC-2: while a writer commits, every read through one snapshot stays at its S.
// Schema (id Int key, v Int, emb Vector dim 2, non-null). Commits 1..=100 insert (i, i, [i, 0]).
// Snapshot S == 100. A writer thread then commits 300 batches (LSNs 101..=400): 230 updates
// cycling over keys 1..=100, round r writing (k, k + 1000 * r, [k + 0.5, 0]); then deletes of keys
// 1..=20, one per batch; then inserts (k, k, [k, 0]) of keys 101..=150, one per batch. Meanwhile
// the reader repeats, at least 20 times and until the writer has finished, get(1..=150),
// column_view(Lsn(0)) and vector_search(Lsn(0), ColId(2), [0, 0], 10). Each repetition equals the
// state at 100. Afterwards a new snapshot has S == 400, get(1) -> Deleted, get(150) -> Row.

use std::path::PathBuf;
use std::sync::{Arc, Barrier};

use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_delta::{CommitError, SharedDelta, Snapshot, SnapshotRead};
use facet_log::{CommitOptions, SyncMode};

fn schema() -> Schema {
    Schema::new(
        vec![
            Column::new("id", DataType::Int, false),
            Column::new("v", DataType::Int, false),
            Column::new("emb", DataType::Vector { dim: 2 }, false),
        ],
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

fn row(k: i64, v: i64, e: f32) -> Row {
    Row::new(vec![Value::Int(k), Value::Int(v), Value::Vector(vec![e, 0.0])])
}

fn commit(shared: &SharedDelta, f: impl FnOnce(&mut ChangeBatch)) -> Lsn {
    let mut b = ChangeBatch::new(Lsn(0));
    f(&mut b);
    shared.commit(&b).unwrap_or_else(|e| panic!("commit: {e:?}"))
}

/// Some(Some(row)) = Row, Some(None) = Deleted, None = NotInDelta.
fn read(snap: &Snapshot, k: i64) -> Option<Option<Row>> {
    match snap.get(&Value::Int(k)) {
        SnapshotRead::Row(row) => Some(Some(row)),
        SnapshotRead::Deleted => Some(None),
        SnapshotRead::NotInDelta => None,
    }
}

/// Everything the reader sees through the snapshot, in one comparable value.
#[derive(Debug, PartialEq)]
struct Seen {
    gets: Vec<Option<Option<Row>>>,
    view_rows: Vec<Row>,
    view_deleted: Vec<Value>,
    hits: Vec<(Value, f32)>,
}

fn look(snap: &Snapshot) -> Seen {
    let view = snap.column_view(Lsn(0)).expect("column_view(0) at S");
    let hits = snap.vector_search(Lsn(0), ColId(2), &[0.0, 0.0], 10).expect("vector_search at S");
    Seen {
        gets: (1..=150).map(|k| read(snap, k)).collect(),
        view_rows: view.rows.to_rows(),
        view_deleted: view.deleted.clone(),
        hits: hits.hits,
    }
}

#[test]
fn ac_2_reads_at_s_stay_stable_while_a_writer_commits() {
    let shared = open("ac2");
    for i in 1..=100i64 {
        assert_eq!(commit(&shared, |b| b.inserts.push(row(i, i, i as f32))), Lsn(i as u64));
    }
    let snap = shared.snapshot();
    assert_eq!(snap.lsn(), Lsn(100), "snapshot S");

    let expected = Seen {
        gets: (1..=150).map(|k| if k <= 100 { Some(Some(row(k, k, k as f32))) } else { None }).collect(),
        view_rows: (1..=100).map(|k| row(k, k, k as f32)).collect(),
        view_deleted: vec![],
        hits: (1..=10).map(|k| (Value::Int(k), (k * k) as f32)).collect(),
    };
    assert_eq!(look(&snap), expected, "reads at S before the writer starts");

    let start = Arc::new(Barrier::new(2));
    let writer = {
        let shared = shared.clone();
        let start = Arc::clone(&start);
        std::thread::spawn(move || {
            start.wait();
            let mut last = Lsn(100);
            for j in 0..230i64 {
                let (k, round) = (j % 100 + 1, j / 100 + 1);
                last = commit(&shared, |b| b.updates.push(row(k, k + 1000 * round, k as f32 + 0.5)));
            }
            for k in 1..=20i64 {
                last = commit(&shared, |b| b.deletes.push(Value::Int(k)));
            }
            for k in 101..=150i64 {
                last = commit(&shared, |b| b.inserts.push(row(k, k, k as f32)));
            }
            last
        })
    };

    start.wait();
    let mut rounds = 0;
    while rounds < 20 || !writer.is_finished() {
        rounds += 1;
        assert_eq!(look(&snap), expected, "reads at S, repetition {rounds}");
        assert_eq!(snap.lsn(), Lsn(100), "snapshot S, repetition {rounds}");
    }
    assert_eq!(writer.join().expect("writer thread"), Lsn(400), "the writer's last commit");
    assert_eq!(look(&snap), expected, "reads at S after the writer finished");

    let after = shared.snapshot();
    assert_eq!(after.lsn(), Lsn(400), "new snapshot S");
    assert_eq!(read(&after, 1), Some(None), "new snapshot: get(1) is Deleted");
    assert_eq!(read(&after, 21), Some(Some(row(21, 3021, 21.5))), "new snapshot: get(21)");
    assert_eq!(read(&after, 31), Some(Some(row(31, 2031, 31.5))), "new snapshot: get(31)");
    assert_eq!(read(&after, 150), Some(Some(row(150, 150, 150.0))), "new snapshot: get(150)");
}
