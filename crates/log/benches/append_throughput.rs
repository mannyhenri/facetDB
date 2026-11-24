//! Log append throughput: appends per second with 1, 8 and 64 writer threads.
//!
//! Group `log_append`, ids `writers/1`, `writers/8` and `writers/64`. One criterion iteration is
//! [`APPENDS_PER_WRITER`] appends by each of the n writers, each append one single-row orders batch
//! (the record shape of `examples/group_commit_throughput.rs`), and criterion reports elements/s,
//! so appends/s. Each sample opens one [`GroupCommitLog`] in [`SyncMode::Fsync`] (plain fsync:
//! survives a process or OS crash, not power loss on macOS) in a fresh temp directory; only the
//! appends are timed, not opening, closing or removing the log.
//!
//!     cargo bench -p facet-log --bench append_throughput

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{CommitOptions, GroupCommitLog, SyncMode};

/// Appends each writer makes per criterion iteration.
const APPENDS_PER_WRITER: u64 = 256;
const WRITERS: [u64; 3] = [1, 8, 64];

/// One small change: one orders-table row (order_id, customer_id, product_id, quantity, price,
/// status), as a single-row batch, as in `examples/group_commit_throughput.rs`.
fn order(id: u64) -> ChangeBatch {
    let mut batch = ChangeBatch::new(Lsn(0));
    batch.inserts.push(Row::new(vec![
        Value::Int(id as i64),
        Value::Int((id % 200_000) as i64),
        Value::Int((id % 20_000) as i64),
        Value::Int((id % 10 + 1) as i64),
        Value::Float(1.99 + (id % 500) as f64),
        Value::Str("paid".into()),
    ]));
    batch
}

/// A fresh directory under the system temp dir; removed on drop.
struct TempDir(PathBuf);
impl TempDir {
    fn new() -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        TempDir(std::env::temp_dir().join(format!(
            "facet-log-append-bench-{}-{nanos}",
            std::process::id()
        )))
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `iters` criterion iterations with `writers` threads: returns the time the appends took.
fn append_iters(writers: u64, iters: u64) -> Duration {
    let dir = TempDir::new();
    let log = GroupCommitLog::open(
        &dir.0,
        CommitOptions {
            sync: SyncMode::Fsync,
            ..Default::default()
        },
    )
    .expect("open the log");
    let per_writer = iters * APPENDS_PER_WRITER;
    let appended = AtomicU64::new(0);
    let start = Instant::now();
    std::thread::scope(|s| {
        for w in 0..writers {
            let (log, appended) = (&log, &appended);
            s.spawn(move || {
                for i in 0..per_writer {
                    log.append(&order(w << 40 | i)).expect("append");
                }
                appended.fetch_add(per_writer, Ordering::Relaxed);
            });
        }
    });
    let elapsed = start.elapsed();
    // The Elements throughput claims exactly these appends; check they all happened.
    assert_eq!(appended.into_inner(), writers * per_writer);
    assert_eq!(log.last_durable(), Lsn(writers * per_writer));
    log.close().expect("close the log");
    elapsed
}

fn log_append(c: &mut Criterion) {
    let mut group = c.benchmark_group("log_append");
    // Short enough for the Phase 1 gate (about 15 s for all three ids).
    group
        .sample_size(10)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    for writers in WRITERS {
        group.throughput(Throughput::Elements(writers * APPENDS_PER_WRITER));
        group.bench_with_input(
            BenchmarkId::new("writers", writers),
            &writers,
            |b, &writers| b.iter_custom(|iters| append_iters(writers, iters)),
        );
    }
    group.finish();
}

criterion_group!(benches, log_append);
criterion_main!(benches);
