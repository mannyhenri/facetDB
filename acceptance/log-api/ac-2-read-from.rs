// AC-2: 4 KiB segments, Fsync, 300 single-row batches appended (≥ 2 segment files).
// read_from(Lsn(5)) → lsn 5..=300 in order, each equal to the batch appended under that LSN;
// read_from(Lsn(0)) and read_from(Lsn(1)) → all 300; read_from(first LSN of each later segment)
// → starts exactly there; read_from(Lsn(301)) → empty.
// Snapshot: it = read_from(Lsn(1)) is created, one record is taken, then 50 batches are appended
// by other threads while it is iterated → it yields exactly LSNs 1..=300; read_from(Lsn(301)) →
// exactly 301..=350, each equal to its appended batch.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{CommitOptions, GroupCommitLog, SyncMode};

const SEGMENT: u64 = 4 * 1024;
const FIRST: u64 = 300;
const MORE_WRITERS: u64 = 5;
const MORE_PER_WRITER: u64 = 10;
const LAST: u64 = FIRST + MORE_WRITERS * MORE_PER_WRITER; // 350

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

/// The batch as read_from must return it: the appended batch with its LSN set.
fn stamped(mut b: ChangeBatch, lsn: u64) -> ChangeBatch {
    b.lsn = Lsn(lsn);
    b
}

fn collect(log: &GroupCommitLog, from: u64) -> Vec<ChangeBatch> {
    log.read_from(Lsn(from))
        .expect("read_from")
        .map(|r| r.expect("record"))
        .collect()
}

fn check_range(got: &[ChangeBatch], from: u64, to: u64, appended: &BTreeMap<u64, ChangeBatch>, what: &str) {
    let lsns: Vec<u64> = got.iter().map(|b| b.lsn.0).collect();
    assert_eq!(lsns, (from..=to).collect::<Vec<u64>>(), "{what}: LSNs");
    for b in got {
        assert_eq!(b, &appended[&b.lsn.0], "{what}: record {} differs from the batch appended under it", b.lsn.0);
    }
}

#[test]
fn read_from_iterates_durable_records_in_lsn_order_bounded_by_the_snapshot() {
    let dir = TempDir::new("ac2");
    let options = CommitOptions { sync: SyncMode::Fsync, segment_bytes: SEGMENT, ..Default::default() };
    let log = GroupCommitLog::open(&dir.0, options).expect("open");

    let mut appended = BTreeMap::new();
    for i in 1..=FIRST {
        let batch = order(i * 7);
        let lsn = log.append(&batch).expect("append");
        assert_eq!(lsn, Lsn(i));
        appended.insert(i, stamped(batch, i));
    }

    let mut firsts: Vec<u64> = fs::read_dir(&dir.0)
        .unwrap()
        .filter_map(|e| {
            let name = e.unwrap().file_name().into_string().unwrap();
            let stem = name.strip_suffix(".log")?;
            (stem.len() == 20).then(|| stem.parse::<u64>().unwrap())
        })
        .collect();
    firsts.sort_unstable();
    assert!(firsts.len() >= 2, "300 batches in 4 KiB segments must span ≥ 2 segments, got {}", firsts.len());
    assert_eq!(firsts[0], 1);

    check_range(&collect(&log, 5), 5, FIRST, &appended, "read_from(5)");
    check_range(&collect(&log, 0), 1, FIRST, &appended, "read_from(0)");
    check_range(&collect(&log, 1), 1, FIRST, &appended, "read_from(1)");
    for &first in &firsts[1..] {
        check_range(&collect(&log, first), first, FIRST, &appended, &format!("read_from({first}), a segment's first LSN"));
        check_range(&collect(&log, first + 1), first + 1, FIRST, &appended, &format!("read_from({})", first + 1));
        check_range(&collect(&log, first - 1), first - 1, FIRST, &appended, &format!("read_from({}), a segment's last LSN", first - 1));
    }
    check_range(&collect(&log, FIRST), FIRST, FIRST, &appended, "read_from(300)");
    assert!(collect(&log, FIRST + 1).is_empty(), "read_from(301) past last_durable is empty");

    // Snapshot bound: the iterator is created at last_durable() == 300; 50 more batches become
    // durable while it is being iterated, and it must still end at 300.
    let mut it = log.read_from(Lsn(1)).expect("read_from");
    let mut got = vec![it.next().expect("first record").expect("record")];
    let more: Vec<(u64, ChangeBatch)> = std::thread::scope(|s| {
        let writers: Vec<_> = (0..MORE_WRITERS)
            .map(|w| {
                let log = &log;
                s.spawn(move || {
                    (0..MORE_PER_WRITER)
                        .map(|i| {
                            let batch = order(1_000_000 + w * 100 + i);
                            let lsn = log.append(&batch).expect("append while a read_from iterator is open");
                            (lsn.0, stamped(batch, lsn.0))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        // Iterate part of the snapshot while the writers run.
        while got.len() < 150 {
            got.push(it.next().expect("record").expect("record"));
        }
        writers.into_iter().flat_map(|h| h.join().expect("writer thread")).collect()
    });
    assert_eq!(log.last_durable(), Lsn(LAST), "all 350 are durable before the rest of the snapshot is read");
    got.extend(it.map(|r| r.expect("record")));
    check_range(&got, 1, FIRST, &appended, "the read_from(1) snapshot taken at 300");

    for (lsn, batch) in more {
        appended.insert(lsn, batch);
    }
    check_range(&collect(&log, FIRST + 1), FIRST + 1, LAST, &appended, "read_from(301) after the snapshot");
    assert!(collect(&log, LAST + 1).is_empty(), "read_from(351) is empty");

    log.close().expect("close");
}
