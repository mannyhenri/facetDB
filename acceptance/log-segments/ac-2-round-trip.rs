// AC-2: three different batches append as LSNs 1, 2, 3 and read back from the segment equal to the
// inputs with `lsn` set from the header (the input's own lsn is ignored). An empty batch round-trips.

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

fn vector(seed: f32) -> Value {
    Value::Vector((0..128).map(|i| seed + i as f32 * 0.125).collect())
}

fn batches() -> Vec<ChangeBatch> {
    let mut a = ChangeBatch::new(Lsn(99)); // the log assigns the LSN; 99 must be ignored
    a.inserts.push(Row::new(vec![Value::Int(1), Value::Str("alpha".into()), Value::Float(1.5), vector(0.0)]));
    a.inserts.push(Row::new(vec![Value::Int(2), Value::Str("beta".into()), Value::Null, vector(1.0)]));

    let mut b = ChangeBatch::new(Lsn(0));
    b.updates.push(Row::new(vec![Value::Int(1), Value::Bytes(vec![9, 8, 7]), Value::Float(-0.5)]));
    b.deletes.push(Value::Int(2));
    b.deletes.push(Value::Str("gone".into()));
    b.deletes.push(Value::Bytes(vec![0xde, 0xad]));

    let mut c = ChangeBatch::new(Lsn(5));
    c.inserts.push(Row::new(vec![
        Value::Int(i64::MIN),
        Value::Int(i64::MAX),
        Value::Float(f64::MAX),
        Value::Float(f64::MIN_POSITIVE),
        Value::Str("ünïcødé ✓".into()),
        Value::Bytes(Vec::new()),
        Value::Null,
        vector(-3.0),
    ]));
    vec![a, b, c]
}

#[test]
fn appended_batches_read_back_equal_in_lsn_order() {
    let dir = TempDir::new("ac2");
    let inputs = batches();
    let mut log = LogWriter::create(&dir.0, SEGMENT_BYTES).expect("create log");
    let lsns: Vec<Lsn> = inputs.iter().map(|b| log.append(b).expect("append")).collect();
    drop(log);
    assert_eq!(lsns, vec![Lsn(1), Lsn(2), Lsn(3)]);

    let read = read_segment(&dir.0.join("00000000000000000001.log")).expect("read_segment");
    let expected: Vec<ChangeBatch> = inputs
        .into_iter()
        .zip([1u64, 2, 3])
        .map(|(mut b, lsn)| {
            b.lsn = Lsn(lsn);
            b
        })
        .collect();
    assert_eq!(read.len(), 3, "three records");
    assert_eq!(read, expected);
}

#[test]
fn an_empty_batch_round_trips() {
    let dir = TempDir::new("ac2-empty");
    let mut log = LogWriter::create(&dir.0, SEGMENT_BYTES).expect("create log");
    assert_eq!(log.append(&ChangeBatch::new(Lsn(0))).expect("append"), Lsn(1));
    drop(log);
    let read = read_segment(&dir.0.join("00000000000000000001.log")).expect("read_segment");
    assert_eq!(read, vec![ChangeBatch::new(Lsn(1))]);
}
