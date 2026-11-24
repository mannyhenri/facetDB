//! Recovery beyond the locked acceptance tests: inspect's scan over every edge (fresh and clean
//! logs, each kind of torn tail, an empty newest segment, each kind of refusal, power-cut holes,
//! junk files, a garbage length), always leaving every byte unchanged.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{
    crc32c, inspect, CommitOptions, GroupCommitLog, LogError, RecoveryReport, SyncMode,
};

/// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        TempDir(std::env::temp_dir().join(format!(
            "facet-recovery-{tag}-{}-{nanos}",
            std::process::id()
        )))
    }
    fn path(&self) -> &Path {
        &self.0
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
        Value::Int(7),
        Value::Int(3),
        Value::Int(1),
        Value::Float(9.99),
        Value::Str("paid".into()),
    ]));
    b
}

/// Writes LSNs 1..=n with `segment_bytes`-sized segments and closes the log.
fn write_log(dir: &Path, n: u64, segment_bytes: u64) {
    let log = GroupCommitLog::open(
        dir,
        CommitOptions {
            sync: SyncMode::Fsync,
            segment_bytes,
            ..Default::default()
        },
    )
    .unwrap();
    for i in 1..=n {
        assert_eq!(log.append(&order(i)).unwrap(), Lsn(i));
    }
    log.close().unwrap();
}

fn seg_path(dir: &Path, first: u64) -> PathBuf {
    dir.join(format!("{first:020}.log"))
}

/// First LSNs of the segment files in `dir`, sorted.
fn firsts(dir: &Path) -> Vec<u64> {
    let mut v: Vec<u64> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let name = e.unwrap().file_name().into_string().unwrap();
            let stem = name.strip_suffix(".log")?;
            (stem.len() == 20).then(|| stem.parse().unwrap())
        })
        .collect();
    v.sort_unstable();
    v
}

/// (offset, total length, lsn) of every record in an intact segment.
fn records(path: &Path) -> Vec<(u64, u64, u64)> {
    let bytes = fs::read(path).unwrap();
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let lsn = u64::from_le_bytes(bytes[at + 8..at + 16].try_into().unwrap());
        out.push((at as u64, 16 + len as u64, lsn));
        at += 16 + len;
    }
    out
}

fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().into_string().unwrap(),
                fs::read(e.path()).unwrap(),
            )
        })
        .collect()
}

/// inspect, asserting it changed nothing on disk.
fn inspect_unchanged(dir: &Path) -> Result<RecoveryReport, LogError> {
    let before = snapshot(dir);
    let result = inspect(dir);
    assert!(snapshot(dir) == before, "inspect changed the directory");
    result
}

fn edit(path: &Path, f: impl FnOnce(&mut Vec<u8>)) {
    let mut bytes = fs::read(path).unwrap();
    f(&mut bytes);
    fs::write(path, bytes).unwrap();
}

/// Rewrites the record at `off` (total length `len`) with `lsn` and a payload transformed by
/// `payload`, then a correct checksum.
fn rewrite(path: &Path, off: u64, len: u64, lsn: u64, payload: impl FnOnce(&mut [u8])) {
    edit(path, |b| {
        let (s, e) = (off as usize, (off + len) as usize);
        b[s + 8..s + 16].copy_from_slice(&lsn.to_le_bytes());
        payload(&mut b[s + 16..e]);
        let crc = crc32c(&b[s + 8..e]);
        b[s + 4..s + 8].copy_from_slice(&crc.to_le_bytes());
    });
}

fn expect_corrupt(dir: &Path, segment: &Path, offset: u64, lsn: u64) {
    match inspect_unchanged(dir) {
        Err(LogError::CorruptLog {
            segment: s,
            offset: o,
            lsn: l,
        }) => {
            assert_eq!((s.as_path(), o, l), (segment, offset, Lsn(lsn)));
        }
        other => panic!(
            "expected CorruptLog at {} @{offset} (LSN {lsn}), got {other:?}",
            segment.display()
        ),
    }
}

// --- clean logs ----------------------------------------------------------------------------------

