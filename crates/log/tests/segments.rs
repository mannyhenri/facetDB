//! facet-log behaviour beyond the locked acceptance tests: CRC32C test vectors, bitwise float
//! round trips, malformed records and payloads, rotation edge cases and LogWriter::create rules.
//!
//! Malformed payloads are written by hand into a segment file (valid header and CRC, bad payload)
//! following the documented format: u32 insert count, rows, u32 update count, rows, u32 delete
//! count, values; a row is a u32 value count then values; a value is a tag byte (0 Int, 1 Float,
//! 2 Str, 3 Bytes, 4 Vector, 5 Null) plus its data. All integers little-endian.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{crc32c, read_segment, LogError, LogWriter, SEGMENT_BYTES};
use proptest::prelude::*;

/// Records the largest single allocation, so a decoder that trusts a huge length is caught even
/// where the OS overcommits memory and the allocation itself would not fail.
struct TrackLargest;
static LARGEST_ALLOC: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for TrackLargest {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LARGEST_ALLOC.fetch_max(layout.size(), Ordering::Relaxed);
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        LARGEST_ALLOC.fetch_max(layout.size(), Ordering::Relaxed);
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LARGEST_ALLOC.fetch_max(new_size, Ordering::Relaxed);
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}
#[global_allocator]
static ALLOCATOR: TrackLargest = TrackLargest;

/// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        TempDir(std::env::temp_dir().join(format!(
            "facet-log-unit-{tag}-{}-{nanos}",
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

/// Sorted file names in `dir`.
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn seg(lsn: u64) -> String {
    format!("{lsn:020}.log")
}

