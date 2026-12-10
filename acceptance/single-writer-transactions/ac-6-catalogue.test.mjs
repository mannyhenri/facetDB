// AC-6: a reopen accepts the same table list and refuses any different one with a DbError, leaving every file
// byte-identical.
// The assertions are in ac-6-catalogue.rs; swt-harness.mjs compiles it against crates/core, crates/log,
// crates/delta and crates/engine.
import { test } from 'node:test';
import { runRustTest } from './swt-harness.mjs';

test('AC-6: the table list is checked on reopen and a refusal changes no file', () => {
  runRustTest('ac-6-catalogue.rs', 'ac_6_catalogue', 1);
});
