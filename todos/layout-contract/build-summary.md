# Layout contract: build summary

Branch `feature/layout-contract`, from `feature/snapshot-property-test` (the unmerged Phase 1 and
Phase 2 stack). Locked acceptance tests: `acceptance/layout-contract/` (ac99f36). Spec:
`docs/layout-contract.md`. Progress: `docs/progress/layout-contract.md`. Run log:
`docs/layout-contract/runlog.md`.

## What was built

- T1 (69cf3eb): spec and core types.
  - `docs/layout-contract.md` quotes section 2 as written, then records every decision it leaves
    open.
  - `crates/core/src/fragment.rs`:
    - `CmpOp` (`:13`) with `holds(Ordering)` (`:24`);
    - `Predicate` (`:38`) with `holds(&Row)` (`:47`);
    - `AggFunc` (`:58`);
    - `Fragment` (`:68`), with `Get`, `Range`, `Filter`, `Aggregate` and `Nearest`.
  - `crates/core/src/stats.rs`: `ColumnStats` (`:7`) and `Stats` (`:17`), every field optional.
  - Both are re-exported from `crates/core/src/lib.rs`.
- T2 (1d6630a): the contract, in `crates/layouts/src/contract.rs`:
  - `LayoutError` (`:11`) and the `Result` alias (`:52`);
  - `BatchStream` (`:55`);
  - `Bid` (`:72`), with a `compile_fail` doctest (`:60`) proving it takes no fifth field;
  - `trait Layout` (`:84`), with section 2's four methods as written.
- T3 (d4d1627): the conformance suite, in `crates/layouts/src/conformance.rs` (test-only):
  - `Kind` (`:23`);
  - the plain replay `Oracle` (`:63`);
  - `check_stream` (`:266`), which runs `check_batch_sizes` on every scan;
  - `check_watermark` (`:386`);
  - `run` (`:444`).

  The 1,024-row batch invariant test was written first, against hand-built streams. The
  reference layout's `apply` and watermark came in the same task (`crates/layouts/src/reference.rs`,
  `apply` at `:272`).
- T4 (e5d6df4): the reference layout's reads, in `crates/layouts/src/reference.rs`:
  - `check` (`:95`), `answer` (`:146`) and `aggregate` (`:205`);
  - `scan` (`:292`), which chunks the answer into `BATCH_ROWS` batches;
  - `bid` (`:301`);
  - `empty_range` (`:43`), and the fixed cost `MILLIS_PER_ROW` (`:40`).

  Two supporting changes:
  - facet-core gains `ColumnBatch::from_columns` (`crates/core/src/column.rs:137`), and
    `from_rows` (`:130`) now calls it, so both share one `validate_row`
    (`crates/core/src/schema.rs:165`).
  - facet-layouts takes proptest as a dev-dependency (`crates/layouts/Cargo.toml:11`).
- T5 (faf21c9, added on the retry): `WriteTxn::commit` drops the writer's pin and slot before
  marking the commit applied (`crates/engine/src/txn.rs:280`). Before, an advance woken by the
  commit could still see the finished writer's snapshot and trim one version short. That made
  delta-trim's `an_advance_and_a_reader_wait_for_a_durable_commit_to_be_applied` fail 8 of 300
  runs, and gate 0 fail in run 1.

## Results

- The five locked layout-contract tests pass, each in 3-5 s, far below NeonCore's 300 s.
- Workspace: 242 passed, 0 failed, 0 ignored (summed with awk); fmt, clippy and build are clean.
- Acceptance: all 66 files pass (run 1 on e5d6df4; the run on faf21c9 had 51 of 66 passing, with
  none failing, when T5 was reported).
- Gates: in run 1, gates 1 and 2 PASS and gate 0 failed on the race T5 fixes. The gates on
  faf21c9 are recorded in the run log.
- Delta-store AC-4 point read: 434.0-554.2 ns across tasks, 452.1 ns on faf21c9 (limit 1,000 ns).
- Proof:
  - all 5 locked tests failed before the work;
  - 23 of 23 broken stand-in copies failed them when they were written;
  - broken copies of the reference layout each fail the conformance suite: batches of 1,000
    rows, the filter ignored, nulls counted, deletes ignored, and the empty-range guard removed;
  - test doubles that break a watermark rule each fail it;
  - the delta-trim race fails 20 of 20 with a forced delay before T5, and 0 of 20 after;
  - it then passes 0 of 300 failing alone, and 0 of 300 under load.

## Decisions taken on the person's behalf

- AC-5's criterion text says `sum(a) → 820`. The rows it describes sum to 780, and the locked test
  asserts 780.
- The locked tests fix the names the brief left open:
  - the `Fragment` variants and their fields;
  - `Predicate`, `CmpOp` and `AggFunc`;
  - `ReferenceLayout::new(schema)`.

  `Aggregate` carries no projection, because its output columns are fixed.
- Group order is not part of the contract. AC-5 accepts groups in any order; the reference layout
  returns them in `cmp_values` order, so a `Null` group comes last.
- A predicate on a `Null` cell or with a `Null` operand never holds, as in SQL, although
  `cmp_values` ranks `Null` last.
- Section 2's `-> Result<BatchStream>` with a borrowing stream trips rustc's
  `mismatched_lifetime_syntaxes` lint. The trait and its implementations allow it locally, rather
  than change the spec's text.
- `LayoutError` has five variants: `Stale`, `Unsupported`, `BadRow`, `BadColumn` and `Overflow`.
  - A batch with a bad row is refused whole.
  - A fragment naming an unknown column gets no bid and a `BadColumn` scan error.
  - A `sum` over a non-numeric column gets no bid and an `Unsupported` scan error.
  - An `Int` sum that overflows is an error, never a wrapped value.
- Deleting an absent key is not an error.
- Reference layout bids:
  - exact, with recall 1.0;
  - ordered by the primary key, except an aggregate, which has no order;
  - millis = 0.0001 ms × rows read (1 for a point get, every row otherwise), until calibration
    exists;
  - `Stats` is not used yet.
- The conformance suite is a `#[cfg(test)]` module of facet-layouts, the crate where every layout
  lives. Its oracle is a sorted `Vec` with its own predicate, range and aggregate code; it shares
  only `cmp_values` with the layouts. Nearest neighbours has no oracle yet: the suite only checks
  that a layout refuses it. The vector layout feature adds the oracle.
- The locked AC-4 does a full scan, so it passed in T4, not T3 as first planned.
- T5 changes engine product code from delta-trim, outside this feature, after the Goal Gate
  failed on it. The person approved the retry with "go ahead and continue" after this fix was
  recommended.

## Known gaps

- A predicate's value is not checked against its column's type. `a < 0.5` on an `Int` column
  matches every row, because `cmp_values` ranks `Int` below `Float` (`crates/core/src/fragment.rs:47`).
  This follows the spec, but it is surprising.
- A trait method added later with a default body would still pass the locked AC-1.
- The reference layout reads its own data only. Merging the delta is the "Merged base-plus-delta
  read" feature's job, and checking a watermark against `last_durable` is the background
  applier's.
