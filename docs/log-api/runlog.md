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
- Red: `cargo test -p facet-core --test cmp_values` → `error[E0432]: unresolved import
  facet_core::cmp_values`.
- Change:
  - the function (unchanged body) and its two set tests moved from `invariants.rs` to the new
    private module `crates/core/src/order.rs`;
  - `pub use order::cmp_values` in `lib.rs`;
  - `invariants.rs` imports `crate::cmp_values` for `check_same_rows`, `run_end` and `rows_equal`.
- Green: `cargo test -p facet-core` → 54 unit tests pass (including `order::tests::
  cmp_values_orders_kinds_and_is_bitwise_for_floats` and
  `cmp_values_orders_every_pair_of_kinds_by_rank`), the new integration test 1/1, doctests 1/1.

### T1 verdict — DONE (e07dba3)

TESTS at 56a8b69 (clean tree):
- `cargo fmt --all --check` exit 0; `cargo clippy --workspace --all-targets -- -D warnings` exit 0.
- `cargo test --workspace`: 123 passed, 0 failed (122 before, plus the new integration test).
- acceptance/group-commit AC-1 and AC-2 pass; acceptance/log-segments AC-1..AC-4 pass.
- `./run_gates.sh 0`: 20 PASS / 0 FAIL.
- acceptance/log-api AC-1..AC-3 still fail (`append`, `read_from` and `facet_check::replay` come in
  T2–T4), as expected.

Measurement: not applicable. T1 does not touch facet-log; T5 owns the throughput regression guard.

### T2 start — append and last_durable (development)

- Starting commit: 1c27e79. No TASK_TARGET; T5 re-measures throughput.
- Requirements:
  - `GroupCommitLog::append(&batch)` and `commit(&batch)` share one implementation, so they share
    the LSN sequence and the durability rule;
  - `last_durable()` is one Acquire load of the durable atomic: `Lsn(0)` on a fresh log, never
    decreasing, never ahead of a sync (every non-zero value is an LSN traced `Durable`);
  - after a failure it stays at the last successful sync.
- Failing tests first: `crates/log/tests/log_api.rs`.
- Red: `cargo test -p facet-log --test log_api` → `error[E0599]: no method named append /
  last_durable found for GroupCommitLog` (12 errors).
- Change (`crates/log/src/group.rs`):
  - the former `commit` body is now `append`, and `commit` calls `self.append(batch)`;
  - `last_durable()` is `Lsn(self.shared.durable.load(Ordering::Acquire))`.
  - No change to the log thread or to the commit hot path.
- Green: `cargo test -p facet-log` → 4 + 11 (group_commit) + 4 (log_api, new) + 16 + 5 passed.

### T2 verdict — DONE (23303ad)

TESTS at 8feb6a7 (clean tree):
- fmt and clippy `-D warnings`: exit 0.
- `cargo test --workspace`: 127 passed, 0 failed (123 + 4).
- Locked acceptance/log-api AC-1: **pass**. AC-2 and AC-3 still fail (T3, T4), as expected.
- acceptance/group-commit AC-1 and AC-2 pass; acceptance/log-segments AC-1..AC-4 pass.
- `./run_gates.sh 0`: 20 PASS / 0 FAIL.

Regression check (MEASURE at 8feb6a7; no TASK_TARGET). Load average 29.0 → 24.3: the 1- and
5-minute averages (75, 51) show a recent burst of unrelated load, but this batch is consistent:

    changes_per_sec=312300 commits=1561901 syncs=24441 writers=64 seconds=5.001 sync=fsync
    changes_per_sec=317118 commits=1585964 syncs=24830 writers=64 seconds=5.001 sync=fsync
    changes_per_sec=310992 commits=1555380 syncs=24344 writers=64 seconds=5.001 sync=fsync

Median **312,300** changes/s (group-commit baseline 291,862); ~63.9 commits per sync. No
regression. T5 re-measures after T3.

### T3 start — read_from (development)

- Starting commit: 7cd99b2. No TASK_TARGET; T5 re-measures throughput.
- Requirements:
  - `read_from(from)` takes S = last_durable() once and yields every record with
    max(from, 1) ≤ LSN ≤ S in LSN order, across segments, each with its lsn set;
  - it starts at the last segment whose first LSN ≤ from;
  - it decodes only up to S, so a torn or unsynced tail beyond S is never parsed;
  - it never holds the state mutex while reading;
  - a corrupt or missing durable record yields one Err, then the iteration ends.
- Decision (poisoned log): read_from still yields the records up to last_durable(). They are on
  disk, and last_durable() stops at the last successful sync, so nothing unsynced can be returned.
- Failing tests first: the read_from section of `crates/log/tests/log_api.rs`.
