// AC-1: 64 writers × 20 single-row commits in SyncMode::Full with the trace on → 1,280 commits
// return Ok with LSNs exactly 1..=1280; syncs() ≤ 320; check_ack_after_durable(trace) is Ok; the
// trace has exactly 1,280 Acked events (LSNs 1..=1280) and syncs() Durable events; the log holds
// the 1,280 records afterwards.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::invariants::{check_ack_after_durable, AckEvent};
use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{read_segment, CommitOptions, GroupCommitLog, SyncMode};

const WRITERS: u64 = 64;
const PER_WRITER: u64 = 20;
const TOTAL: u64 = WRITERS * PER_WRITER;

/// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        TempDir(std::env::temp_dir().join(format!("facet-gc-{tag}-{}-{nanos}", std::process::id())))
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One small change: one orders-table row (order_id, customer_id, product_id, quantity, price, status).
fn order(id: u64) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts.push(Row::new(vec![
        Value::Int(id as i64),
        Value::Int((id % 997) as i64),
        Value::Int((id % 89) as i64),
        Value::Int((id % 10 + 1) as i64),
        Value::Float(9.99 + (id % 50) as f64),
        Value::Str("paid".into()),
    ]));
    b
}

fn segments(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    paths.sort();
    paths
}

#[test]
fn concurrent_commits_share_syncs_and_ack_only_after_durable() {
    let dir = TempDir::new("ac1");
    let options = CommitOptions { sync: SyncMode::Full, record_trace: true, ..Default::default() };
    let log = GroupCommitLog::open(&dir.0, options).expect("open");

    let mut lsns: Vec<u64> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..WRITERS)
            .map(|w| {
                let log = &log;
                s.spawn(move || {
                    (0..PER_WRITER)
                        .map(|i| log.commit(&order(w * 1_000 + i)).expect("commit").0)
                        .collect::<Vec<u64>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("writer thread")).collect()
    });
    lsns.sort_unstable();
    assert_eq!(lsns, (1..=TOTAL).collect::<Vec<u64>>(), "LSNs are exactly 1..=1280, each once");

    let syncs = log.syncs();
    assert!(syncs >= 1, "at least one sync happened");
    assert!(syncs <= TOTAL / 4, "{syncs} syncs for {TOTAL} commits: syncs are not shared (need <= 320)");

    let trace = log.ack_trace();
    check_ack_after_durable(&trace).expect("every Acked(lsn) follows a Durable covering it");
    let mut acked: Vec<u64> = trace.iter().filter_map(|e| match e { AckEvent::Acked(l) => Some(l.0), _ => None }).collect();
    let durable = trace.iter().filter(|e| matches!(e, AckEvent::Durable(_))).count() as u64;
    assert_eq!(acked.len() as u64, TOTAL, "exactly one Acked event per commit");
    acked.sort_unstable();
    assert_eq!(acked, (1..=TOTAL).collect::<Vec<u64>>(), "Acked events cover LSNs 1..=1280");
    assert_eq!(durable, syncs, "one Durable event per sync");

    log.close().expect("close");
    let records: usize = segments(&dir.0).iter().map(|p| read_segment(p).expect("read").len()).sum();
    assert_eq!(records as u64, TOTAL, "every acknowledged record is in the log");
}
