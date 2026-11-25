// AC-5: an invalid trim or commit is refused and changes nothing.
// The assertions are in ac-5-invalid-changes-nothing.rs; sr-harness.mjs compiles it against crates/core, crates/log and
// crates/delta.
import { test } from 'node:test';
import { runRustTest } from './sr-harness.mjs';

test('AC-5: trim above the last applied LSN and malformed commits are refused and change nothing', () => {
  runRustTest('ac-5-invalid-changes-nothing.rs', 'ac_5_invalid_changes_nothing', 1);
});
