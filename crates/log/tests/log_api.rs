//! The log API on GroupCommitLog beyond the locked acceptance tests: append sharing commit's
//! sequence, last_durable on a fresh, busy and failed log, and read_from's edges: start points,
//! the snapshot bound under concurrent appends, a failed log, and corrupt or missing records.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::invariants::AckEvent;
use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{read_segment, CommitOptions, GroupCommitLog, LogError, SyncMode};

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

// --- read_from -------------------------------------------------------------------------------------

/// Appends `n` batches and returns them as read_from must yield them (lsn set), indexed by LSN - 1.
fn append_n(log: &GroupCommitLog, n: u64) -> Vec<ChangeBatch> {
    (1..=n)
        .map(|i| {
            let mut b = order(i * 3);
            let lsn = log.append(&b).unwrap();
            assert_eq!(lsn, Lsn(i));
            b.lsn = lsn;
            b
        })
        .collect()
}

fn read(log: &GroupCommitLog, from: u64) -> Vec<ChangeBatch> {
    log.read_from(Lsn(from))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn lsns(batches: &[ChangeBatch]) -> Vec<u64> {
    batches.iter().map(|b| b.lsn.0).collect()
}

/// First LSNs of the segment files in `dir`, sorted.
fn segment_firsts(dir: &Path) -> Vec<u64> {
    let mut firsts: Vec<u64> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let name = e.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".log")?.parse().ok()
        })
        .collect();
    firsts.sort_unstable();
    firsts
}

#[test]
fn read_from_a_fresh_log_is_empty() {
    let dir = TempDir::new("read-fresh");
    let log = GroupCommitLog::open(dir.path(), fsync_options()).unwrap();
    assert!(read(&log, 0).is_empty());
    assert!(read(&log, 1).is_empty());
    log.close().unwrap();
}

#[test]
fn read_from_starts_at_every_kind_of_lsn_and_stops_at_last_durable() {
    let dir = TempDir::new("read-edges");
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            segment_bytes: 1024,
            ..fsync_options()
        },
    )
    .unwrap();
    let appended = append_n(&log, 120);
    let firsts = segment_firsts(dir.path());
    assert!(firsts.len() >= 3, "{firsts:?}");

    let mut starts = vec![0, 1, 2, 119, 120];
    for &f in &firsts[1..] {
        starts.extend([f - 1, f, f + 1]);
    }
    for from in starts {
        let got = read(&log, from);
        let first = from.max(1);
        assert_eq!(
            lsns(&got),
            (first..=120).collect::<Vec<_>>(),
            "read_from({from})"
        );
        assert_eq!(
            got,
            appended[first as usize - 1..],
            "read_from({from}) records"
        );
    }
    assert!(read(&log, 121).is_empty());
    assert!(read(&log, u64::MAX).is_empty());
    log.close().unwrap();
}

#[test]
fn every_read_during_concurrent_appends_is_a_gapless_prefix_up_to_its_snapshot() {
    let dir = TempDir::new("read-busy");
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            segment_bytes: 4 * 1024,
            ..fsync_options()
        },
    )
    .unwrap();
    let done = AtomicBool::new(false);
    let reads = std::thread::scope(|s| {
        let reader = s.spawn(|| {
            let mut reads = 0u32;
            while !done.load(Ordering::Acquire) {
                let before = log.last_durable().0;
                let got = lsns(&read(&log, 1));
                let after = log.last_durable().0;
                let end = got.len() as u64;
                assert_eq!(got, (1..=end).collect::<Vec<_>>(), "a gapless prefix");
                assert!(
                    before <= end && end <= after,
                    "{before} <= {end} <= {after}"
                );
                reads += 1;
            }
            reads
        });
        let writers: Vec<_> = (0..16u64)
            .map(|w| {
                let log = &log;
                s.spawn(move || {
                    for i in 0..100 {
                        log.append(&order(w * 1_000 + i)).unwrap();
                    }
                })
            })
            .collect();
        for w in writers {
            w.join().unwrap();
        }
        done.store(true, Ordering::Release);
        reader.join().unwrap()
    });
    assert!(reads > 0);
    assert_eq!(lsns(&read(&log, 1)), (1..=1600).collect::<Vec<_>>());
    log.close().unwrap();
}

