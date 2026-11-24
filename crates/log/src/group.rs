//! Group commit: many writers share one log thread that writes and syncs their records together.
//!
//! A writer encodes its batch, then under one lock takes the next LSN and queues the record, so
//! queue order is LSN order. The log thread takes everything queued, writes it in that order
//! (rotating segments as [`LogWriter`](crate::LogWriter) does), syncs once, advances the durable
//! LSN and wakes the waiters. A writer returns only once the durable LSN covers its record.

use std::io;
use std::mem;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};

use facet_core::invariants::AckEvent;
use facet_core::{ChangeBatch, Lsn};

use crate::error::LogError;
use crate::segment::{encode_payload, seal_record, Segments, SyncMode, SEGMENT_BYTES};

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
    /// Records waiting for the log thread, in LSN order (LSN, sealed later).
    queue: Vec<(Lsn, Vec<u8>)>,
    /// The LSN the next commit gets.
    next_lsn: u64,
    /// Every record up to this LSN is synced.
    durable: u64,
    /// Set when a write or sync failed: no later record may be acknowledged.
    failed: bool,
    /// Set by close/Drop: the log thread finishes the queue and exits.
    closing: bool,
}

struct Shared {
    state: Mutex<State>,
    /// Wakes the log thread when work is queued or the log is closing.
    work: Condvar,
    /// Wakes writers after a sync (or a failure).
    synced: Condvar,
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
    shared: Arc<Shared>,
    log_thread: Option<JoinHandle<Result<(), LogError>>>,
}

fn poisoned() -> LogError {
    LogError::Io(io::Error::other(
        "an earlier write or sync failed; this group commit log accepts no more records",
    ))
}

impl GroupCommitLog {
    /// Starts a log in `dir` (created if missing; refused if it already holds `.log` files) and
    /// its log thread. No file is written until the first commit.
    pub fn open(dir: &Path, options: CommitOptions) -> Result<GroupCommitLog, LogError> {
        let segments = Segments::create(dir, options.segment_bytes, options.sync)?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                next_lsn: 1,
                ..State::default()
            }),
            work: Condvar::new(),
            synced: Condvar::new(),
            syncs: AtomicU64::new(0),
            trace: options.record_trace.then(|| Mutex::new(Vec::new())),
        });
        let thread_shared = Arc::clone(&shared);
        let log_thread = thread::Builder::new()
            .name("facet-log-commit".into())
            .spawn(move || run_log_thread(&thread_shared, segments))?;
        Ok(GroupCommitLog {
            shared,
            log_thread: Some(log_thread),
        })
    }

    /// Commits `batch` as the next record and returns its LSN once a sync covers it. The log
    /// assigns LSNs 1, 2, 3, … in commit order; `batch.lsn` is ignored. After any failed write or
    /// sync every commit returns Err.
    pub fn commit(&self, batch: &ChangeBatch) -> Result<Lsn, LogError> {
        let record = encode_payload(batch)?;
        let mut state = self.shared.lock();
        if state.failed {
            return Err(poisoned());
        }
        let lsn = Lsn(state.next_lsn);
        state.next_lsn += 1;
        state.queue.push((lsn, record));
        self.shared.work.notify_one();
        while state.durable < lsn.0 && !state.failed {
            state = self
                .shared
                .synced
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
        if state.durable < lsn.0 {
            return Err(poisoned());
        }
        drop(state);
        self.shared.trace(AckEvent::Acked(lsn));
        Ok(lsn)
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
    loop {
        let group = {
            let mut state = shared.lock();
            while state.queue.is_empty() && !state.closing {
                state = shared.work.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            if state.queue.is_empty() {
                return Ok(());
            }
            mem::take(&mut state.queue)
        };
        let last = group.last().expect("group is not empty").0;
        let result = write_group(&mut segments, group);
        let mut state = shared.lock();
        match result {
            Ok(()) => {
                shared.syncs.fetch_add(1, Ordering::Relaxed);
                // Durable is traced before any waiter can see the new durable LSN and ack.
                shared.trace(AckEvent::Durable(last));
                state.durable = last.0;
                shared.synced.notify_all();
            }
            Err(e) => {
                state.failed = true;
                shared.synced.notify_all();
                return Err(e);
            }
        }
    }
}

/// Seals, writes and syncs one group in LSN order.
fn write_group(segments: &mut Segments, group: Vec<(Lsn, Vec<u8>)>) -> Result<(), LogError> {
    for (lsn, mut record) in group {
        seal_record(&mut record, lsn);
        segments.write(lsn, &record)?;
    }
    segments.sync()
}
