# Snapshot reads: build summary

Branch `feature/snapshot-reads`, from `feature/delta-vector-view` (the unmerged Phase 1 stack, the
delta store, the column view and the vector view). Locked acceptance tests:
`acceptance/snapshot-reads/` (391d96a).

## What was built

- T1 (8421cfc): `DeltaStore::trim(w, live)` (`crates/delta/src/store/trim.rs:14`) drops versions at
  or below w except, per key, the newest at or below each live S, in one `retain` pass (`:26`); a
  version above w still shadows older ones for S at or above it. `w` above the last applied LSN is
  `DeltaError::TrimAboveApplied` (`crates/delta/src/store.rs:93`). The trim point is the highest
  w so far (`trim.rs:37`, `trimmed()` `:53`); `len()` (`:42`) counts versions.
- T2 (5765437): `SharedDelta` (`crates/delta/src/shared.rs:45`) over one `GroupCommitLog` and one
  `RwLock<DeltaStore>`. `open` (`:63`) replays the log. `commit` (`:91`) validates with the delta's
  own rules (`:94`; `DeltaStore::validate`, `store.rs:186`, sharing `stage`, `:192`, with `apply`),
  appends (`:96`) and applies under the log's LSN; commits are serialised. `trim` (`:124`) passes
  the live pins (`:127`). `CommitError` (`:24`) wraps `LogError` and `DeltaError`.
- T3 (37b9ece): `Snapshot` and `SnapshotRead` (`crates/delta/src/shared/snapshot.rs:28`, `:17`),
  re-exported from `facet_delta` (`crates/delta/src/lib.rs:6`). `snapshot()` (`snapshot.rs:37`)
  takes S = last_durable() and the trim point under the pin lock and counts the pin; `Drop`
  (`:100`) releases it. Reads wait on a Condvar until S is applied (`:88`; signalled by
  `apply_logged`, `shared.rs:104`), then read under the read lock only, skipping versions at or
  below the snapshot's trim point (`get_above`, `store.rs:225`; `max(w, trim point)` for views,
  `snapshot.rs:71`).
- 18 unit tests: 4 for trim (`trim.rs`), 8 for the handle (`shared.rs`), 6 for snapshots
  (`snapshot.rs`).

## Results

- Workspace: 194 passed, 0 failed (summed with awk); fmt, clippy and build are clean.
- Acceptance: 50 of 50 files pass, including snapshot-reads AC-1 to AC-5. `run_gates.sh 0` and
  `run_gates.sh 1` PASS (at cfae5bc, full output kept).
- Delta-store AC-4 point read: 452.7 ns at 1M entries (limit 1,000 ns).

## Decisions and deviations

- The trim point per snapshot. Locked AC-3 expects a snapshot taken after trim(50) to read keys 1
  and 3 as NotInDelta, although trim keeps their @30 and @38 for the live S = 40. So a snapshot
  records the trim point when taken and skips versions at or below it (the base holds them).
  Snapshots taken before the trim read what they read before. This goes beyond the brief's "same
  meaning as DeltaRead at S" for snapshots taken after a trim.
- `DeltaStore::apply` was split into `stage` + `apply`, and `validate` reuses `stage`, so commit
  and apply cannot disagree. `apply`'s behaviour is unchanged.
- A commit holds the writer mutex across the log append, so no two concurrent commits use the
  same group-commit sync. Throughput is not a goal here (single writer, no speed target).
- `commit` panics (`expect`) if a validated batch fails to apply at the log's LSN: that cannot
  happen while `commit` is the only write path, and returning an error after the record is durable
  would leave the log ahead of the delta, with readers waiting forever.
- Pins are a count per S (`BTreeMap<Lsn, usize>`). Every lock is taken poison-tolerantly, because
  each critical section leaves its data valid.
- The column-view cache is not evicted by trim (Delta trim's job). A view cached before a trim
  still holds the versions it was built from.
