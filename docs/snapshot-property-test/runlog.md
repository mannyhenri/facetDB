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
- 2026-11-25: T1 start — the property test. Starting commit 281f2b7. Development only (no
  TASK_TARGET). Locked AC-1. Requirements:
  - `crates/engine/tests/snapshot_property.rs` holds exactly one `#[test]`, which runs a
    `TestRunner` with `cases: 10_000` set explicitly, so PROPTEST_CASES (read only by the default
    config) cannot lower it. It has no failure persistence (no files written into the repo) and
    prints the summary line once it passes.
  - Per case: a fresh Database (SyncMode::Fsync, its own temp directory) over p(k Int pk, v Int,
    e Vector dim 2) and q(k Str pk, x Float nullable); up to 40 operations over keys 0..8 / "k0".."k7".
  - Operations: begin a reader (held across commits); read through a reader (get of every key,
    column_view at w = 0 and at a random w ≤ S, vector_search on p with a random query and k);
    drop a reader; begin the writer; insert / update / delete, including refusals (duplicate, missing,
    mistyped row) that must change nothing; read every key through the writer; read views through the
    writer; commit; roll back.
  - Oracle: plain records of committed transactions (LSN, per-key state after the commit), replayed
    up to S. A commit with a net change must get LSN = previous + 1; one without writes nothing and
    returns S.
  - Vector distances use the same f32 expression as the engine, `Σ (a − q)²` in dimension order, with
    ties broken by key order. Components come from a small finite set, so ties happen and NaN never
    does.
  - Proof: at least 3 broken engine copies must fail it.
  A failure on the real engine stops the run for discussion.
- 2026-11-25: T1 build. `crates/engine/Cargo.toml` gains `[dev-dependencies] proptest.workspace =
  true`. `crates/engine/tests/snapshot_property.rs`:
  - One #[test] runs a `TestRunner` with `cases: 10_000` and `failure_persistence: None`, over
    `vec(op(), 0..=40)`. It prints "snapshot property: 10000 cases passed".
  - Operations: BeginRead, Read, DropReader, BeginWrite, Insert, Update, Delete, InsertBadRow,
    WriterRead, Commit and Rollback. An operation that does not apply (no reader, writer already
    open, no writer) is skipped.
  - The oracle (`Oracle`: a Vec of `Committed { lsn, changes: (table, key, state after) }`) replays
    commits with LSN ≤ S into BTreeMaps keyed by its own key order.
  - Reader reads: get of all 16 keys, column_view of p and q at w = 0 and w = S·w_quarter/4, and
    vector_search on p (keys, and distances compared bitwise). Every open reader re-reads its
    snapshot at the end of the case.
  - Writer: after every write, get of all keys against the snapshot plus its pending writes;
    refusals must be DuplicateKey, KeyNotFound or BadRow and change nothing. Commit checks LSN =
    previous + 1, or S with no record when nothing changed net, and last_durable; a rollback must
    leave last_durable alone.
  Run 1 (real engine, release, PROPTEST_CASES unset): `cargo test -p facet-engine --release --test
  snapshot_property -- --nocapture` exit 0 in 461 s; "snapshot property: 10000 cases passed";
  "test result: ok. 1 passed; 0 failed; 0 ignored; … finished in 458.78s".
  Broken engine copies (scratch copy, same command): all 6 killed, each at the first operation
  that exposes it, with the shrunk sequence printed:
  - reader at the latest LSN (13 s): "at the end: reader at S = 0: get(p, Int(0)) = Some(…), oracle
    None";
  - no read-your-own-writes (4 s): "step 1 (Insert(P, 0, 0)): writer at S = 0: get(p, Int(0)) =
    None, expected Some(…)";
  - a dropped writer still commits (commit on Drop, 5 s): "step 2 (Rollback): a rollback changed
    last_durable to Lsn(1)";
  - column view at the latest applied LSN (8 s): "step 4 (Read …): column_view(p, 0) = ([Row(…)],
    []), oracle ([], [])";
  - vector-search ties in reverse key order (26 s): "step 5 (WriterRead … k: 1): vector_search = ([(Int(1), 4.0)], []),
    oracle ([(Int(0), 4.0)], [])";
  - an empty commit that logs a record (4 s): "step 1 (Commit): a commit with no change returned
    Lsn(1), expected its S 0".
  Decision: the test carries `#[cfg_attr(debug_assertions, ignore = "10,000 cases: run in release")]`.
  `cargo test --workspace` (debug, and every run_gates check) would otherwise spend about 8
  minutes more on every run. The release run, which AC-1 and the phase 2 gate use, is not ignored
  and reports "0 ignored".
  Checks: fmt OK; clippy -D warnings exit 0; build OK; `sh -c 'cargo test --workspace 2>&1'` exit 0,
  222 passed, 0 failed, 1 ignored (the property test in debug); no database crate in `cargo tree`.
