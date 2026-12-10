# Group commit: progress

Work: the "Group commit" feature (slug `group-commit`), stage 2 task list from the launch context
(T1 to T3). Run log: `docs/group-commit/runlog.md`.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | Correct slice: GroupCommitLog, CommitOptions, SyncMode, log thread, rotation sync, poisoning, close/Drop drain, writer-side encoding; ack invariant test first; unit tests | DONE | 9af96e1 | Done when locked AC-1 and AC-2 pass, `./run_gates.sh 0` is green and acceptance/log-segments passes |
| T2 | Throughput runner `crates/log/examples/group_commit_throughput.rs` | DONE | 49079aa | Flags, one orders row per commit, last-line format exactly as in the brief |
| T3 | Optimise to a median ≥ 200,000 changes/s (locked AC-3) | DONE | 979ffee | Stop for discussion if not reached after the fair levers |

## Log

- 2026-11-24: branch `feature/group-commit` from `feature/log-segments` @ eb91d1a (main 220a393 lacks
  `crates/log/src/segment.rs`). Locked `acceptance/group-commit/*` committed unchanged.
- 2026-11-24: T1 DONE at 9af96e1. Locked AC-1/AC-2 pass, log-segments passes, 117 workspace tests, gate 20/20. Baseline throughput deferred to T2 (needs the runner).
- 2026-11-24: T2 DONE at 49079aa. Runner + 5 unit tests; baseline median 69,434 changes/s (fsync, 64 writers, ~32 commits/sync). Correctness green (AC-1/AC-2, log-segments, 122 workspace tests, gate 20/20).
- 2026-11-24: T3 DONE at 979ffee. Kept E2 (park/unpark) and E1 (one write per group): median 69,434 → 291,862 changes/s; locked AC-3 passes; all correctness gates green.
