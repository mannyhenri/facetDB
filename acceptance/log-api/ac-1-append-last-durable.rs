// AC-1: fresh GroupCommitLog (Fsync) → last_durable() == Lsn(0). append ×3 → Lsn(1..=3), with
// last_durable() ≥ n after each; commit → Lsn(4), append → Lsn(5) (one shared sequence).
// 64 threads × 20 appends → distinct LSNs exactly 6..=1285, each thread sees last_durable() ≥ its
// LSN right after append returns, last_durable() == Lsn(1285) after the join. last_durable()
// readings sampled during the run never decrease, and each non-zero reading is an LSN the log
// thread announced as durable (AckEvent::Durable), so it never runs ahead of a sync.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::invariants::{check_ack_after_durable, AckEvent};
use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{CommitOptions, GroupCommitLog, SyncMode};

const WRITERS: u64 = 64;
const PER_WRITER: u64 = 20;
const FIRST_CONCURRENT: u64 = 6;
const LAST: u64 = FIRST_CONCURRENT - 1 + WRITERS * PER_WRITER; // 1285

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        TempDir(std::env::temp_dir().join(format!("facet-la-{tag}-{}-{nanos}", std::process::id())))
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn order(id: u64) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts.push(Row::new(vec![
        Value::Int(id as i64),
        Value::Int((id % 997) as i64),
        Value::Int((id % 89) as i64),
        Value::Int((id % 10 + 1) as i64),
        Value::Float(1.25 * (id % 400) as f64),
        Value::Str(["paid", "shipped", "delivered"][(id % 3) as usize].into()),
    ]));
    b
}

#[test]
fn append_returns_its_lsn_once_durable_and_last_durable_covers_it() {
    let dir = TempDir::new("ac1");
    let options = CommitOptions { sync: SyncMode::Fsync, record_trace: true, ..Default::default() };
    let log = GroupCommitLog::open(&dir.0, options).expect("open");

    assert_eq!(log.last_durable(), Lsn(0), "a fresh log has nothing durable");

    for n in 1..=3u64 {
        let lsn = log.append(&order(n)).expect("append");
        assert_eq!(lsn, Lsn(n), "single-threaded appends get LSNs 1, 2, 3");
        assert!(log.last_durable() >= lsn, "last_durable() {:?} < {:?} right after append", log.last_durable(), lsn);
    }
    assert_eq!(log.commit(&order(4)).expect("commit"), Lsn(4), "commit continues append's sequence");
    assert!(log.last_durable() >= Lsn(4));
    assert_eq!(log.append(&order(5)).expect("append"), Lsn(5), "append continues commit's sequence");
    assert!(log.last_durable() >= Lsn(5));

    let done = AtomicBool::new(false);
    let (mut lsns, samples) = std::thread::scope(|s| {
        let sampler = {
            let (log, done) = (&log, &done);
            s.spawn(move || {
                let mut seen = Vec::new();
                while !done.load(Ordering::Acquire) {
                    seen.push(log.last_durable().0);
                    std::thread::yield_now();
                }
                seen.push(log.last_durable().0);
                seen
            })
        };
        let writers: Vec<_> = (0..WRITERS)
            .map(|w| {
                let log = &log;
                s.spawn(move || {
                    (0..PER_WRITER)
                        .map(|i| {
                            let lsn = log.append(&order(10_000 + w * 1_000 + i)).expect("append");
                            let durable = log.last_durable();
                            assert!(durable >= lsn, "writer saw last_durable() {durable:?} < its own {lsn:?}");
                            lsn.0
                        })
                        .collect::<Vec<u64>>()
                })
            })
            .collect();
        let lsns: Vec<u64> = writers.into_iter().flat_map(|h| h.join().expect("writer thread")).collect();
        done.store(true, Ordering::Release);
        (lsns, sampler.join().expect("sampler thread"))
    });

    lsns.sort_unstable();
    assert_eq!(lsns, (FIRST_CONCURRENT..=LAST).collect::<Vec<u64>>(), "concurrent LSNs are exactly 6..=1285, each once");
    assert_eq!(log.last_durable(), Lsn(LAST), "everything is durable after the join");

    assert!(!samples.is_empty());
    for pair in samples.windows(2) {
        assert!(pair[0] <= pair[1], "last_durable() went backwards: {} then {}", pair[0], pair[1]);
    }

    let trace = log.ack_trace();
    check_ack_after_durable(&trace).expect("every Acked(lsn) follows a Durable covering it");
    let acked = trace.iter().filter(|e| matches!(e, AckEvent::Acked(_))).count() as u64;
    assert_eq!(acked, LAST, "append and commit each record one Acked event");
    let synced: std::collections::BTreeSet<u64> =
        trace.iter().filter_map(|e| match e { AckEvent::Durable(l) => Some(l.0), _ => None }).collect();
    for &v in samples.iter().filter(|&&v| v != 0) {
        assert!(synced.contains(&v), "last_durable() reported {v}, which no sync made durable");
    }

    log.close().expect("close");
}
