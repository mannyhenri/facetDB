# Crash test for the log: build summary

Verdict: **delivered by the existing locked test.** No code was written for this feature: the
person chose to close it as delivered, and the crash test is the locked
`acceptance/log-recovery/ac-5-crash.rs` from the Log recovery feature (branch feature/log-recovery,
not merged into main yet). Run log: `docs/crash-test/runlog.md`. Progress: `docs/progress/crash-test.md`.

## Runs (2026-11-24, HEAD 15b6b0d, clean tree, NODE_TEST_CONTEXT unset)

Command, from the repo root: `node --test acceptance/log-recovery/ac-5-crash.test.mjs`
(each invocation is 50 consecutive SIGKILL-and-reopen runs).

| Invocation | Exit | Pass / fail | Duration |
|---|---|---|---|
| 1 | 0 | 1 / 0 | 12,880 ms |
| 2 | 0 | 1 / 0 | 18,193 ms |
| 3 | 0 | 1 / 0 | 7,687 ms |

3 of 3 passed. The machine was heavily loaded (load average 28.3 before, 29.0 after, against about
4–7 for the earlier 5–9 s runs), which explains the longer durations; nothing was tuned. The seeds
are not shown: the harness prints the Rust test's stderr only on failure.

## Invariant: everything else stays green (same HEAD, same tree)

- `sh -c 'cargo test --workspace 2>&1'`: exit 0, 156 passed, 0 failed (summed with awk over every
  `test result` line).
- Every `acceptance/*/*.test.mjs` file run one at a time: 33 of 33 exit 0, no failures (including
  the locked group-commit AC-3 throughput test and the cargo-workspace clean-tree test).
- `git diff 13455ac -- acceptance crates` is empty: nothing under acceptance/ or crates/ changed.

## What the test covers, against the planning document's wording

| Planning document | Where in acceptance/log-recovery/ac-5-crash.rs |
|---|---|
| A child process appends batches | The test binary re-executes itself as the child (`Command::new(&exe)`, lines 112–119); the child opens the log and appends orders from 8 threads (`crash_child_process`, lines 60–84; `CHILD_THREADS = 8`, line 27) |
| and records each acknowledged LSN to a pipe | After each `append` returns Ok, the child writes `acked <lsn> <id>` to stdout (lines 76–79), which is a pipe (`Stdio::piped()`, line 116); the parent keeps complete lines only (lines 122–133) |
| The parent kills it at a random moment | K from a seeded xorshift (`1 + rng.next() % 3000`, line 111; K = 0 on runs 10, 20, …, 50, so the kill can land during recovery); SIGKILL after K acknowledgements (line 147); replay with `FACET_CRASH_SEED` (lines 98–102) |
| reopens the log | `GroupCommitLog::open` on the same directory (lines 167–168) |
| checks every acknowledged LSN is present | Highest acknowledged LSN <= `last_durable()` (lines 171–173); `read_from(1)` is exactly 1..=last_durable, gapless (lines 174–180); each acknowledged record equals the order the child wrote (lines 181–185) |
| 50 consecutive runs | `RUNS = 50` on one directory (lines 26, 110); at least 45 runs must see an acknowledgement (line 191) |
| A commit is acknowledged only after its log record is on disk | Proven from outside: an acknowledged LSN missing after SIGKILL fails lines 172 or 184; Fsync mode (line 45) |

Beyond the document: appends continue at last_durable + 1 after every reopen (lines 186–187) and
close is Ok (line 189).

## Known limit (noted, not fixed)

The parent's own write after each reopen (`order(u64::MAX - run)`, line 186) is checked in the next
run by LSN only: `last >= parent_appended` (line 170), not by its contents. The child's
acknowledged records are compared in full (lines 181–185). Closing this was offered in scoping and
the person chose not to; the file is locked.

## Not done (out of scope)

No second crash test, no change to crates/log, no throughput benchmark, no removal of this feature
from the NeonCore list.
