// AC-4: several live snapshots each keep what they read; dropping one releases its pin.
// The assertions are in ac-4-pins-released-on-drop.rs; sr-harness.mjs compiles it against crates/core, crates/log and
// crates/delta.
import { test } from 'node:test';
import { runRustTest } from './sr-harness.mjs';

test('AC-4: trim keeps what each live snapshot reads and dropping a snapshot releases its pin', () => {
  runRustTest('ac-4-pins-released-on-drop.rs', 'ac_4_pins_released_on_drop', 1);
});
