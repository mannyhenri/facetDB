# Snapshot property test: build summary

Branch `feature/snapshot-property-test`, from `feature/delta-trim` (the unmerged Phase 1 and
Phase 2 stack). Locked acceptance tests: `acceptance/snapshot-property-test/` (e80e70c). Progress:
`docs/progress/snapshot-property-test.md`. Run log: `docs/snapshot-property-test/runlog.md`.

## What was built

- T1 (c8a0605): the property test.
  - `crates/engine/Cargo.toml:14` adds `proptest.workspace = true` under `[dev-dependencies]`.
  - `crates/engine/tests/snapshot_property.rs` holds one `#[test]`
    (`snapshot_reads_equal_a_replay_of_the_committed_changes`, `:560`). It runs a `TestRunner`
    with `cases: 10_000` (`:22`) set explicitly, so PROPTEST_CASES cannot lower it, and
    `failure_persistence: None` (`:563`). When all cases pass it prints "snapshot property: 10000
    cases passed" (`:573`).
  - Each case (`run_case`, `:378`) opens a fresh `Database` with `SyncMode::Fsync` (`:381`) in its
    own temporary directory, over p(k Int, v Int, e Vector dim 2) and q(k Str, x Float nullable).
    It runs up to 40 operations (`:23`) over 8 keys per table (`:24`).
  - The operations (`enum Op`, `:102`): begin, read through and drop a reader; begin the writer;
    insert, update, delete and a mistyped insert; read through the writer; commit; roll back.
  - The oracle (`Oracle`, `:159`) keeps every committed transaction as plain data and replays it
    per S (`versions`, `:169`). It answers `get`, `view` (`:187`) and `search` (`:203`), with
    squared-L2 distances and ties in key order.
  - Every reader read checks get of all 16 keys, then column_view of both tables at w = 0 and at a
    random w ≤ S, then vector_search on p (`check_views`, `:278`; `check_reader`, `:358`). Every
    reader still open re-reads its snapshot at the end of the case (`:548-550`).
  - The writer's get must equal the oracle at S plus its pending writes (`check_gets`, `:336`).
    Refused writes must change nothing.
  - A commit must return the previous LSN + 1, or its own S when nothing changed net (`:505`). A
    rollback must leave `last_durable` unchanged (`:537`).
- T2 (5623a2f, gate record 49bd684): Phase 2 closed.
  - `run_gates.sh:26` defines phase 2 as delta-store, delta-column-view, delta-vector-view,
    snapshot-reads, single-writer-transactions and delta-trim.
  - The debug-only `ignore` on the property test was removed, so every `cargo test --workspace`
    (and so every gate) runs it.
  - `README.md:31-36` describes the Phase 2 gate. `scripts/run-gates.test.mjs` gains
    `PHASE2_DIRS` (`:25`), two phase 2 tests (`:252`, `:272`) and "phases 3-7 are not defined yet"
    (`:284`).
  - `scripts/record_gate.sh 2` ran the gate again, appended `### Phase 2` to `PROGRESS.md` and made
    the commit "Phase 2: gate passed" (49bd684, PROGRESS.md only).
- T3 (5f49edc, added on the retry): a race fixed in an existing engine unit test.
  `a_panic_with_the_writer_open_frees_the_writer_slot` (`crates/engine/src/txn.rs:584`) now joins
  its second writer thread before counting pins (`:607`). That thread released its pin only after
  sending its read, so the count could run first and fail gate 1 at random. Test code only.

## Results

- Property test on the real engine: 10,000 of 10,000 cases pass (459 s in release, about 8 minutes in
  debug inside `cargo test --workspace`).
- Broken engine copies: all 6 fail the test. They are a reader at the latest LSN, no
  read-your-own-writes, a dropped writer that still commits, a column view at the latest LSN,
  vector-search ties in reverse key order, and an empty commit that logs a record. The shrunk
  failing sequence of each is in the run log.
- Workspace: 223 passed, 0 failed, 0 ignored (summed with awk). fmt, clippy and build are clean.
- Acceptance: 61 of 61 files pass on 5f49edc, including snapshot-property-test AC-1 and AC-3.
  `run_gates.sh 0`, `1` and `2` PASS (full outputs kept).
- Delta-store AC-4 point read: 462.0 ns at 1M entries (limit 1,000 ns).
- The T3 race: before the fix, 1 failure in 300 runs, and a failure every time with a forced 100
  ms delay. After it, 0 failures in 300 runs and 0 in 300 under load, and a pass with the delay.

## Decisions taken on the person's behalf

- Phase 2's gate leaves out `snapshot-property-test`, although the brief listed it. Its AC-3 can
  pass only after `scripts/record_gate.sh 2`, and that script records only after a passing gate.
  The planned line was a deadlock. The person chose "Gate runs it in debug" from three options: the
  property test runs in every gate's `cargo test --workspace`, and AC-1 is still run by NeonCore.
  The same choice was passed to `record_gate.sh` as a decision (PROGRESS.md, `### Phase 2`).
- That choice costs every gate, and every `cargo test --workspace`, about 8 minutes for the debug
  property test.
- `README.md` and `scripts/run-gates.test.mjs` were updated with the phase 2 line, beyond "change
  run_gates.sh only to add the phase 2 line". Phase 1's gate commit (db6680d) did the same, and
  without it the script's own tests (which asserted phases 2-7 undefined) would fail.
- Operations are sequential in one thread: an interleaving is the order of transactions, readers
  and commits, not concurrent threads. Concurrency is covered by the single-writer-transactions
  and snapshot-reads tests.
- Views read through the writer are compared with the oracle at its S without its pending writes.
  That is the engine's documented behaviour (`crates/engine/src/txn.rs:242-250`); only `get` reads
  the writer's own writes.
- The column view's random w is S × n / 4 for n in 0..=4, so w = 0, w = S and points between are
  all drawn.
- Vector components come from a small finite set (`snapshot_property.rs:26`), so distance ties
  happen often and NaN never does. Distances are compared bitwise.
- T3 fixed a test from single-writer-transactions (8a7e7a5), outside this feature, after the Goal
  Gate failed on it. The person approved the retry ("retry now") after this fix was proposed.

## Known gaps

- Nothing records how many commits and reads a typical case contains. The broken copies show the
  operations reach the checks, but the distribution was not measured.
- One run-gates-script AC-2b failure (`cargo test` FAIL in a fresh clone) kept no output. The T3
  race is its likeliest cause, but that is unproven.
- The run log contract (`docs/snapshot-property-test/runlog.md:24`) says a "newest commit"; AC-3
  takes the newest "Phase 2: gate passed" commit in HEAD's history.
