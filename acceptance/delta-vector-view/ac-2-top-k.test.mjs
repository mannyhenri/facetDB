// AC-2: k smaller than, zero, or larger than the number of candidates returns exactly the k nearest
// in order, nothing, or every candidate. The assertions are in ac-2-top-k.rs; dvv-harness.mjs
// compiles it against crates/core and crates/delta.
import { test } from 'node:test';
import { runRustTest } from './dvv-harness.mjs';

test('AC-2: vector_search returns the k nearest, nothing for k = 0, every candidate for k > count', () => {
  runRustTest('ac-2-top-k.rs', 'ac_2_top_k', 1);
});
