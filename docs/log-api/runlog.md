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
- Red: `cargo test -p facet-log --test log_api` → `error[E0599]: no method named read_from` and
  `no variant named MissingRecord` (9 errors).
- Change:
  - `GroupCommitLog::read_from` (`group.rs:178-179`) takes S = `last_durable()` once and builds a
    `ReadFrom` (new module `crates/log/src/read.rs`, exported as `facet_log::ReadFrom`) over the
    log directory, which `GroupCommitLog` now keeps.
  - `ReadFrom::new` (`read.rs:35`):
    - lists the segments, keeping only those whose first LSN ≤ S (`:44`);
    - starts at the last one whose first LSN ≤ max(from, 1) (`:51`).
  - `ReadFrom::next` (`read.rs:78`):
    - decodes one segment at a time, holding no lock the writers need;
    - skips records below `from`;
    - requires gapless LSNs (`:84`, `:93`; a gap or a missing segment yields
      `LogError::MissingRecord`, new at `error.rs:30`);
    - yields one Err and then ends (FusedIterator).
  - Bounded reader: `read_segment_until` (`segment.rs:237`) stops after the record with LSN ≥ S
    (`:270`), so a record still being written after S is never parsed. `read_segment` is
    unchanged in behaviour (`read_records(path, None)`, which reads to EOF).
  - `segment_path` (`segment.rs:225`) names segments for both rotation and reading.
  - Poisoned log: read_from still yields the records ≤ last_durable() (documented on read_from).
- Green: `cargo test -p facet-log` → 4 + 11 + 12 (log_api: 4 from T2, 8 new) + 16 + 5 passed. The
  new tests cover:
  - a fresh log;
  - start points 0, 1, 2, and each later segment's first − 1 / first / first + 1;
  - the last LSN, S + 1 and u64::MAX;
  - 120 reads during 16 × 100 concurrent appends, each a gapless prefix with
    `before ≤ end ≤ after`;
  - an open iterator staying bounded while 40 appends complete;
  - a failed log;
  - a corrupt record (ChecksumMismatch, then end);
  - a missing segment (MissingRecord in the middle and at the end);
  - a torn tail beyond S.
- False-pass audit:
  - The first draft routed read_segment through the bounded reader with `upto = u64::MAX`, which
    would stop early after a record whose LSN really is u64::MAX. It was changed to
    `Option<Lsn>`, so `None` reads to EOF.
  - Mutation check: with `read_segment_until` made unbounded, `a_torn_tail_beyond_last_durable_
    is_not_parsed` FAILED (11 passed, 1 failed). The original was restored and passes.

### T3 verdict — DONE (1e1caee)

TESTS at a81eb49 (clean tree):
- fmt and clippy `-D warnings`: exit 0.
- `cargo test --workspace`: 135 passed, 0 failed (127 + 8).
- Locked acceptance/log-api AC-1 and **AC-2 pass**. AC-3 still fails (T4), as expected.
- acceptance/group-commit AC-1 and AC-2 pass; acceptance/log-segments AC-1..AC-4 pass.
- `./run_gates.sh 0`: 20 PASS / 0 FAIL.

Regression check (MEASURE at a81eb49). Load average 16.2 → 16.3; the 5-minute average stayed
about 55 from unrelated load:

    changes_per_sec=287655 commits=1438646 syncs=22525 writers=64 seconds=5.001 sync=fsync
    changes_per_sec=282167 commits=1411222 syncs=22102 writers=64 seconds=5.001 sync=fsync
    changes_per_sec=239714 commits=1198931 syncs=18815 writers=64 seconds=5.002 sync=fsync

Median **282,167** changes/s, ≥ 200,000. T3 does not touch the commit path (it adds one `PathBuf`
field to GroupCommitLog), so the drop from T2's 312,300 tracks the machine load. T5 re-measures on
a quieter machine.

### T4 start — replay helper in facet-check (development)

