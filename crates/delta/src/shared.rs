//! One table's log and delta behind a handle that one writer and many readers share.
//!
//! [`SharedDelta::commit`] is the only write path: the batch is checked against the delta's rules,
//! appended to the log (which assigns its LSN and acknowledges it once it is on disk) and applied
//! to the delta under that LSN. Commits are serialised, so the delta applies batches in LSN order.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::sync::{
    Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};

use facet_core::{ChangeBatch, Lsn, Schema};
use facet_log::{CommitOptions, GroupCommitLog, LogError};

use crate::{DeltaError, DeltaStore};

mod snapshot;
pub use snapshot::{Snapshot, SnapshotRead};

/// Why [`SharedDelta::open`] or [`SharedDelta::commit`] failed.
#[derive(Debug)]
pub enum CommitError {
    /// The log could not be opened, read, appended to or synced.
    Log(LogError),
    /// The batch breaks the delta's rules (it never reached the log), or a record replayed from
    /// the log does not fit the schema.
    Delta(DeltaError),
}

impl fmt::Display for CommitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommitError::Log(e) => write!(f, "log: {e}"),
            CommitError::Delta(e) => write!(f, "batch refused: {e}"),
        }
    }
}

impl std::error::Error for CommitError {}

/// A cloneable handle to one table's log and delta. See the module docs.
#[derive(Clone)]
pub struct SharedDelta {
    inner: Arc<Inner>,
}

struct Inner {
    log: GroupCommitLog,
    delta: RwLock<DeltaStore>,
    /// Held for a whole commit, so appends and applies happen in the same order.
    writer: Mutex<()>,
    /// Live snapshots by S, with a count per S.
    pins: Mutex<BTreeMap<Lsn, usize>>,
    /// The delta's last applied LSN, for readers waiting until their S is applied.
    applied: Mutex<Lsn>,
    applied_changed: Condvar,
}

impl SharedDelta {
    /// Opens the log in `dir` and replays every record it holds into a new delta for `schema`.
    pub fn open(
        dir: &Path,
        options: CommitOptions,
        schema: Schema,
    ) -> Result<SharedDelta, CommitError> {
        let log = GroupCommitLog::open(dir, options).map_err(CommitError::Log)?;
        let mut delta = DeltaStore::new(schema);
        let mut applied = Lsn::ZERO;
        for batch in log.read_from(Lsn(1)).map_err(CommitError::Log)? {
            let batch = batch.map_err(CommitError::Log)?;
            delta.apply(&batch).map_err(CommitError::Delta)?;
            applied = batch.lsn;
        }
        Ok(SharedDelta {
            inner: Arc::new(Inner {
                log,
                delta: RwLock::new(delta),
                writer: Mutex::new(()),
                pins: Mutex::new(BTreeMap::new()),
                applied: Mutex::new(applied),
                applied_changed: Condvar::new(),
            }),
        })
    }

    /// Commits `batch` and returns its LSN once it is on disk and in the delta. `batch.lsn` is
    /// ignored: the log assigns the next LSN. A batch the delta would reject is refused before it
    /// reaches the log.
    pub fn commit(&self, batch: &ChangeBatch) -> Result<Lsn, CommitError> {
        let _writer = lock(&self.inner.writer);
        read(&self.inner.delta)
            .validate(batch)
            .map_err(CommitError::Delta)?;
        let lsn = self.inner.log.append(batch).map_err(CommitError::Log)?;
        let mut logged = batch.clone();
        logged.lsn = lsn;
        self.apply_logged(&logged);
        Ok(lsn)
    }

    /// Applies a batch the log has just made durable, then wakes readers waiting for its LSN.
    fn apply_logged(&self, logged: &ChangeBatch) {
        // The batch passed validate, and the log's LSNs rise past every replayed or applied one.
        write(&self.inner.delta)
            .apply(logged)
            .expect("a validated batch at the log's next LSN applies");
        *lock(&self.inner.applied) = logged.lsn;
        self.inner.applied_changed.notify_all();
    }

    /// The log's last durable LSN.
    pub fn last_durable(&self) -> Lsn {
        self.inner.log.last_durable()
    }

    /// The number of versions the delta holds, tombstones included.
    pub fn versions(&self) -> usize {
        read(&self.inner.delta).len()
    }