#[test]
fn a_missing_or_empty_directory_has_nothing_to_recover() {
    let dir = TempDir::new("missing");
    let r = inspect(dir.path()).unwrap();
    assert_eq!((r.last_lsn, r.segments, r.torn_tail), (Lsn(0), 0, None));
    fs::create_dir_all(dir.path()).unwrap();
    fs::write(dir.path().join("notes.txt"), b"not a segment").unwrap();
    fs::write(dir.path().join("12.log"), b"short name: not a segment").unwrap();
    let r = inspect_unchanged(dir.path()).unwrap();
    assert_eq!((r.last_lsn, r.segments, r.torn_tail), (Lsn(0), 0, None));
}

#[test]
fn a_clean_log_reports_its_last_lsn_and_segments_and_nothing_to_cut() {
    let dir = TempDir::new("clean");
    write_log(dir.path(), 120, 1024);
    fs::write(dir.path().join("notes.txt"), b"ignored").unwrap();
    let r = inspect_unchanged(dir.path()).unwrap();
    assert_eq!(r.last_lsn, Lsn(120));
    assert_eq!(r.segments, firsts(dir.path()).len());
    assert!(r.segments >= 3);
    assert_eq!(r.torn_tail, None);
}

// --- torn tails in the newest segment ------------------------------------------------------------

/// A 40-record log in one segment; returns the segment and (offset, length) of the last record.
fn one_segment(tag: &str) -> (TempDir, PathBuf, u64, u64) {
    let dir = TempDir::new(tag);
    write_log(dir.path(), 40, 1 << 20);
    let seg = seg_path(dir.path(), 1);
    let (off, len, lsn) = records(&seg)[39];
    assert_eq!(lsn, 40);
    (dir, seg, off, len)
}

fn expect_tail(dir: &Path, seg: &Path, last: u64, offset: u64, bytes_cut: u64, dropped: u64) {
    let r = inspect_unchanged(dir).unwrap();
    assert_eq!(r.last_lsn, Lsn(last));
    let t = r.torn_tail.expect("a torn tail");
    assert_eq!(
        (
            t.segment.as_path(),
            t.offset,
            t.bytes_cut,
            t.dropped_records
        ),
        (seg, offset, bytes_cut, dropped)
    );
}

#[test]
fn each_kind_of_torn_tail_is_reported_from_the_first_bad_record() {
    // a header cut short
    let (dir, seg, off, _) = one_segment("torn-header");
    fs::OpenOptions::new()
        .write(true)
        .open(&seg)
        .unwrap()
        .set_len(off + 9)
        .unwrap();
    expect_tail(dir.path(), &seg, 39, off, 9, 0);

    // a payload cut short
    let (dir, seg, off, len) = one_segment("torn-payload");
    fs::OpenOptions::new()
        .write(true)
        .open(&seg)
        .unwrap()
        .set_len(off + len - 1)
        .unwrap();
    expect_tail(dir.path(), &seg, 39, off, len - 1, 0);

    // a checksum mismatch
    let (dir, seg, off, len) = one_segment("bad-crc");
    edit(&seg, |b| b[(off + len - 1) as usize] ^= 1);
    expect_tail(dir.path(), &seg, 39, off, len, 0);

    // an LSN out of sequence (checksum valid)
    let (dir, seg, off, len) = one_segment("bad-lsn");
    rewrite(&seg, off, len, 77, |_| {});
    expect_tail(dir.path(), &seg, 39, off, len, 0);

    // a garbage length: far past the end of the file, no panic, no huge allocation
    let (dir, seg, off, len) = one_segment("bad-len");
    edit(&seg, |b| {
        b[off as usize..off as usize + 4].copy_from_slice(&u32::MAX.to_le_bytes())
    });
    expect_tail(dir.path(), &seg, 39, off, len, 0);

    // damage at offset 0: the newest segment holds no valid record
    let (dir, seg, _, _) = one_segment("at-zero");
    edit(&seg, |b| b[20] ^= 1);
    let size = fs::metadata(&seg).unwrap().len();
    let r = inspect_unchanged(dir.path()).unwrap();
    assert_eq!(r.last_lsn, Lsn(0));
    let t = r.torn_tail.unwrap();
    assert_eq!((t.offset, t.bytes_cut, t.dropped_records), (0, size, 39));
}

