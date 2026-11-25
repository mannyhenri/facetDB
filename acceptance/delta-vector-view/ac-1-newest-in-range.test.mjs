// AC-1: vector_search(W, S, col, query, k) brute-forces the newest vector of every key changed in
// (W, S]: nearest keys with squared L2 distances (ties broken by key), plus the keys deleted in the
// range. The assertions are in ac-1-newest-in-range.rs; dvv-harness.mjs compiles it against
// crates/core and crates/delta.
import { test } from 'node:test';
import { runRustTest } from './dvv-harness.mjs';

test('AC-1: vector_search over (W, S] ranks the newest vector per key and lists deleted keys', () => {
  runRustTest('ac-1-newest-in-range.rs', 'ac_1_newest_in_range', 1);
});
