// AC-1: docs/layout-contract.md quotes section 2's contract verbatim, and the code compiles exactly as
// it is written there. The signatures are compared with all whitespace removed (and a trailing comma
// before a closing brace ignored), so line breaks and indentation in the doc do not matter.
// The compile check is in ac-1-contract.rs; lc-harness.mjs builds it against crates/core and
// crates/layouts.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { ROOT, runRustTest } from './lc-harness.mjs';

const SECTION_2 = [
  'fn apply(&mut self, batch: &ChangeBatch) -> Result<Lsn>;',
  'fn scan(&self, frag: &Fragment) -> Result<BatchStream>;',
  'fn bid(&self, frag: &Fragment, stats: &Stats) -> Option<Bid>;',
  'fn watermark(&self) -> Lsn;',
  'struct Bid { millis: f64, exact: bool, recall: f32, ordered_by: Option<ColId> }',
];

const squash = (s) => s.replace(/\s+/g, '').replace(/,}/g, '}');

test('AC-1: docs/layout-contract.md quotes section 2 verbatim', () => {
  const path = join(ROOT, 'docs', 'layout-contract.md');
  assert.ok(existsSync(path), 'docs/layout-contract.md is missing');
  const doc = squash(readFileSync(path, 'utf8'));
  assert.match(doc, /traitLayout\{/, 'the doc must define trait Layout');
  for (const line of SECTION_2) {
    assert.ok(doc.includes(squash(line)), `docs/layout-contract.md must contain: ${line}`);
  }
});

test('AC-1: the code compiles exactly as section 2 writes the contract', () => {
  runRustTest('ac-1-contract.rs', 'ac_1_contract', 1);
});
