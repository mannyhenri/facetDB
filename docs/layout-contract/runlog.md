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
