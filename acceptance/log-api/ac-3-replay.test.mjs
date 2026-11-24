// AC-3: the checker's replay helper rebuilds the live rows from read_from, in LSN order, and is
// built on read_from rather than on reading segment files itself.
// The behaviour is asserted in ac-3-replay.rs (compiled against crates/check by la-harness.mjs);
// the source check below reads crates/check/src.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';
import { ROOT, runRustTest } from './la-harness.mjs';

function rustFiles(dir) {
  return readdirSync(dir).flatMap((name) => {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) return rustFiles(p);
    return name.endsWith('.rs') ? [p] : [];
  });
}

test('AC-3: replay rebuilds the live rows from read_from', () => {
  runRustTest('ac-3-replay.rs', 'ac_3_replay', 2, { withCheck: true });
});

test('AC-3: the replay helper reads the log through read_from, not segment files', () => {
  const src = rustFiles(join(ROOT, 'crates', 'check', 'src'))
    .map((p) => readFileSync(p, 'utf8'))
    .join('\n');
  assert.match(src, /\bpub fn replay\b/, 'crates/check/src defines pub fn replay');
  assert.match(src, /\.read_from\(/, 'the replay helper calls read_from');
  for (const banned of [/\bread_segment\b/, /\bstd::fs\b/, /\bfs::(read|File|read_dir|OpenOptions)\b/, /\bFile::open\b/]) {
    assert.doesNotMatch(src, banned, `crates/check/src must not read segment files itself (${banned})`);
  }
});
