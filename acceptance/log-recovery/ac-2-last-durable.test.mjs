// AC-2: after recovery the log reports its last durable LSN, continues the sequence in a new
// segment, and a second reopen finds nothing to cut; a fresh directory starts at LSN 1.
// The assertions are in ac-2-last-durable.rs; lr-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './lr-harness.mjs';

test('AC-2: recovery reports the last durable LSN and continues from it', () => {
  runRustTest('ac-2-last-durable.rs', 'ac_2_last_durable', 1);
});
