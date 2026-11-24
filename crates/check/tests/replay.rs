//! The replay helper: rebuilds the live rows of a log from read_from, beyond the locked AC-3 case.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use facet_check::{replay, ReplayError};
use facet_core::invariants::check_same_rows;
use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_log::{CommitOptions, GroupCommitLog, LogError, SyncMode};

/// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        TempDir(std::env::temp_dir().join(format!(
            "facet-check-replay-{tag}-{}-{nanos}",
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

fn open(dir: &TempDir, segment_bytes: u64) -> GroupCommitLog {
    let options = CommitOptions {
        sync: SyncMode::Fsync,
        segment_bytes,
        ..Default::default()
    };
    GroupCommitLog::open(dir.path(), options).unwrap()
}

/// A two-column table keyed by `key_type` in column 1 (not column 0), with an Int value.
fn schema(key_type: DataType) -> Schema {
    Schema::new(
        vec![
            Column::new("v", DataType::Int, false),
            Column::new("k", key_type, false),
        ],
        ColId(1),
    )
    .unwrap()
}

fn row(k: Value, v: i64) -> Row {
    Row::new(vec![Value::Int(v), k])
}

fn batch(inserts: Vec<Row>, updates: Vec<Row>, deletes: Vec<Value>) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts = inserts;
    b.updates = updates;
    b.deletes = deletes;
    b
}

fn int(k: i64) -> Value {
    Value::Int(k)
}

#[test]
fn later_batches_win_and_rows_come_back_sorted_by_the_key_column() {
    let dir = TempDir::new("order");
    let log = open(&dir, 1024);
    let s = schema(DataType::Int);
    log.append(&batch(
        vec![row(int(10), 1), row(int(-2), 1), row(int(3), 1)],
        vec![],
        vec![],
    ))
    .unwrap();
    log.append(&batch(vec![], vec![row(int(3), 2)], vec![]))
        .unwrap();
    log.append(&batch(vec![], vec![row(int(3), 3)], vec![int(-2)]))
        .unwrap();
    log.append(&batch(vec![], vec![], vec![int(-2), int(77)]))
        .unwrap();
    // An update of a key that does not exist sets it, like an insert.
    log.append(&batch(vec![], vec![row(int(5), 9)], vec![]))
        .unwrap();

    let got = replay(&log, &s).unwrap();
    let expected = vec![row(int(3), 3), row(int(5), 9), row(int(10), 1)];
    assert_eq!(got, expected);
    check_same_rows(&s, &got, &expected).unwrap();
    log.close().unwrap();
}

#[test]
fn within_one_batch_inserts_then_updates_then_deletes_apply() {
    let dir = TempDir::new("within");
    let log = open(&dir, 1024);
    let s = schema(DataType::Int);
    // The update beats the insert of the same key; the delete removes a key inserted in the
    // same batch.
    log.append(&batch(
        vec![row(int(1), 1), row(int(2), 1), row(int(1), 4)],
        vec![row(int(1), 7)],
        vec![int(2)],
    ))
    .unwrap();
    assert_eq!(replay(&log, &s).unwrap(), vec![row(int(1), 7)]);
    log.close().unwrap();
}

#[test]
fn string_and_bytes_keys_sort_with_cmp_values() {
    let dir = TempDir::new("keys");
    let log = open(&dir, 1024);
    let str_key = |k: &str| Value::Str(k.into());
    log.append(&batch(
        vec![
            row(str_key("b"), 1),
            row(str_key("B"), 2),
            row(str_key("ab"), 3),
        ],
        vec![],
        vec![],
    ))
    .unwrap();
    assert_eq!(
        replay(&log, &schema(DataType::Str)).unwrap(),
        vec![
            row(str_key("B"), 2),
            row(str_key("ab"), 3),
            row(str_key("b"), 1)
        ]
    );
    log.close().unwrap();

    let dir = TempDir::new("bytes");
    let log = open(&dir, 1024);
    let bytes = |k: &[u8]| Value::Bytes(k.to_vec());
    log.append(&batch(
        vec![
            row(bytes(&[2]), 1),
            row(bytes(&[1, 9]), 2),
            row(bytes(&[]), 3),
        ],
        vec![],
        vec![bytes(&[2])],
    ))
    .unwrap();
    assert_eq!(
        replay(&log, &schema(DataType::Bytes)).unwrap(),
        vec![row(bytes(&[]), 3), row(bytes(&[1, 9]), 2)]
    );
    log.close().unwrap();
}

#[test]
fn replay_reads_every_segment_up_to_the_snapshot() {
    let dir = TempDir::new("segments");
    // Small segments: 200 one-row batches span many files.
    let log = open(&dir, 1024);
    let s = schema(DataType::Int);
    for k in 0..200 {
        log.append(&batch(vec![row(int(k), k)], vec![], vec![]))
            .unwrap();
    }
    for k in (0..200).step_by(2) {
        log.append(&batch(vec![], vec![], vec![int(k)])).unwrap();
    }
    let got = replay(&log, &s).unwrap();
    let expected: Vec<Row> = (0..200)
        .filter(|k| k % 2 == 1)
        .map(|k| row(int(k), k))
        .collect();
    assert_eq!(got, expected);
    log.close().unwrap();
}

#[test]
fn a_row_without_a_key_is_an_error() {
    let dir = TempDir::new("short");
    let log = open(&dir, 1024);
    log.append(&batch(vec![row(int(1), 1)], vec![], vec![]))
        .unwrap();
    log.append(&batch(vec![Row::new(vec![Value::Int(5)])], vec![], vec![]))
        .unwrap();
    match replay(&log, &schema(DataType::Int)) {
        Err(ReplayError::RowWithoutKey { lsn }) => assert_eq!(lsn, Lsn(2)),
        other => panic!("expected RowWithoutKey at LSN 2, got {other:?}"),
    }
    log.close().unwrap();
}

#[test]
fn a_log_error_is_passed_on() {
    let dir = TempDir::new("missing");
    // 64-byte segments: one record per file.
    let log = open(&dir, 64);
    for k in 0..3 {
        log.append(&batch(vec![row(int(k), k)], vec![], vec![]))
            .unwrap();
    }
    fs::remove_file(dir.path().join(format!("{:020}.log", 2))).unwrap();
    match replay(&log, &schema(DataType::Int)) {
        Err(ReplayError::Log(LogError::MissingRecord { lsn })) => assert_eq!(lsn, Lsn(2)),
        other => panic!("expected the log's MissingRecord at LSN 2, got {other:?}"),
    }
    log.close().unwrap();
}