- 2026-11-25: T1 evidence on committed c8a0605 (clean before and after; no `facet-ac_` process
  before or after). Load was 4.45 at the start and 39.82 at the end; the property test and the
  gates' builds drove it up. Every `acceptance/*/*.test.mjs` file was run on its own with
  NODE_TEST_CONTEXT unset:
  - 60 files exit 0: the 59 earlier ones plus the locked snapshot-property-test AC-1, whose run
    printed "snapshot property: 10000 cases passed" and "1 passed; 0 failed; 0 ignored".
  - The locked AC-3 exits 1 (2 failing tests), as expected before T2 records the Phase 2 gate.
  `./run_gates.sh 0` exited 0 with "phase 0: PASS" and `./run_gates.sh 1` with "phase 1: PASS"
  (full outputs kept in spt1-suite/). Guard: delta-store AC-4 best 452.3 ns (< 1,000 ns). Verdict:
  T1 DONE · baseline n/a · final 10,000/10,000 cases, AC-4 452.3 ns · task target NOT APPLICABLE ·
  commit c8a0605.
- 2026-11-25: T2 start — close Phase 2. Starting commit 8621944. Locked AC-2 (`./run_gates.sh 2`
  exit 0) and AC-3 (Phase 2 recorded in PROGRESS.md by the "Phase 2: gate passed" commit). Steps:
  add the phase 2 line to run_gates.sh and commit; run `./run_gates.sh 2` on the clean tree, keeping
  its full output; run `scripts/record_gate.sh 2` with the decisions that differ from the spec; run
  gates 0 and 1 again. Found: `scripts/run-gates.test.mjs:248` asserts that phases 2-7 are not
  defined, and the README says "phases 2-7 today". The Phase 1 gate commit (db6680d) updated both in
  the same commit as its run_gates.sh line, so this commit follows it: phase 2 tests in
  scripts/run-gates.test.mjs, matching Phase 1's (exactly the Phase 2 dirs; a missing dir fails),
  "phases 3-7", and a Phase 2 entry under "Defined gates" in the README. This goes beyond the focus
  text "change run_gates.sh only to add the phase 2 line": the rest keeps the script's own tests and
  docs true. No acceptance/ or PROGRESS.md edit.
- 2026-11-25: T2 BLOCKED — the gate cannot be recorded as planned.
  - `scripts/record_gate.sh 2` runs `./run_gates.sh 2` itself (scripts/record_gate.sh:77) and
    records nothing unless it exits 0 (:81-83).
  - The planned phase 2 line lists `snapshot-property-test`, whose locked
    `ac-3-phase-2-recorded.test.mjs` passes only after the Phase 2 gate has been recorded and
    committed.
  - So `./run_gates.sh 2` fails on AC-3 until the record exists, and the record can only be made by
    a passing `./run_gates.sh 2`. That is a deadlock, built into the scope and the tests (my design
    in the scope round), not an engine bug.
  - Nothing was committed. Working tree: the run_gates.sh line, README and script-test updates
    (`node --test scripts/run-gates.test.mjs`: 20/20 pass; a copy of the line without
    snapshot-property-test fails 2).
  Options put to the person:
  - (1) List the six other Phase 2 dirs and not snapshot-property-test. Remove the debug-only
    `ignore` from the property test, so the gate's shared `cargo test --workspace` check runs it.
    Every gate's cargo test step then takes several minutes more (a debug build, not yet measured).
  - (2) The same list without snapshot-property-test, and keep the property test release-only.
    Gate 2 then does not run the property test; AC-1 is still checked by NeonCore.
  - (3) The person unlocks and moves AC-3 to an acceptance directory outside the phase 2 list
    (for example acceptance/phase-2-record), so the planned line stays as it is.
  In options (1) and (2), AC-2's expected text, which lists snapshot-property-test among the gate's
  dirs, no longer matches word for word; the AC-2 command still decides.
