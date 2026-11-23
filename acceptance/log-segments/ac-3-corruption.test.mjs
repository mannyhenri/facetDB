// AC-3: corruption and truncation are reported, not read.
// The assertions are in ac-3-corruption.rs; log-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './log-harness.mjs';

test('AC-3: corruption and truncation are reported, not read', () => {
  runRustTest('ac-3-corruption.rs', 'ac_3_corruption', 1);
});
