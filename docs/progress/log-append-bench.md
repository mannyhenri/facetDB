# Log append throughput benchmark: progress

Work: the "Log append throughput benchmark" feature (slug `log-append-bench`), stage 2 task list
from the launch context (T1 to T3). Run log: `docs/log-append-bench/runlog.md`. Branch:
feature/log-append-bench, created from feature/log-recovery.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | Criterion benchmark crates/log/benches/append_throughput.rs (log_append/writers/{1,8,64}) | DONE | eb0b5ce | iter_custom timing only the appends; Throughput::Elements; SyncMode::Fsync; one orders row per append; criterion dev-dependency and [[bench]]; small sample_size/measurement_time; locked AC-1/AC-2 pass |
| T2 | Measure: three bench invocations, docs/log-append-bench/results.md | DONE | d684dc7 | Committed tree; load average, commit, sync mode, appends/s per writer count, median; stop for discussion if 64 writers < 200,000/s on a quiet machine |
| T3 | Phase 1 gate: run_gates.sh phase 1, scripts/run-gates.test.mjs, README; record_gate.sh 1 | DONE | db6680d, 3dfcce1; 7341f4f Phase 1: gate passed | Depends on T1 (log-append-bench acceptance dir must pass); --decision for plain-fsync measurement; ./run_gates.sh 0 still passes |

## Log

- 2026-11-24: loaded from the launch context; three tasks. Branch feature/log-append-bench @ ae809be (locked acceptance/log-append-bench files committed unchanged).
- 2026-11-24: T1 DONE at eb0b5ce: benchmark passes locked AC-1/AC-2 (64 writers 299,541 / 297,247 appends/s, fsync); self-check catches the one-thread false pass; workspace 156/0; 35/35 acceptance files; gate 0 PASS.
- 2026-11-24: T2 DONE: three runs at 5030c04, median 64 writers 301,010 appends/s (fsync; 8: 106,505; 1: 19,342), load ~4.5; results.md written.
- 2026-11-24: T3 DONE: phase 1 defined (db6680d), ./run_gates.sh 1 PASS (22 checks), recorded as 7341f4f `Phase 1: gate passed`; phase 0 still PASS. All tasks done.
