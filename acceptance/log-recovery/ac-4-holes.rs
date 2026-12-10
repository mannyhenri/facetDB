// AC-4: Fsync, one segment, 100 appends, close. Flip a payload byte of record 95: records 96..=100
// stay valid (power-cut holes). inspect → last_lsn 94, torn tail at record 95's offset, bytes_cut
// = file length − that offset, dropped_records 5, nothing changed on disk. open → last_durable()
// == Lsn(94), read_from(1) is exactly 1..=94, the segment is cut at record 95's offset, and append
// → Lsn(95).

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
fn valid_looking_records_after_the_damage_are_cut_and_counted() {
    let dir = TempDir::new("ac4");
    let appended = write_log(&dir.0, 100, None);
    let seg = segments(&dir.0)[0].clone();
    let file_len = fs::metadata(&seg).unwrap().len();
    let (off95, len95) = { let r = records(&seg); assert_eq!(r[94].2, 95); (r[94].0, r[94].1) };
    flip_byte(&seg, off95 + 16 + (len95 - 16) / 2);

    let before = snapshot(&dir.0);
    let report = inspect(&dir.0).expect("inspect");
    assert_same(&before, &snapshot(&dir.0), &format!("inspect must not change anything on disk"));
    assert_eq!(report.last_lsn, Lsn(94));
    let tail = report.torn_tail.as_ref().expect("a torn tail is reported");
    assert_eq!(tail.segment, seg);
    assert_eq!(tail.offset, off95);
    assert_eq!(tail.bytes_cut, file_len - off95);
    assert_eq!(tail.dropped_records, 5, "records 96..=100 look valid and are dropped");

    let log = GroupCommitLog::open(&dir.0, options(None)).expect("open recovers");
    assert_eq!(log.last_durable(), Lsn(94));
    let got = read_all(&log);
    assert_eq!(got, appended[..94], "exactly 1..=94 survive");
    assert_eq!(fs::metadata(&seg).unwrap().len(), off95);
    assert_eq!(log.append(&order(9_999)).expect("append"), Lsn(95));
    log.close().expect("close");
}
