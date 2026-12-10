// AC-2: with 64 writers in plain-fsync mode the log sustains >= 200,000 small changes/s. Runs only
// log_append/writers/64 (criterion --exact) and requires Elements per iteration / mean point
// estimate >= 200,000 appends/s, each append being one orders row. The benchmark source must use
// GroupCommitLog with SyncMode::Fsync and never SyncMode::Full, so the number is the plain-fsync
// append path the brief names.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { BENCH_SRC, GROUP, readWriters, withBenchRun } from './lab-harness.mjs';

const TARGET = 200_000;

test('AC-2: 64 writers, plain fsync: >= 200,000 appends/s (criterion mean)', () => {
  assert.ok(existsSync(BENCH_SRC), `benchmark source missing: ${BENCH_SRC}`);
  const src = readFileSync(BENCH_SRC, 'utf8');
  assert.match(src, /\bGroupCommitLog\b/, 'the benchmark must append through GroupCommitLog');
  assert.match(src, /\bSyncMode::Fsync\b/, 'the benchmark must run in SyncMode::Fsync');
  assert.doesNotMatch(src, /\bSyncMode::Full\b/, 'the benchmark must not use SyncMode::Full');

  withBenchRun(['--exact', `${GROUP}/writers/64`], (home) => {
    const { elements, meanNs, perSec } = readWriters(home, 64);
    console.log(`${GROUP}/writers/64: ${Math.round(perSec)} appends/s (${elements} appends per iteration, mean ${(meanNs / 1e6).toFixed(3)} ms), sync=fsync`);
    assert.ok(perSec >= TARGET, `${GROUP}/writers/64: ${Math.round(perSec)} appends/s < ${TARGET}`);
  });
});
