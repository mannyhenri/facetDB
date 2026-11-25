// AC-1: a read at snapshot S returns the row of the newest version at or below S, for an Int key
// and for a Str key in a non-first column. The assertions are in ac-1-newest-at-or-below.rs;
// ds-harness.mjs compiles it against crates/core and crates/delta.
import { test } from 'node:test';
import { runRustTest } from './ds-harness.mjs';

test('AC-1: get(key, S) returns the newest version at or below S', () => {
  runRustTest('ac-1-newest-at-or-below.rs', 'ac_1_newest_at_or_below', 1);
});
