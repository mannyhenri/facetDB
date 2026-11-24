// Shared runner for the log-append-bench acceptance tests: runs the facet-log criterion benchmark
// `append_throughput` with CRITERION_HOME set to a fresh temp directory, so only results written
// by this run can be read back, and parses criterion's own output files for one benchmark id.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

export const HERE = dirname(fileURLToPath(import.meta.url));
export const ROOT = resolve(HERE, '..', '..');
export const BENCH_SRC = join(ROOT, 'crates', 'log', 'benches', 'append_throughput.rs');
export const GROUP = 'log_append';

/**
 * Runs `cargo bench -p facet-log --bench append_throughput -- --noplot [extra...]` from the repo
 * root and calls `inspect(home)` with the fresh CRITERION_HOME; the directory is removed after.
 */
export function withBenchRun(extra, inspect) {
  const home = mkdtempSync(join(tmpdir(), 'facet-lab-criterion-'));
  try {
    const r = spawnSync('cargo', ['bench', '-p', 'facet-log', '--bench', 'append_throughput', '--', '--noplot', ...extra], {
      cwd: ROOT,
      encoding: 'utf8',
      env: { ...process.env, CRITERION_HOME: home, CARGO_NET_OFFLINE: 'true' },
      maxBuffer: 256 * 1024 * 1024,
      timeout: 30 * 60 * 1000,
    });
    const out = `${r.stdout}\n${r.stderr}`;
    assert.equal(r.error, undefined, `cargo bench did not finish: ${r.error}`);
    assert.equal(r.status, 0, `cargo bench -p facet-log --bench append_throughput failed:\n${out.slice(-8000)}`);
    inspect(home, out);
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
}

/** Every benchmark id ("group/function/value") with a new/benchmark.json under `home`. */
export function benchmarkIds(home) {
  const ids = [];
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const p = join(dir, name);
      if (!statSync(p).isDirectory()) continue;
      if (name === 'new' && existsSync(join(p, 'benchmark.json'))) {
        const b = JSON.parse(readFileSync(join(p, 'benchmark.json'), 'utf8'));
        ids.push(b.full_id ?? relative(home, dir).split(sep).join('/'));
      } else {
        walk(p);
      }
    }
  };
  walk(home);
  return ids.sort();
}

/**
 * Reads log_append/writers/<n> from `home` and returns { elements, meanNs, perSec }, after checking
 * the ids criterion recorded and that the throughput is Elements (appends per iteration).
 */
export function readWriters(home, n) {
  const dir = join(home, GROUP, 'writers', String(n), 'new');
  const bFile = join(dir, 'benchmark.json');
  const eFile = join(dir, 'estimates.json');
  assert.ok(existsSync(bFile), `no criterion result for ${GROUP}/writers/${n}: ${bFile} is missing`);
  assert.ok(existsSync(eFile), `no criterion estimates for ${GROUP}/writers/${n}: ${eFile} is missing`);
  const b = JSON.parse(readFileSync(bFile, 'utf8'));
  assert.equal(b.group_id, GROUP, `${bFile}: group_id`);
  assert.equal(b.function_id, 'writers', `${bFile}: function_id`);
  assert.equal(b.value_str, String(n), `${bFile}: value_str`);
  assert.ok(b.throughput && typeof b.throughput === 'object', `${GROUP}/writers/${n}: no throughput set (expected Throughput::Elements)`);
  assert.deepEqual(Object.keys(b.throughput), ['Elements'], `${GROUP}/writers/${n}: throughput must be Elements (appends per iteration), got ${JSON.stringify(b.throughput)}`);
  const elements = b.throughput.Elements;
  assert.ok(Number.isInteger(elements) && elements > 0, `${GROUP}/writers/${n}: Elements must be a positive integer, got ${elements}`);
  const e = JSON.parse(readFileSync(eFile, 'utf8'));
  const meanNs = e?.mean?.point_estimate;
  assert.ok(Number.isFinite(meanNs) && meanNs > 0, `${GROUP}/writers/${n}: mean point estimate must be a positive number of ns, got ${meanNs}`);
  const perSec = elements / (meanNs / 1e9);
  return { elements, meanNs, perSec };
}
