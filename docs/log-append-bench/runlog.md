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
