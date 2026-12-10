// AC-1: Fsync, default segments, 101 single-row appends, close. Damage record 101 in three ways:
//   (a) flip a payload byte, (b) cut the file 7 bytes into its header, (c) cut it halfway through
//   its payload.
// inspect(dir) → last_lsn 100; torn_tail in the one segment at record 101's offset, bytes_cut =
// what is left of record 101 (its full length / 7 / 16 + half the payload), dropped_records 0;
// every file byte-identical afterwards. open → read_from(1) is exactly LSNs 1..=100, each equal to
// its appended batch, and the segment's length equals record 101's offset.
//
// Public API this locks: facet_log::inspect(&Path) -> Result<RecoveryReport, LogError>;
// RecoveryReport { last_lsn: Lsn, segments: usize, torn_tail: Option<TornTail> };
// TornTail { segment: PathBuf, offset: u64, bytes_cut: u64, dropped_records: u64 }.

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

#[derive(Clone, Copy, Debug)]
enum Damage {
    FlipPayloadByte,
    CutInHeader,
    CutInPayload,
}

fn torn_tail_case(damage: Damage) {
    let dir = TempDir::new("ac1");
    let appended = write_log(&dir.0, 101, None);
    let segs = segments(&dir.0);
    assert_eq!(segs.len(), 1, "{damage:?}: 101 small records fit one default segment");
    let seg = &segs[0];
    let (off, len) = { let r = records(seg); (r[100].0, r[100].1) };
    assert_eq!(records(seg)[100].2, 101);
    let expected_cut = match damage {
        Damage::FlipPayloadByte => {
            flip_byte(seg, off + 16 + (len - 16) / 2);
            len
        }
        Damage::CutInHeader => {
            cut_to(seg, off + 7);
            7
        }
        Damage::CutInPayload => {
            let keep = 16 + (len - 16) / 2;
            cut_to(seg, off + keep);
            keep
        }
    };

    let before = snapshot(&dir.0);
    let report = inspect(&dir.0).expect("inspect");
    assert_same(&before, &snapshot(&dir.0), &format!("{damage:?}: inspect must not change anything on disk"));
    assert_eq!(report.last_lsn, Lsn(100), "{damage:?}: last valid LSN");
    assert_eq!(report.segments, 1, "{damage:?}: segment count");
    let tail = report.torn_tail.as_ref().unwrap_or_else(|| panic!("{damage:?}: a torn tail is reported"));
    assert_eq!(tail.segment, *seg, "{damage:?}: torn tail segment");
    assert_eq!(tail.offset, off, "{damage:?}: the damage starts where record 101 starts");
    assert_eq!(tail.bytes_cut, expected_cut, "{damage:?}: bytes to cut");
    assert_eq!(tail.dropped_records, 0, "{damage:?}: no valid-looking records after record 101");

    let log = GroupCommitLog::open(&dir.0, options(None)).expect("open recovers");
    let got = read_all(&log);
    assert_eq!(got.iter().map(|b| b.lsn.0).collect::<Vec<_>>(), (1..=100).collect::<Vec<_>>(), "{damage:?}: LSNs after recovery");
    assert_eq!(got, appended[..100], "{damage:?}: records equal their appended batches");
    assert_eq!(fs::metadata(seg).unwrap().len(), off, "{damage:?}: the tail is truncated at record 101's offset");
    log.close().expect("close");
    assert_eq!(fs::metadata(seg).unwrap().len(), off, "{damage:?}: the recovered segment is not written again");
}

#[test]
fn a_torn_tail_is_reported_by_inspect_and_truncated_by_open() {
    torn_tail_case(Damage::FlipPayloadByte);
    torn_tail_case(Damage::CutInHeader);
    torn_tail_case(Damage::CutInPayload);
}
