//! Group commit: many writers share one log thread that writes and syncs their records together.
//!
//! A writer encodes its batch, then under one lock takes the next LSN and queues the record, so
//! queue order is LSN order. The log thread takes everything queued, writes it in that order
//! (rotating segments as [`LogWriter`](crate::LogWriter) does), syncs once, advances the durable
//! LSN and unparks exactly the writers of that group. A writer parks until the durable LSN covers
//! its record (or the log fails), so no wake-up stampede crosses the shared lock.

use std::fs;
use std::io;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle, Thread};

use facet_core::invariants::AckEvent;
use facet_core::{ChangeBatch, Commit, Lsn};

use crate::codec::Record;
use crate::error::LogError;
use crate::read::ReadFrom;
use crate::recover::{recover, segment_firsts, RecoveryReport};
use crate::segment::{
    any_record, batch_only, encode_commit_payload, encode_payload, seal_record, Segments, SyncMode,
    SEGMENT_BYTES,
};

/// How a [`GroupCommitLog`] writes and syncs.
#[derive(Clone, Debug)]
pub struct CommitOptions {
    /// How each group's sync reaches the disk. Default: [`SyncMode::Full`].
    pub sync: SyncMode,
    /// Segment size limit, as for [`LogWriter`](crate::LogWriter). Default: [`SEGMENT_BYTES`].
    pub segment_bytes: u64,
    /// Record a [`AckEvent`] trace for [`GroupCommitLog::ack_trace`]. Default: off.
    pub record_trace: bool,
}

impl Default for CommitOptions {
    fn default() -> Self {
        CommitOptions {
            sync: SyncMode::Full,
            segment_bytes: SEGMENT_BYTES,
            record_trace: false,
        }
    }
}

/// State shared by the writers and the log thread, under one lock.
#[derive(Default)]
struct State {
    /// Records waiting for the log thread, in LSN order, each with the writer to unpark once it
    /// is durable (the record is sealed later).
    queue: Vec<Pending>,
    /// The LSN the next commit gets.
    next_lsn: u64,
    /// Set when a write or sync failed: no later record may be queued.
    failed: bool,
    /// Set by close/Drop: the log thread finishes the queue and exits.
    closing: bool,
}

/// One queued commit.
struct Pending {
    lsn: Lsn,
    record: Vec<u8>,
    writer: Thread,
}

struct Shared {
    state: Mutex<State>,
    /// Wakes the log thread when work is queued or the log is closing.
    work: Condvar,
    /// Every record up to this LSN is synced. Written only by the log thread, after the sync and
    /// after tracing `Durable`; writers poll it between parks.
    durable: AtomicU64,
    /// Set (before unparking) when a write or sync failed; writers that see it give up.
    failed: AtomicBool,
    syncs: AtomicU64,
    /// `Some` when the trace is recorded.
    trace: Option<Mutex<Vec<AckEvent>>>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn trace(&self, event: AckEvent) {
        if let Some(trace) = &self.trace {
            trace.lock().unwrap_or_else(|e| e.into_inner()).push(event);
        }
    }
}

/// A log that many threads commit to at once. See the module docs.
pub struct GroupCommitLog {
    dir: PathBuf,
    /// What opening an existing log recovered; `None` for a new log.
    recovery: Option<RecoveryReport>,
    shared: Arc<Shared>,
    log_thread: Option<JoinHandle<Result<(), LogError>>>,
}

fn poisoned() -> LogError {
    LogError::Io(io::Error::other(
        "an earlier write or sync failed; this group commit log accepts no more records",
    ))
}

