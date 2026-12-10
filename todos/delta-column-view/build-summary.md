# Delta column view: build summary

Branch `feature/delta-column-view`, from `feature/delta-store` (the unmerged Phase 1 stack plus the
delta store). Locked acceptance tests: `acceptance/delta-column-view/` (2371358).

## What was built

- `DeltaStore::column_view(&self, w, s) -> Result<Arc<ColumnView>, DeltaError>`
  (`crates/delta/src/store/column_view.rs:24`), with `ColumnView { pub rows: ColumnBatch,
  pub deleted: Vec<Value> }` (`column_view.rs:14`), re-exported from `crates/delta/src/lib.rs`.
  - Checks W > S, then S above the last applied LSN, before the cache is touched:
    `DeltaError::RangeReversed { w, s }` and `DeltaError::SnapshotNotApplied { s, last }`
    (`crates/delta/src/store.rs:77`, `store.rs:80`).
  - `build_view` (`column_view.rs:47`) walks the (key, LSN descending) map once: per key the first
    version at or below S is its newest there (`column_view.rs:52`), kept only if above W
    (`column_view.rs:56`); rows go
    through `ColumnBatch::from_rows` in key order (`column_view.rs:64`), tombstones into `deleted`.
  - Cache: `views: Mutex<BTreeMap<(Lsn, Lsn), Arc<ColumnView>>>` in `DeltaStore`
    (`store.rs:118`). A miss builds the view without holding the lock, then
    `entry(..).or_insert`, so concurrent requests for one range all get the same `Arc`.

## Results

- Workspace tests 169/0 (163 before + 6 new); fmt, clippy -D warnings, build pass.
- At cb3234b: locked AC-1..AC-3 pass; all 42 acceptance files pass; `./run_gates.sh 0` and `1` PASS.
  Commands and output: `docs/delta-column-view/runlog.md`.

## Decisions and deviations

- Module placement: `store/column_view.rs` as a child of `store` (not `src/column_view.rs`) keeps
  the store's fields private.
- W > S is checked before S > last, so (13, 12] on a store at @12 reports `RangeReversed`.
- A W == S view goes through the normal path, so it is built (empty) and cached like any range.
- A poisoned cache lock is recovered (`PoisonError::into_inner`): every insert is one call, so the
  map is never half-updated.
- `ColumnBatch::from_rows` failing would mean `apply` stored a row that does not fit the schema;
  that is treated as a bug (`expect`), not a `DeltaError`.
- Concurrent misses for the same range may each build the view; only the first insert is kept.
