// AC-2: a tombstone as the newest version at or below S reads as Deleted (no row), distinct from
// NotInDelta, and a later re-insert is visible from its LSN on. The assertions are in
// ac-2-tombstones.rs; ds-harness.mjs compiles it against crates/core and crates/delta.
import { test } from 'node:test';
import { runRustTest } from './ds-harness.mjs';

test('AC-2: a tombstone at or below S reads as Deleted', () => {
  runRustTest('ac-2-tombstones.rs', 'ac_2_tombstones', 1);
});
