# Delta vector view: progress

Work: the "Delta vector view" feature (slug `delta-vector-view`), stage 2 task list from the launch
context (T1). Run log: `docs/delta-vector-view/runlog.md`. Branch: feature/delta-vector-view,
created from feature/delta-column-view.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | DeltaStore::vector_search(&self, w, s, col, query, k) -> Result<VectorHits, DeltaError> in store/vector_view.rs, VectorHits re-exported from lib.rs | TODO | | Range checks first (via column_view), then column checks: ColId past the schema or not DataType::Vector, nullable vector column, query length != dim, each a new DeltaError variant with a Display message; brute force over the column view's flat ColumnData::Vector values (no second cache), squared L2 in f32, ranked by f32::total_cmp then key in cmp_values order, truncated to k; deleted = the view's deleted keys; unit tests first; no metric, no optimization |

## Log

- 2026-11-25: loaded from the launch context; one task. Branch feature/delta-vector-view @ 204100f (locked acceptance/delta-vector-view files committed unchanged).
