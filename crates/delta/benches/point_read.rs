//! Delta point reads at 1M entries: nanoseconds per `DeltaStore::get`.
//!
//! Group `delta_point_read`, id `entries/1000000`. The store holds 1,000,000 versions over
//! 1,000,000 distinct Int keys, rows (id, id * 7), applied in batches of 1,024 rows (one LSN each),
//! and is built before timing starts. One criterion iteration reads [`READS`] random present keys
//! (generated before timing) at the newest LSN and checks every returned row, and criterion reports
//! elements/s, so mean time per iteration / [`READS`] is the time per point read.
//!
//!     cargo bench -p facet-delta --bench point_read

use std::hint::black_box;

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_delta::{DeltaRead, DeltaStore};

const ENTRIES: u64 = 1_000_000;
const BATCH_ROWS: u64 = 1_024;
/// Point reads per criterion iteration.
const READS: u64 = 1_024;

/// The 1M-entry store and the LSN of its last batch.
fn store() -> (DeltaStore, Lsn) {
    let schema = Schema::new(
        vec![
            Column::new("id", DataType::Int, false),
            Column::new("v", DataType::Int, false),
        ],
        ColId(0),
    )
    .expect("schema");
    let mut store = DeltaStore::new(schema);
    let mut lsn = Lsn::ZERO;
    for first in (0..ENTRIES).step_by(BATCH_ROWS as usize) {
        lsn = lsn.next();
        let mut batch = ChangeBatch::new(lsn);
        for id in first..(first + BATCH_ROWS).min(ENTRIES) {
            let id = id as i64;
            batch
                .inserts
                .push(Row::new(vec![Value::Int(id), Value::Int(id * 7)]));
        }
        store.apply(&batch).expect("apply");
    }
    (store, lsn)
}

/// `READS` keys drawn uniformly from the stored ones by a fixed xorshift sequence.
fn random_keys() -> Vec<i64> {
    let mut x: u64 = 0x2545_F491_4F6C_DD1D;
    (0..READS)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % ENTRIES) as i64
        })
        .collect()
}

fn delta_point_read(c: &mut Criterion) {
    let (store, newest) = store();
    let keys: Vec<(Value, i64)> = random_keys()
        .into_iter()
        .map(|id| (Value::Int(id), id))
        .collect();
    let mut group = c.benchmark_group("delta_point_read");
    group.throughput(Throughput::Elements(READS));
    group.bench_with_input(BenchmarkId::new("entries", ENTRIES), &ENTRIES, |b, _| {
        b.iter(|| {
            for (key, id) in &keys {
                match store.get(black_box(key), black_box(newest)) {
                    DeltaRead::Found(row)
                        if row.values() == [Value::Int(*id), Value::Int(id * 7)] =>
                    {
                        black_box(row);
                    }
                    other => panic!("get({id}) at {newest:?}: {other:?}"),
                }
            }
        })
    });
    group.finish();
}

criterion_group!(benches, delta_point_read);
criterion_main!(benches);