- 2026-11-25: T2 resumed with the person's choice: "Gate runs it in debug". The phase 2 line lists
  delta-store, delta-column-view, delta-vector-view, snapshot-reads, single-writer-transactions and
  delta-trim. The property test loses its debug-only `ignore`, so every gate's `cargo test
  --workspace` runs its 10,000 cases. The README's Phase 2 entry says why snapshot-property-test is
  not listed. scripts/run-gates.test.mjs: PHASE2_DIRS holds the six dirs; the "exactly the Phase 2
  dirs" test also plants a failing snapshot-property-test dir; the missing-dir test drops
  delta-trim; phases 3-7 stay undefined. `node --test scripts/run-gates.test.mjs`: 20 pass, 0 fail.
  With snapshot-property-test put back in the line, 2 fail.
  Measured: the property test in debug, `cargo test -p facet-engine --test snapshot_property`,
  exits 0 in 483 s ("1 passed; 0 failed; 0 ignored; … 480.16s"). `sh -c 'cargo test --workspace
  2>&1'` exits 0 in 523 s, with 223 passed, 0 failed, 0 ignored. fmt OK; clippy -D warnings exit 0;
  build OK.
- 2026-11-25: T2 gate committed as 5623a2f. On the clean tree (load 5.35, no orphan test binaries):
  `./run_gates.sh 2` exit 0 in 630 s, "phase 2: PASS". `scripts/record_gate.sh 2` with four
  decisions exit 0 in 599 s; it re-ran the gate ("phase 2: PASS (29 checks; cargo test: 223 passed,
  0 failed)"), appended `### Phase 2` (1365 min) to PROGRESS.md and committed 49bd684 "Phase 2: gate
  passed", which changes PROGRESS.md only (14 insertions). Then `./run_gates.sh 0` exit 0 in
  1481 s, "phase 0: PASS", and `./run_gates.sh 1` exit 0 in 572 s, "phase 1: PASS". HEAD stayed
  49bd684 with a clean tree; no orphans at the end. Each gate now takes about 10 minutes more,
  because its `cargo test --workspace` runs the property test's 10,000 cases in debug.
- 2026-11-25: Acceptance set on the clean tree at 82fbcda, each file on its own: 60 of 61 files
  exit 0, among them snapshot-property-test AC-1 (2 pass) and AC-3 (2 pass). The one failure was
  run-gates-script AC-2b (1046 s): in its fresh clone, gate 0's `cargo test --workspace` check
  FAILed. Its assertion message carries no gate output, so the failing test is unknown. It did not
  come back: `cargo test --workspace` in a fresh clone exit 0 (223 passed, 0 failed); two exact
  repeats of AC-2b (fresh clone, the injected file, offline `./run_gates.sh 0`) each exit 1 with
  only the injected file FAIL, "cargo test: 223 passed, 0 failed", "phase 0: FAIL (1 of 20 checks
  failed)", about 1530 s each; and the locked AC-2 file re-run exit 0 (AC-2a 105 s, AC-2b 1537 s,
  2 pass, 0 fail). No orphan test binaries. Recorded as an intermittent failure of unknown cause.