- Starting commit: d1e8b3c. No TASK_TARGET.
- Requirements:
  - `facet_check::replay(&GroupCommitLog, &Schema) -> Result<Vec<Row>, ReplayError>`, built only on
    `read_from(Lsn(1))`, so it reads up to the snapshot at the call;
  - applies batches in LSN order: an insert or an update sets the row for its key (last write
    wins), a delete removes it, and a delete or update of a missing key is not an error;
  - returns the live rows sorted by primary key with `facet_core::cmp_values`;
  - no `Value` as a map key: a `Key` wrapper ordered by cmp_values;
  - a log error is passed on.
- Decisions:
  - Within one batch, inserts are applied first, then updates, then deletes.
  - A row too short to have a primary key is an error (`ReplayError::RowWithoutKey { lsn }`).
- Failing tests first: `crates/check/tests/replay.rs`.
- Red: `cargo test -p facet-check --test replay` → `error[E0432]: unresolved imports
  facet_check::replay, facet_check::ReplayError`.
- Change:
  - new private module `crates/check/src/replay.rs`, re-exported from `lib.rs` (whose
    `crate_builds` test stays);
  - `replay` iterates `log.read_from(Lsn(1))` into a `BTreeMap<Key, Row>`, where `Key(Value)` is
    ordered by `facet_core::cmp_values`;
  - inserts, then updates, are applied with `insert` (last write wins), deletes with `remove`
    (a missing key is a no-op); `into_values()` gives the rows in key order;
  - `ReplayError::{Log, RowWithoutKey}`.
  - No file access in crates/check/src: `grep -nE "std::fs|read_segment|File::open|fs::(read|File|
    read_dir|OpenOptions)" -r crates/check/src` returns nothing.
- Green: `cargo test -p facet-check` → lib 1 (crate_builds) + replay 6 passed. The replay tests
  cover:
  - later batches winning;
  - an update of a missing key setting it;
  - a delete of a missing key;
  - the in-batch order (insert < update < delete);
  - sorting by a key in column 1, not column 0;
  - Str and Bytes keys ordered by cmp_values;
  - 200 inserts and 100 deletes across many segments;
  - a short row → RowWithoutKey at LSN 2;
  - a missing segment → `ReplayError::Log(MissingRecord { lsn: 2 })`.

### T4 verdict — DONE (4425c0a)

TESTS at 640f0a4 (clean tree):
- fmt and clippy `-D warnings`: exit 0; `cargo tree --workspace -e normal,dev`: no forbidden crates.
- `cargo test --workspace`: 141 passed, 0 failed (135 + 6).
- Locked acceptance/log-api AC-1, AC-2 and **AC-3 (2/2) pass**: every log-api acceptance test is
  green.
- acceptance/group-commit AC-1 and AC-2 pass; acceptance/log-segments AC-1..AC-4 pass.
- `./run_gates.sh 0`: 20 PASS / 0 FAIL.

Regression check (MEASURE at 640f0a4). Load average 33.0 → 27.6, 5-minute average ~60 from
unrelated work:

    changes_per_sec=275987 commits=1380316 syncs=21620 writers=64 seconds=5.001 sync=fsync
    changes_per_sec=285837 commits=1429533 syncs=22385 writers=64 seconds=5.001 sync=fsync
    changes_per_sec=298561 commits=1493265 syncs=23384 writers=64 seconds=5.002 sync=fsync

Median **285,837** changes/s, ≥ 200,000. T4 does not touch facet-log. T5 is the final guard.

### T5 — throughput regression guard (measurement only)

- Starting commit: a57653a; product code identical to 4425c0a (T5 changes no code).
- Target: the group-commit throughput median of 3 stays ≥ 200,000 changes/s (locked
  acceptance/group-commit/ac-3). Optimise only if it regressed.
