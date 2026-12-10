# Log append throughput benchmark: run log

Experiment journal for the `log-append-bench` feature. Appended across every task and run; state
lives in `docs/progress/log-append-bench.md`.

## Contract

- Correctness: `node --test acceptance/log-append-bench/ac-1-three-writer-counts.test.mjs`,
  `node --test acceptance/log-append-bench/ac-2-64-writers-200k.test.mjs` (locked), and
  `./run_gates.sh 1` (AC-3). Full suite: `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, every
  `acceptance/*/*.test.mjs` file run one by one with NODE_TEST_CONTEXT unset, `./run_gates.sh 0`.
- Metric: appends per second at 64 writers (log_append/writers/64, Elements per iteration /
  criterion mean), higher is better, SyncMode::Fsync, one orders row per append.
- Target: >= 200,000 appends/s, median of three invocations of
  `cargo bench -p facet-log --bench append_throughput` on a committed tree; 1 and 8 writers recorded
  with it. Load average recorded beside every number. A miss on a quiet machine stops for
  discussion (tuning crates/log is out of scope).

## Entries

- 2026-11-24: Load. Branch feature/log-append-bench @ ae809be, clean. Three tasks (T1, T2, T3).

### T1 Criterion benchmark — start

- Starting commit: 49c5015 (feature/log-append-bench), clean tree.
- Acceptance: locked AC-1 (`acceptance/log-append-bench/ac-1-three-writer-counts.test.mjs`: the run
  records exactly log_append/writers/{1,8,64}, each with an Elements throughput and a positive mean)
  and AC-2 (`ac-2-64-writers-200k.test.mjs`: GroupCommitLog + SyncMode::Fsync in the source, no
  SyncMode::Full; writers/64 >= 200,000 appends/s).
- Kind: development (the benchmark does not exist). No TASK_TARGET of its own beyond AC-2; the
  three-run median is T2.
- Failing first: both locked tests were run before any work and fail (AC-1: `no bench target named
  append_throughput in facet-log`; AC-2: `benchmark source missing`), recorded at test writing
  (ae809be) and by NeonCore (3/3 failing).

### T1 — build and runs

- Wrote crates/log/benches/append_throughput.rs: group log_append, BenchmarkId::new("writers", n)
  for n in 1, 8, 64; Throughput::Elements(n × 256) (APPENDS_PER_WRITER, line 21); iter_custom times
  only the appends (append_iters, line 60); one GroupCommitLog per sample in SyncMode::Fsync
  (line 65) in a fresh temp dir; one orders row per append (same shape as
  examples/group_commit_throughput.rs); sample_size 10, warm-up 1 s, measurement 3 s (line 96).
  After each sample it asserts the appends it claims all happened and are durable (lines 86–87).
  crates/log/Cargo.toml: criterion.workspace = true (dev) and [[bench]] append_throughput,
  harness = false. Committed eb0b5ce before running acceptance tests.
- Locked tests at eb0b5ce (load 4.20 → 4.91):

```
ac-1-three-writer-counts exit 0 pass 1 fail 0 (29,345 ms incl. build)
  log_append/writers/1: 20963 appends/s (256 appends per iteration, mean 12.212 ms)
  log_append/writers/8: 109191 appends/s (2048 appends per iteration, mean 18.756 ms)
  log_append/writers/64: 299541 appends/s (16384 appends per iteration, mean 54.697 ms)
ac-2-64-writers-200k exit 0 pass 1 fail 0 (5,247 ms)
  log_append/writers/64: 297247 appends/s (16384 appends per iteration, mean 55.119 ms), sync=fsync
```

- Mutation (the false pass found when the tests were written: only one thread appends while
  Elements claims 64 writers' appends): AC-2 now fails, `panicked at
  crates/log/benches/append_throughput.rs:86:5: assertion left == right failed`. Reverted with git
  checkout.
- Full suite at eb0b5ce, clean tree (load 4.70 before, 6.88 after): cargo fmt --check exit 0;
  clippy -D warnings exit 0; cargo test --workspace exit 0, 156 passed 0 failed (awk sum); every
  acceptance/*/*.test.mjs one by one: 35 files, all exit 0, fail 0; ./run_gates.sh 0 exit 0
  `phase 0: PASS`.

### T1 — verdict

