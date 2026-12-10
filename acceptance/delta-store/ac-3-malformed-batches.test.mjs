// AC-3: malformed change batches (LSN zero or not above the last applied, one key touched twice, a
// missing or wrongly typed key) are rejected with an error and change nothing. The assertions are
// in ac-3-malformed-batches.rs; ds-harness.mjs compiles it against crates/core and crates/delta.
import { test } from 'node:test';
import { runRustTest } from './ds-harness.mjs';

test('AC-3: a malformed batch is rejected and leaves the store unchanged', () => {
  runRustTest('ac-3-malformed-batches.rs', 'ac_3_malformed_batches', 1);
});
