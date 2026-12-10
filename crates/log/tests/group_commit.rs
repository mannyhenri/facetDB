//! GroupCommitLog behaviour beyond the locked acceptance tests: the ack-after-durable invariant
//! (written before the code it guards), a single writer, rotation under concurrency, close/Drop
//! draining, an injected write failure poisoning the log, the default options and open() rules.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::invariants::{check_ack_after_durable, AckEvent};
use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{read_segment, CommitOptions, GroupCommitLog, LogError, SyncMode, SEGMENT_BYTES};

/// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        TempDir(std::env::temp_dir().join(format!(
            "facet-gc-unit-{tag}-{}-{nanos}",
            std::process::id()
        )))
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn order(id: u64) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts.push(Row::new(vec![
        Value::Int(id as i64),
        Value::Int(7),
        Value::Int(3),
        Value::Int(1),
        Value::Float(9.99),
        Value::Str("paid".into()),
    ]));
    b
}

fn fsync_options() -> CommitOptions {
    CommitOptions {
        sync: SyncMode::Fsync,
        ..Default::default()
    }
}

/// Every record in `dir`, reading segments in name order.
fn all_records(dir: &Path) -> Vec<ChangeBatch> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    paths
        .iter()
        .flat_map(|p| read_segment(p).expect("segment decodes"))
        .collect()
}

