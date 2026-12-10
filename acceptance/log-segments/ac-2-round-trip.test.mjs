// AC-2: appended batches read back equal, in LSN order.
// The assertions are in ac-2-round-trip.rs; log-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './log-harness.mjs';

test('AC-2: appended batches read back equal, in LSN order', () => {
  runRustTest('ac-2-round-trip.rs', 'ac_2_round_trip', 2);
});
