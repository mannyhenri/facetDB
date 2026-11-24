// AC-5: the Phase 1 crash test. 50 consecutive runs on one log directory: a child process (this
// test binary re-executed) appends from several threads and prints each acknowledged LSN; it is
// killed with SIGKILL at a seeded random point; the log is reopened and every acknowledged write
// must be there, gapless, with appends continuing at last_durable + 1.
// The assertions are in ac-5-crash.rs; lr-harness.mjs compiles it against crates/log.
// Two tests pass there: the parent, and the child entry point (a no-op unless re-executed).
import { test } from 'node:test';
import { runRustTest } from './lr-harness.mjs';

test('AC-5: every acknowledged write survives 50 consecutive SIGKILL crashes', () => {
  runRustTest('ac-5-crash.rs', 'ac_5_crash', 2);
});
