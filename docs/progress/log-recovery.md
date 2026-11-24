# Log recovery: progress

Work: the "Log recovery" feature (slug `log-recovery`), stage 2 task list from the launch context
(T1 to T4). Run log: `docs/log-recovery/runlog.md`.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | Shared scan, read-only `inspect`, `LogError::CorruptLog` (crates/log/src/recover.rs) | DONE | bb2b323 | Torn-tail rule (newest segment only), refusal rule, bounded count of valid-looking records after the damage; inspect never changes a byte |
| T2 | Recovering `GroupCommitLog::open` + `recovery()` | DONE | 6276697 | Apply exactly the scan's report (set_len + syncs; delete an empty newest segment); start at last + 1 with no current segment; update the unit test that expected open to refuse |
| T3 | Crash test: 50 consecutive SIGKILL runs on one directory | DONE | 6276697 (code); evidence in run log | The locked acceptance/log-recovery/ac-5-crash.rs is the crash test (re-executed test binary as the child); record the runs and wall time (target ≤ 2 min) |
| T4 | Regression guard: group-commit throughput median ≥ 200,000/s; crash-test wall time ×3 | TODO | | Optimise only if it regressed; stop for discussion if it cannot be restored |

## Log

- 2026-11-24: branch feature/log-recovery from feature/log-api @ fba311f (main ba72ce1 lacks
  crates/log/src/read.rs). Locked acceptance/log-recovery files committed unchanged.
- 2026-11-24: T1 DONE at bb2b323: recover.rs (scan, inspect, RecoveryReport/TornTail), shared decode_record, CorruptLog; 8 recovery tests; workspace 149/0; gate 20/20.
- 2026-11-24: T2 DONE at 6276697: recovering open (recover + Segments::recovered), recovery(); 7 new tests; all five locked log-recovery tests pass; workspace 156/0; gate 20/20.
- 2026-11-24: T3 DONE: the locked 50-run SIGKILL crash test passes in ~5 s (seeds 1795533833503168001, 1795533838408621001; replay verified); a mutation that loses the newest record fails at run 10.
