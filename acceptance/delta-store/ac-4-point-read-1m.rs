// AC-4, direct measurement through the public API: a store of 1,000,000 versions over 1,000,000 Int
// keys (applied in batches of 1,024 rows, one LSN per batch) answers point reads of random present
// keys at the newest LSN in under 1,000 ns each on average. 1,048,576 reads per round, keys from a
// fixed xorshift sequence generated before timing; every read must return exactly the inserted row
// (id, id * 7). The best of 3 rounds is compared, so one noisy round does not decide the result.

use std::hint::black_box;
use std::time::Instant;

use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_delta::{DeltaRead, DeltaStore};

const ENTRIES: u64 = 1_000_000;
const BATCH: u64 = 1_024;
const READS: usize = 1 << 20;
const ROUNDS: usize = 3;
const LIMIT_NS: f64 = 1_000.0;

#[test]
fn ac_4_point_read_under_1us_at_1m_entries() {
    let schema = Schema::new(
        vec![Column::new("id", DataType::Int, false), Column::new("v", DataType::Int, false)],
        ColId(0),
    )
    .unwrap();
    let mut store = DeltaStore::new(schema);
    let mut lsn = 0;
    let mut next = 0;
    while next < ENTRIES {
        lsn += 1;
        let mut b = ChangeBatch::new(Lsn(lsn));
        let end = (next + BATCH).min(ENTRIES);
        for id in next..end {
            b.inserts.push(Row::new(vec![Value::Int(id as i64), Value::Int(id as i64 * 7)]));
        }
        assert!(store.apply(&b).is_ok(), "apply @{lsn}");
        next = end;
    }
    let newest = Lsn(lsn);

    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let keys: Vec<Value> = (0..READS)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            Value::Int((x % ENTRIES) as i64)
        })
        .collect();

    let mut best = f64::INFINITY;
    for round in 0..ROUNDS {
        let mut found = 0u64;
        let start = Instant::now();
        for key in &keys {
            if let DeltaRead::Found(row) = store.get(black_box(key), black_box(newest)) {
                black_box(row);
                found += 1;
            }
        }
        let ns = start.elapsed().as_nanos() as f64 / READS as f64;
        assert_eq!(found, READS as u64, "round {round}: every read must find its key");
        println!("ac-4 round {round}: {ns:.1} ns per point read ({READS} reads, {ENTRIES} entries)");
        best = best.min(ns);
    }

    for key in &keys {
        let Value::Int(id) = *key else { unreachable!() };
        match store.get(key, newest) {
            DeltaRead::Found(row) => {
                let row: &Row = row;
                assert_eq!(row, &Row::new(vec![Value::Int(id), Value::Int(id * 7)]), "get({id}, S={})", newest.0);
            }
            DeltaRead::Deleted => panic!("get({id}): Deleted"),
            DeltaRead::NotInDelta => panic!("get({id}): NotInDelta"),
        }
    }
    assert!(
        matches!(store.get(&Value::Int(ENTRIES as i64), newest), DeltaRead::NotInDelta),
        "get({ENTRIES}): a key past the last one must be NotInDelta"
    );
    println!("ac-4 best: {best:.1} ns per point read");
    assert!(best < LIMIT_NS, "point read at 1M entries: {best:.1} ns >= {LIMIT_NS} ns");
}