#[test]
fn an_empty_newest_segment_is_a_torn_tail_of_zero_bytes() {
    let dir = TempDir::new("empty-newest");
    write_log(dir.path(), 30, 1024);
    let next = 31;
    fs::write(seg_path(dir.path(), next), b"").unwrap();
    expect_tail(dir.path(), &seg_path(dir.path(), next), 30, 0, 0, 0);
}

#[test]
fn valid_looking_records_after_the_damage_are_counted() {
    let (dir, seg, _, _) = one_segment("holes");
    let (off, len, lsn) = records(&seg)[29];
    assert_eq!(lsn, 30);
    edit(&seg, |b| b[(off + len - 1) as usize] ^= 1);
    let size = fs::metadata(&seg).unwrap().len();
    expect_tail(dir.path(), &seg, 29, off, size - off, 10);
}

// --- refusals ------------------------------------------------------------------------------------

/// A 200-record log in 1 KiB segments (many files).
fn many_segments(tag: &str) -> TempDir {
    let dir = TempDir::new(tag);
    write_log(dir.path(), 200, 1024);
    assert!(firsts(dir.path()).len() >= 4);
    dir
}

#[test]
fn damage_in_an_older_segment_is_refused() {
    let dir = many_segments("older-crc");
    let f = firsts(dir.path())[1];
    let seg = seg_path(dir.path(), f);
    let (off, len, lsn) = records(&seg)[1];
    edit(&seg, |b| b[(off + len - 1) as usize] ^= 1);
    expect_corrupt(dir.path(), &seg, off, lsn);

    let dir = many_segments("older-cut");
    let f = firsts(dir.path())[1];
    let seg = seg_path(dir.path(), f);
    let (off, _, lsn) = records(&seg)[2];
    fs::OpenOptions::new()
        .write(true)
        .open(&seg)
        .unwrap()
        .set_len(off + 3)
        .unwrap();
    expect_corrupt(dir.path(), &seg, off, lsn);

    // an empty segment that is not the newest
    let dir = many_segments("older-empty");
    let f = firsts(dir.path())[1];
    let seg = seg_path(dir.path(), f);
    fs::write(&seg, b"").unwrap();
    expect_corrupt(dir.path(), &seg, 0, f);
}

#[test]
fn a_misnamed_segment_or_a_gap_is_refused() {
    let dir = many_segments("misnamed");
    let f = firsts(dir.path());
    let wrong = seg_path(dir.path(), f[2] + 1);
    fs::rename(seg_path(dir.path(), f[2]), &wrong).unwrap();
    expect_corrupt(dir.path(), &wrong, 0, f[2]);

    let dir = many_segments("gap");
    let f = firsts(dir.path());
    fs::remove_file(seg_path(dir.path(), f[1])).unwrap();
    expect_corrupt(dir.path(), &seg_path(dir.path(), f[2]), 0, f[1]);

    // a gap at the start: the first segment is missing
    let dir = many_segments("gap-start");
    let f = firsts(dir.path());
    fs::remove_file(seg_path(dir.path(), f[0])).unwrap();
    expect_corrupt(dir.path(), &seg_path(dir.path(), f[1]), 0, 1);
}

#[test]
fn an_undecodable_record_is_refused_in_any_segment() {
    for which in ["older", "newest"] {
        let dir = many_segments(&format!("undecodable-{which}"));
        let f = firsts(dir.path());
        let first = if which == "older" {
            f[1]
        } else {
            *f.last().unwrap()
        };
        let seg = seg_path(dir.path(), first);
        let (off, len, lsn) = records(&seg)[0];
        rewrite(&seg, off, len, lsn, |p| p.fill(0xff));
        expect_corrupt(dir.path(), &seg, off, lsn);
    }
}
