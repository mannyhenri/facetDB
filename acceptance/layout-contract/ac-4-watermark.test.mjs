// AC-4: apply moves the watermark forward only; a batch at or below it is refused and changes
// nothing. The assertions are in ac-4-watermark.rs; lc-harness.mjs builds it against crates/core and
// crates/layouts.
import { test } from 'node:test';
import { runRustTest } from './lc-harness.mjs';

test('AC-4: the watermark moves forward only', () => {
  runRustTest('ac-4-watermark.rs', 'ac_4_watermark', 1);
});