#[test]
fn an_open_reader_is_bounded_by_its_snapshot_and_does_not_block_appends() {
    let dir = TempDir::new("read-snapshot");
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            segment_bytes: 1024,
            ..fsync_options()
        },
    )
    .unwrap();
    append_n(&log, 40);
    let mut it = log.read_from(Lsn(1)).unwrap();
    assert_eq!(it.next().unwrap().unwrap().lsn, Lsn(1));
    // Appends complete while the iterator is open, then it is drained.
    for i in 41..=80 {
        assert_eq!(log.append(&order(i)).unwrap(), Lsn(i));
    }
    let rest: Vec<u64> = it.map(|r| r.unwrap().lsn.0).collect();
    assert_eq!(rest, (2..=40).collect::<Vec<_>>());
    assert_eq!(lsns(&read(&log, 41)), (41..=80).collect::<Vec<_>>());
    log.close().unwrap();
}

#[test]
fn a_failed_log_still_reads_up_to_its_last_successful_sync() {
    let dir = TempDir::new("read-poison");
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            segment_bytes: 64,
            ..fsync_options()
        },
    )
    .unwrap();
    let appended = append_n(&log, 3);
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    assert!(log.append(&order(4)).is_err());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(log.last_durable(), Lsn(3));
    assert_eq!(read(&log, 1), appended);
    assert!(read(&log, 4).is_empty());
    assert!(log.close().is_err());
}

#[test]
fn a_corrupt_durable_record_yields_one_err_and_ends_the_read() {
    let dir = TempDir::new("read-corrupt");
    // 64-byte segments: one record per file.
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            segment_bytes: 64,
            ..fsync_options()
        },
    )
    .unwrap();
    append_n(&log, 3);
    let path = dir.path().join(format!("{:020}.log", 2));
    let mut bytes = fs::read(&path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&path, bytes).unwrap();

    let mut it = log.read_from(Lsn(1)).unwrap();
    assert_eq!(it.next().unwrap().unwrap().lsn, Lsn(1));
    match it.next() {
        Some(Err(LogError::ChecksumMismatch { lsn, .. })) => assert_eq!(lsn, Lsn(2)),
        other => panic!("expected a checksum mismatch at LSN 2, got {other:?}"),
    }
    assert!(it.next().is_none(), "the read ends after an error");
    log.close().unwrap();
}

#[test]
fn a_missing_durable_record_yields_one_err_and_ends_the_read() {
    let dir = TempDir::new("read-missing");
    let log = GroupCommitLog::open(
        dir.path(),
        CommitOptions {
            segment_bytes: 64,
            ..fsync_options()
        },
    )
    .unwrap();
    append_n(&log, 3);
    fs::remove_file(dir.path().join(format!("{:020}.log", 2))).unwrap();

    let mut it = log.read_from(Lsn(1)).unwrap();
    assert_eq!(it.next().unwrap().unwrap().lsn, Lsn(1));
    match it.next() {
        Some(Err(LogError::MissingRecord { lsn })) => assert_eq!(lsn, Lsn(2)),
        other => panic!("expected LSN 2 to be reported missing, got {other:?}"),
    }
    assert!(it.next().is_none(), "the read ends after an error");

    // The last durable record missing (its segment gone) is reported too.
    fs::remove_file(dir.path().join(format!("{:020}.log", 3))).unwrap();
    let got: Vec<_> = log.read_from(Lsn(3)).unwrap().collect();
    assert!(
        matches!(
            got.as_slice(),
            [Err(LogError::MissingRecord { lsn: Lsn(3) })]
        ),
        "{got:?}"
    );
    log.close().unwrap();
}

#[test]
fn a_torn_tail_beyond_last_durable_is_not_parsed() {
    let dir = TempDir::new("read-torn");
    let log = GroupCommitLog::open(dir.path(), fsync_options()).unwrap();
    let appended = append_n(&log, 3);
    // Half a record header after LSN 3, as a write still in progress would leave it.
    let path = dir.path().join(format!("{:020}.log", 1));
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend_from_slice(&[0xab; 7]);
    fs::write(&path, bytes).unwrap();
    assert!(
        matches!(read_segment(&path), Err(LogError::TruncatedRecord { .. })),
        "read_segment decodes to the end and sees the torn tail"
    );
    assert_eq!(read(&log, 1), appended, "read_from stops at LSN 3");
    log.close().unwrap();
}
