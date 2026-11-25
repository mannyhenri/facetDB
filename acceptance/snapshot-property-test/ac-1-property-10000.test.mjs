// AC-1: the snapshot property test in crates/engine/tests/snapshot_property.rs passes 10,000 cases.
// Runs `cargo test -p facet-engine --release --test snapshot_property -- --nocapture` from the repo
// root with PROPTEST_CASES unset, and requires: exit 0, exactly one test run and passed in that
// target, and the line "snapshot property: 10000 cases passed". Also requires proptest as a
// dev-dependency of facet-engine taken from [workspace.dependencies].
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');

/** The lines of the TOML table `[header]`, up to the next header. */
function tomlSection(text, header) {
  const lines = text.split(/\r?\n/);
  const start = lines.findIndex((l) => l.trim() === `[${header}]`);
  if (start === -1) return '';
  const out = [];
  for (const l of lines.slice(start + 1)) {
    if (/^\s*\[/.test(l)) break;
    out.push(l);
  }
  return out.join('\n');
}

test('AC-1: facet-engine takes proptest as a workspace dev-dependency', () => {
  const manifest = readFileSync(join(ROOT, 'crates', 'engine', 'Cargo.toml'), 'utf8');
  const dev = tomlSection(manifest, 'dev-dependencies');
  assert.match(dev, /^\s*proptest(\.workspace\s*=\s*true|\s*=\s*\{[^}]*workspace\s*=\s*true[^}]*\})\s*$/m,
    `crates/engine/Cargo.toml [dev-dependencies] must hold proptest from the workspace:\n${dev}`);
});

test('AC-1: the snapshot property test passes 10,000 cases', () => {
  const env = { ...process.env, CARGO_NET_OFFLINE: 'true' };
  delete env.PROPTEST_CASES;
  delete env.NODE_TEST_CONTEXT;
  const r = spawnSync('cargo', ['test', '-p', 'facet-engine', '--release', '--test', 'snapshot_property', '--', '--nocapture'], {
    cwd: ROOT,
    encoding: 'utf8',
    env,
    maxBuffer: 256 * 1024 * 1024,
    timeout: 40 * 60 * 1000,
  });
  const out = `${r.stdout}\n${r.stderr}`;
  assert.equal(r.error, undefined, `cargo did not finish: ${r.error}`);
  assert.equal(r.status, 0, `the property test failed:\n${out.slice(-12000)}`);
  const results = r.stdout.split('\n').filter((l) => l.startsWith('test result:'));
  assert.equal(results.length, 1, `exactly one test target runs:\n${results.join('\n')}`);
  assert.match(results[0], /^test result: ok\. 1 passed; 0 failed; 0 ignored;/, `exactly one test, passed: ${results[0]}`);
  const lines = out.split('\n').filter((l) => l.includes('snapshot property:'));
  assert.deepEqual(lines.map((l) => l.trim()), ['snapshot property: 10000 cases passed'],
    `the test prints exactly one summary line:\n${out.slice(-4000)}`);
});