DONE. Baseline: none (no benchmark existed). Final at eb0b5ce: 64 writers 299,541 and 297,247
appends/s (sync=fsync), 8 writers 109,191, 1 writer 20,963. AC-1 and AC-2 pass. No experiments, so
none kept or rejected; no crates/log source change. The three-run median is T2.

### T2 Measure — start

- Starting commit: 08557a3 (feature/log-append-bench), clean tree; benchmark code at eb0b5ce.
- Acceptance: three invocations of `cargo bench -p facet-log --bench append_throughput` on a
  committed tree, load average, commit, sync mode and appends/s for 1, 8, 64 writers each;
  docs/log-append-bench/results.md with the command and the median.
- Kind: measurement (OVERALL_TARGET: median at 64 writers >= 200,000 appends/s). No optimisation
  unless the target is missed on a quiet machine, and then stop for discussion.

### T2 — runs (raw)

```
HEAD 5030c04 dirty=[]
machine: MacPro7,1 | Intel(R) Xeon(R) W-3265M CPU @ 2.70GHz | 48 logical CPUs | 96 GiB | macOS 26.7 | rustc 1.94.0 (4a4ef493e 2026-03-02)
run 1 start 2026-11-24T23:14:03Z load { 4.85 7.45 6.40 }
run 1 exit 0 load { 4.65 7.23 6.34 }
  writers=1 appends_per_sec=19628 elements=256 mean_ms=13.043 ci95_ms=[12.455, 14.002] sync=fsync
  writers=8 appends_per_sec=106505 elements=2048 mean_ms=19.229 ci95_ms=[18.582, 20.012] sync=fsync
  writers=64 appends_per_sec=301010 elements=16384 mean_ms=54.430 ci95_ms=[53.455, 55.426] sync=fsync
  | log_append/writers/1    time:   [12.348 ms 12.722 ms 13.702 ms]
  |                         thrpt:  [18.684 Kelem/s 20.122 Kelem/s 20.733 Kelem/s]
  | log_append/writers/8    time:   [18.446 ms 19.090 ms 19.683 ms]
  |                         thrpt:  [104.05 Kelem/s 107.28 Kelem/s 111.02 Kelem/s]
  | log_append/writers/64   time:   [52.732 ms 53.198 ms 54.235 ms]
  |                         thrpt:  [302.09 Kelem/s 307.98 Kelem/s 310.70 Kelem/s]
run 2 start 2026-11-24T23:14:21Z load { 4.65 7.23 6.34 }
run 2 exit 0 load { 4.35 7.04 6.29 }
  writers=1 appends_per_sec=19342 elements=256 mean_ms=13.236 ci95_ms=[12.666, 13.781] sync=fsync
  writers=8 appends_per_sec=106973 elements=2048 mean_ms=19.145 ci95_ms=[18.602, 19.745] sync=fsync
  writers=64 appends_per_sec=290239 elements=16384 mean_ms=56.450 ci95_ms=[53.039, 62.034] sync=fsync
  | log_append/writers/1    time:   [12.264 ms 12.691 ms 13.310 ms]
  |                         thrpt:  [19.234 Kelem/s 20.172 Kelem/s 20.873 Kelem/s]
  |                         thrpt:  [-7.8746% -1.4582% +7.3925%]
  | log_append/writers/8    time:   [18.396 ms 18.883 ms 19.685 ms]
  |                         thrpt:  [104.04 Kelem/s 108.46 Kelem/s 111.33 Kelem/s]
  |                         thrpt:  [-4.2832% +0.4388% +5.4806%]
  | log_append/writers/64   time:   [54.013 ms 59.079 ms 67.957 ms]
  |                         thrpt:  [241.09 Kelem/s 277.32 Kelem/s 303.34 Kelem/s]
  |                         thrpt:  [-12.923% -3.5783% +3.1059%]
run 3 start 2026-11-24T23:14:37Z load { 4.35 7.04 6.29 }
run 3 exit 0 load { 4.83 7.01 6.29 }
  writers=1 appends_per_sec=19107 elements=256 mean_ms=13.398 ci95_ms=[12.768, 14.093] sync=fsync
  writers=8 appends_per_sec=106083 elements=2048 mean_ms=19.306 ci95_ms=[18.552, 20.180] sync=fsync
  writers=64 appends_per_sec=302113 elements=16384 mean_ms=54.231 ci95_ms=[53.304, 55.268] sync=fsync
  | log_append/writers/1    time:   [12.621 ms 13.521 ms 14.547 ms]
  |                         thrpt:  [17.598 Kelem/s 18.933 Kelem/s 20.284 Kelem/s]
  |                         thrpt:  [-7.6047% -1.2125% +5.6615%]
  | log_append/writers/8    time:   [18.484 ms 19.496 ms 20.779 ms]
  |                         thrpt:  [98.559 Kelem/s 105.05 Kelem/s 110.80 Kelem/s]
  |                         thrpt:  [-6.1173% -0.8321% +4.0704%]
  | log_append/writers/64   time:   [52.734 ms 53.858 ms 55.572 ms]
  |                         thrpt:  [294.83 Kelem/s 304.21 Kelem/s 310.69 Kelem/s]
  |                         thrpt:  [-2.6663% +4.0913% +14.822%]
HEAD 5030c04 dirty=[]
DONE
```

