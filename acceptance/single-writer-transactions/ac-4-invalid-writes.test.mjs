// AC-4: invalid writes return typed errors (DuplicateKey, KeyNotFound, schema, UnknownTable) and leave the
// transaction unchanged and usable.
// The assertions are in ac-4-invalid-writes.rs; swt-harness.mjs compiles it against crates/core, crates/log,
// crates/delta and crates/engine.
import { test } from 'node:test';
import { runRustTest } from './swt-harness.mjs';

test('AC-4: invalid writes are refused with typed errors and change nothing', () => {
  runRustTest('ac-4-invalid-writes.rs', 'ac_4_invalid_writes', 1);
});
