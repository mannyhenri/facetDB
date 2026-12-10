// AC-3: over 10,000 commits with a layout lagging 50 behind, the delta holds at most 51 versions; a held reader
// lets it grow to its snapshot and no further, and it shrinks back once the reader is gone.
// The assertions are in ac-3-bounded.rs; dt-harness.mjs compiles it against crates/core, crates/log,
// crates/delta and crates/engine.
import { test } from 'node:test';
import { runRustTest } from './dt-harness.mjs';

test('AC-3: the delta stays bounded behind a lagging layout', () => {
  runRustTest('ac-3-bounded.rs', 'ac_3_bounded', 1);
});
