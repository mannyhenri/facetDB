// AC-2: a second request for the same (W, S) returns the same Arc<ColumnView>, a different pair gets
// its own view, and applying a later batch does not change or evict a cached view.
// The assertions are in ac-2-cache.rs; dcv-harness.mjs compiles it against crates/core and crates/delta.
import { test } from 'node:test';
import { runRustTest } from './dcv-harness.mjs';

test('AC-2: the same (W, S) is served from the cache', () => {
  runRustTest('ac-2-cache.rs', 'ac_2_cache', 1);
});
