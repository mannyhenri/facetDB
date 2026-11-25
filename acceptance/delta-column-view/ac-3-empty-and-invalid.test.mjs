// AC-3: W == S gives an empty view; W > S and S above the last applied LSN are errors, and the
// error caches nothing: once the missing batches arrive, the same request succeeds with them.
// The assertions are in ac-3-empty-and-invalid.rs; dcv-harness.mjs compiles it against crates/core
// and crates/delta.
import { test } from 'node:test';
import { runRustTest } from './dcv-harness.mjs';

test('AC-3: empty and invalid ranges give an empty view or an error and cache nothing invalid', () => {
  runRustTest('ac-3-empty-and-invalid.rs', 'ac_3_empty_and_invalid', 1);
});