Median appends/s (mean-based, as the locked tests compute): 1 writer 19,342; 8 writers 106,505;
64 writers 301,010 (runs 301,010 / 290,239 / 302,113). Target >= 200,000 met by the median and by
every run. Load 4.35-4.85 throughout. Written up in docs/log-append-bench/results.md.

### T2 — verdict

DONE. Baseline (T1, eb0b5ce, single runs): 64 writers 299,541 / 297,247. Final (three-run
median at 5030c04): 301,010 appends/s, sync=fsync. OVERALL_TARGET met. No experiments; no code
changed.

### T3 Phase 1 gate — start

- Starting commit: 7aa2b9f (feature/log-append-bench), clean tree. Depends on T1 (done).
- Acceptance: AC-3 `./run_gates.sh 1` exits 0 with last line `phase 1: PASS`, running the shared
  checks plus acceptance dirs log-segments group-commit log-api log-recovery log-append-bench;
  scripts/run-gates.test.mjs and README "Phase gates" match; `scripts/record_gate.sh 1` records the
  gate in PROGRESS.md and commits `Phase 1: gate passed`; `./run_gates.sh 0` still passes.
- Kind: development (gate definition), no metric.

### T3 — build and gate run

- run_gates.sh: `1) acceptance_dirs="log-segments group-commit log-api log-recovery log-append-bench" ;;`.
  README "Phase gates" lists the defined gates (0 and 1) and says phases 2-7 are still undefined.
  scripts/run-gates.test.mjs: phases 2-7 undefined; two new tests: phase 1 runs the shared checks
  then exactly the Phase 1 dirs (Phase 0 dirs hold a failing file and must not run), and a missing
  Phase 1 dir fails the gate. Fail first: against the old run_gates.sh, 16 pass / 2 fail (the two
  new tests); with the change 18/18. Committed db6680d before running the gate.
- Gate run at db6680d, clean tree (load 5.68 at start):

```
HEAD db6680d dirty=[] load { 5.68 6.38 6.15 } start 23:17:38Z
run_gates 1 exit 0 end 23:19:24Z
PASS cargo fmt --all --check
PASS cargo clippy --workspace --all-targets -- -D warnings
PASS cargo build --workspace
PASS cargo test --workspace
    cargo test: 156 passed, 0 failed
PASS forbidden crates (cargo tree --workspace -e normal,dev)
PASS acceptance/log-segments/ac-1-record-format.test.mjs
PASS acceptance/log-segments/ac-2-round-trip.test.mjs
PASS acceptance/log-segments/ac-3-corruption.test.mjs
PASS acceptance/log-segments/ac-4-rotation.test.mjs
PASS acceptance/group-commit/ac-1-grouped-acks.test.mjs
PASS acceptance/group-commit/ac-2-segments-in-order.test.mjs
PASS acceptance/group-commit/ac-3-throughput.test.mjs
PASS acceptance/log-api/ac-1-append-last-durable.test.mjs
PASS acceptance/log-api/ac-2-read-from.test.mjs
PASS acceptance/log-api/ac-3-replay.test.mjs
PASS acceptance/log-recovery/ac-1-torn-tail.test.mjs
PASS acceptance/log-recovery/ac-2-last-durable.test.mjs
PASS acceptance/log-recovery/ac-3-refuse-older-damage.test.mjs
PASS acceptance/log-recovery/ac-4-holes.test.mjs
PASS acceptance/log-recovery/ac-5-crash.test.mjs
PASS acceptance/log-append-bench/ac-1-three-writer-counts.test.mjs
PASS acceptance/log-append-bench/ac-2-64-writers-200k.test.mjs
phase 1: PASS
run_gates 0 exit 0 phase 0: PASS
run-gates unit exit 0 ℹ pass 18 ℹ fail 0 
acceptance/run-gates-script/ac-1-phase0-clean-checkout.test.mjs exit 0 ℹ pass 1 ℹ fail 0 
acceptance/run-gates-script/ac-2-failing-check-exits-nonzero.test.mjs exit 0 ℹ pass 2 ℹ fail 0 
acceptance/run-gates-script/ac-3-invalid-phase-usage-error.test.mjs exit 0 ℹ pass 1 ℹ fail 0 
acceptance/progress-tracking/ac-1-schedule-and-decisions.test.mjs exit 0 ℹ pass 1 ℹ fail 0 
acceptance/progress-tracking/ac-2-record-passed-gate.test.mjs exit 0 ℹ pass 2 ℹ fail 0 
acceptance/progress-tracking/ac-3-overrun-requires-cut.test.mjs exit 0 ℹ pass 2 ℹ fail 0 
HEAD db6680d dirty=[] load { 7.82 22.35 20.53 }
DONE
```

