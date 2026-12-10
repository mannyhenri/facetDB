// AC-1: appending one batch to a new log writes one record [len u32 | crc32c u32 | lsn u64] + payload
// (little-endian) to `00000000000000000001.log`; the CRC32C over lsn+payload is checked against an
// independent bitwise implementation, and facet_log::crc32c matches the standard check value.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{crc32c, LogWriter, SEGMENT_BYTES};

/// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        TempDir(std::env::temp_dir().join(format!("facet-log-{tag}-{}-{nanos}", std::process::id())))
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Reference CRC32C (Castagnoli, reflected polynomial 0x82F63B78), bit by bit.
fn reference_crc32c(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0x82F6_3B78 } else { crc >> 1 };
        }
    }
    !crc
}

fn u32_le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b.try_into().unwrap())
}

#[test]
fn crc32c_matches_the_standard_check_value() {
    assert_eq!(reference_crc32c(b"123456789"), 0xE306_9283, "reference implementation sanity");
    assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    assert_eq!(crc32c(b""), 0);
    let data: Vec<u8> = (0..10_000u32).map(|i| (i * 31 % 251) as u8).collect();
    assert_eq!(crc32c(&data), reference_crc32c(&data));
}

#[test]
fn one_append_writes_one_record_of_len_crc_lsn_payload() {
    let dir = TempDir::new("ac1");
    let mut batch = ChangeBatch::new(Lsn(0));
    batch.inserts.push(Row::new(vec![
        Value::Int(-42),
        Value::Float(2.5),
        Value::Str("héllo".to_string()),
        Value::Bytes(vec![0, 1, 2, 255]),
        Value::Vector(vec![0.5, -1.25, 3.0]),
        Value::Null,
    ]));
    batch.inserts.push(Row::new(vec![Value::Int(7), Value::Str(String::new())]));
    batch.updates.push(Row::new(vec![Value::Int(-42), Value::Float(-0.75), Value::Null]));
    batch.deletes.push(Value::Int(9));

    let mut log = LogWriter::create(&dir.0, SEGMENT_BYTES).expect("create log");
    let lsn = log.append(&batch).expect("append");
    assert_eq!(lsn, Lsn(1), "the first record gets LSN 1");
    drop(log);

    let mut names: Vec<String> = fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, vec!["00000000000000000001.log".to_string()], "exactly one segment file");

    let bytes = fs::read(dir.0.join("00000000000000000001.log")).unwrap();
    assert!(bytes.len() > 16, "a record is a 16-byte header plus a payload, got {} bytes", bytes.len());
    let len = u32_le(&bytes[0..4]) as usize;
    assert_eq!(len, bytes.len() - 16, "len = payload length = file size - 16");
    assert!(len > 0, "a batch with changes has a non-empty payload");
    let lsn_field = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
    assert_eq!(lsn_field, 1, "the header carries LSN 1");
    let crc_field = u32_le(&bytes[4..8]);
    assert_eq!(crc_field, reference_crc32c(&bytes[8..]), "crc = CRC32C over the LSN bytes and the payload");
}
