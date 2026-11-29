# Layout contract: run log

Experiment journal for the `layout-contract` feature. Appended across every task and run; state
lives in `docs/progress/layout-contract.md`.

## Contract

- Correctness: the locked `env -u NODE_TEST_CONTEXT node --test acceptance/layout-contract/<file>.test.mjs`
  for ac-1-contract, ac-2-batches, ac-3-bid-none, ac-4-watermark and ac-5-fragments (committed at
  ac99f36). Each compiles its .rs file against crates/core and crates/layouts in debug; NeonCore
  kills a test after 300 s, so every run's time is recorded.
  Full suite: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo build --workspace`, `cargo test --workspace`, every `acceptance/*/*.test.mjs` file run one
  by one with NODE_TEST_CONTEXT unset on a committed tree, `./run_gates.sh 0`, `1` and `2` with
  their full output kept, `cargo tree --workspace -e normal,dev` with no database crates.
- Metric: none to optimise. Guard: the locked delta-store AC-4 point read stays under 1,000 ns at
  1M entries (run by `./run_gates.sh 2`), measured with `pgrep -fl 'facet-ac_'` empty. No other
  speed claim.
- What the locked tests pin (beyond the brief): facet_core::{Fragment, Stats, Predicate, CmpOp,
  AggFunc} with Stats: Default; Fragment::{Get, Range, Filter, Aggregate, Nearest} with the field
  names listed at the top of acceptance/layout-contract/ac-1-contract.rs; Aggregate has no
  projection; a filter is a Vec<Predicate>; facet_layouts::contract::{Layout, Bid, BatchStream,
  LayoutError, Result} with Layout object-safe; facet_layouts::reference::ReferenceLayout::new(schema).
  AC-5 asserts sum(a) = 780 (the criterion's text says 820; the rows sum to 780), and accepts the
  two groups in either order.
- Known from proving the tests: section 2's `-> Result<BatchStream>` with a borrowing BatchStream
  triggers rustc's mismatched_lifetime_syntaxes warning (needs a targeted allow under clippy -D
  warnings); a ColumnBatch with a Null in its first column (grouped aggregates) needs a constructor
  that does not take a Schema.

## Entries

- 2026-11-26: Load. Branch feature/layout-contract @ ac99f36 (from feature/snapshot-property-test @
  744df70), clean. Four tasks: T1 → T2 → T3 → T4. The locked tests were proven before locking: all
  5 fail on this tree (AC-1: docs/layout-contract.md missing; AC-2 to AC-5: unresolved imports); in
  a scratch clone they pass against a stand-in in 8-12 s each and catch 23 of 23 broken copies.
- 2026-11-26: T1 start — spec and core types. Starting commit d864c4f. Development only (no
  TASK_TARGET). Requirements: docs/layout-contract.md first, quoting section 2 verbatim plus every
  scoping decision (locked AC-1's doc check); facet-core gains Fragment (Get, Range, Filter,
  Aggregate, Nearest, with the field names the locked tests pin) with Predicate, CmpOp and AggFunc,
  and Stats (row count and per-column null count, min, max, distinct estimate, all optional;
  Default), one private module each, re-exported from lib.rs; the crate doc names them; exhaustive
  unit tests over every Fragment kind and every comparison operator.
- 2026-11-26: T1 build.
  - docs/layout-contract.md written first: section 2 verbatim (trait Layout and struct Bid), then
    every scoping decision (where the types live; errors and streams, including the
    mismatched_lifetime_syntaxes note; Fragment; Stats; apply and the watermark; what scan
    returns; bid; proving a layout; changing the contract).
  - Tests first: crates/core/src/fragment.rs and stats.rs held only their tests; `cargo test -p
    facet-core --lib` failed to compile (48 errors: Fragment, CmpOp, AggFunc, Predicate, Stats,
    ColumnStats undefined).
  - crates/core/src/fragment.rs: CmpOp (Eq, Ne, Lt, Le, Gt, Ge) with `holds(Ordering)`;
    Predicate { column, op, value } with `holds(&Row)` (cmp_values; a Null cell or operand, or a
    missing column, never holds); AggFunc (Count, Sum, Min, Max); Fragment (Get, Range, Filter,
    Aggregate, Nearest, with the fields the locked tests pin). crates/core/src/stats.rs:
    ColumnStats { null_count, min, max, distinct_estimate } and Stats { row_count, columns }, all
    optional, Default. Both re-exported from lib.rs; the crate doc names Fragment and Stats.
  - Tests: every operator × every ordering against an explicit table with an exhaustive match;
    predicates on Int and Str cells, Null cell, Null operand and a missing column for every
    operator; one fragment of every kind through an exhaustive match; every AggFunc; Stats default.
  - Decision: a predicate on a Null cell or with a Null operand never holds (SQL), although
    cmp_values orders Null last. Recorded in docs/layout-contract.md.
  Checks: fmt exit 0; clippy -D warnings exit 0; `cargo test -p facet-core --lib` 59 passed;
  `sh -c 'cargo test --workspace 2>&1'` exit 0 in 543 s, 227 passed, 0 failed, 0 ignored (223 + 4).
- 2026-11-26: T1 evidence on committed 69cf3eb (clean; no `facet-ac_` process before or after).
  Each with NODE_TEST_CONTEXT unset:
  - acceptance/layout-contract/ac-1-contract: exit 1 in 3 s. The doc test passes ("✔ AC-1:
    docs/layout-contract.md quotes section 2 verbatim"); the compile test fails until T2 adds
    facet_layouts::contract.
  - cargo-workspace AC-1: exit 0 in 528 s (8 pass).
  - core-data-types AC-1, AC-2, AC-3: exit 0 (AC-3 in 511 s, 5 pass).
  - invariant-checkers AC-1 to AC-5: exit 0.
  Guard: delta-store AC-4 exit 0 in 20 s, best 434.0 ns (< 1,000 ns), samples 434.0 and 454.2 ns,
  load 4.95.
  The full acceptance set and gates 0, 1 and 2 run at T4, after the last code task, as each gate
  takes 10-25 minutes.
  Verdict: T1 DONE · baseline n/a · final core types in place, 227 workspace tests pass, AC-1's doc
  check passes · task target NOT APPLICABLE · commit 69cf3eb.
- 2026-11-26: T2 start — the contract. Starting commit 272b495. Development only (no
  TASK_TARGET). Requirements: crates/layouts/src/contract.rs holds trait Layout with exactly
  section 2's four methods, struct Bid with exactly its four fields, LayoutError (an enum, Display
  and Error) with a Result<T> alias, BatchStream = Box<dyn Iterator<Item = Result<ColumnBatch>> +
  '_>; Layout is object-safe; a compile_fail doctest proves Bid takes no other field; the locked
  AC-1 compile test passes.
- 2026-11-26: T2 build.
  - Tests first: crates/layouts/src/contract.rs held only its tests; `cargo test -p facet-layouts
    --lib` failed to compile (18 errors: Layout, Bid, BatchStream, LayoutError undefined).
  - crates/layouts/src/contract.rs:
    - LayoutError: Stale { watermark, batch }, Unsupported, BadRow(RowError), BadColumn(ColId),
      with Display and Error.
    - The Result<T> alias, and BatchStream<'a> = Box<dyn Iterator<Item = Result<ColumnBatch>> + 'a>.
    - Bid: exactly millis, exact, recall, ordered_by; a compile_fail doctest with a fifth field and
      a passing doctest without it.
    - trait Layout: section 2's four methods as written, with a local
      `#[allow(mismatched_lifetime_syntaxes)]` on the trait (see docs/layout-contract.md).
  - Unit tests: a one-batch layout used through Box<dyn Layout> (apply, a refused stale batch,
    watermark, bid, scan, None and Unsupported for nearest neighbours); every LayoutError's message
    through an exhaustive match.
  Checks: fmt exit 0; clippy -D warnings exit 0; `cargo test -p facet-layouts` 2 unit tests and 2
  doctests pass; `sh -c 'cargo test --workspace 2>&1'` exit 0 in 516 s, 231 passed, 0 failed, 0
  ignored (227 + 2 unit tests + 2 doctests).
- 2026-11-26: T2 evidence on committed 1d6630a (clean; no `facet-ac_` process before or after).
  acceptance/layout-contract/ac-1-contract exit 0 in 3 s, 2 pass ("docs/layout-contract.md quotes
  section 2 verbatim"; "the code compiles exactly as section 2 writes the contract").
  cargo-workspace AC-1 exit 0 in 516 s, 8 pass. Guard: delta-store AC-4 exit 0 in 17 s, best
  554.2 ns (< 1,000 ns; T1 434.0 ns). T2 touched only facet-layouts, which the delta point read
  does not use, so the difference is run-to-run noise.
  Verdict: T2 DONE · baseline n/a · final the contract compiles as section 2 writes it, locked
  AC-1 passes, 231 workspace tests pass · task target NOT APPLICABLE · commit 1d6630a.
- 2026-11-26: T3 start — conformance suite and watermark. Starting commit 17b42fe. Development
  only (no TASK_TARGET). Requirements:
  - crates/layouts/src/conformance.rs (test-only, so every layout in facet-layouts can run it): a
    plain replay oracle kept independent of the reference layout (a sorted Vec, not a BTreeMap);
    `check_stream`, which runs every scan's batch sizes through check_batch_sizes and compares its
    rows with the oracle; the watermark rules (start at Lsn(0), equal and older LSNs refused with
    nothing changed, skipped LSNs accepted); and kinds a layout does not claim must bid None and
    fail to scan.
  - The 1,024-row batch invariant test is written first, against hand-built streams, before any
    scan code exists.
  - crates/layouts/src/reference.rs: ReferenceLayout::new(schema), rows in a BTreeMap keyed by
    primary key, apply (validates every row and the LSN before changing anything) and watermark.
    Until T4 it answers no fragment kind.
  - Locked AC-4 passes.
- 2026-11-26: T3 build.
  - Tests first, before any scan code. crates/layouts/src/conformance.rs held only its tests:
    the batch invariant test `a_stream_passes_only_with_full_batches_and_the_oracles_rows`, which
    feeds check_stream hand-built streams ([1024, 1024, 452] ok; [1000, …], 1 row each, [1024,
    1024, 451, 1], an empty batch, wrong rows, a missing row and a failed batch all refused); the
    unordered compare; the oracle on the scope's fixed case (sum 780) and its edges; and doubles
    that each break one watermark rule. `cargo test -p facet-layouts --lib` failed to compile (26
    errors). reference.rs then held only its tests: 2 errors (ReferenceLayout undefined).
  - crates/layouts/src/conformance.rs (`#[cfg(test)] mod conformance`):
    - Oracle: rows in a Vec sorted by key, with its own predicate, range and aggregate code; only
      cmp_values is shared.
    - check_stream: check_batch_sizes, then the rows, ordered or unordered.
    - check_watermark, plus checks that unclaimed kinds bid None and fail to scan.
    - run(make, kinds, batches, fragments). Kind is Get, Range, Filter or Aggregate; nearest
      neighbours has no oracle yet, so the suite only checks that it is refused.
  - crates/layouts/src/reference.rs: ReferenceLayout::new(schema); rows in a BTreeMap<Key, Row>
    with Key ordered by cmp_values; apply checks the LSN and validates every row before changing
    anything (Stale, BadRow), applies inserts and updates, then deletes. Until T4, scan is
    Unsupported and bid None.
  - Decision: deleting an absent key is not an error; the oracle and the reference layout agree.
  - Correction to the progress table: the locked AC-4 checks that rows are unchanged with a full
    scan, so it passes only once T4 adds scan. T3 proves the watermark rules through the suite.
  Checks: fmt exit 0; clippy -D warnings exit 0; `cargo test -p facet-layouts` 8 unit tests and 2
  doctests pass; `sh -c 'cargo test --workspace 2>&1'` exit 0 in 539 s, 237 passed, 0 failed, 0
  ignored (231 + 6).
- 2026-11-26: T3 evidence on committed d4d1627 (clean; no `facet-ac_` process before or after).
  - acceptance/layout-contract/ac-1-contract: exit 0 in 3 s, 2 pass.
  - acceptance/layout-contract/ac-4-watermark: exit 1 in 7 s, "full scan failed" at
    tests/ac_4_watermark.rs:40. As expected: its first check, a new layout's full scan, needs T4.
  - Guard: delta-store AC-4 exit 0 in 19 s, best 456.3 ns (< 1,000 ns).
  Verdict: T3 DONE · baseline n/a · final the conformance suite runs, its batch invariant test
  passes, and the reference layout passes the suite's watermark rules; 237 workspace tests pass;
  the locked AC-4 waits for T4's scan · task target NOT APPLICABLE · commit d4d1627.
- 2026-11-26: T4 start — reference layout reads. Starting commit 73c2fed. Development only (no
  TASK_TARGET). Requirements: ReferenceLayout scan and bid for point get, key range, filter and
  aggregate; nearest neighbours bids None and its scan is an error; scan emits batches of at least
  BATCH_ROWS rows while that many remain, never empty; the reference layout passes the full
  conformance suite for all four kinds, on fixed batches and on a proptest of random batches and
  fragments; locked AC-2, AC-3, AC-4 and AC-5 pass. Needs a ColumnBatch built from column types
  rather than a Schema, because a grouped aggregate's first column may be Null and a projection
  may leave out the key.
- 2026-11-26: T4 build.
  - Tests first (`cargo test -p facet-layouts --lib`: no LayoutError::Overflow; core:
    ColumnBatch::from_columns not found):
    - the full suite on fixed batches: 2,500 rows, updates and deletes across batch boundaries,
      skipped LSNs; 41 fragments covering every kind, inverted and empty ranges, a filter on the
      nullable column, every aggregate function with and without filter and group-by;
    - a proptest (256 cases, no failure persistence) of random batches and fragments through
      conformance::run;
    - the bid rules (exact, recall 1.0, ordered by the key except aggregates, millis in proportion
      to rows read); refusals (nearest neighbours, sum over Str, a missing column in a projection,
      predicate, aggregate or group-by); a sum overflow;
    - in core, ColumnBatch::from_columns over a nullable first column, a mismatch, a short row and
      a Null in a non-nullable column.
  - facet-core: ColumnBatch::from_columns(&[Column], rows) builds a batch from a column list, with
    no key required; from_rows(schema, rows) now calls it. Schema::validate and from_columns share
    one validate_row.
  - crates/layouts/src/reference.rs:
    - check refuses nearest neighbours, a sum over a non-numeric column and unknown columns.
    - answer computes get, range (an inverted or empty range is empty, since BTreeMap::range would
      panic), filter (Predicate::holds) and aggregate (groups in a BTreeMap by value, nulls
      skipped, checked Int sums).
    - scan chunks the answer into batches of BATCH_ROWS rows.
    - bid is millis = 0.0001 ms × rows read.
  - crates/layouts/src/contract.rs gains LayoutError::Overflow(ColId).
  - docs/layout-contract.md records: bad column, non-numeric sum and overflow errors; group order
    is not part of the contract (value order here); deleting an absent key is not an error; the
    reference layout's bids.
  - Proof: broken copies of the reference layout, each caught by the suite's tests (cargo test -p
    facet-layouts --lib):
    - batches of 1,000 rows;
    - the filter ignored;
    - Null values counted in aggregates;
    - deletes ignored;
    - the empty-range guard removed.
  Checks: fmt exit 0; clippy -D warnings exit 0; `cargo test -p facet-layouts` 12 unit tests and 2
  doctests pass; `sh -c 'cargo test --workspace 2>&1'` exit 0 in 548 s, 242 passed, 0 failed, 0
  ignored (237 + 5).
- 2026-11-26: T4 evidence on committed e5d6df4 (clean; no `facet-ac_` process at the start; load
  122 at the start from another session, 9 later). TESTS run (`lc-tests.sh`), each acceptance file
  on its own with NODE_TEST_CONTEXT unset:
  - fmt exit 0; clippy exit 0; `cargo test --workspace` exit 0 in 501 s, 242 passed, 0 failed, 0
    ignored.
  - The five locked layout-contract tests:
    - ac-1-contract: exit 0 in 4 s (2 pass);
    - ac-2-batches: exit 0 in 4 s;
    - ac-3-bid-none: exit 0 in 3 s;
    - ac-4-watermark: exit 0 in 4 s;
    - ac-5-fragments: exit 0 in 5 s.
    All are far below NeonCore's 300 s.
  - Guard: delta-store AC-4 best 466.2 ns (< 1,000 ns).
  - When this step was reported, 51 of the 66 acceptance files had finished with no failure,
    cargo-workspace AC-1 included (8 pass). run-gates-script AC-2 was running, and gates 0, 1 and
    2 had not started. Their results go in the next entry.
  Verdict: T4 DONE · baseline n/a · final the reference layout answers point get, key range,
  filter and aggregate and passes the conformance suite; all five locked tests pass; 242
  workspace tests pass · task target NOT APPLICABLE · commit e5d6df4.
- 2026-11-26: TESTS run on e5d6df4 finished (started for T4; HEAD 34bb626 at the end, docs-only
  since; clean; no orphan test binaries): all 66 acceptance files exit 0. `./run_gates.sh 0` exit 1
  in 1019 s, "phase 0: FAIL (1 of 20 checks failed)", cargo test 154 passed, 1 failed:
  `watermark::tests::an_advance_and_a_reader_wait_for_a_durable_commit_to_be_applied`
  (crates/engine/src/watermark.rs:337, left (5, 1), right (6, 0)). `./run_gates.sh 1` exit 0 in
  581 s, PASS; `./run_gates.sh 2` exit 0 in 601 s, PASS; each 242 passed, 0 failed.
- 2026-11-26: Audit (Verify Coverage and Evidence), HEAD 34bb626 (code identical to e5d6df4).
  - Coverage: T1 DONE (69cf3eb), T2 DONE (1d6630a), T3 DONE (d4d1627), T4 DONE (e5d6df4). 4/4 done,
    0 skipped, 0 blocked, 0 outstanding. One task commit each; the rest are evidence-only docs
    commits (d864c4f, 272b495, 17b42fe, 73c2fed, 34bb626) plus the locked tests (ac99f36).
  - TESTS: the run above. fmt exit 0; clippy exit 0; cargo test 242 passed, 0 failed; 66/66
    acceptance files pass; the five locked layout-contract tests take 3-5 s each; gates 1 and 2
    PASS; gate 0 FAILs once on the engine test above.
  - The gate 0 failure is a race outside this feature, in delta-trim's test (added in 047f357).
    WriteTxn::commit wakes waiters at crates/engine/src/txn.rs:278 (applied_changed.notify_all)
    and releases the writer's pin, at its S = 5, only when `self` drops on return (:279). The woken
    advance_watermark(a, Lsn(6)) can see that pin and trim to min(6, 5) = 5. That keeps one extra
    version, so it is conservative and reads stay correct, but the test asserts exactly (6, 0).
    Measured: the test binary run alone 300 times with `--exact` fails 8 times (2.7%), each with
    left (5, 1). Not fixed: this step changes no code, and the code is not this feature's.
  - Metrics: no metric-bearing task. Guard, delta-store AC-4: 434.0 ns (T1), 554.2 (T2), 456.3
    (T3), 466.2 ns (T4 run), all under 1,000 ns.
  - Review findings:
    - todos/layout-contract/build-summary.md does not exist, although the launch context asks
      for one build summary. No task in T1-T4 covered it.
    - CLAUDE.md:31 and :115 still say Fragment, Bid, Stats and Layout do not exist.
    - A predicate's value is not checked against its column's type: crates/core/src/fragment.rs:47
      compares with cmp_values, so `a < 0.5` on an Int column matches every row (Int ranks below
      Float). This follows the spec ("values compare with cmp_values"), but it is surprising, and
      check() in crates/layouts/src/reference.rs does not refuse it.
- 2026-11-28: Load (retry). The Goal Gate FAILed on: gate 0's failure, the race behind it
  (crates/engine/src/txn.rs:278-279, see the audit above), and the missing
  todos/layout-contract/build-summary.md. The person said "go ahead and continue" after the
  recommended fix was proposed: release the writer's pin before notifying applied_changed. State
  kept: T1-T4 DONE. Added T5 (the engine fix, proven with a forced delay and repeated runs, then
  TESTS with gates 0, 1 and 2 PASS) and T6 (the build summary, plus the stale CLAUDE.md:31 and :115).
  TESTS, METRIC and MEASURE are unchanged.
- 2026-11-28: T5 start — the commit pin race. Starting commit cce36a8. Development only (no
  TASK_TARGET). Acceptance: a committed writer's pin is gone before any waiter can observe the
  commit as applied, so an advance woken by it trims to its full watermark; the delta-trim test
  `an_advance_and_a_reader_wait_for_a_durable_commit_to_be_applied` fails every time with a
  forced delay before the fix and passes after, and passes hundreds of repeated runs, with load
  too; then TESTS with gates 0, 1 and 2 PASS on a committed tree.
- 2026-11-28: T5 build.
  - Reproduced. A temporary 50 ms sleep after `applied_changed.notify_all()` in WriteTxn::commit
    (reverted, never committed) made `facet_engine-… --exact
    watermark::tests::an_advance_and_a_reader_wait_for_a_durable_commit_to_be_applied` fail 20 of
    20 runs, left (5, 1), right (6, 0). Without the sleep: 8 of 300 (audit entry).
  - Fix (crates/engine/src/txn.rs, WriteTxn::commit): after the apply, `drop(self)` releases the
    writer's pin and the writer slot before `applied` is set and waiters are notified. Safe
    because begin_read and begin_write wait until the commit is applied (txn.rs:311, :320), so a
    transaction that begins in between still sees it. Keeping fewer versions pinned changes no read:
    a finished writer no longer holds a trim at its old snapshot.
  - After the fix: with the same 50 ms sleep, 0 of 20 failed. 300 runs alone: 0 failed. 300 runs
    with 8 busy loops for load: 0 failed. facet-engine lib: 20 passed.
  Checks: fmt exit 0; clippy -D warnings exit 0; `sh -c 'cargo test --workspace 2>&1'` exit 0 in
  520 s, 242 passed, 0 failed, 0 ignored.
- 2026-11-28: T5 evidence on committed faf21c9 (clean; no `facet-ac_` process at the start; load
  4.90). TESTS run (`lc-tests.sh`), each acceptance file on its own with NODE_TEST_CONTEXT unset:
  fmt exit 0; clippy exit 0; `cargo test --workspace` exit 0 in 516 s, 242 passed, 0 failed, 0
  ignored. The five locked layout-contract tests exit 0 in 3-4 s each; delta-store AC-4 best 452.1
  ns. When this step was reported, 51 of the 66 acceptance files had finished with no failure;
  run-gates-script AC-2 was running, and gates 0, 1 and 2 had not started. Their results go in the
  next entry.
  Verdict: T5 DONE · baseline 8 failures in 300 runs (and 20 of 20 with a 50 ms delay after the
  notify) · final 0 in 300, 0 in 300 under load, 0 of 20 with the delay · AC-4 452.1 ns · task
  target NOT APPLICABLE · commit faf21c9.
- 2026-11-28: T6 — build summary and docs. Starting commit 02c2bd6. Documentation only (no
  TASK_TARGET).
  - todos/layout-contract/build-summary.md: what was built (T1-T5), results, every decision taken
    on the person's behalf, and known gaps. Every file:line citation in it was taken from `grep
    -n` on the final code (after faf21c9, the last code commit).
  - CLAUDE.md: the line saying Fragment, Bid, Stats and Layout do not exist now describes where
    they live and the spec; the caveat about crates/core/src/lib.rs naming a missing type is
    updated; the core import list names the new core types.
  The TESTS run on faf21c9 was still in its acceptance files (before the gates) when this was
  committed; code is unchanged since faf21c9.
  Verdict: T6 DONE · baseline n/a · final build summary written, CLAUDE.md current · task target
  NOT APPLICABLE.
- 2026-11-28: Audit (Verify Coverage and Evidence, retry), HEAD 33606e7 (code identical to faf21c9).
  - Coverage: T1 DONE (69cf3eb), T2 (1d6630a), T3 (d4d1627), T4 (e5d6df4), T5 (faf21c9), T6
    (803ef82). 6/6 done, 0 skipped, 0 blocked, 0 outstanding; one task commit each, the rest
    evidence-only docs commits and the locked tests (ac99f36).
  - TESTS on faf21c9 (`lc-tests.sh`, clean tree, load 3-5):
    - finished: fmt exit 0; clippy exit 0; `cargo test --workspace` exit 0 in 516 s, 242 passed, 0
      failed, 0 ignored; the five locked layout-contract tests exit 0 in 3-4 s each; delta-store
      AC-4 best 452.1 ns; 51 of 66 acceptance files exit 0, none failing.
    - not finished when this step had to be reported: run-gates-script AC-2 (82 minutes so far,
      against about 27 before; the machine was disk-bound, `cargo metadata` in state U, another
      project's cargo nextest running), the last 14 acceptance files, and gates 0, 1 and 2. These
      are NOT counted as passed.
  - The run-1 gate 0 failure is fixed in T5: the delta-trim test failed 20 of 20 with a forced
    delay before the fix and 0 of 20 after, then 0 of 300 alone and 0 of 300 under load (T5
    entries).
  - Metrics: no metric-bearing task. Guard, delta-store AC-4: 434.0 ns (T1) → 452.1 ns (faf21c9).
  - Review: todos/layout-contract/build-summary.md now exists; CLAUDE.md no longer says the
    contract types do not exist. Still open, by design: a predicate value is not type-checked
    against its column (crates/core/src/fragment.rs:47).
- 2026-11-28: TESTS run on faf21c9 (`lc-tests.sh`) finished at 16:24, all green. It started at
  11:05 on a clean faf21c9. The docs-only commits 803ef82, 33606e7 and 6148eea landed during the
  run; `git diff --stat faf21c9 6148eea -- crates acceptance Cargo.toml Cargo.lock run_gates.sh
  scripts` is empty, so the code tested is HEAD's code.
  - fmt exit 0; clippy exit 0; `cargo test --workspace` exit 0, 242 passed, 0 failed, 0 ignored.
  - Acceptance: 66 of 66 files exit 0, 0 failing (the five locked layout-contract files 3-4 s
    each); delta-store AC-4 best 452.1 ns.
  - `./run_gates.sh 0` exit 0 in 1529 s, `1` exit 0 in 612 s, `2` exit 0 in 638 s: each PASS,
    cargo test 242 passed, 0 failed.
  - No `facet-ac_` process left afterwards; tree clean at the end.
- 2026-11-29: Develop and Optimize (run 3, step a1f03a24), HEAD 0f3ce59. ALL TASKS COMPLETE:
  `grep -c '| DONE |' docs/progress/layout-contract.md` -> 6; TODO/BLOCKED/SKIPPED -> 0. Nothing
  built or measured in this dispatch; the last TESTS and MEASURE results are the faf21c9 run above
  (all green, AC-4 452.1 ns).
- 2026-11-29: Audit (Verify Coverage and Evidence, run 3, step 4784ac0f), HEAD c8156a3.
  - Coverage: 6/6 done (T1 69cf3eb, T2 1d6630a, T3 d4d1627, T4 e5d6df4, T5 faf21c9, T6 803ef82),
    0 skipped, 0 blocked, 0 outstanding; one `[Tn]` commit each.
  - `git diff --stat faf21c9 HEAD -- crates acceptance Cargo.toml Cargo.lock run_gates.sh scripts
    rust-toolchain.toml` is empty: the code is the code the full TESTS run passed on (2dc2e85
    entry: 66/66 acceptance files, ./run_gates.sh 0, 1, 2 PASS).
  - Re-run on HEAD c8156a3 (clean tree, load 4.9, no `facet-ac_` before or after): fmt exit 0;
    clippy exit 0; `cargo test --workspace` exit 0 in 515 s, 242 passed, 0 failed, 0 ignored; the
    five locked layout-contract tests exit 0 in 3, 4, 3, 3, 4 s.
  - Metrics: no metric-bearing task. Guard, delta-store AC-4: 434.0 ns (T1) → 452.1 ns (faf21c9),
    under 1,000.
  - Issues: none.
