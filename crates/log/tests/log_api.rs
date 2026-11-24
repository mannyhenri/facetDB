//! The log API on GroupCommitLog beyond the locked acceptance tests: append sharing commit's
//! sequence, last_durable on a fresh, busy and failed log.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::invariants::AckEvent;
use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{CommitOptions, GroupCommitLog, SyncMode};

/// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        TempDir(std::env::temp_dir().join(format!(
            "facet-log-api-{tag}-{}-{nanos}",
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

// --- append and last_durable ---------------------------------------------------------------------

#[test]
fn a_fresh_log_has_nothing_durable() {
    let dir = TempDir::new("fresh");
    let log = GroupCommitLog::open(dir.path(), fsync_options()).unwrap();
    assert_eq!(log.last_durable(), Lsn::ZERO);
    log.close().unwrap();
}

#[test]
fn append_and_commit_share_one_sequence_and_last_durable_follows() {
    let dir = TempDir::new("shared");
    let log = GroupCommitLog::open(dir.path(), fsync_options()).unwrap();
    for n in 1..=6u64 {
        let lsn = if n % 2 == 0 {
            log.commit(&order(n)).unwrap()
        } else {
            log.append(&order(n)).unwrap()
        };
        assert_eq!(lsn, Lsn(n));
        // One writer: the sync covering n is the last one, so last_durable is exactly n.
        assert_eq!(log.last_durable(), Lsn(n));
    }
    log.close().unwrap();
}

#[test]
fn last_durable_never_decreases_and_only_takes_synced_values_under_64_writers() {
    let dir = TempDir::new("busy");
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            record_trace: true,
            ..fsync_options()
        },
    )
    .unwrap();
    let done = AtomicBool::new(false);
    let samples = std::thread::scope(|s| {
        let sampler = s.spawn(|| {
            let mut seen = Vec::new();
            while !done.load(Ordering::Acquire) {
                seen.push(log.last_durable().0);
                std::thread::yield_now();
            }
            seen
        });
        let writers: Vec<_> = (0..64u64)
            .map(|w| {
                let log = &log;
                s.spawn(move || {
                    for i in 0..20 {
                        let lsn = log.append(&order(w * 100 + i)).unwrap();
                        assert!(log.last_durable() >= lsn);
                    }
                })
            })
            .collect();
        for w in writers {
            w.join().unwrap();
        }
        done.store(true, Ordering::Release);
        sampler.join().unwrap()
    });
    assert_eq!(log.last_durable(), Lsn(1280));
    assert!(samples.windows(2).all(|p| p[0] <= p[1]), "went backwards");
    let synced: BTreeSet<u64> = log
        .ack_trace()
        .iter()
        .filter_map(|e| match e {
            AckEvent::Durable(l) => Some(l.0),
            AckEvent::Acked(_) => None,
        })
        .collect();
    assert!(
        samples.iter().all(|v| *v == 0 || synced.contains(v)),
        "last_durable reported an LSN no sync made durable"
    );
    log.close().unwrap();
}

#[test]
fn last_durable_stays_at_the_last_successful_sync_after_a_failure() {
    let dir = TempDir::new("poison");
    // Tiny segments: every append needs a new segment file, which a read-only dir refuses.
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            segment_bytes: 64,
            ..fsync_options()
        },
    )
    .unwrap();
    assert_eq!(log.append(&order(1)).unwrap(), Lsn(1));
    assert_eq!(log.append(&order(2)).unwrap(), Lsn(2));
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    assert!(log.append(&order(3)).is_err());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(log.append(&order(4)).is_err(), "the log stays poisoned");
    assert_eq!(log.last_durable(), Lsn(2));
    assert!(log.close().is_err());
}
