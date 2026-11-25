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
