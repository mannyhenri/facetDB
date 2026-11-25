// AC-3: trim keeps every version a live snapshot reads and drops the rest at or below w.
// The assertions are in ac-3-trim-keeps-live-reads.rs; sr-harness.mjs compiles it against crates/core, crates/log and
// crates/delta.
import { test } from 'node:test';
import { runRustTest } from './sr-harness.mjs';

test('AC-3: trim(50) with a live S = 40 keeps its reads and drops the other 12 versions', () => {
  runRustTest('ac-3-trim-keeps-live-reads.rs', 'ac_3_trim_keeps_live_reads', 1);
});