impl GroupCommitLog {
    /// Opens the log in `dir` and starts its log thread. A missing directory (created) or one with
    /// no segments starts a new log. Otherwise the log is recovered first (see
    /// [`inspect`](crate::inspect)): a torn tail of the newest segment is cut off, durably, and the
    /// log continues at the LSN after the last record that survives, in a new segment; damage a
    /// torn write cannot explain is [`LogError::CorruptLog`] and changes nothing.
    pub fn open(dir: &Path, options: CommitOptions) -> Result<GroupCommitLog, LogError> {
        fs::create_dir_all(dir)?;
        let recovery = if segment_firsts(dir)?.is_empty() {
            None
        } else {
            Some(recover(dir, options.sync)?)
        };
        let last = recovery.as_ref().map_or(0, |r| r.last_lsn.0);
        let segments = Segments::recovered(dir, options.segment_bytes, options.sync);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                next_lsn: last + 1,
                ..State::default()
            }),
            work: Condvar::new(),
            durable: AtomicU64::new(last),
            failed: AtomicBool::new(false),
            syncs: AtomicU64::new(0),
            trace: options.record_trace.then(|| Mutex::new(Vec::new())),
        });
        let thread_shared = Arc::clone(&shared);
        let log_thread = thread::Builder::new()
            .name("facet-log-commit".into())
            .spawn(move || run_log_thread(&thread_shared, segments))?;
        Ok(GroupCommitLog {
            dir: dir.to_path_buf(),
            recovery,
            shared,
            log_thread: Some(log_thread),
        })
    }

    /// Appends `batch` as the next record and returns its LSN once a sync covers it. The log
    /// assigns LSNs 1, 2, 3, … in append order; `batch.lsn` is ignored. After any failed write or
    /// sync every append returns Err.
    pub fn append(&self, batch: &ChangeBatch) -> Result<Lsn, LogError> {
        self.append_record(encode_payload(batch)?)
    }

    /// Appends `commit` as ONE record, like [`GroupCommitLog::append`]: the LSN is the next one
    /// (`commit.lsn` and every table batch's `lsn` are ignored), returned once a sync covers it.
    pub fn append_commit(&self, commit: &Commit) -> Result<Lsn, LogError> {
        self.append_record(encode_commit_payload(commit)?)
    }

    fn append_record(&self, record: Vec<u8>) -> Result<Lsn, LogError> {
        let mut state = self.shared.lock();
        if state.failed {
            return Err(poisoned());
        }
        let lsn = Lsn(state.next_lsn);
        state.next_lsn += 1;
        state.queue.push(Pending {
            lsn,
            record,
            writer: thread::current(),
        });
        drop(state);
        self.shared.work.notify_one();
        // park() may return spuriously, and an unpark that lands before it is kept as a token,
        // so polling the atomics around each park never misses the log thread's wake-up.
        while self.shared.durable.load(Ordering::Acquire) < lsn.0 {
            if self.shared.failed.load(Ordering::Acquire) {
                return Err(poisoned());
            }
            thread::park();
        }
        self.shared.trace(AckEvent::Acked(lsn));
        Ok(lsn)
    }

    /// The same as [`GroupCommitLog::append`]: one implementation, one LSN sequence.
    pub fn commit(&self, batch: &ChangeBatch) -> Result<Lsn, LogError> {
        self.append(batch)
    }

    /// The highest LSN a successful sync has covered: every record up to it is on disk. It is
    /// [`Lsn::ZERO`] before the first sync, never decreases, and stays at the last successful sync
    /// after a failure.
    pub fn last_durable(&self) -> Lsn {
        Lsn(self.shared.durable.load(Ordering::Acquire))
    }

    /// Every record from `from` (`Lsn(0)` or `Lsn(1)` meaning the start) up to the
    /// [`last_durable`](GroupCommitLog::last_durable) LSN as of this call, in LSN order across
    /// segments. Records that become durable later are not included: continue with
    /// `read_from(Lsn(that + 1))`. Reading does not block appends. After a failed write or sync the
    /// records up to the last successful sync can still be read.
    /// A commit record yields [`LogError::BadPayload`]: it is not a single batch.
    pub fn read_from(&self, from: Lsn) -> Result<ReadFrom, LogError> {
        ReadFrom::new(&self.dir, from, self.last_durable(), batch_only)
    }

    /// Like [`read_from`](GroupCommitLog::read_from), yielding every record as a [`Record`]: batches
    /// and multi-table commits alike.
    pub fn read_records_from(&self, from: Lsn) -> Result<ReadFrom<Record>, LogError> {
        ReadFrom::new(&self.dir, from, self.last_durable(), any_record)
    }

    /// What opening this log recovered: `None` for a new log (no segments were found), else the
    /// report it applied, the same one [`inspect`](crate::inspect) gave before.
    pub fn recovery(&self) -> Option<&RecoveryReport> {
        self.recovery.as_ref()
    }

    /// Number of group syncs the log thread has made (one per [`AckEvent::Durable`]).
    pub fn syncs(&self) -> u64 {
        self.shared.syncs.load(Ordering::Relaxed)
    }

    /// The recorded trace, or nothing if [`CommitOptions::record_trace`] was off.
    pub fn ack_trace(&self) -> Vec<AckEvent> {
        self.shared
            .trace
            .as_ref()
            .map(|t| t.lock().unwrap_or_else(|e| e.into_inner()).clone())
            .unwrap_or_default()
    }

    /// Writes and syncs everything already committed, stops the log thread and reports whether
    /// the log failed at any point.
    pub fn close(mut self) -> Result<(), LogError> {
        self.shut_down()
    }

    fn shut_down(&mut self) -> Result<(), LogError> {
        let Some(handle) = self.log_thread.take() else {
            return Ok(());
        };
        self.shared.lock().closing = true;
        self.shared.work.notify_all();
        handle
            .join()
            .unwrap_or_else(|_| Err(LogError::Io(io::Error::other("the log thread panicked"))))
    }
}

impl Drop for GroupCommitLog {
    fn drop(&mut self) {
        let _ = self.shut_down();
    }
}

/// The log thread: one group per loop, until closed with an empty queue or until a failure.
fn run_log_thread(shared: &Shared, mut segments: Segments) -> Result<(), LogError> {
    // Reused across groups: each group is written with one write_all per segment.
    let mut buf = Vec::new();
    loop {
        let mut group = {
            let mut state = shared.lock();
            while state.queue.is_empty() && !state.closing {
                state = shared.work.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            if state.queue.is_empty() {
                return Ok(());
            }
            mem::take(&mut state.queue)
        };
        let last = group.last().expect("group is not empty").lsn;
        match write_group(&mut segments, &mut group, &mut buf) {
            Ok(()) => {
                shared.syncs.fetch_add(1, Ordering::Relaxed);
                // Durable is traced before any waiter can see the new durable LSN and ack.
                shared.trace(AckEvent::Durable(last));
                shared.durable.store(last.0, Ordering::Release);
                for pending in &group {
                    pending.writer.unpark();
                }
            }
            Err(e) => {
                // Under the lock, so no writer queues after this; wake this group and everyone
                // already queued behind it, and none of them is acknowledged.
                let mut state = shared.lock();
                state.failed = true;
                shared.failed.store(true, Ordering::Release);
                let queued = mem::take(&mut state.queue);
                drop(state);
                for pending in group.iter().chain(&queued) {
                    pending.writer.unpark();
                }
                return Err(e);
            }
        }
    }
}

/// Seals one group's records, writes them in LSN order (one write_all per segment) and syncs.
fn write_group(
    segments: &mut Segments,
    group: &mut [Pending],
    buf: &mut Vec<u8>,
) -> Result<(), LogError> {
    for pending in group.iter_mut() {
        seal_record(&mut pending.record, pending.lsn);
    }
    segments.write_group(group.iter().map(|p| (p.lsn, p.record.as_slice())), buf)?;
    segments.sync()
}
