// Shared runner for the log-api acceptance tests: compiles one Rust file as an integration test of
// a throwaway crate that depends on crates/core and crates/log (and, when asked, crates/check) by
// path, so it uses their public APIs exactly as a sibling crate would.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const HERE = dirname(fileURLToPath(import.meta.url));
export const ROOT = resolve(HERE, '..', '..');
const crate = (dir) => join(ROOT, 'crates', dir);

/**
 * Runs `<rsFile>` (in this directory) as `tests/<name>.rs`; expects exactly `passed` tests to pass.
 * `withCheck` adds facet-check as a dependency.
 */
export function runRustTest(rsFile, name, passed, { withCheck = false } = {}) {
  const deps = [['facet-core', 'core'], ['facet-log', 'log'], ...(withCheck ? [['facet-check', 'check']] : [])];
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

    const r = spawnSync('cargo', ['test', '--release', '--test', name, '--', '--test-threads=1'], {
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
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
