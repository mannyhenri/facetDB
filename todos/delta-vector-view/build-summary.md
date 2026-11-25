# Delta vector view: build summary

Branch `feature/delta-vector-view`, from `feature/delta-column-view` (the unmerged Phase 1 stack, the
delta store and the column view). Locked acceptance tests: `acceptance/delta-vector-view/` (204100f).

## What was built

- `DeltaStore::vector_search(w, s, col, query, k) -> Result<VectorHits, DeltaError>`
  (`crates/delta/src/store/vector_view.rs:27`), and `VectorHits { hits, deleted }` (`:15`),
  re-exported from `facet_delta` (`crates/delta/src/lib.rs:5`).
- The order of checks: the range check shared with column_view (`crates/delta/src/store/column_view.rs:36`,
  called at `vector_view.rs:35`), then the column must exist and be a vector column (`:39`), not
  nullable (`:43`), with a query of its dimension (`:46`).
- The flat array is the column view's vector column, taken from `column_view(w, s)` (`:53`), so a
  search shares the view's (W, S) cache.
- Ranking: squared L2 distance in f32, ordered by `total_cmp` and then row index (`:66`). Row order
  is key order, so ties go by key. `select_nth_unstable_by` (`:71`) keeps the k smallest.
- New `DeltaError` variants `NotVectorColumn(ColId)`, `NullableVectorColumn(ColId)` and
  `QueryDimMismatch { dim, len }` (`crates/delta/src/store.rs:86`, `:88`, `:90`), with Display messages.
- 7 unit tests in `vector_view.rs`.

## Results

- Workspace: 176 passed, 0 failed (summed with awk); fmt, clippy and build are clean.
- Acceptance: 45 of 45 files pass, including delta-vector-view AC-1 to AC-3. `run_gates.sh 0` and
  `run_gates.sh 1` PASS (at beb0bf9).
- Delta-store AC-4 point read: 433.1 ns at 1M entries (limit 1,000 ns).

## Decisions and deviations

- The range check moved out of `column_view` into `check_range`, so both methods refuse ranges the
  same way and range errors come before column errors. `column_view`'s behaviour is unchanged.
- Ties are broken by row index rather than by calling `cmp_values` on keys. The column view's rows
  are already in `cmp_values` key order, so this is the same order without cloning every key; only
  the k kept keys are read.
- NaN: `total_cmp` places a NaN distance by its sign bit (above every number if positive). It is
  deterministic but not "NaN last" for a negative NaN. The unit test asserts determinism and
  key order among NaNs, not the sign.
- A `Vector { dim: 0 }` column (which `Schema` allows) gives every row distance 0, so the order is
  key order.
