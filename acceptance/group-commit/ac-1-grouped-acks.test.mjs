// AC-1: 64 writers committing concurrently share syncs (≤ 320 syncs for 1,280 commits), get LSNs
// 1..=1280, and every acknowledgement follows the sync that covers it (check_ack_after_durable).
// The assertions are in ac-1-grouped-acks.rs; gc-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './gc-harness.mjs';

test('AC-1: concurrent commits share syncs and are acknowledged only after them', () => {
  runRustTest('ac-1-grouped-acks.rs', 'ac_1_grouped_acks', 1);
});
