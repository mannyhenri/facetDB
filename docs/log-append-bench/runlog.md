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
