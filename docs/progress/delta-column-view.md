# Delta column view: progress

Work: the "Delta column view" feature (slug `delta-column-view`), stage 2 task list from the launch
context (T1). Run log: `docs/delta-column-view/runlog.md`. Branch: feature/delta-column-view,
created from feature/delta-store.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | DeltaStore::column_view(&self, w, s) -> Result<Arc<ColumnView>, DeltaError> with its (W, S) cache, re-exported from lib.rs | DONE | (this commit) | One scan of the (key, LSN desc) map: per key the first version with LSN <= S, kept if LSN > W; rows via ColumnBatch::from_rows in key order, tombstones into deleted; Mutex<BTreeMap<(Lsn, Lsn), Arc<ColumnView>>>; W > S and S above last applied rejected with new DeltaError variants before the cache; set-based unit tests first (AC-1..AC-3 cases, Str/Bytes keys, re-insert after delete in range); no metric, no optimization |

## Log

- 2026-11-24: loaded from the launch context; one task. Branch feature/delta-column-view @ 2371358 (locked acceptance/delta-column-view files committed unchanged).
- 2026-11-24: T1 DONE: 6 new unit tests red on a todo!() stub, then green; workspace 169/0; fmt, clippy -D warnings, build PASS; facet-delta deps still facet-core, facet-log. Acceptance set run on the committed tree: see run log.