fn commit_concurrently(log: &GroupCommitLog, writers: u64, each: u64) -> Vec<u64> {
    let mut lsns: Vec<u64> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..writers)
            .map(|w| {
                s.spawn(move || {
                    (0..each)
                        .map(|i| log.commit(&order(w * 10_000 + i)).unwrap().0)
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    lsns.sort_unstable();
    lsns
}

// --- the section 2 invariant: ack only after the record is durable ------------------------------

#[test]
fn invariant_every_ack_follows_the_sync_that_covers_it() {
    let dir = TempDir::new("invariant");
    let options = CommitOptions {
        record_trace: true,
        ..fsync_options()
    };
    let log = GroupCommitLog::open(dir.path(), options).unwrap();
    let lsns = commit_concurrently(&log, 16, 40);
    assert_eq!(lsns, (1..=640).collect::<Vec<_>>());
    let trace = log.ack_trace();
    check_ack_after_durable(&trace).expect("no Acked(lsn) before a Durable covering it");
    // The trace really interleaves: each Durable is followed only by acks it covers.
    let durable: Vec<u64> = trace
        .iter()
        .filter_map(|e| match e {
            AckEvent::Durable(l) => Some(l.0),
            _ => None,
        })
        .collect();
    assert!(
        durable.windows(2).all(|w| w[0] < w[1]),
        "Durable LSNs strictly increase"
    );
    assert_eq!(durable.last(), Some(&640));
    assert_eq!(durable.len() as u64, log.syncs());
    log.close().unwrap();
}

#[test]
fn the_trace_is_empty_unless_requested() {
    let dir = TempDir::new("no-trace");
    let log = GroupCommitLog::open(dir.path(), fsync_options()).unwrap();
    log.commit(&order(1)).unwrap();
    assert!(log.ack_trace().is_empty());
    log.close().unwrap();
}

// --- options and open() ------------------------------------------------------------------------

#[test]
fn default_options_are_full_sync_64_mib_segments_and_no_trace() {
    let o = CommitOptions::default();
    assert_eq!(o.sync, SyncMode::Full);
    assert_eq!(o.segment_bytes, SEGMENT_BYTES);
    assert!(!o.record_trace);
    assert_eq!(SyncMode::default(), SyncMode::Full);
}

#[test]
fn open_creates_missing_dirs_and_reopens_existing_segments() {
    let root = TempDir::new("open");
    let nested = root.path().join("a").join("b");
    let log = GroupCommitLog::open(&nested, fsync_options()).expect("creates missing dirs");
    log.commit(&order(1)).unwrap();
    log.close().unwrap();
    // A directory that holds segments is recovered and continued, not refused.
    let log = GroupCommitLog::open(&nested, fsync_options()).expect("reopens");
    assert_eq!(log.last_durable(), Lsn(1));
    assert_eq!(log.commit(&order(2)).unwrap(), Lsn(2));
    log.close().unwrap();
}

// --- single writer, full sync ------------------------------------------------------------------

#[test]
fn a_single_writer_gets_consecutive_lsns_and_one_sync_per_commit() {
    let dir = TempDir::new("single");
    let log = GroupCommitLog::open(dir.path(), CommitOptions::default()).unwrap(); // Full sync
    for i in 1..=5u64 {
        assert_eq!(log.commit(&order(i)).unwrap(), Lsn(i));
    }
    assert_eq!(
        log.syncs(),
        5,
        "one writer waits for each commit, so each is its own group"
    );
    log.close().unwrap();
    let records = all_records(dir.path());
    assert_eq!(
        records.iter().map(|b| b.lsn.0).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
    assert_eq!(records[2].inserts, order(3).inserts);
}

// --- rotation under concurrency ----------------------------------------------------------------

#[test]
fn rotation_under_concurrency_keeps_every_record_once_in_order() {
    let dir = TempDir::new("rotate");
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            segment_bytes: 4096,
            ..fsync_options()
        },
    )
    .unwrap();
    let lsns = commit_concurrently(&log, 32, 30);
    assert_eq!(lsns, (1..=960).collect::<Vec<_>>());
    log.close().unwrap();
    let mut names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert!(
        names.len() > 10,
        "960 records in 4 KiB segments rotate often: {}",
        names.len()
    );
    let mut next = 1;
    for name in &names {
        assert_eq!(name, &format!("{next:020}.log"));
        assert!(fs::metadata(dir.path().join(name)).unwrap().len() <= 4096);
        for b in read_segment(&dir.path().join(name)).unwrap() {
            assert_eq!(b.lsn, Lsn(next));
            next += 1;
        }
    }
    assert_eq!(next, 961);
}

// --- close and Drop drain ----------------------------------------------------------------------

#[test]
fn close_after_concurrent_commits_leaves_every_record_on_disk() {
    let dir = TempDir::new("close");
    let log = GroupCommitLog::open(dir.path(), fsync_options()).unwrap();
    commit_concurrently(&log, 8, 25);
    log.close().expect("close joins the log thread");
    assert_eq!(all_records(dir.path()).len(), 200);
}

#[test]
fn drop_without_close_also_joins_and_keeps_every_record() {
    let dir = TempDir::new("drop");
    {
        let log = GroupCommitLog::open(dir.path(), fsync_options()).unwrap();
        commit_concurrently(&log, 8, 25);
    }
    assert_eq!(all_records(dir.path()).len(), 200);
}

#[test]
fn an_unused_log_closes_and_writes_nothing() {
    let dir = TempDir::new("unused");
    GroupCommitLog::open(dir.path(), fsync_options())
        .unwrap()
        .close()
        .unwrap();
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

// --- failure poisons the log -------------------------------------------------------------------

#[test]
fn a_failed_write_poisons_the_log_and_no_later_commit_succeeds() {
    let dir = TempDir::new("poison");
    // Tiny segments: every commit needs a new segment file, which a read-only dir refuses.
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            segment_bytes: 64,
            ..fsync_options()
        },
    )
    .unwrap();
    assert_eq!(log.commit(&order(1)).unwrap(), Lsn(1));
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let failed = log.commit(&order(2));
    assert!(
        failed.is_err(),
        "creating the next segment fails, so the commit must fail: {failed:?}"
    );
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    // Even with the directory writable again, the log stays poisoned.
    for i in 3..6 {
        assert!(
            log.commit(&order(i)).is_err(),
            "commit {i} after a failure must fail"
        );
    }
    assert!(log.close().is_err(), "close reports the failure");
    let records = all_records(dir.path());
    assert_eq!(
        records.iter().map(|b| b.lsn.0).collect::<Vec<_>>(),
        vec![1],
        "nothing after the failure is on disk"
    );
}

#[test]
fn concurrent_waiters_are_released_with_err_when_the_log_fails() {
    let dir = TempDir::new("poison-many");
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            segment_bytes: 64,
            ..fsync_options()
        },
    )
    .unwrap();
    log.commit(&order(0)).unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let results: Vec<Result<Lsn, LogError>> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..16)
            .map(|i| {
                let log = &log;
                s.spawn(move || log.commit(&order(i + 1)))
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        results.iter().all(|r| r.is_err()),
        "every waiter returns (none hangs) and none is acked: {results:?}"
    );
    let _ = log.close();
}
