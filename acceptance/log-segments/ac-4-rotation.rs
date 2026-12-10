// AC-4: with the default 64 MiB segment size, appending 70 batches of ~1 MiB writes exactly two
// segment files: the first starts at LSN 1 and is at most 67,108,864 bytes (and nearly full), the
// second is named after the LSN of its first record, and reading both in name order returns every
// batch with LSNs 1..70.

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

use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{read_segment, LogWriter, SEGMENT_BYTES};

const BATCHES: u64 = 70;
const PAYLOAD: usize = 1 << 20;

fn batch(i: u64) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts.push(Row::new(vec![Value::Int(i as i64), Value::Bytes(vec![(i % 251) as u8; PAYLOAD])]));
    b
}

#[test]
fn appends_past_64_mib_start_a_second_segment_named_after_its_first_lsn() {
    assert_eq!(SEGMENT_BYTES, 67_108_864, "SEGMENT_BYTES is 64 MiB");
    let dir = TempDir::new("ac4");
    let mut log = LogWriter::create(&dir.0, SEGMENT_BYTES).expect("create log");
    for i in 1..=BATCHES {
        assert_eq!(log.append(&batch(i)).expect("append"), Lsn(i));
    }
    drop(log);

    let mut names: Vec<String> = fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names.len(), 2, "exactly two segment files, got {names:?}");
    for n in &names {
        assert!(
            n.len() == 24 && n.ends_with(".log") && n[..20].bytes().all(|c| c.is_ascii_digit()),
            "segment names are <20-digit LSN>.log, got {n}"
        );
    }
    assert_eq!(names[0], "00000000000000000001.log");

    let first_size = fs::metadata(dir.0.join(&names[0])).unwrap().len();
    assert!(first_size <= SEGMENT_BYTES, "first segment {first_size} bytes exceeds 64 MiB");
    assert!(
        first_size > SEGMENT_BYTES - 2 * PAYLOAD as u64,
        "first segment ({first_size} bytes) rotated too early: it should be nearly full"
    );

    let first = read_segment(&dir.0.join(&names[0])).expect("read first segment");
    let second = read_segment(&dir.0.join(&names[1])).expect("read second segment");
    let last_in_first = first.last().expect("first segment has records").lsn;
    assert_eq!(names[1], format!("{:020}.log", last_in_first.0 + 1), "second segment is named after its first LSN");
    assert_eq!(second.first().expect("second segment has records").lsn, Lsn(last_in_first.0 + 1));

    let all: Vec<ChangeBatch> = first.into_iter().chain(second).collect();
    assert_eq!(all.len() as u64, BATCHES, "every appended batch is read back");
    for (i, b) in all.iter().enumerate() {
        let n = i as u64 + 1;
        assert_eq!(b.lsn, Lsn(n), "LSNs are contiguous 1..{BATCHES}");
        assert_eq!(b.inserts, batch(n).inserts, "batch {n} reads back unchanged");
    }
}
