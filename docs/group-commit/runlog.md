# Group commit: run log

Experiment journal, appended across tasks. Each entry lists the exact command, the commit it ran at,
the machine load, the three last lines, the median, and commits per sync.

## Metric contract

- Metric: `changes_per_sec`, committed single-row changes per second. Higher is better.
- Target: median of three runs ≥ 200,000 (locked `acceptance/group-commit/ac-3-throughput.test.mjs`).
- Workload: 64 writers; each loops committing a one-row orders batch (6 small columns) for 5 s;
  `SyncMode::Fsync` (plain fsync(2): OS-crash safe, not power-loss safe on macOS). The default mode
  stays `Full`.
- Measure: `cargo build --release -p facet-log --example group_commit_throughput`, then three times
  `target/release/examples/group_commit_throughput --writers 64 --seconds 5 --sync fsync`; take the
  median of `changes_per_sec` from each last stdout line.
- Correctness after every experiment: `cargo test -p facet-log`, and locked AC-1 and AC-2.

## Prior evidence (acceptance-test proof, scratch clone, not this branch)

- A reference with Mutex + Condvar `notify_all` reached ~110,000–122,000/s; spin-then-sleep and a
  50–400 µs coalescing wait did no better (80,000–114,000/s).
- Writers parking on an atomic durable LSN, with the log thread unparking only the synced group,
  reached ~301,000–305,000/s.
- A 4 KB append + fsync costs ~0.085 ms here (~740,000/s ceiling): the limit was wake-up cost,
  not the disk.

## Entries

### T1 start — correct slice (development)

- Starting commit: 5a4a454 (`feature/group-commit`).
- Acceptance:
  - Locked AC-1 (`ac-1-grouped-acks`) and AC-2 (`ac-2-segments-in-order`) pass.
  - `./run_gates.sh 0` is green.
  - `acceptance/log-segments/*` still pass.
  - Unit tests cover: the ack invariant (written first), a single writer, rotation under
    concurrency, close/Drop draining, an injected write failure poisoning the log, the default
    options, and the open() directory rules.
- No TASK_TARGET; throughput is measured only as a regression baseline (T3 owns the target).

### T1 verdict — DONE (9af96e1)

Implementation (`crates/log/src/group.rs`, `crates/log/src/segment.rs`):
- `GroupCommitLog`, `CommitOptions` and `SyncMode` (Full = `sync_data`, Fsync = `libc::fsync`).
- Shared crate-private `Segments` (write / rotate / sync); the old segment is synced before rotation.
- Writer-side payload encoding (`encode_payload`); the log thread seals the record with LSN + CRC.
- One Mutex + one Condvar with `notify_all` (the simple design; T3 tunes it).
- The log is poisoned on any write or sync failure, and close/Drop drain and join.
- `LogWriter` keeps its behaviour on top of `Segments` (Full).

Tests written first (`crates/log/tests/group_commit.rs`, 11): they failed with E0432 before the code
existed. They cover: the ack invariant via `check_ack_after_durable`, trace off by default, the
default options, open() rules, a single writer (Full, 5 syncs for 5 commits), rotation under
concurrency (32×30 commits, 4 KiB segments), close and Drop draining, an unused log, and an injected
write failure (read-only dir) poisoning the log for one writer and for 16 concurrent waiters.

Correctness at 9af96e1 (clean tree):
- locked AC-1 `ac-1-grouped-acks`: pass 1 fail 0 (4.1 s, Full)
- locked AC-2 `ac-2-segments-in-order`: pass 1 fail 0 (3.1 s)
- `acceptance/log-segments/ac-1..ac-4`: pass 1 fail 0 each
- `cargo test --workspace`: 117 passed, 0 failed (summed by awk)
- `./run_gates.sh 0`: exit 0, 20 PASS / 0 FAIL

