// AC-3: a flipped bit in record 2's payload makes read_segment return a checksum error, a file cut
// 5 bytes short makes it return a truncated-record error, neither panics, and the intact file reads
// back as the 3 batches.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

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
use std::panic::catch_unwind;
use std::path::Path;

use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{read_segment, LogWriter, SEGMENT_BYTES};

fn batch(i: i64) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts.push(Row::new(vec![
        Value::Int(i),
        Value::Str(format!("row {i} with some text")),
        Value::Bytes(vec![i as u8; 32]),
    ]));
    b
}

/// read_segment's result; a panic fails the test with a clear message.
fn read_no_panic(path: &Path, what: &str) -> Result<Vec<ChangeBatch>, String> {
    let owned = path.to_path_buf();
    match catch_unwind(move || read_segment(&owned).map_err(|e| format!("{e:?} / {e}"))) {
        Ok(r) => r,
        Err(_) => panic!("read_segment panicked on {what}; it must return an error"),
    }
}

#[test]
fn corruption_and_truncation_are_errors_not_wrong_data() {
    let dir = TempDir::new("ac3");
    let mut log = LogWriter::create(&dir.0, SEGMENT_BYTES).expect("create log");
    for i in 1..=3 {
        log.append(&batch(i)).expect("append");
    }
    drop(log);
    let path = dir.0.join("00000000000000000001.log");
    let good = fs::read(&path).unwrap();

    // Intact file: the three batches.
    let read = read_no_panic(&path, "the intact file").expect("intact segment must read");
    let lsns: Vec<Lsn> = read.iter().map(|b| b.lsn).collect();
    assert_eq!(lsns, vec![Lsn(1), Lsn(2), Lsn(3)]);
    assert_eq!(read[1].inserts, batch(2).inserts);

    // Locate record 2's payload from the headers.
    let len1 = u32::from_le_bytes(good[0..4].try_into().unwrap()) as usize;
    let rec2 = 16 + len1;
    let len2 = u32::from_le_bytes(good[rec2..rec2 + 4].try_into().unwrap()) as usize;
    assert!(len2 > 0);
    let flip_at = rec2 + 16 + len2 / 2;

    let mut corrupt = good.clone();
    corrupt[flip_at] ^= 0x04;
    fs::write(&path, &corrupt).unwrap();
    let err = read_no_panic(&path, "a flipped payload bit").expect_err("a flipped bit must be an error");
    let lower = err.to_lowercase();
    assert!(lower.contains("checksum") || lower.contains("crc"), "expected a checksum error, got: {err}");

    // Restore the bit, cut the last 5 bytes.
    fs::write(&path, &good[..good.len() - 5]).unwrap();
    let err = read_no_panic(&path, "a truncated file").expect_err("a truncated record must be an error");
    assert!(err.to_lowercase().contains("truncat"), "expected a truncated-record error, got: {err}");

    // And the restored, complete file reads again.
    fs::write(&path, &good).unwrap();
    assert_eq!(read_no_panic(&path, "the restored file").expect("restored").len(), 3);
}
