// AC-4: appends past 64 MiB start a second segment named after its first LSN.
// The assertions are in ac-4-rotation.rs; log-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './log-harness.mjs';

test('AC-4: appends past 64 MiB start a second segment named after its first LSN', () => {
  runRustTest('ac-4-rotation.rs', 'ac_4_rotation', 1);
});
