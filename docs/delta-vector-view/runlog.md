# Delta vector view: run log

Experiment journal for the `delta-vector-view` feature. Appended across every task and run; state
lives in `docs/progress/delta-vector-view.md`.

## Contract

- Correctness: the locked `env -u NODE_TEST_CONTEXT node --test acceptance/delta-vector-view/ac-1-newest-in-range.test.mjs`,
  `ac-2-top-k.test.mjs`, `ac-3-invalid.test.mjs` (committed at 204100f).
  Full suite: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo build --workspace`, `cargo test --workspace`, every `acceptance/*/*.test.mjs` file run one
  by one with NODE_TEST_CONTEXT unset on a committed tree, `./run_gates.sh 0`, `./run_gates.sh 1`,
  `cargo tree --workspace -e normal,dev` with no database crates.
- Metric: none. The brief sets no speed target ("Do not tune further; there is no speed target for
  this feature"), so there is no optimization loop. The one speed check is a regression guard:
  the locked delta-store AC-4 point read must stay under 1,000 ns at 1M entries, measured with no
  other facet test binary running (`pgrep -fl 'facet-ac_'` empty).

## Entries

- 2026-11-25: Load. Branch feature/delta-vector-view @ 204100f (from feature/delta-column-view @ 6bb6ebf),
  clean. One task (T1). The locked tests were proven before locking: they fail to compile on
  6bb6ebf (no vector_search or VectorHits), pass against a scratch reference implementation, and
  15 broken copies each fail the criterion they target.
- 2026-11-25: T1 start — DeltaStore::vector_search and VectorHits. Starting commit 794cfbb.
  Development only (no TASK_TARGET; the brief sets no speed target, so no optimization). Acceptance:
  locked AC-1 (newest vector per key in (W, S], squared L2, ties by key, deleted keys), AC-2 (k = 3,
  0, 10, 1000, 5000 over 1,000 keys), AC-3 (range errors first, non-vector / past-the-schema /
  nullable column and wrong-length query are errors, never panics). Plan: shared range check with
  column_view, then the column checks, then column_view(w, s) for the flat ColumnData::Vector
  array (no second cache); rank (distance by total_cmp, row index) where row index order is key
  order, select the k smallest, read only their keys.
- 2026-11-25: T1 red. `crates/delta/src/store/vector_view.rs` with the 6 unit tests and a `todo!()`
  body; `sh -c 'cargo test -p facet-delta 2>&1'` → `test result: FAILED. 14 passed; 6 failed`
  (all 6 vector_view tests panicked at the stub; every older delta test passed).
- 2026-11-25: T1 green. Implementation: the range check is factored out of column_view into
  `check_range` (`crates/delta/src/store/column_view.rs:36`) and called first
  (`vector_view.rs:35`); then the column checks (`:39` past the schema or not a vector,
  `:43` nullable, `:46` query length); then `column_view(w, s)` (`:53`) supplies the flat vector
  array and the cache. Ranking is (distance by `total_cmp`, row index) (`:66`), and row index
  order is key order because the view's rows are sorted by key; `select_nth_unstable_by` (`:71`)
  keeps the k smallest and `sort_unstable_by` (`:75`) orders them. A 7th unit test (dim-0 column)
  was added for the `row * dim` slicing. `cargo test -p facet-delta` → `20 passed; 0 failed`
  before the 7th test.
- 2026-11-25: T1 unit-test mutants (scratch copy, `cargo test -p facet-delta --lib vector_view`):
  no-tie-break, partial-cmp, sqrt, k-off-by-one, k0-all, no-nullable, column-before-range,
  no-dim-check and deleted-empty-k0 each fail 1–4 tests. own-view-no-cache did not compile
  (`build_view` is private) and is not counted.
- 2026-11-25: T1 full check at c1e2272: `cargo fmt --all --check` 0, `cargo clippy --workspace
  --all-targets -- -D warnings` 0, `cargo build --workspace` 0, `cargo test --workspace` 0 →
  `grep '^test result' | awk` = 176 passed, 0 failed (169 before + 7). `cargo tree --workspace -e
  normal,dev` has 0 matches for rusqlite|sled|rocksdb|duckdb|redb|lmdb; facet-delta depends on
  exactly facet-core and facet-log.
- 2026-11-25: T1 acceptance at beb0bf9 (clean tree; `pgrep -fl 'facet-ac_'` empty; load 4.26 at
  start, 5.46 at end): every `acceptance/*/*.test.mjs` file run one by one with NODE_TEST_CONTEXT
  unset → 45/45 exit 0, fail 0, including delta-vector-view AC-1, AC-2 and AC-3.
  `./run_gates.sh 0` → `phase 0: PASS`; `./run_gates.sh 1` → `phase 1: PASS`.
- 2026-11-25: Measure (regression guard only, no TASK_TARGET): delta-store AC-4 best 433.1 ns per
  point read at 1M entries (< 1,000 ns). Baseline: 463.0 ns at the end of delta-column-view.
  No optimization experiments: none kept, none rejected.
- 2026-11-25: T1 verdict: DONE · baseline n/a (no metric) · final n/a · task target NOT APPLICABLE ·
  commit c1e2272 · 0 remaining.
