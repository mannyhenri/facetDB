// AC-3: Fsync, 4 KiB segments, 300 appends (≥ 3 segments), close.
//   (a) flip a payload byte of record 50, which is not in the newest segment;
//   (b) delete the second segment (a gap between segments);
//   (c) replace record 50's payload with 0xFF bytes and fix its CRC32C (checksum valid, payload
//       does not decode);
//   (d) the same for record 299, in the newest segment: an undecodable record is refused there
//       too, not treated as a torn tail.
// Each time: open and inspect both return Err(LogError::CorruptLog { segment, offset, lsn }), with
// lsn the next expected LSN (and, for (a), (c) and (d), segment = that record's file and offset =
// its offset); the directory snapshot is identical before and after both calls.
//
// Public API this locks: LogError::CorruptLog { segment: PathBuf, offset: u64, lsn: Lsn }.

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

fn expect_refusal(dir: &Path, what: &str, check: impl Fn(&Path, u64, Lsn)) {
    let before = snapshot(dir);
    match inspect(dir) {
        Err(LogError::CorruptLog { segment, offset, lsn }) => check(&segment, offset, lsn),
        other => panic!("{what}: inspect must refuse with CorruptLog, got {other:?}"),
    }
    assert_same(&before, &snapshot(dir), &format!("{what}: inspect changed the directory"));
    match GroupCommitLog::open(dir, options(Some(4096))) {
        Err(LogError::CorruptLog { segment, offset, lsn }) => check(&segment, offset, lsn),
        Ok(_) => panic!("{what}: open must refuse, but it opened the log"),
        Err(other) => panic!("{what}: open must refuse with CorruptLog, got {other:?}"),
    }
    assert_same(&before, &snapshot(dir), &format!("{what}: a refused open changed the directory"));
}

fn three_segment_log(tag: &str) -> TempDir {
    let dir = TempDir::new(tag);
    write_log(&dir.0, 300, Some(4096));
    let segs = segments(&dir.0);
    assert!(segs.len() >= 3, "{tag}: 300 records in 4 KiB segments span >= 3 segments, got {}", segs.len());
    dir
}

#[test]
fn damage_outside_the_newest_segment_tail_is_refused_and_nothing_changes() {
    // (a) a bad checksum in an older segment
    let dir = three_segment_log("ac3-older");
    let (seg50, off50, len50) = locate(&dir.0, 50);
    assert_ne!(seg50, *segments(&dir.0).last().unwrap(), "record 50 is not in the newest segment");
    flip_byte(&seg50, off50 + 16 + (len50 - 16) / 2);
    expect_refusal(&dir.0, "bad checksum at LSN 50", |segment, offset, lsn| {
        assert_eq!(segment, seg50.as_path(), "the error names record 50's segment");
        assert_eq!(offset, off50, "the error names record 50's offset");
        assert_eq!(lsn, Lsn(50), "the error names LSN 50");
    });

    // (b) a gap: the second segment is missing
    let dir = three_segment_log("ac3-gap");
    let segs = segments(&dir.0);
    let missing_first: u64 = segs[1].file_name().unwrap().to_str().unwrap()[..20].parse().unwrap();
    fs::remove_file(&segs[1]).unwrap();
    expect_refusal(&dir.0, "missing second segment", |_, _, lsn| {
        assert_eq!(lsn, Lsn(missing_first), "the error names the first missing LSN");
    });

    // (c) and (d): a checksum-valid record whose payload does not decode, in an older segment and
    // in the newest one
    for (lsn, in_newest) in [(50u64, false), (299u64, true)] {
        let dir = three_segment_log(&format!("ac3-undecodable-{lsn}"));
        let (seg, off, len) = locate(&dir.0, lsn);
        assert_eq!(seg == *segments(&dir.0).last().unwrap(), in_newest, "fixture: where record {lsn} lives");
        let mut bytes = fs::read(&seg).unwrap();
        let (start, end) = (off as usize, (off + len) as usize);
        for b in &mut bytes[start + 16..end] {
            *b = 0xff;
        }
        let crc = facet_log::crc32c(&bytes[start + 8..end]);
        bytes[start + 4..start + 8].copy_from_slice(&crc.to_le_bytes());
        fs::write(&seg, &bytes).unwrap();
        assert!(
            matches!(facet_log::read_segment(&seg), Err(LogError::BadPayload { lsn: l, .. }) if l == Lsn(lsn)),
            "fixture: record {lsn} has a valid checksum and an undecodable payload"
        );
        expect_refusal(&dir.0, &format!("undecodable payload at LSN {lsn}"), |segment, offset, got| {
            assert_eq!(segment, seg.as_path());
            assert_eq!(offset, off);
            assert_eq!(got, Lsn(lsn));
        });
    }
}
