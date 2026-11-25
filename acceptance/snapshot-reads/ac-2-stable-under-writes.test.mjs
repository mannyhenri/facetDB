// AC-2: while a writer commits, get, column_view and vector_search through one snapshot stay at S.
// The assertions are in ac-2-stable-under-writes.rs; sr-harness.mjs compiles it against crates/core, crates/log and
// crates/delta.
import { test } from 'node:test';
import { runRustTest } from './sr-harness.mjs';

test('AC-2: reads through one snapshot stay identical while a writer commits 300 batches', () => {
  runRustTest('ac-2-stable-under-writes.rs', 'ac_2_stable_under_writes', 1);
});
