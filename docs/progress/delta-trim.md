# Delta trim: progress

Work: the "Delta trim" feature (slug `delta-trim`), stage 2 task list from the launch context
(T1–T2, in dependency order). Run log: `docs/delta-trim/runlog.md`. Branch: feature/delta-trim,
created from feature/single-writer-transactions.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | View eviction in facet-delta: when DeltaStore::trim raises the trim point, evict cached column views whose W is below it | DONE | c242e55 | Dependencies: None. Which versions trim keeps is unchanged (snapshot-reads locked AC-3/AC-4); unit tests: evicted views rebuilt correctly, views at or above the point keep their Arc, SharedDelta/Snapshot reads unchanged |
| T2 | Watermark registry and trim in facet-engine: LayoutId, WatermarkError, register_layout, advance_watermark (refusals, then trim to P = min(table's lowest watermark, oldest pinned S) under the pins lock), delta_versions, trim_point, views and searches from max(w, trim point) | DONE | (this commit) | Dependencies: T1. Locked AC-1, AC-2, AC-3; unit tests for the trim point (several layouts, read and write pins, a table without layout), refusals, a pin taken during a trim |

## Log

- 2026-11-25: loaded from the launch context; two tasks. Branch feature/delta-trim @ 6cf79dd (locked acceptance/delta-trim files committed unchanged).
- 2026-11-25: T1 done — raising the trim point evicts cached views starting below it.
- 2026-11-25: T2 done — watermark registry and trim; all 3 locked delta-trim tests pass.
