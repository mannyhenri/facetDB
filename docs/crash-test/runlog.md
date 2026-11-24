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

### T1 Confirm the locked crash test — start

- Starting commit: 13455ac (feature/log-recovery), clean tree.
- Acceptance: AC-1, `node --test acceptance/log-recovery/ac-5-crash.test.mjs` exits 0 (pass 1,
  fail 0); the test asserts 50 consecutive SIGKILL-and-reopen runs.
- Kind: verification only (no development, no optimisation; the person chose to close the feature
  as delivered). No TASK_TARGET; OVERALL_TARGET 3 of 3 invocations pass.

### T1 — runs (HEAD 15b6b0d, clean, NODE_TEST_CONTEXT unset)

```
load before: { 28.32 17.39 14.21 }
crash run 1: exit 0 ℹ pass 1 ℹ fail 0 ℹ duration_ms 12879.536926
crash run 2: exit 0 ℹ pass 1 ℹ fail 0 ℹ duration_ms 18193.46022
crash run 3: exit 0 ℹ pass 1 ℹ fail 0 ℹ duration_ms 7686.911718
load after crash: { 28.95 19.05 14.97 }
cargo test --workspace exit 0 passed/failed 156 0
acceptance/*/*.test.mjs, one at a time: 33 files, all exit 0, fail 0
HEAD 15b6b0d dirty=[]
```

Baseline: none (first measurement for this feature). Final: 3 of 3 invocations pass. Durations are
longer than the earlier 5–9 s because of machine load (~28 vs ~4–7); nothing tuned. No experiments,
none kept or rejected. Coverage mapping with checked citations: todos/crash-test/build-summary.md.

### T1 — verdict

DONE: OVERALL_TARGET 3 of 3 met; AC-1 command exits 0; workspace 156/0; 33/33 acceptance files
green; acceptance/ and crates/ unchanged. Known limit recorded, not fixed: the parent's own write
is checked by LSN only (ac-5-crash.rs:170).

## Coverage and evidence audit (2026-11-24, HEAD 833cde4, clean tree)

- Tasks: T1 DONE (docs/progress/crash-test.md), 1 of 1; none skipped, blocked or outstanding.
- Commits: one scoped task commit, 2d9d2f1 `[T1] Confirm the locked crash test — develop and
  optimize` (run log, progress doc, build summary only); WIP commits 13455ac, 15b6b0d, 833cde4 touch
  only docs. `git diff 13455ac -- acceptance crates` is empty.
- TESTS re-run on the final tree (load 5.97): `node --test acceptance/log-recovery/ac-5-crash.test.mjs`
  exit 0, pass 1 fail 0, 8,562 ms; `cargo test --workspace` exit 0, 156 passed 0 failed (awk sum).
- Metric: 3 of 3 invocations at 15b6b0d, plus this fourth at 833cde4, which differs from 15b6b0d
  only in docs/ and todos/: 4 of 4. Raw samples, load and HEAD are in the T1 entries above. No
  experiments, so no keep/revert decisions or abandoned worktrees.
- Evidence gap (accepted): the seeds of the passing runs are not recorded; the harness prints the
  Rust test's stderr only on failure.
