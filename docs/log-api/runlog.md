# Log API: run log

Running journal, appended across tasks. Each entry lists the exact commands, the commit they ran
at, and the raw results.

## Metric contract

- This feature is not an optimisation target. The metric is a regression guard (T5).
- Metric: `changes_per_sec`, committed single-row changes per second. Higher is better.
- Target: median of three runs ≥ 200,000 (locked `acceptance/group-commit/ac-3-throughput.test.mjs`).
  The group-commit baseline was a median of 291,862 at 979ffee (`docs/group-commit/runlog.md`).
- Workload: 64 writers, each committing a one-row orders batch for 5 s, `SyncMode::Fsync`.
- Measure: `cargo build --release -p facet-log --example group_commit_throughput`, then three times
  `target/release/examples/group_commit_throughput --writers 64 --seconds 5 --sync fsync`; take the
  median of `changes_per_sec` from each last stdout line. Record the load average before and after.
- Correctness (TESTS): `cargo test --workspace`, the locked acceptance/log-api,
  acceptance/group-commit AC-1/AC-2 and acceptance/log-segments tests, and `./run_gates.sh 0`.

## Prior evidence (acceptance-test proof, scratch clone, not this branch)

- A throwaway reference implementation passed AC-1 (1/1), AC-2 (1/1) and AC-3 (2/2).
- Five deliberately broken copies each failed the intended assertion:
  - last_durable ahead of the sync (AC-1);
  - read_from not skipping below `from` (AC-2);
  - a lazy read_from bounded per segment (AC-2);
  - replay ignoring deletes (AC-3);
  - replay not sorting (AC-3).

## Entries

### T1 start — promote cmp_values (development)

- Starting commit: 8bb5334. No TASK_TARGET (not metric-bearing).
- Requirements:
  - one total order on `Value`, public and re-exported as `facet_core::cmp_values`;
  - `check_same_rows` uses it;
  - no behaviour change: NaN equals NaN, `0.0` ≠ `-0.0`, kinds ordered Int < Float < Str < Bytes <
    Vector < Null;
  - the existing set tests are kept, including the 6×6 kind test.
- Failing test first: `crates/core/tests/cmp_values.rs` imports `facet_core::cmp_values`.
