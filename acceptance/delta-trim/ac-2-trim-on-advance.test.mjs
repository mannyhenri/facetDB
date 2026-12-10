// AC-2: every watermark advance trims its table before advance_watermark returns, and no stale view survives.
// The assertions are in ac-2-trim-on-advance.rs; dt-harness.mjs compiles it against crates/core, crates/log,
// crates/delta and crates/engine.
import { test } from 'node:test';
import { runRustTest } from './dt-harness.mjs';

test('AC-2: a watermark advance trims before it returns', () => {
  runRustTest('ac-2-trim-on-advance.rs', 'ac_2_trim_on_advance', 1);
});
