// AC-2: read_from(lsn) iterates the durable records in LSN order from that LSN, across segments,
// and stops at the last durable LSN as of the call, even while other threads keep appending.
// The assertions are in ac-2-read-from.rs; la-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './la-harness.mjs';

test('AC-2: read_from iterates durable records in LSN order, bounded by the snapshot', () => {
  runRustTest('ac-2-read-from.rs', 'ac_2_read_from', 1);
});
