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