Measurement: not run. MEASURE needs `examples/group_commit_throughput`, which is T2; T1 has no task
target. The baseline is taken in T2 on this code (the design matches the scratch reference that
measured ~110,000–122,000/s).

### T2 start — throughput runner (development, plus the first baseline)

- Starting commit: 948a483.
- Requirements, from the brief:
  - Command: `cargo run --release -p facet-log --example group_commit_throughput -- --writers 64 --seconds 5 --sync fsync`; `--sync full` is accepted too.
  - Runs in a fresh temp directory, removed afterwards.
  - Each writer loops committing a one-row orders batch (6 small columns, generated in-process) until time is up.
  - The last stdout line is exactly `changes_per_sec=<n> commits=<c> syncs=<s> writers=<w> seconds=<elapsed> sync=<fsync|full>`.
  - Bad arguments exit 2 with a usage message.
- No TASK_TARGET; this task records the baseline for T3.

### T2 verdict — DONE (49079aa)

Runner: `crates/log/examples/group_commit_throughput.rs`, with `[[example]] test = true` so `cargo test`
runs its 5 unit tests (defaults, flags in any order, 9 bad inputs, exact result line, a short real
run). They failed with E0425/E0422 before the code existed and pass now. Bad arguments exit 2 with a
usage message.

**Baseline** (T1 design: one Mutex, Condvar notify_all, one write_all per record) at 49079aa.
Command: `cargo build --release -p facet-log --example group_commit_throughput`, then 3 ×
`target/release/examples/group_commit_throughput --writers 64 --seconds 5 --sync fsync`.
Load average 9.30 before, 10.29 after.

    changes_per_sec=69682 commits=348505 syncs=10834 writers=64 seconds=5.001 sync=fsync
    changes_per_sec=65908 commits=329638 syncs=10270 writers=64 seconds=5.001 sync=fsync
    changes_per_sec=69434 commits=347260 syncs=10790 writers=64 seconds=5.001 sync=fsync

- Median **69,434 changes/s**; ~32 commits per sync; ~2,150 syncs/s (~0.46 ms per group).
- The locked AC-3, run separately, fails as expected before T3: median 74,548 (runs 72,840, 74,548,
  76,161).
- Full mode spot check (2 s): `changes_per_sec=1505 commits=3048 syncs=91 … sync=full` (~33 commits
  per 22 ms sync).

Correctness at 49079aa (clean tree):
- locked AC-1 and AC-2: pass; `acceptance/log-segments` AC-1..AC-4: pass;
- `cargo test --workspace`: 122 passed, 0 failed;
- `./run_gates.sh 0`: 20 PASS / 0 FAIL.

Note for T3: the scratch reference with the same wake-up scheme reached ~110,000–122,000/s, but it
wrote one buffer per group. T1 does one write_all syscall per record (~32 per group), which is a
likely part of the gap.

### T3 start — optimise (optimisation)

- Starting commit: 478d5ce (code 49079aa). TASK_TARGET = the overall target: median of 3 runs ≥ 200,000
  changes/s (locked AC-3). Baseline 69,434 (T2).
- Noise: the three baseline runs spread ±3%; across sessions, machine load moved results by ~10%.
  Keep an experiment only if its median beats the current best by > 10%.
- Correctness gates per experiment (run in the experiment worktree):
  - `cargo test -p facet-log` (unit, group_commit, segments and runner tests);
  - locked AC-1 (`ac-1-grouped-acks`) and AC-2 (`ac-2-segments-in-order`).
- Hypotheses, ranked by expected gain, confidence and risk:
  1. E2 — wake-ups: 64 writers block on one Condvar and `notify_all` wakes them all into one mutex.
     Writers park on an atomic durable LSN; the log thread unparks only the threads in the group it
     synced. Expected gain large (scratch: ~110k → ~300k). Risk: lost wake-ups on failure or close.
  2. E1 — one `write_all` per group instead of one per record (~32 syscalls → 1 per group, more
     only on rotation). Expected gain moderate. Risk: low.
  3. E3 — fewer allocations on the log thread (reuse the group Vec). Expected gain small.