- Waited for the 1-minute load average to fall below 10 (75 s; unrelated load from a headless
  Chromium and the Logitech agent had pushed the 5-minute average to ~55). Then ran MEASURE at
  a57653a (clean tree), load average 9.8 → 8.4:

      changes_per_sec=285526 commits=1428000 syncs=22368 writers=64 seconds=5.001 sync=fsync
      changes_per_sec=320546 commits=1603259 syncs=25086 writers=64 seconds=5.002 sync=fsync
      changes_per_sec=314273 commits=1571750 syncs=24602 writers=64 seconds=5.001 sync=fsync

- Median **314,273** changes/s; ~63.9 commits per sync.
- Locked `node --test acceptance/group-commit/ac-3-throughput.test.mjs` → pass 1, fail 0
  (15.8 s); load average at the end 8.3.

| Point | Commit | Median changes/s | Load (1 min) |
|---|---|---|---|
| Group-commit final (baseline) | 979ffee | 291,862 | ~8 |
| After T2 (append, last_durable) | 8feb6a7 | 312,300 | ~29 |
| After T3 (read_from) | a81eb49 | 282,167 | ~16 (5 min ~55) |
| After T4 (replay) | 640f0a4 | 285,837 | ~33 (5 min ~60) |
| T5 final | a57653a | **314,273** | ~9 |

### T5 verdict — DONE

No regression: the final median is 314,273, above both the 200,000 target and the 291,862
group-commit baseline, so no optimisation was needed and no experiment was run. The T3/T4 dips
tracked machine load; none of T2–T4 changed the commit hot path.

## Audit — coverage and evidence (2026-11-24, at 30b24f4)

Environment (every measurement in this log): Intel(R) Xeon(R) W-3265M CPU @ 2.70GHz, 48 logical CPUs, 96 GiB RAM, macOS 26.7, rustc 1.94.0. Release build of `examples/group_commit_throughput`, SyncMode::Fsync, 64 writers, 5 s per run.

Coverage:
- T1–T5 are DONE in `docs/progress/log-api.md`, with nothing skipped, blocked or outstanding.
- Each has one scoped task commit: `[T1]` 1c27e79, `[T2]` 7cd99b2, `[T3]` d1e8b3c, `[T4]` a57653a,
  `[T5]` 30b24f4.
- The code is in e07dba3, 23303ad, 1e1caee and 4425c0a; T5 changed no code.
- The locked acceptance/log-api files are unchanged since 185b016.

Correctness, TESTS at 30b24f4 (clean tree; product code identical to 4425c0a, `git diff --quiet
4425c0a HEAD -- crates Cargo.toml Cargo.lock` → 0):
- `cargo test --workspace`: 141 passed, 0 failed.
- Locked log-api AC-1 1/1, AC-2 1/1, AC-3 2/2.
- group-commit AC-1 and AC-2 pass; log-segments AC-1..AC-4 pass.
- `./run_gates.sh 0`: 20 PASS / 0 FAIL.

Metrics:
- T5 is the only metric-bearing task (a regression guard).
- The baseline is the group-commit final at 979ffee (median 291,862,
  `docs/group-commit/runlog.md`, same MEASURE and machine).
- Checks after T2, T3 and T4, and T5's final, each have raw lines and load averages.
- No experiments were run, so there are no keep/revert decisions.

Final tree reproduces the result: re-measured at 30b24f4, load average 8.2 → 8.5.

    changes_per_sec=316550 commits=1583328 syncs=24782 writers=64 seconds=5.002 sync=fsync
    changes_per_sec=294291 commits=1471872 syncs=23048 writers=64 seconds=5.001 sync=fsync
    changes_per_sec=327578 commits=1638315 syncs=25643 writers=64 seconds=5.001 sync=fsync

Median **316,550**, which confirms T5's 314,273 on the retained tree. Target ≥ 200,000: met.

Evidence gap found and closed: the environment identity was not recorded earlier in this log; it is
added above.
