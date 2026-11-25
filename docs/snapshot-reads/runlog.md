# Snapshot reads: run log

Experiment journal for the `snapshot-reads` feature. Appended across every task and run; state
lives in `docs/progress/snapshot-reads.md`.

## Contract

- Correctness: the locked `env -u NODE_TEST_CONTEXT node --test acceptance/snapshot-reads/<file>.test.mjs`
  for ac-1-s-from-last-durable, ac-2-stable-under-writes, ac-3-trim-keeps-live-reads,
  ac-4-pins-released-on-drop and ac-5-invalid-changes-nothing (committed at 391d96a).
  Full suite: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo build --workspace`, `cargo test --workspace`, every `acceptance/*/*.test.mjs` file run one
  by one with NODE_TEST_CONTEXT unset on a committed tree, `./run_gates.sh 0` and `./run_gates.sh 1`
  with their full output kept, `cargo tree --workspace -e normal,dev` with no database crates.
- Metric: none. The brief sets no speed target, so there is no optimization loop. Regression
  guard only: the locked delta-store AC-4 point read must stay under 1,000 ns at 1M entries,
  measured with `pgrep -fl 'facet-ac_'` empty.
- Locked-test implication (recorded when the tests were written): AC-3 expects a snapshot taken
  after trim(50) to read keys 1 and 3 as NotInDelta, although trim keeps their @30 and @38 versions
  for the live S = 40 snapshot. So each Snapshot records the delta's trim point when it is taken,
  and its reads ignore versions at or below that point (the base has them). A snapshot taken
  before a trim keeps reading what it read before.

## Entries

- 2026-11-25: Load. Branch feature/snapshot-reads @ 391d96a (from feature/delta-vector-view @ 1a32bf7),
  clean. Three tasks: T1 → T2 → T3. The locked tests were proven before locking: they fail to compile
  on 1a32bf7 (no SharedDelta, Snapshot, SnapshotRead or CommitError), pass against a scratch
  reference implementation, and 16 broken copies each fail the criterion they target.
- 2026-11-25: T1 start — DeltaStore::trim(w, live), version count, trim point, TrimAboveApplied.
  Starting commit 3548c29. Development only (no TASK_TARGET). Requirements: drop every version with
  LSN ≤ w except, per key, the newest at or below each live S; never drop a version above w (and a
  version above w still counts as "the newest at or below S" for S at or above it, so it shadows
  older ones); w above the last applied LSN → new DeltaError variant, nothing changed; record the
  trim point as the max w trimmed so far (T3's snapshots use it); len() counts versions,
  tombstones included. Locked ACs exercising it later through SharedDelta: AC-3, AC-4, AC-5.
  Plan: child module crates/delta/src/store/trim.rs; one BTreeMap::retain pass in (key, LSN desc)
  order with the live S sorted descending and a per-key pointer; unit tests against a brute-force
  oracle written from the rule.