#### E2 — park/unpark only the synced group: KEEP (exp/gc-e2 @ 663d367)

- Hypothesis: `notify_all` on one Condvar wakes all 64 writers into one mutex; parking each writer on
  an atomic durable LSN and unparking only the synced group removes the stampede.
- Change: `crates/log/src/group.rs`:
  - each queued `Pending` carries its writer's `Thread`;
  - `durable: AtomicU64` and `failed: AtomicBool` live outside the lock;
  - the log thread traces Durable, stores durable (Release), then unparks the group;
  - on failure it sets failed under the lock, drains the queue and unparks everyone;
  - records are sealed in place (`&mut [Pending]`), with no clone.
- Correctness:
  - `cargo test -p facet-log`: 4 + 11 + 16 + 5 passed, including the 16-waiter failure test;
  - locked AC-1 and AC-2 pass;
  - clippy clean.
- Measurement (load average 6.4 → 5.9):

      changes_per_sec=121553 commits=607923 syncs=9518 writers=64 seconds=5.001 sync=fsync
      changes_per_sec=125963 commits=630013 syncs=9867 writers=64 seconds=5.002 sync=fsync
      changes_per_sec=121907 commits=609755 syncs=9546 writers=64 seconds=5.002 sync=fsync

- Median **121,907** (+75% over 69,434). Commits per sync ≈ 63.9: groups now hold every writer.
- Cycle ≈ 0.525 ms per group against a ~0.085 ms 4 KB fsync. The rest is per-record work on the
  log thread (64 write_all syscalls) plus the wake-to-enqueue round trip. Next: E1 on top of E2.

#### E1 — one write_all per group: KEEP (exp/gc-e1 @ 5cca929, on top of E2)

- Hypothesis: with full groups (~64 per sync), the 64 per-record `write_all` syscalls dominate the
  ~0.525 ms cycle.
- Change: `Segments::write_group` copies a group's records into one reused buffer and writes it
  with one `write_all` per segment. A flush, then sync-old-and-rotate happens at a boundary; the
  rotation rules are unchanged. `Segments::write` (LogWriter) is refactored onto the same
  `fits` / `rotate` / `append_bytes` helpers.
- Correctness:
  - `cargo test -p facet-log`: 4 + 11 + 16 + 5 passed;
  - locked AC-1 and AC-2 pass;
  - log-segments AC-4 (rotation) passes;
  - clippy clean.
- Measurement (load average 6.8 → 8.0):

      changes_per_sec=269984 commits=1350380 syncs=21164 writers=64 seconds=5.002 sync=fsync
      changes_per_sec=265084 commits=1325831 syncs=20773 writers=64 seconds=5.002 sync=fsync
      changes_per_sec=275076 commits=1376144 syncs=21558 writers=64 seconds=5.003 sync=fsync

