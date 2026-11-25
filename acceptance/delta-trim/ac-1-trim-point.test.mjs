// AC-1: trim drops only versions at or below min(lowest layout watermark, oldest live snapshot); a table with no
// layout is never trimmed; refused watermark moves change nothing.
// The assertions are in ac-1-trim-point.rs; dt-harness.mjs compiles it against crates/core, crates/log,
// crates/delta and crates/engine.
import { test } from 'node:test';
import { runRustTest } from './dt-harness.mjs';

test('AC-1: the trim point is min(lowest layout watermark, oldest live snapshot), per table', () => {
  runRustTest('ac-1-trim-point.rs', 'ac_1_trim_point', 1);
});
