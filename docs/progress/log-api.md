# Log API: progress

Work: the "Log API: append, last_durable, read_from" feature (slug `log-api`), stage 2 task list from the
launch context (T1 to T5). Run log: `docs/log-api/runlog.md`.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | Promote cmp_values to one shared, re-exported core helper; check_same_rows uses it | DONE | e07dba3 | No behaviour change; keep its set tests, including the 6×6 kind test |
| T2 | `append` and `last_durable` on GroupCommitLog | DONE | 23303ad | append and commit share one implementation; last_durable is one Acquire load |
| T3 | `read_from(from)`, bounded by S = last_durable() at the call | DONE | 1e1caee | Bounded segment reader (torn tail beyond S is not an error); document and test poisoned-log behaviour |
| T4 | Replay helper `facet_check::replay` built only on read_from | DONE | 4425c0a | Last write wins; missing-key delete or update is a no-op; sorted by primary key |
| T5 | Regression guard: group-commit throughput median ≥ 200,000/s | DONE | a57653a (measured) | Optimise only if it regressed; stop for discussion if it cannot be restored |

## Log

- 2026-11-24: branch feature/log-api from feature/group-commit @ 1ed9c2e (main ba72ce1 lacks
  crates/log/src/group.rs). Locked acceptance/log-api files committed unchanged.
- 2026-11-24: T1 DONE at e07dba3: `facet_core::cmp_values` (crates/core/src/order.rs), used by check_same_rows; workspace 123/0, gate 20/20.
- 2026-11-24: T2 DONE at 23303ad: append (commit delegates to it) and last_durable; locked log-api AC-1 passes; workspace 127/0; gate 20/20; throughput median 312,300.
- 2026-11-24: T3 DONE at 1e1caee: read_from + ReadFrom (read.rs) + bounded reader + MissingRecord; locked log-api AC-1 and AC-2 pass; workspace 135/0; gate 20/20; throughput median 282,167 under load.
- 2026-11-24: T4 DONE at 4425c0a: facet_check::replay (crates/check/src/replay.rs) over read_from, Key ordered by cmp_values; all three locked log-api tests pass; workspace 141/0; gate 20/20; throughput median 285,837 under load.
- 2026-11-24: T5 DONE: median 314,273 changes/s at a57653a (load 9.8 → 8.4), locked group-commit AC-3 passes; no optimisation needed. Hand-off: todos/log-api/build-summary.md.
