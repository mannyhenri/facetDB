# Versioned delta store with tombstones: progress

Work: the "Versioned delta store with tombstones" feature (slug `delta-store`), stage 2 task list
from the launch context (T1, T2). Run log: `docs/delta-store/runlog.md`. Branch:
feature/delta-store, created from feature/log-append-bench.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | DeltaStore in crates/delta/src/store.rs (apply, get, DeltaError), re-exported from lib.rs | DONE | 2cdfa2a, 7ce4e59 | BTreeMap keyed by (key ordered by cmp_values, Reverse(Lsn)); Version = Row or Tombstone; all-or-nothing apply; get returns DeltaRead { Found(&Row), Deleted, NotInDelta } (names pinned by the locked tests); set-based unit tests over Int, Str, Bytes keys; locked AC-1..AC-3 pass |
| T2 | Criterion bench crates/delta/benches/point_read.rs (delta_point_read/entries/1000000) | DONE | 26f009a | 1M versions over 1M Int keys in 1,024-row batches; 1,024 pre-generated random present keys per iteration; Throughput::Elements(1024); each read asserted; criterion workspace dev-dependency; locked AC-4 passes; three runs, median; optimize only if > 1,000 ns per read |

## Log

- 2026-11-24: loaded from the launch context; two tasks. Branch feature/delta-store @ cd7f32d (locked acceptance/delta-store files committed unchanged).
- 2026-11-24: T1 DONE at 2cdfa2a (+7ce4e59 restores the crate_builds test the locked cargo-workspace test needs): locked AC-1..AC-3 pass; AC-4 public-API part 515-637 ns per read under load 10-75; workspace 163/0; 38/39 acceptance files (AC-4 bench part waits for T2); gates 0 and 1 PASS.
- 2026-11-24: T2 DONE at 26f009a: 3-run median 326.9 ns per read (target < 1,000 ns, met, no optimization); locked AC-4 passes (bench 334.9 ns, public API 469.3 ns); 39/39 acceptance files; workspace 163/0; gates 0 and 1 PASS. All tasks done.
