// AC-1: commit() returns Ok(lsn) only once last_durable() >= lsn; 200 commits survive a reopen.
// The assertions are in ac-1-ack-after-durable.rs; swt-harness.mjs compiles it against crates/core, crates/log,
// crates/delta and crates/engine.
import { test } from 'node:test';
import { runRustTest } from './swt-harness.mjs';

test('AC-1: 200 commits are each durable when acknowledged and all survive reopen', () => {
  runRustTest('ac-1-ack-after-durable.rs', 'ac_1_ack_after_durable', 1);
});
