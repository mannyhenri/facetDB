// AC-3: an invalid range, column or query returns an error and no hits, and never panics.
// The assertions are in ac-3-invalid.rs; dvv-harness.mjs compiles it against crates/core and
// crates/delta.
import { test } from 'node:test';
import { runRustTest } from './dvv-harness.mjs';

test('AC-3: vector_search refuses invalid ranges, non-vector or nullable columns and wrong-length queries', () => {
  runRustTest('ac-3-invalid.rs', 'ac_3_invalid', 1);
});
