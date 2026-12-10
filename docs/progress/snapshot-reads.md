# Snapshot reads: progress

Work: the "Snapshot reads" feature (slug `snapshot-reads`), stage 2 task list from the launch
context (T1–T3, in dependency order). Run log: `docs/snapshot-reads/runlog.md`. Branch:
feature/snapshot-reads, created from feature/delta-vector-view.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | DeltaStore::trim(&mut self, w, live: &[Lsn]) and a version count, plus the DeltaError variant for w above the last applied LSN | DONE | 8421cfc | Dependencies: None. Drops versions with LSN ≤ w except, per key, the newest at or below each live S; versions above w never dropped; records the trim point (max w) so a snapshot taken after a trim ignores versions at or below it (implied by locked AC-3, see run log); pure, single-threaded, unit tests first |
| T2 | SharedDelta in crates/delta/src/shared.rs: open (replay), commit (validate, append, apply, serialised), last_durable, versions, trim; CommitError | DONE | 5765437 | Dependencies: T1. Validation shared with DeltaStore::apply (LSN aside) so the log never holds a batch the delta rejects; delta applies under the log-assigned LSN |
| T3 | Snapshot: snapshot() with S = last_durable(), multiset pins released in Drop, get / column_view / vector_search at S (lock per read, Condvar wait until S applied); SnapshotRead | DONE | 37b9ece | Dependencies: T2. Snapshot records the trim point when taken; its reads ignore versions at or below it and column_view / vector_search use max(w, that point) |

## Log

- 2026-11-25: loaded from the launch context; three tasks. Branch feature/snapshot-reads @ 391d96a (locked acceptance/snapshot-reads files committed unchanged).
- 2026-11-25: T1 DONE at 8421cfc. 4 new unit tests red on todo!() stubs (21 passed, 4 failed), then green; workspace 180 passed / 0 failed; at 3c9d6f5 45/50 acceptance files pass (the 5 snapshot-reads files fail to compile until T2/T3, as expected), run_gates 0/1 PASS; delta-store AC-4 best 436.0 ns. 2 remaining (T2, T3).
- 2026-11-25: T2 DONE at 5765437. 7 of 8 new unit tests red on todo!() stubs (26 passed, 7 failed; the 8th is a compile-time Send + Sync + Clone check), then green; workspace 188 passed / 0 failed; at f6f84a2 45/50 acceptance files pass (the 5 snapshot-reads files now fail only on the missing facet_delta::Snapshot), run_gates 0/1 PASS; delta-store AC-4 best 417.3 ns. 1 remaining (T3).
- 2026-11-25: T3 DONE at 37b9ece. 5 of 6 new unit tests red on todo!() stubs, then green; 10/10 unit-test mutants caught after adding an at-the-trim-point case; workspace 194 passed / 0 failed; at cfae5bc 50/50 acceptance files pass (snapshot-reads AC-1..AC-5 included), run_gates 0/1 PASS; delta-store AC-4 best 452.7 ns. 0 remaining.
