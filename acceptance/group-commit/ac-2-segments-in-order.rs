// AC-2: with 64 KiB segments and SyncMode::Fsync, 64 writers × 50 single-row commits → close() is
// Ok; at least 2 `<20-digit LSN>.log` files, each named after its first record's LSN and no bigger
// than 64 KiB; reading all segments in name order gives LSNs exactly 1..=3200, and each record
// equals the batch committed under that LSN.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{read_segment, CommitOptions, GroupCommitLog, SyncMode};

const WRITERS: u64 = 64;
const PER_WRITER: u64 = 50;
const TOTAL: u64 = WRITERS * PER_WRITER;
const SEGMENT: u64 = 64 * 1024;

/// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        TempDir(std::env::temp_dir().join(format!("facet-gc-{tag}-{}-{nanos}", std::process::id())))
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

fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    n.sort();
    n
}

#[test]
fn concurrent_commits_across_segments_are_written_once_in_lsn_order() {
    let dir = TempDir::new("ac2");
    let options = CommitOptions { sync: SyncMode::Fsync, segment_bytes: SEGMENT, ..Default::default() };
    let log = GroupCommitLog::open(&dir.0, options).expect("open");

    let committed: BTreeMap<u64, ChangeBatch> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..WRITERS)
            .map(|w| {
                let log = &log;
                s.spawn(move || {
                    (0..PER_WRITER)
                        .map(|i| {
                            let batch = order(w * 1_000 + i);
                            let lsn = log.commit(&batch).expect("commit");
                            (lsn.0, batch)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("writer thread")).collect()
    });
    assert_eq!(committed.len() as u64, TOTAL, "every commit got a distinct LSN");
    log.close().expect("close");

    let files = names(&dir.0);
    assert!(files.len() >= 2, "3,200 records in 64 KiB segments must rotate: {files:?}");
    let mut next = 1u64;
    for name in &files {
        assert!(
            name.len() == 24 && name.ends_with(".log") && name[..20].bytes().all(|c| c.is_ascii_digit()),
            "segment names are <20-digit LSN>.log, got {name}"
        );
        assert_eq!(name, &format!("{next:020}.log"), "each segment is named after its first LSN");
        let path = dir.0.join(name);
        assert!(fs::metadata(&path).unwrap().len() <= SEGMENT, "{name} is bigger than 64 KiB");
        for batch in read_segment(&path).expect("segment decodes") {
            assert_eq!(batch.lsn, Lsn(next), "LSNs are contiguous across segments");
            let expected = committed.get(&next).expect("an LSN that was acknowledged");
            assert_eq!(batch.inserts, expected.inserts, "record {next} is the batch committed under it");
            assert!(batch.updates.is_empty() && batch.deletes.is_empty());
            next += 1;
        }
    }
    assert_eq!(next - 1, TOTAL, "exactly 3,200 records, each once");
}
