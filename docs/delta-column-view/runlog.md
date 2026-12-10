# Delta column view: run log

Experiment journal for the `delta-column-view` feature. Appended across every task and run; state
lives in `docs/progress/delta-column-view.md`.

## Contract

- Correctness: the locked `node --test acceptance/delta-column-view/ac-1-newest-in-range.test.mjs`,
  `ac-2-cache.test.mjs`, `ac-3-empty-and-invalid.test.mjs` (committed at 2371358).
  Full suite: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo build --workspace`, `cargo test --workspace`, every `acceptance/*/*.test.mjs` file run one
  by one with NODE_TEST_CONTEXT unset on a committed tree, `./run_gates.sh 0`, `./run_gates.sh 1`,
  `cargo tree --workspace -e normal,dev` with no database crates.
- Metric: none. The feature has no speed target, so there is no optimization loop. The only
  recorded quantity is structural: column_view(0, 2) over 2,000 keys is one ColumnBatch of
  2,000 rows (locked AC-1), so the view is never split below 1,024 rows.

## Entries

- 2026-11-24: Load. Branch feature/delta-column-view @ 2371358 (from feature/delta-store @ f22a804),
  clean. One task (T1). The locked tests were proven before locking: they fail on f22a804 (no
  column_view), pass against a scratch reference implementation, and 13 broken copies each fail
  the criterion they target.

### T1 column_view and its (W, S) cache — start

- Starting commit 3f6b30f (feature/delta-column-view), load average 6.28 6.93 7.21; no leftover
  acceptance processes (`pgrep -fl 'facet-ac_'` printed nothing).
- Kind: development only. No TASK_TARGET (the feature has no metric).
- Acceptance: locked AC-1 (newest row per key changed in (W, S], key order, deleted keys; 2,000
  rows in one batch), AC-2 (same (W, S) -> same Arc; other pair -> other Arc; unchanged after a
  later batch), AC-3 (W == S empty; W > S and S above last applied are errors that cache nothing).
- Requirements enumerated: (R1) per key, the newest version with LSN <= S, kept only if its LSN
  > W; (R2) rows in primary-key order (cmp_values) as one ColumnBatch built with
  ColumnBatch::from_rows, no row cap; (R3) a tombstone as that version puts the key in `deleted`,
  in the same order; a key deleted and re-inserted inside the range is a row, not deleted;
  (R4) W == S is an empty view; (R5) W > S and S > last applied are typed DeltaError variants,
  checked before the cache is touched; (R6) the first request per (W, S) stores an
  Arc<ColumnView> in a Mutex<BTreeMap<(Lsn, Lsn), Arc<ColumnView>>>, later ones return that Arc,
  also after later batches; (R7) column_view takes &self; get/apply unchanged; (R8) Int, Str,
  Bytes keys, key in column 0 or 1; (R9) names pinned by the locked tests:
  facet_delta::{ColumnView, DeltaError, DeltaStore}, column_view(Lsn, Lsn) ->
  Result<Arc<ColumnView>, DeltaError>, ColumnView { pub rows: ColumnBatch, pub deleted: Vec<Value> }.
- Placement: `crates/delta/src/store/column_view.rs`, a child module of `store`, so it reads the
  store's private `versions`, `schema`, `last` and `views` without widening their visibility (the
  brief allowed a new module or store.rs; a sibling module would have needed `pub(crate)` fields).
- Red: 6 new unit tests in `store/column_view.rs` against a `todo!()` stub:
  `cargo test -p facet-delta` -> `test result: FAILED. 8 passed; 6 failed` (all 6 new tests
  failed; the 8 existing ones passed, including the extended `errors_describe_the_problem`).
- Green: `cargo test -p facet-delta` -> `test result: ok. 14 passed; 0 failed`.
- Unit-test mutants (each applied to the green file with sed, then reverted):
  `*lsn <= w` -> `*lsn < w` (W inclusive): 3 failed; dropping `|| done == Some(key)` (older
  versions leak in): 3 failed; ignoring S (`if false ||`): 2 failed; no S-above-last check: 2 failed.
- Checks on the working tree: `cargo fmt --all --check` exit 0; `cargo clippy --workspace
  --all-targets -- -D warnings` exit 0; `cargo build --workspace` exit 0;
  `sh -c 'cargo test --workspace 2>&1'` exit 0, summed with awk: 169 passed, 0 failed (163 before
  + 6 new); `cargo tree --workspace -e normal,dev`: 0 lines matching rusqlite|sled|rocksdb|duckdb|
  redb|lmdb; `cargo tree -p facet-delta -e normal --depth 1`: facet-core, facet-log only.
- Measure: no metric. The structural record: `a_view_is_one_batch_however_many_rows` builds one
  ColumnBatch of 3,077 rows (3 x BATCH_ROWS + 5) from three batches, and locked AC-1 checks 2,000
  rows in one batch.
- T1 commit cb3234b. Acceptance set on the committed tree (NODE_TEST_CONTEXT unset, each file run
  on its own): HEAD cb3234b dirty=[] load { 6.42 6.31 6.86 }; no leftover `facet-ac_` processes
  before or after. 42/42 files exit 0, including
  `acceptance/delta-column-view/ac-1-newest-in-range.test.mjs exit 0 ℹ pass 1 ℹ fail 0`,
  `ac-2-cache.test.mjs exit 0 ℹ pass 1 ℹ fail 0`, `ac-3-empty-and-invalid.test.mjs exit 0 ℹ pass 1
  ℹ fail 0`, all four delta-store files (AC-4 `ℹ pass 2 ℹ fail 0`) and cargo-workspace
  (`ℹ pass 8 ℹ fail 0`). `./run_gates.sh 0` exit 0 `phase 0: PASS`; `./run_gates.sh 1` exit 0
  `phase 1: PASS`. Load after: { 7.37 7.28 7.28 }.
- Citations re-checked with `sed -n` after the last code commit; `column_view.rs:52` was cited for
  the W check, which is at `column_view.rs:56`; fixed in the build summary.
- Verdict T1: DONE. Baseline: no column_view (locked AC-1..AC-3 failing). Final: AC-1..AC-3 pass,
  no regression. Task target: not applicable. No optimization experiments (no metric).

## Audit (coverage and evidence)

- Tasks: T1 DONE (docs/progress/delta-column-view.md:9), one scoped task commit cb3234b
  (crates/delta/src/lib.rs, crates/delta/src/store.rs, crates/delta/src/store/column_view.rs and
  this feature's three docs). Other commits on the branch: 2371358 (locked tests), 3f6b30f (load
  docs), fb82eb0 (evidence and citation fix, docs only). `git diff 2371358 HEAD -- acceptance` is
  empty.
- TESTS re-run at HEAD fb82eb0 (docs-only change since cb3234b), clean tree, start load
  { 6.54 7.04 7.19 }, no leftover `facet-ac_` processes: fmt exit 0; clippy -D warnings exit 0;
  build exit 0; `cargo test --workspace` exit 0, awk sum 169 passed 0 failed; 41/42 acceptance files
  exit 0, including delta-column-view AC-1, AC-2, AC-3 (`ℹ pass 1 ℹ fail 0` each);
  `./run_gates.sh 0` exit 0 `phase 0: PASS`; `./run_gates.sh 1` exit 0 `phase 1: PASS`; end load
  { 38.54 55.94 36.72 }.
- The one red file: `acceptance/delta-store/ac-4-point-read-1m.test.mjs exit 1 ℹ pass 0 ℹ fail 2`.
  Its failure output was not captured. During that run the load average rose from ~7 to 19-56;
  `ps` showed other projects' processes (comfy-mac Python workers, logioptionsplus_updater at
  95% CPU). Re-run alone at HEAD right after, with load { 36.33 55.19 36.57 }: exit 0,
  `ac-4 round 1: 485.6 ns`, `round 2: 463.0 ns`, `best: 463.0 ns per point read`,
  `ℹ pass 2 ℹ fail 0`. It also passed at cb3234b in the T1 run (load 6.4). T1 did not change
  `get`, `apply` or `crates/delta/benches/point_read.rs`. The cause of the failed run is not
  established; the coincident machine load is the likely one.
- Metrics: none. T1 has no metric, so there is no baseline/final measurement to compare. The
  structural record (one ColumnBatch for 2,000 and 3,077 rows) is in the T1 entries above.
- Review observations (not bugs, no change made): `build_view` walks every stored version per
  cache miss (crates/delta/src/store/column_view.rs:51), O(total versions) even for a narrow
  range; acceptable with no metric, and a candidate if the column layout's read path ever needs
  it. The cache is unbounded (crates/delta/src/store.rs:118) until the Delta trim feature, as
  scoped.