- 2026-11-25: Audit (Verify Coverage and Evidence), on the clean tree at 5f2a014, no orphan test
  binaries before or after.
  - Coverage: T1 DONE (c8a0605), T2 DONE (5623a2f; gate record 49bd684 by scripts/record_gate.sh).
    2/2 done, 0 skipped, 0 blocked, 0 outstanding. The other branch commits are tests (e80e70c)
    and evidence-only docs (281f2b7, 8621944, 82fbcda, 5f2a014).
  - TESTS: fmt exit 0; clippy -D warnings exit 0; `cargo test --workspace` exit 0 in 471 s, 223
    passed, 0 failed, 0 ignored; all 61 `acceptance/*/*.test.mjs` files exit 0, delta-store AC-4
    best 458.6 ns (T1: 452.3 ns; under 1,000 ns); `./run_gates.sh 0` exit 0 in 1481 s, "phase 0:
    PASS"; `./run_gates.sh 1` exit 1 in 98 s, "phase 1: FAIL (1 of 22 checks failed)"; `./run_gates.sh
    2` exit 0 in 596 s, "phase 2: PASS (… cargo test: 223 passed, 0 failed)".
  - Gate 1's failure: `txn::tests::a_panic_with_the_writer_open_frees_the_writer_slot`
    (crates/engine/src/txn.rs:607): `assert_eq!(pins(&db), [])` saw `[(0, 1)]`. A race in the test,
    not in the engine: the second thread sends its `get` result (txn.rs:598) while its WriteTxn,
    pinned at S = 0, is still alive, and drops it only afterwards, so the main thread can check pins
    before the pin is released. The test came with single-writer-transactions T3 (8a7e7a5); this
    feature did not touch it. It is the likeliest cause of the earlier one-off run-gates-script AC-2b
    failure (cargo test FAIL in a fresh clone), but that output was not kept, so this is unproven.
    Not fixed: this step does not change code.
  - Metrics: no metric-bearing task (METRIC: none to optimise). The guard, delta-store AC-4, was
    452.3 ns at T1 and 458.6 ns now, on the retained tree. T2's entries had no AC-4 figure (the
    gate prints only PASS); this audit supplies it.
  - Doc notes: the Contract (line 24) says "a newest commit" subjected "Phase 2: gate passed"; AC-3
    takes the newest such commit in HEAD's history. Line 109's citation `scripts/run-gates.test.mjs:248`
    was right before T2's edit; that assertion is now at line 284.
- 2026-11-26: Load (retry). The Goal Gate of run 17 FAILed: `./run_gates.sh 1` exit 1 on the
  racy unit test `txn::tests::a_panic_with_the_writer_open_frees_the_writer_slot`
  (crates/engine/src/txn.rs:607), see the Audit entry above. The launch context also requires
  `todos/snapshot-property-test/build-summary.md`, which does not exist. The person said "retry
  now" after the fix was proposed. State kept: T1 and T2 DONE. Added T3 (fix the test's race, test
  code only, proven by repeated runs, then the full TESTS set with gates 0, 1 and 2 PASS) and T4
  (the build summary). HEAD 1b09c72, clean. TESTS, METRIC and MEASURE unchanged from the first
  load: no metric to optimise; guard delta-store AC-4 under 1,000 ns.
- 2026-11-26: T3 start — fix the race in `txn::tests::a_panic_with_the_writer_open_frees_the_writer_slot`.
  Starting commit 7416db4. Development only (no TASK_TARGET). Acceptance: the test no longer
  depends on thread timing (fails on demand before the fix with a forced delay, passes after it,
  and passes in many repeated runs); test code only; then TESTS with `./run_gates.sh 0`, `1` and
  `2` PASS on a committed tree, delta-store AC-4 under 1,000 ns.
- 2026-11-26: T3 build. The race: the second writer thread sends its `get` result while its
  WriteTxn, pinned at S = 0, is alive, and drops it only when the closure ends; the main thread
  can count pins in between.
  - Before the fix, the test binary run alone 300 times (`facet_engine-… --exact
    txn::tests::a_panic_with_the_writer_open_frees_the_writer_slot`): 1 failed ("left: [(0, 1)]
    right: []").
  - Failing on demand: a temporary `thread::sleep(100 ms)` after the send (reverted, never
    committed) made `cargo test -p facet-engine --lib -- --exact …` exit 101, "left: [(0, 1)]
    right: []", "0 passed; 1 failed".
  - Fix (test code only, crates/engine/src/txn.rs): keep the second thread's JoinHandle and join
    it after `recv_timeout` and before the `last_durable` and pins asserts. A writer that blocked
    after the panic still fails at `recv_timeout` (10 s), before the join.
  - After the fix: with the same temporary 100 ms sleep, exit 0, "1 passed; 0 failed"; 300 runs
    alone, 0 failed; 300 runs with 8 busy-loop processes for load, 0 failed.
  Checks: fmt exit 0; clippy -D warnings exit 0; `sh -c 'cargo test --workspace 2>&1'` exit 0 in
  499 s, 223 passed, 0 failed, 0 ignored.
- 2026-11-26: T3 evidence on committed 5f49edc (clean before and after; no `facet-ac_` process
  before or after; load 3.80 at the start). fmt exit 0; clippy exit 0; `cargo test --workspace`
  exit 0 in 466 s, 223 passed, 0 failed, 0 ignored. All 61 `acceptance/*/*.test.mjs` files exit 0,
  each on its own with NODE_TEST_CONTEXT unset; delta-store AC-4 best 462.0 ns (2 pass, 0 fail).
  `./run_gates.sh 0` exit 0 in 1478 s, "phase 0: PASS"; `./run_gates.sh 1` exit 0 in 575 s,
  "phase 1: PASS"; `./run_gates.sh 2` exit 0 in 595 s, "phase 2: PASS"; each "cargo test: 223
  passed, 0 failed". Verdict: T3 DONE · baseline 1 failure in 300 runs (and FAIL every time with a
  100 ms delay) · final 0 in 300, 0 in 300 under load, pass with the delay · AC-4 462.0 ns · task
  target NOT APPLICABLE · commit 5f49edc.
- 2026-11-26: T4 start and build — the build summary. Starting commit 9ae6a36. Documentation only
  (no TASK_TARGET). Wrote `todos/snapshot-property-test/build-summary.md` in the format of
  `todos/delta-trim/build-summary.md`: what was built (T1-T3), results, decisions taken on the
  person's behalf, known gaps. Every file:line citation in it checked with `sed -n` against the
  tree (one fixed: the writer-view doc comment starts at txn.rs:242). No code changed since
  5f49edc, whose full TESTS run is the T3 evidence above.
- 2026-11-26: Audit (Verify Coverage and Evidence, retry), on the clean tree at 3e67f04, no orphan
  test binaries at the start.
  - Coverage: T1 DONE (c8a0605), T2 DONE (5623a2f; gate record 49bd684), T3 DONE (5f49edc), T4
    DONE (602f4f6). 4/4 done, 0 skipped, 0 blocked, 0 outstanding. One task commit each; the
    other commits are evidence-only docs.
  - TESTS (`audit-tests.sh` on 3e67f04): fmt exit 0; clippy -D warnings exit 0; `cargo test
    --workspace` exit 0 in 479 s, 223 passed, 0 failed, 0 ignored; all 61 `acceptance/*/*.test.mjs`
    files exit 0, delta-store AC-4 best 453.2 ns. `./run_gates.sh 0`, `1` and `2` were still
    running when this step was reported (gate 0 had passed its five shared checks, cargo-workspace
    and core-data-types AC-1); their results follow in the next entry. The code is identical to
    5f49edc (`git diff --stat 5f49edc..HEAD -- . ':!docs' ':!todos'` is empty), where gates 0, 1
    and 2 each exit 0 with PASS (T3 evidence).
  - T3 review: the fix (crates/engine/src/txn.rs:597-609) joins the second thread only after
    `recv_timeout`, so a writer blocked after the panic still fails within 10 s. No other engine
    test asserts pins after another thread's send without a join. The "still blocked" checks at
    txn.rs:441 and watermark.rs:312-316 cannot fail falsely on a correct engine.
  - Metrics: no metric-bearing task. Guard delta-store AC-4: 452.3 ns (T1), 462.0 ns (T3), 453.2
    ns now; under 1,000 ns.
- 2026-11-26: Audit gate re-run finished (started on clean 3e67f04; HEAD d4e6165 at the end,
  docs-only between; clean; no orphan test binaries): `./run_gates.sh 0` exit 0 in 1539 s, "phase
  0: PASS"; `./run_gates.sh 1` exit 0 in 614 s, "phase 1: PASS"; `./run_gates.sh 2` exit 0 in
  627 s, "phase 2: PASS"; each "cargo test: 223 passed, 0 failed". Goal Gate (retry): PASS.
