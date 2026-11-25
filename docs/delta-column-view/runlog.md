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
