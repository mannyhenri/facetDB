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
