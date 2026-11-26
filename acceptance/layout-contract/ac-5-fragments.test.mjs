// AC-5: every fragment kind the reference layout answers equals a plain replay of the applied
// batches: a fixed case from the scope and 300 fixed-seed random batches. The assertions are in
// ac-5-fragments.rs; lc-harness.mjs builds it against crates/core and crates/layouts.
import { test } from 'node:test';
import { runRustTest } from './lc-harness.mjs';

test('AC-5: get, range, filter and aggregate match a plain replay', () => {
  runRustTest('ac-5-fragments.rs', 'ac_5_fragments', 2);
});
