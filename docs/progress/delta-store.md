# Versioned delta store with tombstones: progress

Work: the "Versioned delta store with tombstones" feature (slug `delta-store`), stage 2 task list
from the launch context (T1, T2). Run log: `docs/delta-store/runlog.md`. Branch:
feature/delta-store, created from feature/log-append-bench.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | DeltaStore in crates/delta/src/store.rs (apply, get, DeltaError), re-exported from lib.rs | TODO | | BTreeMap keyed by (key ordered by cmp_values, Reverse(Lsn)); Version = Row or Tombstone; all-or-nothing apply; get returns DeltaRead { Found(&Row), Deleted, NotInDelta } (names pinned by the locked tests); set-based unit tests over Int, Str, Bytes keys; locked AC-1..AC-3 pass |
| T2 | Criterion bench crates/delta/benches/point_read.rs (delta_point_read/entries/1000000) | TODO | | 1M versions over 1M Int keys in 1,024-row batches; 1,024 pre-generated random present keys per iteration; Throughput::Elements(1024); each read asserted; criterion workspace dev-dependency; locked AC-4 passes; three runs, median; optimize only if > 1,000 ns per read |

## Log

- 2026-11-24: loaded from the launch context; two tasks. Branch feature/delta-store @ cd7f32d (locked acceptance/delta-store files committed unchanged).
