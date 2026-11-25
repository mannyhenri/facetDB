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
- 2026-11-25: T1 red. `crates/delta/src/store/trim.rs` with 4 unit tests and `todo!()` bodies;
  `sh -c 'cargo test -p facet-delta 2>&1'` → `test result: FAILED. 21 passed; 4 failed` (the 4 trim
  tests panicked at the stubs; every older delta test passed).
- 2026-11-25: T1 green. `trim` (`crates/delta/src/store/trim.rs:14`) refuses w above the last
  applied LSN (`:15`, `DeltaError::TrimAboveApplied`, `crates/delta/src/store.rs:93`), then one
  `BTreeMap::retain` pass (`:26`) in (key, LSN desc) order with the live S sorted descending: a
  version is the newest at or below every still-waiting S ≥ its LSN (`:32`), and it survives if its
  LSN is above w or it satisfied some S (`:35`). Versions above w advance the pointer too, so they
  shadow older ones. The trim point is `max(trimmed, w)` (`:37`; field `store.rs:150`), read by
  `trimmed()` (`:53`); `len()` (`:42`) and `is_empty()` count versions. The main unit test checks
  every w in 0..=12 × every live set of up to two S (plus a duplicate and an unsorted set) × 6 key
  layouts against a brute-force oracle written from the rule, and checks that reads at every live S
  are unchanged. `cargo test -p facet-delta` → `25 passed; 0 failed`.
- 2026-11-25: T1 unit-test mutants (scratch copy, `cargo test -p facet-delta --lib trim`): no-pins,
  keep-all-pinned-older, strict-s (`>` for `>=`), above-w-not-shadowing, no-key-reset,
  trimmed-not-max, no-above-check and drop-at-w-kept each fail 1–3 tests. 8/8 caught.
- 2026-11-25: T1 full check at 8421cfc: `cargo fmt --all --check` 0; `cargo clippy --workspace
  --all-targets -- -D warnings` first failed on `len_zero` in a test assertion (`empty.len() == 0`),
  fixed before the commit by splitting it, then 0; `cargo build --workspace` 0; `cargo test
  --workspace` 0 → awk sum 180 passed, 0 failed (176 before + 4). `cargo tree` has no database
  crates; facet-delta depends on exactly facet-core and facet-log.
- 2026-11-25: T1 acceptance at 3c9d6f5 (clean tree, `pgrep -fl 'facet-ac_'` empty, load 6.21 at
  start, 6.43 at end): 45/50 `acceptance/*/*.test.mjs` files exit 0. The 5 snapshot-reads files exit 1
  with `error[E0432]: unresolved imports facet_delta::CommitError, facet_delta::SharedDelta, …`,
  expected until T2 and T3. `./run_gates.sh 0` → `phase 0: PASS`, `./run_gates.sh 1` → `phase 1: PASS`
  (full output kept, no FAIL lines). Delta-store AC-4: rounds 475.8 and 475.4 ns as printed, best
  436.0 ns (< 1,000 ns). No metric, no experiments.
- 2026-11-25: T1 verdict: DONE · baseline n/a · final n/a · task target NOT APPLICABLE ·
  commit 8421cfc · 2 remaining.
- 2026-11-25: T2 start — SharedDelta (open with replay, commit, last_durable, versions, trim) and
  CommitError. Starting commit 3e63948. Development only (no TASK_TARGET). Requirements: a
  cloneable Send + Sync handle over one GroupCommitLog and one RwLock<DeltaStore>; open replays
  read_from(Lsn(1)) into the delta; commit checks the batch with the delta's own rules (LSN aside)
  before appending, appends (the log assigns the LSN, batch.lsn ignored), then applies under that
  LSN, with commits serialised; trim passes the live pins (the registry is added here, filled by
  T3's snapshots). Locked ACs it serves: AC-1, AC-4, AC-5 through SharedDelta (they also need T3's
  Snapshot to compile). Plan: split DeltaStore::apply into a validating step shared with
  commit; crates/delta/src/shared.rs with unit tests in the TempDir style of crates/log/tests.
- 2026-11-25: T2 red. `crates/delta/src/shared.rs` with 8 unit tests and `todo!()` bodies;
  `sh -c 'cargo test -p facet-delta 2>&1'` → `test result: FAILED. 26 passed; 7 failed`. The 8th
  new test (Clone + Send + Sync) is a compile-time check and passed on the stub.
- 2026-11-25: T2 green. `DeltaStore::apply` is split: `stage` (`crates/delta/src/store.rs:192`)
  checks rows, deleted keys and duplicates; `validate` (`:186`) runs it without the LSN check and
  changes nothing. `SharedDelta` (`crates/delta/src/shared.rs:40`) holds the log, an
  `RwLock<DeltaStore>`, a writer mutex and the pin registry. `open` (`:55`) replays
  `read_from(Lsn(1))` (`:62`); `commit` (`:79`) holds the writer mutex, validates (`:82`), appends
  (`:84`) and applies under the log's LSN (`:86`), so a refused batch never reaches the log;
  `trim` (`:105`) passes the live pins (`:108`) and holds the pin lock while trimming. `CommitError`
  (`:19`) wraps LogError and DeltaError. `cargo test -p facet-delta` → `33 passed; 0 failed`.
- 2026-11-25: T2 unit-test mutants (scratch copy, `cargo test -p facet-delta --lib shared`):
  no-validate, validate-after-append, apply-under-batch-lsn, no-replay, replay-ignores-errors,
  display-swapped and versions-wrong each fail 1–6 tests. 7/7 caught.
- 2026-11-25: T2 full check at 5765437: `cargo fmt --all --check` 0, `cargo clippy --workspace
  --all-targets -- -D warnings` 0, `cargo build --workspace` 0, `cargo test --workspace` 0 → awk sum
  188 passed, 0 failed (180 before + 8). No database crates; facet-delta depends on exactly
  facet-core and facet-log.
- 2026-11-25: T2 acceptance at f6f84a2 (clean tree, `pgrep -fl 'facet-ac_'` empty; load 4.34 at
  start, 16.57 at end as other projects loaded the machine): 45/50 files exit 0. The 5 snapshot-reads
  files exit 1 with `error[E0432]: unresolved imports facet_delta::Snapshot` only (SharedDelta and
  CommitError now resolve), expected until T3. `./run_gates.sh 0` → `phase 0: PASS`,
  `./run_gates.sh 1` → `phase 1: PASS`, full output kept, no FAIL lines. Delta-store AC-4: rounds
  417.3 and 421.0 ns, best 417.3 ns. No metric, no experiments.
- 2026-11-25: T2 verdict: DONE · baseline n/a · final n/a · task target NOT APPLICABLE ·
  commit 5765437 · 1 remaining.
- 2026-11-25: T3 start — Snapshot and SnapshotRead. Starting commit 2a9427b. Development only (no
  TASK_TARGET). Requirements: snapshot() takes S = last_durable() and registers a pin (multiset),
  released in Drop, also when a reader panics; Snapshot is not Clone; get / column_view /
  vector_search at S lock the delta per read and first wait (Condvar) until the delta has applied S;
  the snapshot records the delta's trim point when taken and ignores versions at or below it
  (column_view / vector_search use max(w, that point)), as locked AC-3 requires. Locked ACs it
  completes: AC-1..AC-5 (all need Snapshot to compile). Lock order: pins → delta (snapshot, trim);
  writer → delta (commit); readers take only the applied mutex, then the delta read lock.
