// AC-3: the passed Phase 2 gate is recorded in PROGRESS.md and committed with the phase number.
// PROGRESS.md's "## Gates" section has "### Phase 1" and, after it, "### Phase 2", whose entry holds
// a line starting "- Gate: phase 2: PASS". The history of HEAD has a commit whose subject is exactly
// "Phase 2: gate passed", which changes only PROGRESS.md and whose PROGRESS.md already holds that
// entry.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');

function git(args) {
  const r = spawnSync('git', args, { cwd: ROOT, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
  assert.equal(r.status, 0, `git ${args.join(' ')} failed:\n${r.stderr}`);
  return r.stdout;
}

/** The "### Phase N" entries of the "## Gates" section, in order, each with its lines. */
function gateEntries(text) {
  const lines = text.split(/\r?\n/);
  const start = lines.findIndex((l) => l.trim() === '## Gates');
  assert.notEqual(start, -1, 'PROGRESS.md has a "## Gates" section');
  const entries = [];
  for (const l of lines.slice(start + 1)) {
    if (/^## /.test(l)) break;
    const h = l.match(/^### Phase (\d+)\s*$/);
    if (h) entries.push({ phase: Number(h[1]), lines: [] });
    else if (entries.length) entries[entries.length - 1].lines.push(l);
  }
  return entries;
}

/** Throws unless `text` records the Phase 2 gate as passed, after Phase 1. */
function assertPhase2Recorded(text, where) {
  const entries = gateEntries(text);
  const phases = entries.map((e) => e.phase);
  const one = phases.indexOf(1);
  const two = phases.indexOf(2);
  assert.notEqual(one, -1, `${where}: "### Phase 1" is in the Gates section (${phases})`);
  assert.notEqual(two, -1, `${where}: "### Phase 2" is in the Gates section (${phases})`);
  assert.ok(two > one, `${where}: Phase 2 comes after Phase 1 (${phases})`);
  assert.equal(phases.filter((p) => p === 2).length, 1, `${where}: one Phase 2 entry (${phases})`);
  const gate = entries[two].lines.filter((l) => l.startsWith('- Gate: '));
  assert.equal(gate.length, 1, `${where}: the Phase 2 entry has one "- Gate:" line`);
  assert.match(gate[0], /^- Gate: phase 2: PASS\b/, `${where}: the Phase 2 gate passed: ${gate[0]}`);
}

test('AC-3: PROGRESS.md records the passed Phase 2 gate after Phase 1', () => {
  assertPhase2Recorded(readFileSync(join(ROOT, 'PROGRESS.md'), 'utf8'), 'PROGRESS.md');
});

test('AC-3: a "Phase 2: gate passed" commit in HEAD\'s history changes only PROGRESS.md', () => {
  const log = git(['log', '--format=%H%x09%s', 'HEAD']).trim().split('\n');
  const commits = log.map((l) => l.split('\t')).filter(([, subject]) => subject === 'Phase 2: gate passed');
  assert.ok(commits.length >= 1, 'a commit with the subject "Phase 2: gate passed" is in the history of HEAD');
  const [hash] = commits[0]; // the newest one
  const changed = git(['show', '--name-only', '--format=', hash]).trim().split('\n').filter(Boolean);
  assert.deepEqual(changed, ['PROGRESS.md'], `${hash} changes only PROGRESS.md`);
  assertPhase2Recorded(git(['show', `${hash}:PROGRESS.md`]), `PROGRESS.md at ${hash}`);
});
