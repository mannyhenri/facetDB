// AC-3: 64 writers committing single-row changes in plain-fsync mode sustain ≥ 200,000 changes/s.
// Builds the facet-log example in release mode, runs it three times for 5 s, parses each run's last
// stdout line, and requires the median changes_per_sec ≥ 200,000. Each line must be consistent:
// syncs < commits (syncs are shared), commits / seconds within 1% of changes_per_sec, the run
// lasted at least ~5 s, and the mode printed is sync=fsync.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { ROOT } from './gc-harness.mjs';

const LINE = /^changes_per_sec=(\d+(?:\.\d+)?) commits=(\d+) syncs=(\d+) writers=64 seconds=(\d+(?:\.\d+)?) sync=fsync$/;
const env = { ...process.env, CARGO_NET_OFFLINE: 'true' };

function example() {
  const b = spawnSync('cargo', ['build', '--release', '-p', 'facet-log', '--example', 'group_commit_throughput'], {
    cwd: ROOT, encoding: 'utf8', env, maxBuffer: 64 << 20, timeout: 15 * 60 * 1000,
  });
  assert.equal(b.status, 0, `release build of the example failed:\n${b.stderr}`);
  const m = spawnSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], { cwd: ROOT, encoding: 'utf8', env, maxBuffer: 64 << 20 });
  assert.equal(m.status, 0, `cargo metadata failed:\n${m.stderr}`);
  const exe = join(JSON.parse(m.stdout).target_directory, 'release', 'examples', 'group_commit_throughput');
  assert.ok(existsSync(exe), `example binary not found at ${exe}`);
  return exe;
}

test('AC-3: 64 writers, single-row commits, plain fsync: median of 3 runs ≥ 200,000 changes/s', () => {
  const exe = example();
  const rates = [];
  for (let run = 1; run <= 3; run++) {
    const r = spawnSync(exe, ['--writers', '64', '--seconds', '5', '--sync', 'fsync'], {
      cwd: ROOT, encoding: 'utf8', env, maxBuffer: 64 << 20, timeout: 120 * 1000,
    });
    const out = `${r.stdout}\n${r.stderr}`;
    assert.equal(r.error, undefined, `run ${run} did not finish: ${r.error}`);
    assert.equal(r.status, 0, `run ${run} exited ${r.status}:\n${out.slice(-4000)}`);
    const lines = r.stdout.trim().split('\n');
    const last = lines[lines.length - 1].trim();
    const m = LINE.exec(last);
    assert.ok(m, `run ${run}: last stdout line has the wrong format: ${JSON.stringify(last)}`);
    const [n, c, s, t] = [Number(m[1]), Number(m[2]), Number(m[3]), Number(m[4])];
    assert.ok(c > 0 && s > 0, `run ${run}: no commits or no syncs: ${last}`);
    assert.ok(s < c, `run ${run}: ${s} syncs for ${c} commits, syncs are not shared: ${last}`);
    assert.ok(t >= 4.9 && t <= 15, `run ${run}: the run must last about 5 s, got ${t}: ${last}`);
    assert.ok(Math.abs(c / t - n) <= 0.01 * n, `run ${run}: changes_per_sec ${n} is not commits/seconds = ${c / t}: ${last}`);
    rates.push(n);
  }
  rates.sort((a, b) => a - b);
  assert.ok(rates[1] >= 200_000, `median changes_per_sec ${rates[1]} < 200,000 (runs: ${rates.join(', ')})`);
});
