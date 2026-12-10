//! Multi-table commit records in a real log: written as one record by append_commit, read back by
//! read_records_from in LSN order among batch records, refused by the batch-only readers, and
//! treated by recovery like any other record.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_core::{ChangeBatch, Commit, Lsn, Row, TableId, Value};
use facet_log::{inspect, read_segment, CommitOptions, GroupCommitLog, LogError, Record, SyncMode};

/// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        TempDir(std::env::temp_dir().join(format!(
            "facet-commit-records-{tag}-{}-{nanos}",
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

fn fsync() -> CommitOptions {
    CommitOptions {
        sync: SyncMode::Fsync,
        ..Default::default()
    }
}

fn batch(k: i64) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts
        .push(Row::new(vec![Value::Int(k), Value::Int(k * 10)]));
    b
}

fn commit(k: i64) -> Commit {
    let mut deletes = ChangeBatch::new(Lsn(0));
    deletes.deletes.push(Value::Int(k));
    Commit {
        lsn: Lsn(0),
        tables: vec![(TableId(1), batch(k)), (TableId(0), deletes)],
    }
}

/// `record` as read back at `lsn`: every batch takes the LSN.
fn at(lsn: u64, record: Record) -> Record {
    match record {
        Record::Batch(mut b) => {
            b.lsn = Lsn(lsn);
            Record::Batch(b)
        }
        Record::Commit(mut c) => {
            c.lsn = Lsn(lsn);
            for (_, b) in &mut c.tables {
                b.lsn = Lsn(lsn);
            }
            Record::Commit(c)
        }
    }
}

/// Batch @1, commit @2, batch @3, commit @4.
fn expected() -> Vec<Record> {
    vec![
        at(1, Record::Batch(batch(1))),
        at(2, Record::Commit(commit(2))),
        at(3, Record::Batch(batch(3))),
        at(4, Record::Commit(commit(4))),
    ]
}

fn write_mixed(dir: &Path) {
    let log = GroupCommitLog::open(dir, fsync()).unwrap();
    assert_eq!(log.append(&batch(1)).unwrap(), Lsn(1));
    assert_eq!(log.append_commit(&commit(2)).unwrap(), Lsn(2));
    assert_eq!(
        log.last_durable(),
        Lsn(2),
        "append_commit returns once the record is durable"
    );
    assert_eq!(log.commit(&batch(3)).unwrap(), Lsn(3));
    assert_eq!(log.append_commit(&commit(4)).unwrap(), Lsn(4));
    log.close().unwrap();
}

fn records(log: &GroupCommitLog, from: u64) -> Vec<Record> {
    log.read_records_from(Lsn(from))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn segment(dir: &Path) -> PathBuf {
    dir.join("00000000000000000001.log")
}

#[test]
fn commits_and_batches_share_one_lsn_sequence_and_read_back_in_order() {
    let dir = TempDir::new("mixed");
    write_mixed(dir.path());
    let log = GroupCommitLog::open(dir.path(), fsync()).unwrap();
    assert_eq!(log.last_durable(), Lsn(4));
    assert_eq!(records(&log, 0), expected());
    assert_eq!(records(&log, 2), expected()[1..].to_vec());
    assert_eq!(records(&log, 4), expected()[3..].to_vec());
    assert_eq!(
        fs::read_dir(dir.path()).unwrap().count(),
        1,
        "one segment, one record per call"
    );
}

#[test]
fn the_batch_readers_refuse_a_commit_record_instead_of_misreading_it() {
    let dir = TempDir::new("batch-only");
    write_mixed(dir.path());
    let log = GroupCommitLog::open(dir.path(), fsync()).unwrap();
    let mut read = log.read_from(Lsn(1)).unwrap();
    let Record::Batch(first) = expected()[0].clone() else {
        unreachable!()
    };
    assert_eq!(read.next().unwrap().unwrap(), first);
    assert!(
        matches!(read.next(), Some(Err(LogError::BadPayload { lsn, .. })) if lsn == Lsn(2)),
        "read_from on a commit record"
    );
    assert!(read.next().is_none(), "the read ends after its error");
    assert!(
        matches!(read_segment(&segment(dir.path())), Err(LogError::BadPayload { offset, lsn, .. }) if lsn == Lsn(2) && offset > 0),
        "read_segment on a commit record"
    );
}

#[test]
fn recovery_keeps_commit_records_and_cuts_a_torn_one() {
    let dir = TempDir::new("recover");
    write_mixed(dir.path());
    let report = inspect(dir.path()).unwrap();
    assert_eq!(report.last_lsn, Lsn(4));
    assert_eq!(report.torn_tail, None, "a commit record is a valid record");

    // Tear the last record, a commit: recovery cuts it and keeps the three before it.
    let path = segment(dir.path());
    let len = fs::metadata(&path).unwrap().len();
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(len - 3).unwrap();
    drop(file);
    let report = inspect(dir.path()).unwrap();
    assert_eq!(report.last_lsn, Lsn(3));
    assert!(report.torn_tail.is_some());
    let log = GroupCommitLog::open(dir.path(), fsync()).unwrap();
    assert_eq!(records(&log, 1), expected()[..3].to_vec());
    assert_eq!(
        log.append_commit(&commit(4)).unwrap(),
        Lsn(4),
        "appends resume after the cut"
    );
    assert_eq!(records(&log, 1), expected());
}
