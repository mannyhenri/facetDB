// AC-2: scan answers with column batches of at least 1,024 rows while that many remain, never an
// empty batch. The assertions are in ac-2-batches.rs; lc-harness.mjs builds it against crates/core
// and crates/layouts.
import { test } from 'node:test';
import { runRustTest } from './lc-harness.mjs';

test('AC-2: scans over more than 1,024 rows come back in batches of at least 1,024 rows', () => {
  runRustTest('ac-2-batches.rs', 'ac_2_batches', 3);
});
