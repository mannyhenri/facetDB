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