- Phase 1: 22 checks, all PASS, 1 min 46 s. Phase 0 still PASS. Locked run-gates-script and
  progress-tracking acceptance tests still pass.

### T3 — gate recorded

- `scripts/record_gate.sh 1` with three --decision lines (plain-fsync measurement mode; benchmark in
  crates/log/benches; crash test built as Log recovery's AC-5), load 6.95 at start: re-ran
  ./run_gates.sh 1 → `phase 1: PASS (22 checks; cargo test: 156 passed, 0 failed)`, appended
  `### Phase 1` (time spent 1579 min since `Phase 0: gate passed` 2ac7c42) and the three decisions
  to PROGRESS.md, committed PROGRESS.md alone as 7341f4f `Phase 1: gate passed`.
- results.md now states why the benchmark lives in crates/log/benches (cited by the second decision).

### T3 — verdict

DONE. AC-3 `./run_gates.sh 1` exit 0, `phase 1: PASS`, twice (db6680d and inside record_gate.sh).
Phase 0 still PASS; run-gates unit tests 18/18; run-gates-script and progress-tracking acceptance
tests pass. No metric for this task.

## Coverage and evidence audit (2026-11-24, HEAD 66d3be1, clean tree)

- Tasks (docs/progress/log-append-bench.md): T1, T2, T3 DONE, 3 of 3; none skipped, blocked or
  outstanding.
- Commits: one `[T<n>] … — develop and optimize` commit per task (08557a3, d684dc7, 3dfcce1). The
  code itself landed in commits made before the tests ran, as the clean-tree rule requires:
  eb0b5ce (benchmark, labelled WIP) for T1 and db6680d (gate definition) for T3; 7341f4f is the
  `Phase 1: gate passed` record. T2 changed no code.
- Retained tree = measured tree: `git diff eb0b5ce -- crates Cargo.lock` is empty, so the
  benchmark measured in T2 (5030c04) is the one at HEAD; `git diff ae809be -- acceptance` is empty
  (locked files unchanged). No experiments, no worktrees.
- TESTS re-run at 66d3be1 (load 4.61 → 7.55): AC-1 exit 0 pass 1 (1 writer 18,614, 8 writers
  101,833, 64 writers 300,392 appends/s); AC-2 exit 0 pass 1 (64 writers 291,790 appends/s,
  sync=fsync); `./run_gates.sh 1` exit 0, 22 PASS 0 FAIL, cargo test 156 passed 0 failed,
  `phase 1: PASS`.
- Metric: baseline (T1 at eb0b5ce, single runs) 299,541 / 297,247 → final median (T2, 3 runs at
  5030c04) 301,010 appends/s at 64 writers, sync=fsync; target >= 200,000 MET. Raw outputs,
  machine, load and command are in the T2 section; this audit's run agrees (291,790-300,392).
- Gaps: none blocking. The T1 baseline is single runs, the final a median of three, same command
  and machine (comparable, not identical in sampling).
