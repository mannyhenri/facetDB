# Crash test for the log: progress

Work: the "Crash test for the log" feature (slug `crash-test`), stage 1 task list from the launch
context (T1). No code changes: the person chose to close this feature as delivered. Run log:
`docs/crash-test/runlog.md`. Branch: feature/log-recovery (the locked crash test exists only there).

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | Confirm the locked crash test (acceptance/log-recovery/ac-5-crash.test.mjs) | TODO | | Run ×3 on a clean tree with NODE_TEST_CONTEXT unset; map ac-5-crash.rs to the planning document's wording with checked citations; note the LSN-only check of the parent's own write; cargo test --workspace and every other acceptance file stay green; hand-off todos/crash-test/build-summary.md |

## Log

- 2026-11-24: loaded from the launch context; one task. Branch feature/log-recovery @ c5ce6d1, clean.