- Median **269,984** (+121% over E2's 121,907); ~63.8 commits per sync; cycle ≈ 0.236 ms.
- TASK_TARGET met, so optimisation stops here. E3 (allocations) was not tried.

#### Integration into ROOT

- E2 and E1 were cherry-picked onto `feature/group-commit` as 1f59394 and 979ffee (their originals
  are exp/gc-e2 663d367 and exp/gc-e1 5cca929).
- Re-run in ROOT at 979ffee (clean tree, load average 8.3 → 8.0):

      changes_per_sec=291515 commits=1457973 syncs=22825 writers=64 seconds=5.001 sync=fsync
      changes_per_sec=314336 commits=1572132 syncs=24618 writers=64 seconds=5.001 sync=fsync
      changes_per_sec=291862 commits=1459666 syncs=22860 writers=64 seconds=5.001 sync=fsync

- Median **291,862** changes/s; ~63.9 commits per sync.
- Full mode spot check (2 s): `changes_per_sec=2651 commits=5354 syncs=88 … sync=full`.
- Locked AC-3, run alone: pass 1, fail 0 (15.8 s).
- TESTS at 979ffee:
  - locked AC-1 and AC-2 pass;
  - log-segments AC-1..AC-4 pass;
  - `cargo test --workspace` 122 passed, 0 failed;
  - `./run_gates.sh 0` 20 PASS / 0 FAIL;
  - clippy `-D warnings` exit 0.

### T3 verdict — DONE

Baseline 69,434 → final **291,862** changes/s (median of 3, Fsync, 64 writers, one orders row per
commit). Kept: E2 (park/unpark the synced group) and E1 (one write per group). Not tried: E3. The
experiment worktrees gc-e2 and gc-e1 were removed after integration; branches exp/gc-e2 and
exp/gc-e1 were deleted (their commits live on as 1f59394 and 979ffee).

## Audit — coverage and evidence (2026-11-24, at 4d5a77d)

Environment (applies to every measurement in this log): Intel Xeon W-3265M @ 2.70 GHz, 48 logical
CPUs, 96 GiB RAM, macOS 26.7, rustc 1.94.0, Apple PCIe SSD (/System/Volumes/Data). Release build of
`examples/group_commit_throughput`, SyncMode::Fsync, 64 writers, 5 s per run.

Coverage:
- T1, T2 and T3 are DONE in `docs/progress/group-commit.md`.
- Each has a scoped task commit: `[T1]` 948a483, `[T2]` 478d5ce, `[T3]` 4d5a77d.
- Their code landed in the commit before each: 9af96e1; 49079aa; 1f59394 + 979ffee (the
  cherry-picked experiments).
- Nothing is skipped or blocked.

Correctness, TESTS at 4d5a77d (clean tree; code identical to 979ffee, `git diff --quiet 979ffee..HEAD
-- crates Cargo.toml Cargo.lock` → 0):
- `cargo test --workspace`: 122 passed, 0 failed;
- locked AC-1 and AC-2: pass; `acceptance/log-segments` AC-1..AC-4: pass;
- `./run_gates.sh 0`: 20 PASS / 0 FAIL.

Metrics:
- T2 holds the baseline (3 raw lines, median 69,434).
- T3 holds both experiments (3 raw lines each, correctness result, keep decision) and the
  integration re-run on ROOT at 979ffee (median 291,862, locked AC-3 passing).
- All runs used MEASURE.
- T1 is not metric-bearing (no runner yet; recorded).

Final tree reproduces the result: re-measured at 4d5a77d.

- Batch 1, load average 13.7 → 15.8 (a burst from other programs: the Logitech Options+ agent at
  ~92% CPU and comfy-mac Python processes starting):

      changes_per_sec=36821 commits=184230 syncs=3029 writers=64 seconds=5.003 sync=fsync
      changes_per_sec=71064 commits=355462 syncs=5715 writers=64 seconds=5.002 sync=fsync
      changes_per_sec=266815 commits=1334517 syncs=20905 writers=64 seconds=5.002 sync=fsync

  Median 71,064: invalid as a measurement (machine saturated by unrelated work), kept here as
  evidence of load sensitivity.

- Batch 2, load average 12.1 → 11.1:

      changes_per_sec=319616 commits=1598552 syncs=25014 writers=64 seconds=5.001 sync=fsync
      changes_per_sec=309673 commits=1548741 syncs=24234 writers=64 seconds=5.001 sync=fsync
      changes_per_sec=321872 commits=1609806 syncs=25184 writers=64 seconds=5.001 sync=fsync

  Median **319,616**: confirms the reported final (291,862) on the retained tree.

Risk carried forward: the locked AC-3 is load-sensitive. A burst of unrelated CPU load during a
NeonCore run can push the median below 200,000 (batch 1). It is not a code regression; re-run on a
quieter machine.
