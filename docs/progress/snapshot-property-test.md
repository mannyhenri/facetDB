# Snapshot property test: progress

Work: the "Snapshot property test" feature (slug `snapshot-property-test`), stage 2 task list from
the launch context (T1–T2, in dependency order), plus T3–T4 added on the retry after the Goal Gate FAIL. Run log: `docs/snapshot-property-test/runlog.md`.
Branch: feature/snapshot-property-test, created from feature/delta-trim.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | Property test: proptest dev-dependency on facet-engine; crates/engine/tests/snapshot_property.rs with 10,000 cases (PROPTEST_CASES ignored), a fresh Database per case over p and q, up to 40 sequential operations, a plain oracle of committed transactions; get / column_view / vector_search through held readers and the writer's own-write gets; summary line; proof on at least 3 broken engine copies | DONE | c8a0605 | Dependencies: None. Locked AC-1. A failing case on the real engine stops the run for discussion |
| T2 | Close Phase 2: the phase 2 line in run_gates.sh (committed), ./run_gates.sh 2 on a clean tree with full output, scripts/record_gate.sh 2 ("Phase 2: gate passed", PROGRESS.md only), then ./run_gates.sh 0 and 1 again | DONE | 5623a2f, 49bd684 | Dependencies: T1 (the gate runs the property test through cargo test --workspace; acceptance/snapshot-property-test is not in the phase 2 line, by the person's choice "Gate runs it in debug"). Locked AC-2 (command) and AC-3 |
| T3 | Fix the race in the unit test txn::tests::a_panic_with_the_writer_open_frees_the_writer_slot (crates/engine/src/txn.rs:607 asserts no pins while the second thread's WriteTxn may still be alive), test code only; prove it with repeated runs, then the full TESTS set with ./run_gates.sh 0, 1 and 2 PASS on a committed tree | DONE | 5f49edc | Dependencies: None. From the Goal Gate FAIL of run 17 (gate 1 failed on this test); authorized by the person's "retry now". The test belongs to single-writer-transactions (8a7e7a5); no product code changes |
| T4 | Build summary: todos/snapshot-property-test/build-summary.md, one per feature, listing what was built and every decision taken on the person's behalf | DONE | (this commit) | Dependencies: T3 (the summary records its fix and final evidence). Required by the launch context; missing after run 17 |

## Log

- 2026-11-25: loaded from the launch context; two tasks. Branch feature/snapshot-property-test @ e80e70c (locked acceptance/snapshot-property-test files committed unchanged).
- 2026-11-25: T1 done — 10,000 cases pass on the real engine (459 s); 6 broken engine copies each fail it.
- 2026-11-25: T2 done — Phase 2 gate PASS, recorded as 49bd684 "Phase 2: gate passed"; gates 0 and 1 PASS.
- 2026-11-26: retry after the Goal Gate FAIL (run 17: gate 1 failed on a racy engine unit test; build summary missing). T1 and T2 stay DONE; T3 and T4 added.
- 2026-11-26: T3 done — the test joins the second writer before counting pins; 0 failures in 600 runs; 61 acceptance files and gates 0, 1, 2 PASS.
- 2026-11-26: T4 done — todos/snapshot-property-test/build-summary.md written; citations checked.
