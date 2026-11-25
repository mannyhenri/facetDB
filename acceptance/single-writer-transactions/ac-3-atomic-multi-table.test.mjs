// AC-3: a write transaction over district, orders, order_line and stock commits all of its changes at once,
// reads its own writes, and leaves no trace when dropped.
// The assertions are in ac-3-atomic-multi-table.rs; swt-harness.mjs compiles it against crates/core, crates/log,
// crates/delta and crates/engine.
import { test } from 'node:test';
import { runRustTest } from './swt-harness.mjs';

test('AC-3: a multi-table commit is all or nothing, with read-your-own-writes', () => {
  runRustTest('ac-3-atomic-multi-table.rs', 'ac_3_atomic_multi_table', 1);
});
