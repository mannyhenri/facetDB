# Layout contract: progress

Work: the "Layout contract" feature (slug `layout-contract`), stage 2 task list from the launch
context (T1–T4, in dependency order). Run log: `docs/layout-contract/runlog.md`.
Branch: feature/layout-contract, created from feature/snapshot-property-test.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | Spec and core types: docs/layout-contract.md first (section 2 verbatim plus every scoping decision); Fragment (five kinds with projections) and Stats (all fields optional) in facet-core, one private module each, re-exported from lib.rs; facet-core crate doc updated; exhaustive-match unit tests over every Fragment kind and comparison operator | DONE | 69cf3eb | Dependencies: None. Locked AC-1 (doc part) |
| T2 | Contract: crates/layouts/src/contract.rs with trait Layout (apply, scan, bid, watermark exactly as section 2), struct Bid (exactly millis, exact, recall, ordered_by), LayoutError with a Result<T> alias, BatchStream = Box<dyn Iterator<Item = Result<ColumnBatch>> + '_>; a compile_fail test that Bid takes no other field | DONE | 1d6630a | Dependencies: T1. Locked AC-1 |
| T3 | Conformance suite and watermark: reusable conformance suite in facet-layouts (BTreeMap oracle, check_batch_sizes, apply's watermark rules); the 1,024-row batch invariant test written first; then the reference layout's apply and watermark (crates/layouts/src/reference.rs) | DONE | d4d1627 | Dependencies: T2. Watermark rules through the suite; the locked AC-4 needs T4 (it checks with a full scan) |
| T4 | Reference layout reads: scan and bid for get, range, filter and aggregate; bid None and a scan error for nearest neighbours; batches of at least BATCH_ROWS while that many remain; passes the full conformance suite including a proptest | DONE | e5d6df4 | Dependencies: T3. Locked AC-2, AC-3, AC-4, AC-5 |

## Log

- 2026-11-26: loaded from the launch context; four tasks. Branch feature/layout-contract @ ac99f36 (locked acceptance/layout-contract files committed unchanged).
- 2026-11-26: T1 done — docs/layout-contract.md, Fragment and Stats in facet-core; 227 workspace tests pass.
- 2026-11-26: T2 done — the contract in facet_layouts::contract; locked AC-1 passes.
- 2026-11-26: T3 done — conformance suite (batch invariant test first), reference layout apply and watermark; 237 workspace tests pass.
- 2026-11-26: T4 done — reference layout reads; the five locked layout-contract tests pass; 242 workspace tests pass.