    /// Trims the delta to `w` (see [`DeltaStore::trim`]), keeping what every live snapshot reads.
    pub fn trim(&self, w: Lsn) -> Result<(), DeltaError> {
        // The pins stay locked while trimming, so no snapshot is taken halfway through.
        let pins = lock(&self.inner.pins);
        let live: Vec<Lsn> = pins.keys().copied().collect();
        write(&self.inner.delta).trim(w, &live)
    }
}

// Every critical section leaves its data valid (each change is one call), so a lock poisoned by a
// panicking holder is still safe to use.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(PoisonError::into_inner)
}

fn write<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::DeltaRead;
    use facet_core::{ColId, Column, DataType, Row, Value};
    use facet_log::SyncMode;

    /// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
    pub(super) struct TempDir(pub(super) PathBuf);
    impl TempDir {
        pub(super) fn new(tag: &str) -> TempDir {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            TempDir(std::env::temp_dir().join(format!(
                "facet-delta-shared-{tag}-{}-{nanos}",
                std::process::id()
            )))
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn schema() -> Schema {
        Schema::new(
            vec![
                Column::new("id", DataType::Int, false),
                Column::new("v", DataType::Int, false),
            ],
            ColId(0),
        )
        .unwrap()
    }

    /// Plain fsync: these tests commit hundreds of batches and measure nothing.
    pub(super) fn options() -> CommitOptions {
        CommitOptions {
            sync: SyncMode::Fsync,
            ..CommitOptions::default()
        }
    }

    fn r(k: i64, v: i64) -> Row {
        Row::new(vec![Value::Int(k), Value::Int(v)])
    }

    /// A batch carrying `lsn`, which commit must ignore.
    fn insert(lsn: u64, k: i64, v: i64) -> ChangeBatch {
        let mut b = ChangeBatch::new(Lsn(lsn));
        b.inserts.push(r(k, v));
        b
    }

    fn read(s: &SharedDelta, k: i64, at: u64) -> Option<Option<Row>> {
        let delta = s.inner.delta.read().unwrap();
        match delta.get(&Value::Int(k), Lsn(at)) {
            DeltaRead::Found(row) => Some(Some(row.clone())),
            DeltaRead::Deleted => Some(None),
            DeltaRead::NotInDelta => None,
        }
    }

    #[test]
    fn the_handle_is_cloneable_and_shareable_across_threads() {
        fn shareable<T: Clone + Send + Sync + 'static>() {}
        shareable::<SharedDelta>();
    }

    #[test]
    fn commits_get_the_logs_lsns_whatever_the_batch_carries() {
        let dir = TempDir::new("lsns");
        let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
        assert_eq!((s.last_durable(), s.versions()), (Lsn(0), 0));
        // Batch LSNs 0, 99 and 1 are all ignored.
        for (i, carried) in [(1, 0), (2, 99), (3, 1)] {
            assert_eq!(
                s.commit(&insert(carried, i, i * 10)).unwrap(),
                Lsn(i as u64)
            );
        }
        let mut d = ChangeBatch::new(Lsn(0));
        d.deletes.push(Value::Int(2));
        assert_eq!(s.commit(&d).unwrap(), Lsn(4));
        assert_eq!(s.last_durable(), Lsn(4));
        assert_eq!(s.versions(), 4);
        assert_eq!(read(&s, 1, 4), Some(Some(r(1, 10))));
        assert_eq!(read(&s, 2, 3), Some(Some(r(2, 20))));
        assert_eq!(read(&s, 2, 4), Some(None));
        assert_eq!(read(&s, 3, 2), None);
    }

    #[test]
    fn a_refused_batch_never_reaches_the_log() {
        let dir = TempDir::new("refused");
        let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
        s.commit(&insert(0, 1, 1)).unwrap();
        let mut dup = ChangeBatch::new(Lsn(0));
        dup.inserts.push(r(7, 7));
        dup.updates.push(r(7, 8));
        let mut short = ChangeBatch::new(Lsn(0));
        short.inserts.push(Row::new(vec![Value::Int(9)]));
        let mut bad_delete = ChangeBatch::new(Lsn(0));
        bad_delete.deletes.push(Value::Str("x".into()));
        let refused = [
            (dup, DeltaError::DuplicateKey(Value::Int(7))),
            (
                short,
                DeltaError::InvalidRow(facet_core::RowError::Arity {
                    expected: 2,
                    actual: 1,
                }),
            ),
            (
                bad_delete,
                DeltaError::InvalidDeleteKey(Value::Str("x".into())),
            ),
        ];
        for (batch, want) in &refused {
            match s.commit(batch) {
                Err(CommitError::Delta(e)) => assert_eq!(e, *want),
                other => panic!("expected Err(Delta({want:?})), got {other:?}"),
            }
        }
        assert_eq!((s.last_durable(), s.versions()), (Lsn(1), 1));
        assert_eq!(s.commit(&insert(0, 2, 2)).unwrap(), Lsn(2));
        drop(s);
        // The log holds exactly the two accepted records.
        let log = GroupCommitLog::open(&dir.0, options()).unwrap();
        let lsns: Vec<Lsn> = log
            .read_from(Lsn(1))
            .unwrap()
            .map(|b| b.unwrap().lsn)
            .collect();
        assert_eq!(lsns, [Lsn(1), Lsn(2)]);
    }

    #[test]
    fn open_replays_the_records_the_log_already_holds() {
        let dir = TempDir::new("replay");
        {
            let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
            for i in 1..=5 {
                s.commit(&insert(0, i, i)).unwrap();
            }
            let mut b = ChangeBatch::new(Lsn(0));
            b.updates.push(r(1, 100));
            b.deletes.push(Value::Int(2));
            s.commit(&b).unwrap();
        }
        let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
        assert_eq!((s.last_durable(), s.versions()), (Lsn(6), 7));
        assert_eq!(read(&s, 1, 5), Some(Some(r(1, 1))));
        assert_eq!(read(&s, 1, 6), Some(Some(r(1, 100))));
        assert_eq!(read(&s, 2, 6), Some(None));
        assert_eq!(read(&s, 5, 6), Some(Some(r(5, 5))));
        assert_eq!(s.commit(&insert(0, 6, 6)).unwrap(), Lsn(7));
    }

    #[test]
    fn open_refuses_a_log_whose_records_do_not_fit_the_schema() {
        let dir = TempDir::new("mismatch");
        SharedDelta::open(&dir.0, options(), schema())
            .unwrap()
            .commit(&insert(0, 1, 1))
            .unwrap();
        let other = Schema::new(vec![Column::new("id", DataType::Int, false)], ColId(0)).unwrap();
        match SharedDelta::open(&dir.0, options(), other) {
            Err(CommitError::Delta(DeltaError::InvalidRow(_))) => {}
            Err(e) => panic!("expected Err(Delta(InvalidRow(_))), got Err({e:?})"),
            Ok(_) => panic!("expected Err(Delta(InvalidRow(_))), got Ok"),
        }
    }

    #[test]
    fn concurrent_commits_are_serialised_in_lsn_order() {
        let dir = TempDir::new("concurrent");
        let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
        let threads: Vec<_> = (0..4)
            .map(|t| {
                let s = s.clone();
                std::thread::spawn(move || {
                    (0..50)
                        .map(|i| s.commit(&insert(0, t * 1000 + i, i)).unwrap())
                        .collect::<Vec<Lsn>>()
                })
            })
            .collect();
        let mut lsns: Vec<Lsn> = threads
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect();
        lsns.sort();
        assert_eq!(lsns, (1..=200).map(Lsn).collect::<Vec<_>>());
        assert_eq!((s.last_durable(), s.versions()), (Lsn(200), 200));
        // Every committed row is in the delta at the LSN its commit returned.
        for t in 0..4 {
            for i in 0..50 {
                assert_eq!(read(&s, t * 1000 + i, 200), Some(Some(r(t * 1000 + i, i))));
            }
        }
    }

    #[test]
    fn trim_without_live_snapshots_drops_everything_at_or_below_w() {
        let dir = TempDir::new("trim");
        let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
        for i in 1..=10 {
            s.commit(&insert(0, i % 3, i)).unwrap();
        }
        assert_eq!(
            s.trim(Lsn(11)).unwrap_err(),
            DeltaError::TrimAboveApplied {
                w: Lsn(11),
                last: Lsn(10)
            }
        );
        assert_eq!(s.versions(), 10);
        s.trim(Lsn(7)).unwrap();
        assert_eq!(s.versions(), 3);
        assert_eq!(read(&s, 1, 10), Some(Some(r(1, 10))));
        assert_eq!(read(&s, 1, 7), None);
    }

    #[test]
    fn errors_describe_the_problem() {
        let delta = CommitError::Delta(DeltaError::DuplicateKey(Value::Int(7))).to_string();
        assert_eq!(
            delta,
            "batch refused: batch changes key Int(7) more than once"
        );
        let io = CommitError::Log(LogError::Io(std::io::Error::other("disk gone"))).to_string();
        assert!(io.starts_with("log: "), "{io}");
    }
}
