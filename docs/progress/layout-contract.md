# Layout contract: progress

Work: the "Layout contract" feature (slug `layout-contract`), stage 2 task list from the launch
context (T1–T4, in dependency order), plus T5–T6 added on the retry after the Goal Gate FAIL. Run log: `docs/layout-contract/runlog.md`.
Branch: feature/layout-contract, created from feature/snapshot-property-test.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | Spec and core types: docs/layout-contract.md first (section 2 verbatim plus every scoping decision); Fragment (five kinds with projections) and Stats (all fields optional) in facet-core, one private module each, re-exported from lib.rs; facet-core crate doc updated; exhaustive-match unit tests over every Fragment kind and comparison operator | DONE | 69cf3eb | Dependencies: None. Locked AC-1 (doc part) |
| T2 | Contract: crates/layouts/src/contract.rs with trait Layout (apply, scan, bid, watermark exactly as section 2), struct Bid (exactly millis, exact, recall, ordered_by), LayoutError with a Result<T> alias, BatchStream = Box<dyn Iterator<Item = Result<ColumnBatch>> + '_>; a compile_fail test that Bid takes no other field | DONE | 1d6630a | Dependencies: T1. Locked AC-1 |
| T3 | Conformance suite and watermark: reusable conformance suite in facet-layouts (BTreeMap oracle, check_batch_sizes, apply's watermark rules); the 1,024-row batch invariant test written first; then the reference layout's apply and watermark (crates/layouts/src/reference.rs) | DONE | d4d1627 | Dependencies: T2. Watermark rules through the suite; the locked AC-4 needs T4 (it checks with a full scan) |
| T4 | Reference layout reads: scan and bid for get, range, filter and aggregate; bid None and a scan error for nearest neighbours; batches of at least BATCH_ROWS while that many remain; passes the full conformance suite including a proptest | DONE | e5d6df4 | Dependencies: T3. Locked AC-2, AC-3, AC-4, AC-5 |
| T5 | Fix the race behind gate 0's failure: WriteTxn::commit (crates/engine/src/txn.rs:270-279) wakes waiters before the writer's pin drops, so an advance can trim below its watermark. Release the pin before notifying; prove it with the delta-trim test failing every time with a forced delay before the fix and passing after, and in hundreds of repeated runs, then the full TESTS set with gates 0, 1 and 2 PASS | DONE | faf21c9 | Dependencies: None. From the Goal Gate FAIL of run 1 (gate 0 failed on watermark::tests::an_advance_and_a_reader_wait_for_a_durable_commit_to_be_applied); the person said "go ahead and continue" after this fix was recommended. Engine product code in delta-trim's area |
| T6 | Build summary: todos/layout-contract/build-summary.md (what was built, results, every decision taken on the person's behalf, known gaps), and the stale CLAUDE.md lines 31 and 115 that say Fragment, Bid, Stats and Layout do not exist | DONE | 803ef82 | Dependencies: T5 (the summary records its fix and the final evidence). Required by the launch context; missing after run 1 |

## Log

- 2026-11-26: loaded from the launch context; four tasks. Branch feature/layout-contract @ ac99f36 (locked acceptance/layout-contract files committed unchanged).
- 2026-11-26: T1 done — docs/layout-contract.md, Fragment and Stats in facet-core; 227 workspace tests pass.
- 2026-11-26: T2 done — the contract in facet_layouts::contract; locked AC-1 passes.
- 2026-11-26: T3 done — conformance suite (batch invariant test first), reference layout apply and watermark; 237 workspace tests pass.
- 2026-11-26: T4 done — reference layout reads; the five locked layout-contract tests pass; 242 workspace tests pass.
- 2026-11-28: retry after the Goal Gate FAIL (gate 0 failed on a racy delta-trim test; build summary missing). T1–T4 stay DONE; T5 and T6 added.
- 2026-11-28: T5 done — a committed writer's pin and slot drop before the commit is marked applied; the delta-trim race no longer fails (0 of 600 runs).
- 2026-11-28: T6 done — todos/layout-contract/build-summary.md written; CLAUDE.md updated for the contract.
- 2026-11-29: loaded again for run 3 (step 5260c4d1). Statuses kept: T1–T6 DONE, 0 unfinished. The full TESTS run on faf21c9 finished all green (runlog entry, 2dc2e85).
