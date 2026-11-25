// Shared runner for the delta-store acceptance tests.
// runRustTest compiles one Rust file as an integration test of a throwaway crate that depends on
// crates/core and crates/delta by path, so it uses their public APIs exactly as a sibling crate
// would. withBenchRun runs the facet-delta criterion benchmark `point_read` with CRITERION_HOME set
// to a fresh temp directory, so only results written by this run can be read back.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const HERE = dirname(fileURLToPath(import.meta.url));
export const ROOT = resolve(HERE, '..', '..');
export const BENCH_SRC = join(ROOT, 'crates', 'delta', 'benches', 'point_read.rs');
export const GROUP = 'delta_point_read';
export const FUNCTION = 'entries';
export const VALUE = '1000000';
const crate = (dir) => join(ROOT, 'crates', dir);

/** Runs `<rsFile>` (in this directory) as `tests/<name>.rs` in release; expects exactly `passed` tests to pass. */
export function runRustTest(rsFile, name, passed) {
  const deps = [['facet-core', 'core'], ['facet-delta', 'delta']];
  for (const [, dir] of deps) {
    assert.ok(existsSync(join(crate(dir), 'Cargo.toml')), `crates/${dir}/Cargo.toml missing`);
  }
  const dir = mkdtempSync(join(tmpdir(), `facet-${name}-`));
  try {
    writeFileSync(join(dir, 'Cargo.toml'), [
      '[package]',
      `name = "facet-${name.replace(/_/g, '-')}"`,
      'version = "0.0.0"',
      'edition = "2021"',
      'publish = false',
      '',
      '[dependencies]',
      ...deps.map(([pkg, d]) => `${pkg} = { path = ${JSON.stringify(crate(d))} }`),
      '',
      '[workspace]',
      '',
    ].join('\n'));
    mkdirSync(join(dir, 'src'));
    writeFileSync(join(dir, 'src', 'lib.rs'), '');
    mkdirSync(join(dir, 'tests'));
    copyFileSync(join(HERE, rsFile), join(dir, 'tests', `${name}.rs`));

    const r = spawnSync('cargo', ['test', '--release', '--test', name, '--', '--test-threads=1', '--nocapture'], {
      cwd: dir,
      encoding: 'utf8',
      env: { ...process.env, CARGO_TARGET_DIR: join(dir, 'target'), CARGO_NET_OFFLINE: 'true' },
      maxBuffer: 256 * 1024 * 1024,
      timeout: 15 * 60 * 1000,
    });
    const out = `${r.stdout}\n${r.stderr}`;
    assert.equal(r.error, undefined, `${name}: cargo did not finish: ${r.error}`);
    assert.equal(r.status, 0, `${name} failed:\n${out.slice(-8000)}`);
    assert.match(r.stdout, new RegExp(`test result: ok\\. ${passed} passed; 0 failed`),
      `${name}: expected exactly ${passed} passing tests:\n${out.slice(-8000)}`);
    return out;
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/**
 * Runs `cargo bench -p facet-delta --bench point_read -- --noplot [extra...]` from the repo root
 * and calls `inspect(home)` with the fresh CRITERION_HOME; the directory is removed after.
 */
export function withBenchRun(extra, inspect) {
  const home = mkdtempSync(join(tmpdir(), 'facet-ds-criterion-'));
  try {
    const r = spawnSync('cargo', ['bench', '-p', 'facet-delta', '--bench', 'point_read', '--', '--noplot', ...extra], {
      cwd: ROOT,
      encoding: 'utf8',
      env: { ...process.env, CRITERION_HOME: home, CARGO_NET_OFFLINE: 'true' },
      maxBuffer: 256 * 1024 * 1024,
      timeout: 30 * 60 * 1000,
    });
    const out = `${r.stdout}\n${r.stderr}`;
    assert.equal(r.error, undefined, `cargo bench did not finish: ${r.error}`);
    assert.equal(r.status, 0, `cargo bench -p facet-delta --bench point_read failed:\n${out.slice(-8000)}`);
    inspect(home, out);
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
}

/**
 * Reads delta_point_read/entries/1000000 from `home` and returns { elements, meanNs, nsPerRead },
 * after checking the id criterion recorded and that the throughput is Elements (reads per iteration).
 */
export function readPointRead(home) {
  const id = `${GROUP}/${FUNCTION}/${VALUE}`;
  const dir = join(home, GROUP, FUNCTION, VALUE, 'new');
  const bFile = join(dir, 'benchmark.json');
  const eFile = join(dir, 'estimates.json');
  assert.ok(existsSync(bFile), `no criterion result for ${id}: ${bFile} is missing`);
  assert.ok(existsSync(eFile), `no criterion estimates for ${id}: ${eFile} is missing`);
  const b = JSON.parse(readFileSync(bFile, 'utf8'));
  assert.equal(b.group_id, GROUP, `${bFile}: group_id`);
  assert.equal(b.function_id, FUNCTION, `${bFile}: function_id`);
  assert.equal(b.value_str, VALUE, `${bFile}: value_str`);
  assert.ok(b.throughput && typeof b.throughput === 'object', `${id}: no throughput set (expected Throughput::Elements)`);
  assert.deepEqual(Object.keys(b.throughput), ['Elements'], `${id}: throughput must be Elements (reads per iteration), got ${JSON.stringify(b.throughput)}`);
  const elements = b.throughput.Elements;
  assert.ok(Number.isInteger(elements) && elements > 0, `${id}: Elements must be a positive integer, got ${elements}`);
  const e = JSON.parse(readFileSync(eFile, 'utf8'));
  const meanNs = e?.mean?.point_estimate;
  assert.ok(Number.isFinite(meanNs) && meanNs > 0, `${id}: mean point estimate must be a positive number of ns, got ${meanNs}`);
  return { elements, meanNs, nsPerRead: meanNs / elements };
}
