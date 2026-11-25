# Snapshot property test: run log

Experiment journal for the `snapshot-property-test` feature. Appended across every task and run;
state lives in `docs/progress/snapshot-property-test.md`.

## Contract

- Correctness: the locked `env -u NODE_TEST_CONTEXT node --test acceptance/snapshot-property-test/<file>.test.mjs`
  for ac-1-property-10000 and ac-3-phase-2-recorded (committed at e80e70c), and the AC-2 command
  `./run_gates.sh 2` (exit 0).
  Full suite: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo build --workspace`, `cargo test --workspace`, every `acceptance/*/*.test.mjs` file run one
  by one with NODE_TEST_CONTEXT unset on a committed tree, `./run_gates.sh 0`, `1` and `2` with their
  full output kept, `cargo tree --workspace -e normal,dev` with no database crates.
- Metric: none to optimise. AC-1 counts cases (10,000), and AC-2's speed check is the locked
  delta-store AC-4 point read (best under 1,000 ns at 1M entries), measured with `pgrep -fl
  'facet-ac_'` empty. No other speed claim.
- What the locked tests pin: AC-1 runs `cargo test -p facet-engine --release --test
  snapshot_property -- --nocapture` with PROPTEST_CASES unset (40-minute limit). It needs exactly one
  `test result:` line reading `ok. 1 passed; 0 failed; 0 ignored`, exactly one line containing
  `snapshot property:`, equal to `snapshot property: 10000 cases passed`, and proptest from the
  workspace in crates/engine [dev-dependencies]. So the target holds exactly one #[test]. AC-3
  needs one `### Phase 2` entry after `### Phase 1` in PROGRESS.md's `## Gates`, with one `- Gate:
  phase 2: PASS` line, and a newest commit subjected exactly `Phase 2: gate passed` that changes only
  PROGRESS.md and already holds that entry.

## Entries

- 2026-11-25: Load. Branch feature/snapshot-property-test @ e80e70c (from feature/delta-trim @
  41ee46b), clean. Two tasks: T1 → T2. The locked tests were proven before locking: both fail now
  (no snapshot_property target, no Phase 2 record), and in a scratch clone they pass against a
  correct stand-in and fail 6 (AC-1) and 7 (AC-3) broken variants. `./run_gates.sh 2` exits 2 today
  ("phase 2 gate is not defined yet").
