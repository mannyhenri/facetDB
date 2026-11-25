// AC-5: a second begin_write() blocks until the open writer commits or is dropped, while readers proceed.
// The assertions are in ac-5-one-writer.rs; swt-harness.mjs compiles it against crates/core, crates/log,
// crates/delta and crates/engine.
import { test } from 'node:test';
import { runRustTest } from './swt-harness.mjs';

test('AC-5: one writer at a time; readers never wait', () => {
  runRustTest('ac-5-one-writer.rs', 'ac_5_one_writer', 1);
});
