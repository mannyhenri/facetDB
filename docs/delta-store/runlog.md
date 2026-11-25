# Versioned delta store with tombstones: run log

Experiment journal for the `delta-store` feature. Appended across every task and run; state lives
in `docs/progress/delta-store.md`.

## Contract

- Correctness: the locked `node --test acceptance/delta-store/ac-1-newest-at-or-below.test.mjs`,
  `ac-2-tombstones.test.mjs`, `ac-3-malformed-batches.test.mjs`, `ac-4-point-read-1m.test.mjs`.
  Full suite: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo build --workspace`, `cargo test --workspace`, every `acceptance/*/*.test.mjs` file run one
  by one with NODE_TEST_CONTEXT unset on a committed tree, `./run_gates.sh 0`, `./run_gates.sh 1`,
  `cargo tree --workspace -e normal,dev` with no database crates.
- Metric: nanoseconds per point read at 1,000,000 entries, lower is better: criterion mean
  iteration time of `delta_point_read/entries/1000000` divided by its Elements (1,024 reads).
- Target: < 1,000 ns per read, median of three invocations of
  `cargo bench -p facet-delta --bench point_read -- --noplot` on a committed tree; load average
  recorded beside every number. Workload: 1,000,000 versions over 1,000,000 distinct Int keys
  (rows (id, id*7)), applied in 1,024-row batches (one LSN each), 1,024 random present keys read at
  the newest LSN. Optimize only if the median misses the target.

## Entries

- 2026-11-24: Load. Branch feature/delta-store @ cd7f32d, clean. Two tasks (T1, T2). Scratch
  reference while writing the tests measured 282 ns per read (proof only, not a result).

### T1 DeltaStore — start

- Starting commit 3b69e08 (feature/delta-store), load average 8.54 10.76 16.72.
- Kind: development (no TASK_TARGET; the speed target belongs to T2).
- Acceptance: locked AC-1 (newest version at or below S, Int and Str keys), AC-2 (tombstone reads
  Deleted, distinct from NotInDelta; re-insert visible from its LSN), AC-3 (malformed batches
  rejected whole, store and last LSN unchanged). AC-4 needs T2's bench as well as T1.
- Requirements enumerated: (R1) apply records inserts and updates as row versions and deletes as
  tombstones at the batch LSN; (R2) get(key, S) returns the newest version with LSN <= S of exactly
  that key, by reference; (R3) Deleted vs NotInDelta; (R4) reject LSN 0 and LSN <= last applied;
  (R5) reject a key touched twice in one batch (any mix of insert/update/delete); (R6) reject rows
  that do not fit the schema (missing key, wrong key type) and delete keys of the wrong type;
  (R7) a rejected batch changes nothing, including the last applied LSN; (R8) Int, Str and Bytes
  keys, key in any column; (R9) names pinned by the locked tests: facet_delta::{DeltaStore,
  DeltaRead}, DeltaRead::{Found, Deleted, NotInDelta}, DeltaStore::new(Schema).

### T1 DeltaStore — red, then green

- Unit tests written in `crates/delta/src/store.rs` (tests module) against a stubbed apply
  (`Ok(())`, stores nothing) and get (`NotInDelta`): `cargo test -p facet-delta` →
  `test result: FAILED. 3 passed; 4 failed` (failed: reads_the_newest_version_at_or_below_s_for_every_key_type,
  rejects_malformed_batches_and_changes_nothing, a_read_returns_a_reference_into_the_store,
  an_empty_batch_advances_the_last_lsn).
- First implementation borrowed the caller's key in the seek bound (`Key<'a>(Cow<'a, Value>)`
  relying on map covariance): rejected by the compiler (`lifetime may not live long enough`,
  store.rs get): the range iterator ties the returned row's lifetime to the borrowed key. Rejected
  alternative: a `Borrow<dyn Trait>` composite-key lookup (about 40 lines). Kept: the bound owns a
  copy of the key (`get`, store.rs:149), free for Int keys, one allocation for Str/Bytes.
- Real implementation: `cargo test -p facet-delta` → `test result: ok. 7 passed; 0 failed`.
  Tests are set-based over every key type (Int, Str, Bytes; exhaustive DataType match) × key in
  column 0 and 1: a 17-row (key, S) → expected table (store.rs:239) and a 15-case malformed-batch
  table with the exact DeltaError per case (store.rs:325).
- Full check at 2cdfa2a/10ed9a9: fmt 0, clippy 0, build 0, `cargo test --workspace` 162/0, no
  database crates. Acceptance at 10ed9a9 (load 10.1 → 75.1 during the run): delta-store AC-1..AC-3
  pass; AC-4 public-API part passes (best 515.4 ns per read), bench part fails (no bench until T2,
  expected). Regression: `acceptance/cargo-workspace/ac-1-scaffold-runs.test.mjs` failed,
  "crates/delta/src/lib.rs needs a unit test" (line 4 of its output): T1 had removed the
  `crate_builds` placeholder. Fixed at 7ce4e59 by restoring it. log-append-bench AC-2 and the gates
  also failed in that run (load average 61-75 from unrelated processes plus an orphan, below).
- Orphan found: the linear-scan mutant from proving AC-4 left its test binary
  (`facet-ac_4_point_read_1m-*/.../ac_4_point_read_1m-*`) running at 100% CPU after the harness's
  15-minute spawnSync timeout killed cargo but not cargo's child. Killed (pid 5220). Harness note
  for the record (locked, not editable): a pathologically slow AC-4 implementation leaks that
  process.
- Rerun at 7ce4e59 (clean tree, load 35.6 → 7.0): 38 of 39 acceptance files pass; the only failure
  is delta-store AC-4's bench part (T2). AC-4 public-API part best 636.7 ns per read under load.
  `./run_gates.sh 0` PASS, `./run_gates.sh 1` PASS (cargo test 163 passed, 0 failed).
- Verdict: T1 DONE. Baseline for T2: AC-4 public-API timing 515-637 ns per read at load 10-75
  (regression check only; T1 has no target).

### T2 point_read benchmark — start

- Starting commit 28b8f97, load average { 7.21 12.09 21.28 }.
- Kind: development, then optimization only if the 3-run median misses the target.
  TASK_TARGET: < 1,000 ns per read (criterion mean of delta_point_read/entries/1000000 / Elements),
  the same as OVERALL_TARGET.
- Acceptance: locked AC-4, both parts (public-API timing already passes after T1; the bench part
  fails now: "benchmark source missing: crates/delta/benches/point_read.rs").

### T2 point_read benchmark — develop

- `crates/delta/benches/point_read.rs`: `store()` (point_read.rs:23) builds 1,000,000 versions over
  1,000,000 Int keys in 1,024-row batches before timing; `random_keys()` (point_read.rs:49) draws
  1,024 present keys by a fixed xorshift sequence; `Throughput::Elements(1024)` (point_read.rs:68);
  id `BenchmarkId::new("entries", 1_000_000)` in group `delta_point_read` (point_read.rs:69); every
  read must return exactly (id, id * 7) or the bench panics (point_read.rs:73-78).
  `crates/delta/Cargo.toml`: `criterion.workspace = true` (dev) and `[[bench]] name = "point_read"
  harness = false`. Committed as 26f009a; clippy -D warnings 0, fmt 0.

### T2 point_read benchmark — measure (26f009a, clean tree)

Command per run, each with a fresh CRITERION_HOME:
`cargo bench -p facet-delta --bench point_read -- --noplot`

| Run | ns per read (mean / 1,024) | 95% CI | Load before | Load after |
|---|---|---|---|---|
| 1 | 329.3 | 328.0-330.6 | 6.06 11.34 20.69 | 5.89 11.14 20.50 |
| 2 | 326.8 | 325.5-328.1 | 5.89 11.14 20.50 | 5.60 10.90 20.31 |
| 3 | 326.9 | 325.4-328.5 | 5.60 10.90 20.31 | 5.84 10.69 20.07 |

- Median 326.9 ns per read: target < 1,000 ns MET (about 3x headroom). No optimization run (the
  task says optimize only on a miss); no experiments kept or rejected.
- Machine: MacPro7,1, Xeon W-3265M, 48 logical CPUs, 96 GiB, macOS 26.7, rustc 1.94.0; unrelated
  processes were using several cores (load 5.6-6.1 one-minute).

### T2 — per-task gate (26f009a, clean tree)

- fmt 0, clippy 0, build 0, `cargo test --workspace` 163 passed 0 failed (awk sum), no database
  crates in `cargo tree --workspace -e normal,dev`.
- All 39 `acceptance/*/*.test.mjs` files pass, run one by one with NODE_TEST_CONTEXT unset. Locked
  AC-4: public-API part best 469.3 ns per read (rounds 479.4, 500.5 shown), bench part 334.9 ns per
  read.
- `./run_gates.sh 0` PASS, `./run_gates.sh 1` PASS (cargo test 163 passed, 0 failed).
- Verdict: T2 DONE. Baseline 326.9 ns (first measurement), final 326.9 ns, TASK_TARGET MET.

## Verify Coverage and Evidence (audit at e487a9e)

- Tasks: T1 DONE, T2 DONE (2/2); none skipped, blocked or outstanding.
- Commits: one `[Tn] … — develop and optimize` commit per task (T1 28b8f97, T2 e487a9e). Those two
  hold STATE and RUNLOG only; the code is in the commits before each: T1 2cdfa2a (store.rs, lib.rs)
  and 7ce4e59 (restores `crate_builds`), T2 26f009a (bench, Cargo.toml, Cargo.lock, run-log start).
  Every commit touches only crates/delta, Cargo.lock or the feature's docs.
- TESTS at e487a9e, clean tree (load 7.4 → 10.1): fmt 0, clippy 0, build 0,
  `cargo test --workspace` 163 passed 0 failed (awk sum); all 39 `acceptance/*/*.test.mjs` files
  pass one by one; `./run_gates.sh 0` PASS, `./run_gates.sh 1` PASS (163/0). Locked AC-4: bench
  332.0 ns per read (mean 339,954 ns / 1,024), public-API best 490.9 ns per read.
- Final tree = measured tree: `git diff --stat 26f009a e487a9e` lists only docs/delta-store/runlog.md,
  docs/progress/delta-store.md and todos/delta-store/build-summary.md; no crates/, Cargo.toml or
  Cargo.lock change since the three runs. No experiment worktrees were made.
- Raw criterion output for the three T2 runs (console lines, kept here because the per-run
  CRITERION_HOME directories were removed). Criterion prints its slope estimate, which differs
  slightly from the mean used as the metric:

  | Run | Printed time [low est high] per 1,024 reads | Outliers | Mean (metric) per read |
  |---|---|---|---|
  | 1 | [337.77 µs 339.36 µs 341.24 µs] | 3 of 100 | 329.3 ns |
  | 2 | [338.53 µs 339.26 µs 339.86 µs] | 0 of 100 | 326.8 ns |
  | 3 | [333.43 µs 335.81 µs 337.86 µs] | 1 of 100 | 326.9 ns |

- Metric-bearing task T2: baseline and final are the same 3-run measurement (326.9 ns median,
  MEASURE as contracted, machine identity and load recorded, correctness green, no experiments to
  keep or revert). T1 has no metric.
- Evidence observation (not a defect): the bench re-reads the same 1,024 keys every iteration, so
  their tree paths stay in CPU cache; the locked public-API timing reads 1,048,576 keys drawn over
  all 1M entries and is consistently slower (469-637 ns across four runs, load 5-75). Both are
  under 1,000 ns; the colder figure is the more conservative claim for a point read at 1M entries.
- Issues: none open.
