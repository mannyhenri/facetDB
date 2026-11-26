// AC-3: a layout that cannot answer a fragment bids None (and its scan of it is an error); fragments
// it can answer get an exact bid. The assertions are in ac-3-bid-none.rs; lc-harness.mjs builds it
// against crates/core and crates/layouts.
import { test } from 'node:test';
import { runRustTest } from './lc-harness.mjs';

test('AC-3: the reference layout bids None for nearest neighbours', () => {
  runRustTest('ac-3-bid-none.rs', 'ac_3_bid_none', 2);
});
