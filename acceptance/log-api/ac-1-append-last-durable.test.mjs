// AC-1: append returns each batch's LSN once it is durable, last_durable() is at least that LSN,
// append and commit share one LSN sequence, and last_durable() never decreases and only ever takes
// values the log thread actually synced to.
// The assertions are in ac-1-append-last-durable.rs; la-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './la-harness.mjs';

test('AC-1: append returns its LSN once durable and last_durable() covers it', () => {
  runRustTest('ac-1-append-last-durable.rs', 'ac_1_append_last_durable', 1);
});
