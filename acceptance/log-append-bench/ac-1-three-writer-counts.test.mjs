// AC-1: `cargo bench -p facet-log --bench append_throughput` exits 0 and criterion records exactly
// the benchmarks log_append/writers/1, log_append/writers/8 and log_append/writers/64 (no other id
// in the run), each with an Elements throughput (appends per iteration) and a positive mean time,
// so appends/s = elements per iteration / mean time is positive for all three. The rates are
// printed for the record.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { GROUP, readWriters, withBenchRun, benchmarkIds } from './lab-harness.mjs';

test('AC-1: the benchmark reports appends per second for 1, 8 and 64 writers', () => {
  withBenchRun([], (home) => {
    assert.deepEqual(benchmarkIds(home), [`${GROUP}/writers/1`, `${GROUP}/writers/64`, `${GROUP}/writers/8`],
      'the run must record exactly log_append/writers/{1,8,64}');
    for (const n of [1, 8, 64]) {
      const { elements, meanNs, perSec } = readWriters(home, n);
      assert.ok(perSec > 0, `${GROUP}/writers/${n}: appends/s must be > 0, got ${perSec}`);
      console.log(`${GROUP}/writers/${n}: ${Math.round(perSec)} appends/s (${elements} appends per iteration, mean ${(meanNs / 1e6).toFixed(3)} ms)`);
    }
  });
});
