# Crash test for the log: run log

Experiment journal for the `crash-test` feature. Appended across every task and run; state lives in
`docs/progress/crash-test.md`.

## Contract

- Correctness: `node --test acceptance/log-recovery/ac-5-crash.test.mjs` exits 0 (pass 1, fail 0);
  the test itself asserts 50 consecutive SIGKILL-and-reopen runs. Locked; never edited.
- Full suite: `cargo test --workspace`, then every `acceptance/*/*.test.mjs` file run one by one.
- Metric: consecutive passing invocations of the locked crash test command (higher is better,
  count); target 3 of 3. Wall time per invocation is recorded for information only (about 5–9 s,
  load-dependent); nothing is optimised.

## Entries

- 2026-11-24: Load. Branch feature/log-recovery @ c5ce6d1, clean tree. One task (T1).
