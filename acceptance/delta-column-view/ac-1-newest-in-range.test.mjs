// AC-1: column_view(W, S) returns one ColumnBatch with exactly the newest row version of each key
// changed in (W, S], sorted by key, plus the keys whose newest version in that range is a delete.
// The assertions are in ac-1-newest-in-range.rs; dcv-harness.mjs compiles it against crates/core
// and crates/delta.
import { test } from 'node:test';
import { runRustTest } from './dcv-harness.mjs';

test('AC-1: column_view(W, S) holds the newest row per key changed in (W, S], sorted, plus deleted keys', () => {
  runRustTest('ac-1-newest-in-range.rs', 'ac_1_newest_in_range', 2);
});
