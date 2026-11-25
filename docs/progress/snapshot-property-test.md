# Snapshot property test: progress

Work: the "Snapshot property test" feature (slug `snapshot-property-test`), stage 2 task list from
the launch context (T1–T2, in dependency order). Run log: `docs/snapshot-property-test/runlog.md`.
Branch: feature/snapshot-property-test, created from feature/delta-trim.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | Property test: proptest dev-dependency on facet-engine; crates/engine/tests/snapshot_property.rs with 10,000 cases (PROPTEST_CASES ignored), a fresh Database per case over p and q, up to 40 sequential operations, a plain oracle of committed transactions; get / column_view / vector_search through held readers and the writer's own-write gets; summary line; proof on at least 3 broken engine copies | DONE | c8a0605 | Dependencies: None. Locked AC-1. A failing case on the real engine stops the run for discussion |
| T2 | Close Phase 2: the phase 2 line in run_gates.sh (committed), ./run_gates.sh 2 on a clean tree with full output, scripts/record_gate.sh 2 ("Phase 2: gate passed", PROGRESS.md only), then ./run_gates.sh 0 and 1 again | DONE | 5623a2f, 49bd684 | Dependencies: T1 (the gate runs the property test through cargo test --workspace; acceptance/snapshot-property-test is not in the phase 2 line, by the person's choice "Gate runs it in debug"). Locked AC-2 (command) and AC-3 |

## Log

- 2026-11-25: loaded from the launch context; two tasks. Branch feature/snapshot-property-test @ e80e70c (locked acceptance/snapshot-property-test files committed unchanged).
- 2026-11-25: T1 done — 10,000 cases pass on the real engine (459 s); 6 broken engine copies each fail it.
