// AC-2: a read transaction sees one snapshot for its whole duration (get and column_view).
// The assertions are in ac-2-one-snapshot.rs; swt-harness.mjs compiles it against crates/core, crates/log,
// crates/delta and crates/engine.
import { test } from 'node:test';
import { runRustTest } from './swt-harness.mjs';

test('AC-2: reads in one transaction are unchanged by later commits', () => {
  runRustTest('ac-2-one-snapshot.rs', 'ac_2_one_snapshot', 1);
});
