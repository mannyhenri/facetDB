// AC-4: with 1,000,000 entries in the delta, a point read takes under 1 microsecond.
// Two measurements, both required:
// 1. ac-4-point-read-1m.rs builds a 1M-version store through the public API (release build) and
//    times 1,048,576 random present-key reads at the newest LSN, checking each returned row; the
//    best of 3 rounds must be < 1,000 ns per read.
// 2. `cargo bench -p facet-delta --bench point_read` must record delta_point_read/entries/1000000
//    with an Elements throughput (reads per iteration); criterion's mean time per iteration divided
//    by Elements must be < 1,000 ns. The benchmark source must build its store with DeltaStore,
//    read with get, and hold 1,000,000 entries.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { BENCH_SRC, GROUP, FUNCTION, VALUE, readPointRead, runRustTest, withBenchRun } from './ds-harness.mjs';

const LIMIT_NS = 1_000;

test('AC-4: a point read at 1M entries takes < 1 µs (public API, release build)', () => {
  const out = runRustTest('ac-4-point-read-1m.rs', 'ac_4_point_read_1m', 1);
  for (const line of out.split('\n').filter((l) => l.startsWith('ac-4 '))) console.log(line);
});

test('AC-4: cargo bench point_read reports < 1 µs per read at 1M entries (criterion mean)', () => {
  assert.ok(existsSync(BENCH_SRC), `benchmark source missing: ${BENCH_SRC}`);
  const src = readFileSync(BENCH_SRC, 'utf8');
  assert.match(src, /\bDeltaStore\b/, 'the benchmark must read from a DeltaStore');
  assert.match(src, /\.get\(/, 'the benchmark must time DeltaStore::get');
  assert.match(src, /\b1_000_000\b|\b1000000\b/, 'the benchmark must hold 1,000,000 entries');

  withBenchRun(['--exact', `${GROUP}/${FUNCTION}/${VALUE}`], (home) => {
    const { elements, meanNs, nsPerRead } = readPointRead(home);
    console.log(`${GROUP}/${FUNCTION}/${VALUE}: ${nsPerRead.toFixed(1)} ns per point read (${elements} reads per iteration, mean ${meanNs.toFixed(0)} ns)`);
    assert.ok(nsPerRead < LIMIT_NS, `${GROUP}/${FUNCTION}/${VALUE}: ${nsPerRead.toFixed(1)} ns per read >= ${LIMIT_NS} ns`);
  });
});
