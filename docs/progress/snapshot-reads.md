# Snapshot reads: progress

Work: the "Snapshot reads" feature (slug `snapshot-reads`), stage 2 task list from the launch
context (T1–T3, in dependency order). Run log: `docs/snapshot-reads/runlog.md`. Branch:
feature/snapshot-reads, created from feature/delta-vector-view.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | DeltaStore::trim(&mut self, w, live: &[Lsn]) and a version count, plus the DeltaError variant for w above the last applied LSN | TODO | | Dependencies: None. Drops versions with LSN ≤ w except, per key, the newest at or below each live S; versions above w never dropped; records the trim point (max w) so a snapshot taken after a trim ignores versions at or below it (implied by locked AC-3, see run log); pure, single-threaded, unit tests first |
| T2 | SharedDelta in crates/delta/src/shared.rs: open (replay), commit (validate, append, apply, serialised), last_durable, versions, trim; CommitError | TODO | | Dependencies: T1. Validation shared with DeltaStore::apply (LSN aside) so the log never holds a batch the delta rejects; delta applies under the log-assigned LSN |
| T3 | Snapshot: snapshot() with S = last_durable(), multiset pins released in Drop, get / column_view / vector_search at S (lock per read, Condvar wait until S applied); SnapshotRead | TODO | | Dependencies: T2. Snapshot records the trim point when taken; its reads ignore versions at or below it and column_view / vector_search use max(w, that point) |

## Log

- 2026-11-25: loaded from the launch context; three tasks. Branch feature/snapshot-reads @ 391d96a (locked acceptance/snapshot-reads files committed unchanged).
