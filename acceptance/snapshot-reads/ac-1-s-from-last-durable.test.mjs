// AC-1: a snapshot takes S from last_durable() and sees every commit acknowledged up to S.
// The assertions are in ac-1-s-from-last-durable.rs; sr-harness.mjs compiles it against crates/core, crates/log and
// crates/delta.
import { test } from 'node:test';
import { runRustTest } from './sr-harness.mjs';

test('AC-1: snapshot().lsn() is last_durable() and the snapshot sees every acknowledged commit', () => {
  runRustTest('ac-1-s-from-last-durable.rs', 'ac_1_s_from_last_durable', 1);
});
