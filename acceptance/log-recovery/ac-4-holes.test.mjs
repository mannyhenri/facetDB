// AC-4: valid-looking records after the damage in the newest segment (power-cut holes) are cut
// with the rest of the tail, and inspect reports how many.
// The assertions are in ac-4-holes.rs; lr-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './lr-harness.mjs';

test('AC-4: valid-looking records after the damage are cut and counted', () => {
  runRustTest('ac-4-holes.rs', 'ac_4_holes', 1);
});
