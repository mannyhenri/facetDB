// AC-2: concurrent commits that cross 64 KiB segment boundaries are each written exactly once, in
// LSN order, and each record equals the batch committed under its LSN.
// The assertions are in ac-2-segments-in-order.rs; gc-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './gc-harness.mjs';

test('AC-2: concurrent commits across segments are written once, in LSN order', () => {
  runRustTest('ac-2-segments-in-order.rs', 'ac_2_segments_in_order', 1);
});