/// One record: [len u32][crc32c(lsn ++ payload) u32][lsn u64][payload].
fn record(lsn: u64, payload: &[u8]) -> Vec<u8> {
    let mut crc_input = lsn.to_le_bytes().to_vec();
    crc_input.extend_from_slice(payload);
    let mut out = (payload.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&crc32c(&crc_input).to_le_bytes());
    out.extend_from_slice(&lsn.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Writes `bytes` as a segment file in a fresh dir and reads it back.
fn read_bytes(tag: &str, bytes: &[u8]) -> Result<Vec<ChangeBatch>, LogError> {
    let dir = TempDir::new(tag);
    fs::create_dir_all(dir.path()).unwrap();
    let path = dir.path().join(seg(1));
    fs::write(&path, bytes).unwrap();
    read_segment(&path)
}

fn one_row_batch(values: Vec<Value>) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts.push(Row::new(values));
    b
}

fn round_trip(tag: &str, batch: &ChangeBatch) -> ChangeBatch {
    let dir = TempDir::new(tag);
    let mut log = LogWriter::create(dir.path(), SEGMENT_BYTES).expect("create");
    assert_eq!(log.append(batch).expect("append"), Lsn(1));
    drop(log);
    let mut read = read_segment(&dir.path().join(seg(1))).expect("read_segment");
    assert_eq!(read.len(), 1);
    read.remove(0)
}

// --- CRC32C ------------------------------------------------------------------------------------

#[test]
fn crc32c_matches_published_vectors_and_is_not_crc32() {
    assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    assert_ne!(
        crc32c(b"123456789"),
        0xCBF4_3926,
        "that is plain CRC32 (IEEE), not CRC32C"
    );
    assert_eq!(crc32c(b""), 0);
    // RFC 3720 (iSCSI) appendix B.4 test vectors.
    assert_eq!(crc32c(&[0u8; 32]), 0x8A91_36AA);
    assert_eq!(crc32c(&[0xFFu8; 32]), 0x62A8_AB43);
    let ascending: Vec<u8> = (0u8..32).collect();
    assert_eq!(crc32c(&ascending), 0x46DD_794E);
}

// --- payload round trips ------------------------------------------------------------------------

#[test]
fn every_value_kind_round_trips_including_empty_and_unicode() {
    let values = vec![
        Value::Int(0),
        Value::Int(i64::MIN),
        Value::Int(i64::MAX),
        Value::Float(1.5),
        Value::Str(String::new()),
        Value::Str("ünïcødé ✓ 漢字".into()),
        Value::Bytes(Vec::new()),
        Value::Bytes((0..=255).collect()),
        Value::Vector(Vec::new()),
        Value::Vector(vec![1.0, -2.5, 3.25]),
        Value::Null,
    ];
    let mut batch = one_row_batch(values.clone());
    batch
        .updates
        .push(Row::new(vec![Value::Str("k".into()), Value::Null]));
    batch.updates.push(Row::new(Vec::new()));
    batch.deletes = values;
    let read = round_trip("kinds", &batch);
    let mut expected = batch;
    expected.lsn = Lsn(1);
    assert_eq!(read, expected);
}

#[test]
fn floats_round_trip_bit_for_bit() {
    let f64s = [
        f64::from_bits(0x7FF8_0000_0000_0001), // NaN with a payload
        f64::from_bits(0xFFF0_0000_0000_0002), // negative signalling-pattern NaN
        -0.0,
        0.0,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MIN_POSITIVE / 2.0, // subnormal
    ];
    let f32s = vec![
        f32::from_bits(0x7FC0_0001),
        -0.0f32,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MIN_POSITIVE / 2.0,
    ];
    let mut values: Vec<Value> = f64s.iter().map(|&x| Value::Float(x)).collect();
    values.push(Value::Vector(f32s.clone()));
    let read = round_trip("floats", &one_row_batch(values));
    let row = &read.inserts[0].0;
    for (i, &x) in f64s.iter().enumerate() {
        match &row[i] {
            Value::Float(y) => assert_eq!(y.to_bits(), x.to_bits(), "f64 #{i} changed bits"),
            other => panic!("expected Float, got {other:?}"),
        }
    }
    match &row[f64s.len()] {
        Value::Vector(v) => {
            let got: Vec<u32> = v.iter().map(|x| x.to_bits()).collect();
            let want: Vec<u32> = f32s.iter().map(|x| x.to_bits()).collect();
            assert_eq!(got, want, "f32 bits changed");
        }
        other => panic!("expected Vector, got {other:?}"),
    }
}

fn value_strategy() -> impl Strategy<Value = Value> {
    prop_oneof![
        any::<i64>().prop_map(Value::Int),
        (-1e12f64..1e12).prop_map(Value::Float),
        ".{0,12}".prop_map(Value::Str),
        proptest::collection::vec(any::<u8>(), 0..16).prop_map(Value::Bytes),
        proptest::collection::vec(-1e6f32..1e6, 0..8).prop_map(Value::Vector),
        Just(Value::Null),
    ]
}

fn rows_strategy() -> impl Strategy<Value = Vec<Row>> {
    proptest::collection::vec(
        proptest::collection::vec(value_strategy(), 0..6).prop_map(Row::new),
        0..6,
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn random_batches_round_trip(
        inserts in rows_strategy(),
        updates in rows_strategy(),
        deletes in proptest::collection::vec(value_strategy(), 0..6),
    ) {
        let batch = ChangeBatch { lsn: Lsn(7), inserts, updates, deletes };
        let read = round_trip("prop", &batch);
        let mut expected = batch;
        expected.lsn = Lsn(1);
        prop_assert_eq!(read, expected);
    }
}

// --- malformed payloads: Err, never a panic, no huge allocation ---------------------------------

fn u32le(n: u32) -> Vec<u8> {
    n.to_le_bytes().to_vec()
}

/// A payload with one insert row holding the given encoded values, then empty updates/deletes.
fn payload_one_row(encoded_values: &[u8], value_count: u32) -> Vec<u8> {
    let mut p = u32le(1);
    p.extend(u32le(value_count));
    p.extend_from_slice(encoded_values);
    p.extend(u32le(0));
    p.extend(u32le(0));
    p
}

fn assert_bad_payload(tag: &str, payload: &[u8]) {
    match read_bytes(tag, &record(1, payload)) {
        Err(LogError::BadPayload { offset, lsn, .. }) => {
            assert_eq!(offset, 0, "{tag}: the bad record starts at byte 0");
            assert_eq!(lsn, Lsn(1), "{tag}: the header's LSN is reported");
        }
        other => panic!("{tag}: expected LogError::BadPayload, got {other:?}"),
    }
}

#[test]
fn a_well_formed_hand_built_payload_decodes() {
    // Guards the hand-built format used below: Int 5, Str "ab", Null.
    let mut values = vec![0u8];
    values.extend(5i64.to_le_bytes());
    values.push(2);
    values.extend(u32le(2));
    values.extend(b"ab");
    values.push(5);
    let read =
        read_bytes("good", &record(1, &payload_one_row(&values, 3))).expect("well-formed payload");
    assert_eq!(
        read,
        vec![{
            let mut b = one_row_batch(vec![Value::Int(5), Value::Str("ab".into()), Value::Null]);
            b.lsn = Lsn(1);
            b
        }]
    );
}

#[test]
fn malformed_payloads_are_bad_payload_errors() {
    assert_bad_payload("unknown-tag", &payload_one_row(&[0xFF], 1));
    assert_bad_payload("truncated-int", &payload_one_row(&[0, 1, 2, 3], 1));
    let mut str_past_end = vec![2u8];
    str_past_end.extend(u32le(10));
    str_past_end.extend(b"abc");
    assert_bad_payload("str-past-end", &payload_one_row(&str_past_end, 1));
    let mut bad_utf8 = vec![2u8];
    bad_utf8.extend(u32le(2));
    bad_utf8.extend([0xC3, 0x28]);
    assert_bad_payload("invalid-utf8", &payload_one_row(&bad_utf8, 1));
    let mut vector_past_end = vec![4u8];
    vector_past_end.extend(u32le(3));
    vector_past_end.extend(1.0f32.to_le_bytes());
    assert_bad_payload("vector-past-end", &payload_one_row(&vector_past_end, 1));
    // Trailing bytes after the deletes are not a valid payload.
    let mut trailing = payload_one_row(&[5], 1);
    trailing.push(0);
    assert_bad_payload("trailing-bytes", &trailing);
    // A payload too short for the counts.
    assert_bad_payload("short-counts", &[1, 0]);
}

#[test]
fn huge_lengths_and_counts_fail_without_allocating_them() {
    // Each claims ~4 billion items in a few bytes; a decoder must not allocate for them. Other
    // tests in this binary allocate well under 1 MiB at a time, so 64 MiB is a safe ceiling.
    LARGEST_ALLOC.store(0, Ordering::Relaxed);
    let mut huge_rows = u32le(u32::MAX);
    huge_rows.extend(u32le(0));
    assert_bad_payload("huge-row-count", &huge_rows);
    assert_bad_payload("huge-value-count", &payload_one_row(&[], u32::MAX));
    let mut huge_str = vec![2u8];
    huge_str.extend(u32le(u32::MAX));
    assert_bad_payload("huge-str", &payload_one_row(&huge_str, 1));
    let mut huge_bytes = vec![3u8];
    huge_bytes.extend(u32le(u32::MAX));
    assert_bad_payload("huge-bytes", &payload_one_row(&huge_bytes, 1));
    let mut huge_dim = vec![4u8];
    huge_dim.extend(u32le(u32::MAX));
    assert_bad_payload("huge-vector", &payload_one_row(&huge_dim, 1));
    let largest = LARGEST_ALLOC.load(Ordering::Relaxed);
    assert!(
        largest < 64 << 20,
        "a decoder trusted a huge length: allocated {largest} bytes at once"
    );
}

// --- record-level errors name the offset --------------------------------------------------------

#[test]
fn a_checksum_mismatch_names_the_record_offset_and_lsn() {
    let empty = {
        let mut p = u32le(0);
        p.extend(u32le(0));
        p.extend(u32le(0));
        p
    };
    let first = record(1, &empty);
    let mut second = record(2, &empty);
    second[4] ^= 0x01; // corrupt the stored CRC
    let mut file = first.clone();
    file.extend(&second);
    match read_bytes("crc-offset", &file) {
        Err(LogError::ChecksumMismatch { offset, lsn }) => {
            assert_eq!(offset, first.len() as u64);
            assert_eq!(lsn, Lsn(2));
        }
        other => panic!("expected ChecksumMismatch, got {other:?}"),
    }
}

#[test]
fn truncated_headers_and_bodies_name_the_record_offset() {
    let empty = [0u8; 12]; // three zero counts
    let first = record(1, &empty);
    // A partial header after a good record.
    let mut file = first.clone();
    file.extend_from_slice(&record(2, &empty)[..9]);
    match read_bytes("short-header", &file) {
        Err(LogError::TruncatedRecord { offset }) => assert_eq!(offset, first.len() as u64),
        other => panic!("expected TruncatedRecord, got {other:?}"),
    }
    // A header whose len runs past the end of the file (and is huge).
    let mut huge = first.clone();
    let mut bad = record(2, &empty);
    bad[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
    huge.extend(&bad);
    match read_bytes("huge-len", &huge) {
        Err(LogError::TruncatedRecord { offset }) => assert_eq!(offset, first.len() as u64),
        other => panic!("expected TruncatedRecord, got {other:?}"),
    }
}

#[test]
fn an_empty_segment_reads_as_no_batches() {
    assert_eq!(
        read_bytes("empty-file", &[]).expect("empty segment"),
        Vec::new()
    );
}

#[test]
fn error_messages_name_what_went_wrong_and_where() {
    let empty = [0u8; 12];
    let mut file = record(1, &empty);
    file[4] ^= 0x01;
    let err = read_bytes("display", &file).expect_err("corrupt");
    let text = err.to_string().to_lowercase();
    assert!(text.contains("checksum"), "{text}");
    assert!(text.contains('0'), "the message names the offset: {text}");
    let as_error: &dyn std::error::Error = &err;
    assert!(!as_error.to_string().is_empty());
    let truncated = read_bytes("display-trunc", &record(1, &empty)[..20]).expect_err("truncated");
    assert!(truncated.to_string().to_lowercase().contains("truncated"));
}

// --- writer: LSNs, rotation, create -------------------------------------------------------------

#[test]
fn lsns_continue_across_rotation_and_records_never_span_segments() {
    let dir = TempDir::new("rotate-small");
    let mut log = LogWriter::create(dir.path(), 4096).expect("create");
    let mut appended = Vec::new();
    for i in 0..40u8 {
        let b = one_row_batch(vec![Value::Int(i.into()), Value::Bytes(vec![i; 300])]);
        assert_eq!(log.append(&b).expect("append"), Lsn(u64::from(i) + 1));
        appended.push(b);
    }
    // An empty batch also gets the next LSN.
    assert_eq!(
        log.append(&ChangeBatch::new(Lsn(0))).expect("append empty"),
        Lsn(41)
    );
    drop(log);

    let names = files(dir.path());
    assert!(
        names.len() >= 3,
        "40 x ~330-byte records in 4 KiB segments rotate several times: {names:?}"
    );
    let mut next = 1u64;
    for name in &names {
        let path = dir.path().join(name);
        assert!(
            fs::metadata(&path).unwrap().len() <= 4096,
            "{name} exceeds the segment size"
        );
        assert_eq!(
            name,
            &seg(next),
            "each segment is named after its first LSN"
        );
        let batches = read_segment(&path).expect("each segment decodes on its own");
        for b in &batches {
            assert_eq!(b.lsn, Lsn(next), "LSNs are contiguous across segments");
            if next <= 40 {
                assert_eq!(b.inserts, appended[next as usize - 1].inserts);
            } else {
                assert_eq!(b, &ChangeBatch::new(Lsn(41)));
            }
            next += 1;
        }
    }
    assert_eq!(next, 42, "every record is read back exactly once");
}

#[test]
fn a_record_larger_than_the_segment_size_gets_its_own_segment() {
    let dir = TempDir::new("oversize");
    let mut log = LogWriter::create(dir.path(), 1024).expect("create");
    let small = one_row_batch(vec![Value::Int(1)]);
    let big = one_row_batch(vec![Value::Bytes(vec![7; 5000])]);
    assert_eq!(log.append(&small).unwrap(), Lsn(1));
    assert_eq!(log.append(&big).unwrap(), Lsn(2));
    assert_eq!(log.append(&small).unwrap(), Lsn(3));
    drop(log);
    assert_eq!(files(dir.path()), vec![seg(1), seg(2), seg(3)]);
    assert!(fs::metadata(dir.path().join(seg(2))).unwrap().len() > 5000);
    let only = read_segment(&dir.path().join(seg(2))).unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].lsn, Lsn(2));
    assert_eq!(only[0].inserts, big.inserts);
}

#[test]
fn a_first_oversize_record_does_not_leave_an_empty_segment() {
    let dir = TempDir::new("oversize-first");
    let mut log = LogWriter::create(dir.path(), 64).expect("create");
    log.append(&one_row_batch(vec![Value::Bytes(vec![1; 500])]))
        .unwrap();
    log.append(&one_row_batch(vec![Value::Int(2)])).unwrap();
    drop(log);
    assert_eq!(files(dir.path()), vec![seg(1), seg(2)]);
}

#[test]
fn create_makes_missing_directories_and_refuses_existing_segments() {
    let root = TempDir::new("create");
    let nested = root.path().join("a").join("b");
    let mut log = LogWriter::create(&nested, SEGMENT_BYTES).expect("missing dirs are created");
    log.append(&ChangeBatch::new(Lsn(0))).unwrap();
    drop(log);
    match LogWriter::create(&nested, SEGMENT_BYTES) {
        Err(LogError::DirectoryNotEmpty(path)) => assert_eq!(path, nested),
        Err(other) => panic!("expected DirectoryNotEmpty, got {other:?}"),
        Ok(_) => panic!("create must refuse a directory that holds segment files"),
    }
    // Other files do not count as segments.
    let other = root.path().join("other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("notes.txt"), "hi").unwrap();
    LogWriter::create(&other, SEGMENT_BYTES).expect("a directory without .log files is fine");
}

#[test]
fn nothing_is_written_until_the_first_append() {
    let dir = TempDir::new("lazy");
    let _log = LogWriter::create(dir.path(), SEGMENT_BYTES).expect("create");
    assert_eq!(
        files(dir.path()),
        Vec::<String>::new(),
        "no empty segment file before any record"
    );
}
