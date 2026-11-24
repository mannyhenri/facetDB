// AC-2: after the AC-1 recovery (record 101's payload byte flipped): last_durable() == Lsn(100)
// and log.recovery() reports last_lsn 100. append(b) → Lsn(101); close; the recovered file is
// byte-identical to how recovery left it and b is alone in a new file 00000000000000000101.log.
// inspect then reports last_lsn 101, 2 segments, no torn tail. Reopen → last_durable() == 101,
// recovery() reports no torn tail, read_from(1) is 1..=101 with 101 == b. A fresh (missing)
// directory → last_durable() == Lsn(0) and append → Lsn(1).
//
// Public API this locks, beyond AC-1's: GroupCommitLog::recovery() -> Option<&RecoveryReport>.

#![allow(dead_code, unused_imports)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{inspect, CommitOptions, GroupCommitLog, LogError, SyncMode};

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        TempDir(std::env::temp_dir().join(format!("facet-lr-{tag}-{}-{nanos}", std::process::id())))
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

fn options(segment_bytes: Option<u64>) -> CommitOptions {
    let mut o = CommitOptions { sync: SyncMode::Fsync, ..Default::default() };
    if let Some(bytes) = segment_bytes {
        o.segment_bytes = bytes;
    }
    o
}

/// Opens a fresh log in `dir`, appends `n` orders (LSNs 1..=n), closes it, and returns the
/// batches as read_from must yield them (lsn set), indexed by LSN - 1.
fn write_log(dir: &Path, n: u64, segment_bytes: Option<u64>) -> Vec<ChangeBatch> {
    let log = GroupCommitLog::open(dir, options(segment_bytes)).expect("open a new log");
    let mut out = Vec::new();
    for i in 1..=n {
        let mut b = order(i * 11);
        assert_eq!(log.append(&b).expect("append"), Lsn(i));
        b.lsn = Lsn(i);
        out.push(b);
    }
    log.close().expect("close");
    out
}

/// Segment files in `dir` (`<20 digits>.log`), sorted by name.
fn segments(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let name = p.file_name().unwrap().to_str().unwrap();
            name.len() == 24 && name.ends_with(".log")
        })
        .collect();
    v.sort();
    v
}

/// (offset, total length, lsn) of every record in an intact segment file.
fn records(path: &Path) -> Vec<(u64, u64, u64)> {
    let bytes = fs::read(path).unwrap();
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let lsn = u64::from_le_bytes(bytes[at + 8..at + 16].try_into().unwrap());
        out.push((at as u64, (16 + len) as u64, lsn));
        at += 16 + len;
    }
    out
}

/// The segment holding `lsn` and that record's (offset, total length).
fn locate(dir: &Path, lsn: u64) -> (PathBuf, u64, u64) {
    for seg in segments(dir) {
        if let Some(&(off, len, _)) = records(&seg).iter().find(|r| r.2 == lsn) {
            return (seg, off, len);
        }
    }
    panic!("LSN {lsn} not found in {}", dir.display());
}

/// Every file name in `dir` with its full contents: equal snapshots mean nothing was written,
/// truncated, created or deleted.
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (e.file_name().into_string().unwrap(), fs::read(e.path()).unwrap())
        })
        .collect()
}

/// Panics with each file's name and length (not its bytes) if the snapshots differ.
fn assert_same(before: &BTreeMap<String, Vec<u8>>, after: &BTreeMap<String, Vec<u8>>, what: &str) {
    if before != after {
        let sizes = |m: &BTreeMap<String, Vec<u8>>| m.iter().map(|(k, v)| format!("{k}: {} bytes", v.len())).collect::<Vec<_>>();
        panic!("{what}: files changed on disk; before {:?}, after {:?}", sizes(before), sizes(after));
    }
}

fn flip_byte(path: &Path, at: u64) {
    let mut bytes = fs::read(path).unwrap();
    bytes[at as usize] ^= 0x5a;
    fs::write(path, bytes).unwrap();
}

fn cut_to(path: &Path, len: u64) {
    fs::OpenOptions::new().write(true).open(path).unwrap().set_len(len).unwrap();
}

fn read_all(log: &GroupCommitLog) -> Vec<ChangeBatch> {
    log.read_from(Lsn(1)).expect("read_from").map(|r| r.expect("record")).collect()
}

#[test]
fn recovery_reports_the_last_durable_lsn_and_continues_from_it() {
    let dir = TempDir::new("ac2");
    let mut appended = write_log(&dir.0, 101, None);
    let first = segments(&dir.0)[0].clone();
    let (off, len) = { let r = records(&first); (r[100].0, r[100].1) };
    flip_byte(&first, off + 16 + (len - 16) / 2);

    let log = GroupCommitLog::open(&dir.0, options(None)).expect("open recovers");
    assert_eq!(log.last_durable(), Lsn(100));
    let report = log.recovery().expect("a recovered log exposes its report");
    assert_eq!(report.last_lsn, Lsn(100));
    assert_eq!(report.torn_tail.as_ref().expect("the cut is in the report").offset, off);
    let recovered = fs::read(&first).unwrap();
    assert_eq!(recovered.len() as u64, off);

    let mut b = order(4242);
    assert_eq!(log.append(&b).expect("append after recovery"), Lsn(101));
    b.lsn = Lsn(101);
    log.close().expect("close");
    appended.truncate(100);
    appended.push(b.clone());

    let names: Vec<String> = segments(&dir.0).iter().map(|p| p.file_name().unwrap().to_str().unwrap().to_string()).collect();
    assert_eq!(names, vec!["00000000000000000001.log".to_string(), "00000000000000000101.log".to_string()]);
    assert_eq!(fs::read(&first).unwrap(), recovered, "the recovered segment is never written again");
    let new_seg = dir.0.join("00000000000000000101.log");
    assert_eq!(records(&new_seg).iter().map(|r| r.2).collect::<Vec<_>>(), vec![101], "record 101 is alone in the new segment");

    let before = snapshot(&dir.0);
    let clean = inspect(&dir.0).expect("inspect");
    assert_same(&before, &snapshot(&dir.0), "the directory");
    assert_eq!(clean.last_lsn, Lsn(101));
    assert_eq!(clean.segments, 2);
    assert!(clean.torn_tail.is_none(), "nothing to cut after a clean close: {:?}", clean.torn_tail);

    let log = GroupCommitLog::open(&dir.0, options(None)).expect("reopen");
    assert_eq!(log.last_durable(), Lsn(101));
    let again = log.recovery().expect("report");
    assert_eq!(again.last_lsn, Lsn(101));
    assert!(again.torn_tail.is_none());
    assert_eq!(read_all(&log), appended, "1..=101, with 101 equal to the batch appended after recovery");
    log.close().expect("close");
    assert_same(&before, &snapshot(&dir.0), &format!("a clean reopen and close change nothing"));

    let fresh = TempDir::new("ac2-fresh");
    let log = GroupCommitLog::open(&fresh.0, options(None)).expect("open a missing directory");
    assert_eq!(log.last_durable(), Lsn(0));
    assert_eq!(log.append(&order(1)).expect("append"), Lsn(1));
    log.close().expect("close");
}
