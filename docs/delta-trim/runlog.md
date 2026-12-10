# Delta trim: run log

Experiment journal for the `delta-trim` feature. Appended across every task and run; state lives in
`docs/progress/delta-trim.md`.

## Contract

- Correctness: the locked `env -u NODE_TEST_CONTEXT node --test acceptance/delta-trim/<file>.test.mjs`
  for ac-1-trim-point, ac-2-trim-on-advance and ac-3-bounded (committed at 6cf79dd).
  Full suite: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo build --workspace`, `cargo test --workspace`, every `acceptance/*/*.test.mjs` file run one
  by one with NODE_TEST_CONTEXT unset on a committed tree, `./run_gates.sh 0` and `./run_gates.sh 1`
  with their full output kept, `cargo tree --workspace -e normal,dev` with no database crates.
- Metric: none. The brief sets no speed target and forbids speed claims; AC-3's bound is a version
  count, checked by the locked test. Regression guard only: the locked delta-store AC-4 point read
  must stay under 1,000 ns at 1M entries, measured with `pgrep -fl 'facet-ac_'` empty.
- API the locked tests pin: `facet_engine::{LayoutId, WatermarkError}`; `register_layout(&str) ->
  Result<LayoutId, WatermarkError>`; `advance_watermark(LayoutId, Lsn) -> Result<(), WatermarkError>`
  (tests pass `id.clone()`, so LayoutId is Clone); `delta_versions(&str) -> Option<usize>`,
  `trim_point(&str) -> Option<Lsn>` (None for an unknown table); variants Backwards, PastDurable,
  UnknownTable matched with `{ .. }`. AC-2 requires that a column view built before a trim is not
  served after it.

## Entries

- 2026-11-25: Load. Branch feature/delta-trim @ 6cf79dd (from feature/single-writer-transactions @
  dc9253f), clean. Two tasks: T1 → T2. The locked tests were proven before locking: they fail to
  compile on dc9253f (no LayoutId / WatermarkError), pass against a scratch reference, and 9 broken
  copies each fail the criterion they target.
- 2026-11-25: T1 start — view eviction in facet-delta. Starting commit cf3bc94. Development only
  (no TASK_TARGET). Requirements: after `DeltaStore::trim` sets the trim point, every cached column
  view whose W is below it is removed from the cache (the versions it copied are then freed once no
  caller holds the Arc); views with W at or above it stay cached (same Arc). Which versions trim
  keeps is unchanged. A refused trim (w above the last applied LSN) evicts nothing. SharedDelta and
  Snapshot reads give the same results after the eviction: a view asked for again is rebuilt from
  the versions trim kept for live snapshots. Locked ACs exercising it later: delta-trim AC-2 (through
  T2). Plan: make `cached()` visible to the sibling `trim` module (`pub(super)`), add one `retain` in
  `trim`, unit tests in `trim.rs` and `shared/snapshot.rs` first.
- 2026-11-25: T1 build. Red first: the new `a_trim_evicts_the_cached_views_that_start_below_the_trim_point`
  (`crates/delta/src/store/trim.rs`) and the extended `a_snapshot_taken_after_a_trim_skips_what_the_base_now_holds`
  (`crates/delta/src/shared/snapshot.rs`) failed ("W below 9 evicted": all 6 ranges still cached;
  "the view was evicted"). Then `trim` evicts, only when it raises the trim point, every cached view
  with W below the new point (`retain`); `cached()` is `pub(super)` so the sibling `trim` module
  reaches it. Which versions trim keeps is unchanged. Decision: a trim that does not raise the trim
  point evicts nothing (a view built after the trim, from the kept versions, stays cached).
  Tests: views (0,12], (4,12], (8,12] evicted by trim(9), (9,9], (9,12], (10,12] kept with the same
  Arc; evicted ranges rebuilt equal to (9,12]; a refused trim and trim(0) evict nothing; a Snapshot's
  view cached before a trim is rebuilt after it with the same rows and deletes. 4 broken copies,
  each killed: no eviction, eviction at the point (`>`), evicting everything, evicting on every trim.
  Checks: fmt OK; clippy -D warnings exit 0; build OK; `sh -c 'cargo test --workspace 2>&1'` exit 0,
  217 passed, 0 failed (216 + 1 new); no database crate in `cargo tree`; facet-delta depends on
  facet-core and facet-log only.
- 2026-11-25: T1 evidence on committed c242e55 (clean before and after; load 6.93 → 8.62; no
  `facet-ac_` process before or after): the 56 earlier acceptance files exit 0, each run on its own
  with NODE_TEST_CONTEXT unset. The 3 delta-trim files exit 1 and still fail to compile (E0432:
  no LayoutId or WatermarkError), as expected before T2. `./run_gates.sh 0` exited 0 with "phase 0:
  PASS" and `./run_gates.sh 1` exited 0 with "phase 1: PASS" (full outputs kept in dt1-suite/).
  Guard: delta-store AC-4 best 441.5 ns (< 1,000 ns). Verdict: T1 DONE · baseline n/a · final
  441.5 ns guard · task target NOT APPLICABLE · commit c242e55.
- 2026-11-25: T2 start — watermark registry and trim in facet-engine. Starting commit 6b4d074.
  Development only (no TASK_TARGET). Requirements: `LayoutId` (Clone), `WatermarkError`
  (UnknownTable, UnknownLayout, Backwards, PastDurable); `register_layout(&str)` at Lsn(0);
  `advance_watermark(LayoutId, Lsn)` refuses an unknown id, a backwards move or one past
  `last_durable()`, changing nothing, else records it and, before returning, trims the layout's table
  to P = min(the table's lowest watermark, oldest pinned S), with `DeltaStore::trim(P, &[])`. A table
  with no layout is never touched. `delta_versions` / `trim_point` (None for an unknown table).
  Transaction `column_view` / `vector_search` read from max(w, trim point). Locked ACs: AC-1, AC-2,
  AC-3. Design: `crates/engine/src/watermark.rs`; lock order layouts → pins → deltas (no other
  path takes them the other way round). Advances are serialised by the layouts lock. A watermark
  can be durable but not yet applied (a commit between its log write and its apply), so before
  trimming, advance waits until the deltas have applied the table's lowest watermark, while it holds
  no pins lock. Then P is computed and the delta trimmed with the pins lock held, so no transaction
  can pin an S below P in between.
- 2026-11-25: T2 build. `crates/engine/src/watermark.rs`: `LayoutId(usize)` (Copy), `WatermarkError`
  (UnknownTable, UnknownLayout, Backwards, PastDurable), `register_layout`, `advance_watermark`,
  `delta_versions`, `trim_point`; `Database` gains `layouts` and `wait_until_applied(lsn)` (shared
  with `Pin`); transaction `column_view` / `vector_search` read from max(w, trim point). Lock order
  layouts → (wait for apply, no lock held) → pins → deltas write.
  Locked acceptance on the working tree: all 3 delta-trim files exit 0.
  Tests: 5 unit tests (each table trims to its own lowest watermark, a table without layout is
  untouched, a later layout at 0 holds the point; the oldest open snapshot holds the point, then
  the next oldest, and an open writer never holds it below a watermark; refusals (Backwards,
  PastDurable, UnknownLayout, UnknownTable) change nothing; readers coming and going under 300
  commits + lagging advances never see the trim point pass their snapshot; a commit stopped between
  its log write and its apply, by holding a delta read guard, makes an advance to its LSN and a new
  reader wait until it applies). The last one also closes single-writer-transactions' gap: the
  commit's `notify_all` waking a reader that began mid-commit is now tested.
  Broken copies (11): killed by assertion — pins ignored; newest pin; advancing layout's watermark
  only; layouts of all tables; trimming every table; no backwards check; no apply wait. Killed by a
  hang (test timeout) — no last-durable check (the advance then waits forever for an LSN that is
  never applied); commit without `notify_all`. Survived, equivalent — releasing the pins lock
  before the trim: a new pin's S = last_durable() ≥ every watermark ≥ P, so no pin can land below P;
  the lock is kept as the brief asks. Not separately tested, behaviour-equivalent after T1 — the
  view clamp to max(w, trim point): T1 already evicts views below the trim point and a rebuilt view
  holds the same rows; the clamp only keeps (0, S] keys out of the cache.
  Checks: fmt OK; clippy -D warnings exit 0; build OK; `sh -c 'cargo test --workspace 2>&1'` exit 0,
  222 passed, 0 failed (217 + 5 new); no database crate in `cargo tree`.
- 2026-11-25: T2 evidence on committed 047f357 (clean before and after; load 4.90 → 4.35; no
  `facet-ac_` process before or after): all 59 `acceptance/*/*.test.mjs` files exit 0, each run on
  its own with NODE_TEST_CONTEXT unset (the 56 earlier ones and delta-trim AC-1 … AC-3).
  `./run_gates.sh 0` exited 0 with "phase 0: PASS" and `./run_gates.sh 1` exited 0 with "phase 1:
  PASS" (full outputs kept in dt2-suite/). Guard: delta-store AC-4 best 439.4 ns (< 1,000 ns).
  Verdict: T2 DONE · baseline n/a · final 439.4 ns guard · task target NOT APPLICABLE · commit
  047f357. Both tasks are DONE.

## Audit (Verify Coverage and Evidence)

- 2026-11-25: Tasks: T1 DONE (c242e55) and T2 DONE (047f357), so 2/2, each with one scoped
  `[Tn] … — develop and optimize` commit. Evidence, progress and build-summary commits are separate
  (6b4d074, aaf96ae, 9f2b750). No task was skipped or blocked.
- TESTS re-run on 9f2b750, which only adds `todos/delta-trim/build-summary.md`; `git diff --stat
  047f357 HEAD -- crates acceptance` is empty. `cargo fmt --all --check` exit 0; `cargo clippy
  --workspace --all-targets -- -D warnings` exit 0; `sh -c 'cargo test --workspace 2>&1'` exit 0,
  222 passed and 0 failed (summed with awk). All 59 `acceptance/*/*.test.mjs` files exit 0, each run
  on its own with NODE_TEST_CONTEXT unset (the 56 earlier ones and delta-trim AC-1 … AC-3).
  `./run_gates.sh 0` exited 0 with "phase 0: PASS" and `./run_gates.sh 1` with "phase 1: PASS"
  (full outputs kept in dv-suite/). The tree was clean before and after, and no `facet-ac_` process
  was left.
- Metric: no task is metric-bearing (no TASK_TARGET; the brief forbids speed claims). The guard,
  the delta-store AC-4 best in ns at 1M entries (limit 1,000): T1 441.5 → T2 439.4 → audit 454.6.
  Each was taken by the locked test's own sampler on a committed tree with no `facet-ac_` process
  running. No optimization experiments were run, so nothing was kept or reverted.
- Coverage walk (each new function and branch → the test that reaches it):
  - `register_layout` and its UnknownTable refusal: watermark tests and AC-1.
  - `advance_watermark`: UnknownLayout, Backwards and PastDurable (`refused_advances_change_nothing`,
    AC-1); the apply wait (`an_advance_and_a_reader_wait_for_a_durable_commit_to_be_applied`); P
    with and without a pin (`the_oldest_open_snapshot_holds_the_trim_point`, AC-1, AC-3); the
    per-table minimum (`each_table_trims_to_its_own_lowest_layout_watermark`).
  - `delta_versions` and `trim_point`, including None for an unknown table: the refusals test and
    AC-1.
  - T1 eviction: `a_trim_evicts_the_cached_views_that_start_below_the_trim_point` and the snapshot
    test.
  - Gaps, recorded in the build summary: `Display for WatermarkError`
    (`crates/engine/src/watermark.rs:33`) is untested. The view clamp (`crates/engine/src/txn.rs:83`,
    `:98`) behaves the same as no clamp once T1 evicts the views. The `expect` after the trim
    (`watermark.rs:111`) is unreachable, because the apply wait comes first.
  - Two broken copies are caught only by a hang (no last-durable check; commit without
    `notify_all`); one is equivalent (pins lock released before the trim).
- Citations: every `file:line` in the build summary and this run log re-checked with `sed -n`
  against the code, which is unchanged since the last code commit 047f357.
- Build summary: `todos/delta-trim/build-summary.md` (9f2b750), listing every decision taken on the
  person's behalf, including that trimmed keys read as absent until merged base-plus-delta reads
  exist.
