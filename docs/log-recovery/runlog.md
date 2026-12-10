# Log recovery: run log

Running journal, appended across tasks. Each entry lists the exact commands, the commit they ran
at, and the raw results.

## Metric contract

- This feature is not an optimisation target. The metrics are regression guards (T4).
- Primary metric: `changes_per_sec`, committed single-row changes per second. Higher is better.
  - Target: median of three runs ≥ 200,000 (locked `acceptance/group-commit/ac-3-throughput.test.mjs`).
  - Baseline: median 314,273 at feature/log-api 30b24f4 (`docs/log-api/runlog.md`).
  - Workload: 64 writers, each committing a one-row orders batch for 5 s, `SyncMode::Fsync`.
  - Measure: `cargo build --release -p facet-log --example group_commit_throughput`, then three
    times `target/release/examples/group_commit_throughput --writers 64 --seconds 5 --sync fsync`;
    take the median of `changes_per_sec` from each last stdout line, with load averages recorded.
- Secondary metric: the crash test's wall time, from `node --test
  acceptance/log-recovery/ac-5-crash.test.mjs` (`ℹ duration_ms`, which includes compiling the
  throwaway crate). Target ≤ 2 minutes; record 3 runs.
- Environment: Intel Xeon W-3265M @ 2.70 GHz, 48 logical CPUs, 96 GiB RAM, macOS 26.7, rustc 1.94.0.
- Correctness (TESTS):
  - `cargo test --workspace`;
  - the locked acceptance/log-recovery tests;
  - acceptance/log-segments, acceptance/group-commit AC-1/AC-2 and acceptance/log-api;
  - `./run_gates.sh 0`.

## Prior evidence (acceptance-test proof, scratch clone, not this branch)

- A throwaway reference (shared scan, inspect, recovering open) passed AC-1..AC-4 (1/1 each) and
  AC-5 (2/2, ~21 s for 50 runs).
- Six broken copies each failed the intended assertion:
  - an inspect that writes (AC-1, AC-4);
  - continuing in the recovered segment (AC-2);
  - dropped_records always 0 (AC-4);
  - older-segment damage treated as a tail (AC-3);
  - an undecodable record treated as a tail (AC-3, newest-segment case);
  - a recovery dropping the newest valid record (AC-5, AC-2).
- The locked AC-5 (`acceptance/log-recovery/ac-5-crash.rs`) is itself the crash test. The test
  binary re-executes itself as the child, so T3 delivers it by making recovery correct, not by
  writing a second harness.

## Entries

### T1 start — shared scan, inspect, CorruptLog (development)

- Starting commit: 457c421. No TASK_TARGET.
- Requirements:
  - `facet_log::inspect(dir) -> Result<RecoveryReport, LogError>` is read-only;
  - `RecoveryReport { last_lsn, segments, torn_tail: Option<TornTail> }` and
    `TornTail { segment, offset, bytes_cut, dropped_records }`, the names the locked tests use;
  - only `<20 digits>.log` files are segments; other files are ignored;
  - file name = first record's LSN, LSNs gapless across segments;
  - newest segment: the first short header, length past EOF, checksum mismatch or out-of-sequence
    LSN starts the torn tail (to EOF), and a bounded forward count of valid-looking records is
    reported;
  - older segment damage, a misnamed segment, a gap, or a checksum-valid undecodable payload (in
    any segment) → `LogError::CorruptLog { segment, offset, lsn }` with lsn = the next expected LSN;
  - the record parser is shared with `read_segment` (no second parser).
- Failing tests first: `crates/log/tests/recovery.rs` (inspect cases).
- Red: `cargo test -p facet-log --test recovery` → `error[E0432]: unresolved imports
  facet_log::inspect, facet_log::RecoveryReport` and `no variant named CorruptLog`.
- Change:
  - `crates/log/src/segment.rs`: the per-record parsing in `read_records` became
    `pub(crate) fn decode_record(bytes, at)`, which bounds-checks the length before slicing and is
    used by both `read_segment` and recovery. `HEADER_BYTES` is pub(crate).
  - New `crates/log/src/recover.rs`:
    - `RecoveryReport` and `TornTail` (pub fields, the names the locked tests use);
    - `inspect` = `scan`;
    - `segment_firsts` (only `<20 digits>.log`);
    - `scan`: name = expected LSN, else CorruptLog at offset 0. Records must decode with the
      next LSN. BadPayload → CorruptLog in any segment. Other damage → CorruptLog in an older
      segment, a torn tail in the newest. An empty newest segment is a 0-byte tail; an empty
      older segment → CorruptLog;
    - `count_valid_after`, with candidates filtered on len and on an LSN in
      (last, last + span/16 + 1] before any checksum.
  - `LogError::CorruptLog { segment, offset, lsn }` with Display.
- Green: `cargo test -p facet-log --test recovery` → 8 passed. The tests cover:
  - a missing or empty directory and junk files;
  - a clean multi-segment log;
  - torn header / payload / checksum / out-of-sequence LSN / u32::MAX length / damage at offset 0
    (39 dropped);
  - an empty newest segment;
  - holes (10 dropped);
  - older checksum / older cut / older empty;
  - a misnamed segment, a gap in the middle, a gap at the start;
  - an undecodable record in an older and in the newest segment.
  Every call checks that the directory is byte-identical afterwards.
- First green attempt failed 2 tests:
  - the dropped-record bound used the room left after each candidate, rejecting records near
    EOF (33 counted instead of 39, 9 instead of 10);
  - fixed to bound the LSN by the span after the damage.
- Mutation check: disabling the BadPayload refusal fails
  `an_undecodable_record_is_refused_in_any_segment`; with the code restored, 8 pass.

### T1 verdict — DONE (bb2b323)

TESTS at c22ff0a (clean tree):
- fmt and clippy `-D warnings`: exit 0.
- `cargo test --workspace`: 149 passed, 0 failed (141 + 8).
- acceptance/log-segments AC-1..AC-4, group-commit AC-1/AC-2 and log-api AC-1..AC-3 pass.
- `./run_gates.sh 0`: 20 PASS / 0 FAIL.
- Locked log-recovery AC-1..AC-5 still fail, as expected before T2:
  - AC-1, AC-3 and AC-4 now get past their inspect assertions and fail at `GroupCommitLog::open`
    (ac-1:186, ac-3:155, ac-4:157);
  - AC-2 fails because `recovery()` is missing;
  - AC-5 fails on the reopen.

Measurement: not applicable (T1 adds a read-only scan; the commit path is untouched). T4 owns the
guard.

### T2 start — recovering open and recovery() (development)

- Starting commit: 40b6ce0. No TASK_TARGET; T4 re-measures throughput.
- Requirements:
  - `GroupCommitLog::open`: a missing or segment-less directory starts a new log;
  - otherwise it runs the T1 scan (a refusal changes nothing) and applies exactly the report:
    set_len to the damage offset, then sync the file and the directory in the log's SyncMode; or
    delete a newest segment left with no valid record, then sync the directory;
  - it starts with next LSN = last + 1, durable = last, and no current segment, so the next append
    creates a new segment named after its LSN through the existing rotate path;
  - `recovery() -> Option<&RecoveryReport>` is Some exactly when the directory held segments;
  - LogWriter::create keeps refusing a directory with segments.
- Decision change: `open_creates_missing_dirs_and_refuses_existing_segments`
  (crates/log/tests/group_commit.rs) expected open to refuse existing segments. By the scoping
  decision ("open recovers"), it now expects a reopen to continue the log; it is renamed to match.
- Failing tests first: the open section of `crates/log/tests/recovery.rs`.
- Red: `cargo test -p facet-log --test recovery --test group_commit` → `error[E0599]: no method
  named recovery found for GroupCommitLog` (4×).
- Change:
  - `recover::recover(dir, sync)` scans, then applies exactly the report: offset 0 →
    `remove_file`; else `set_len(offset)` + `sync_file(file)`; then `sync_file(dir)`. A refusal
    returns before any write.
  - `Segments::recovered` (no current segment) lets the next write rotate into a new segment named
    after its LSN.
  - `GroupCommitLog::open`: `create_dir_all`; `recovery = None` if no segments, else
    `Some(recover(..))`; `next_lsn = last + 1`, `durable = last`; `recovery()` exposes the report.
  - `LogWriter` keeps `Segments::create`, which still refuses a directory with segments.
  - The group-commit unit test was changed as recorded above (now
    `open_creates_missing_dirs_and_reopens_existing_segments`).
- Green: `cargo test -p facet-log` → 4 + 11 + 12 + 15 (recovery: 8 from T1, 7 new) + 16 + 5
  passed. The new tests cover:
  - a fresh directory (recovery() None);
  - a clean reopen (nothing changes, open's report == inspect's, LSN 51 alone in a new segment,
    old segments untouched);
  - a torn tail cut to the offset, then a second reopen with nothing to cut;
  - an empty newest segment deleted, then recreated by LSN 31; damage at offset 0 → segment
    deleted, log restarts at LSN 1;
  - a refused open (CorruptLog, directory unchanged);
  - recovery in Full mode;
  - LogWriter still refusing.

### T2 verdict — DONE (6276697)

TESTS at b8a1e72 (clean tree):
- fmt and clippy `-D warnings`: exit 0.
- `cargo test --workspace`: 156 passed, 0 failed (149 + 7).
- **Locked acceptance/log-recovery AC-1..AC-5 all pass**: AC-1, AC-2, AC-3, AC-4 1/1 each; AC-5
  (the 50-run crash test) pass, `duration_ms` 7443. T3 records the crash-test evidence.
- acceptance/log-segments AC-1..AC-4, group-commit AC-1/AC-2 and log-api AC-1..AC-3 pass.
- `./run_gates.sh 0`: 20 PASS / 0 FAIL.

Measurement: deferred to T4. The commit path is unchanged; open now starts `next_lsn`/`durable`
from the recovered LSN instead of 1/0.

### T3 — crash test (development: delivered by T2; evidence here)

- Starting commit: 53f9c14. No TASK_TARGET (wall-time target ≤ 2 minutes).
- The crash test is the locked `acceptance/log-recovery/ac-5-crash.rs`, as the scope allows ("the
  child as a facet-log example or a re-executed test binary"):
  - The test binary re-executes itself as the child (`crash_child_process`). The child opens
    (recovering) the log in Fsync with 64 KiB segments and appends from 8 threads, printing
    `acked <lsn> <id>`.
  - The parent SIGKILLs it after K acknowledgements: K from a seeded xorshift; K = 0 on runs 10,
    20, …, 50, which can land during the child's own recovery.
  - After each kill the parent checks acked ≤ last_durable, read_from(1) gapless,
    acknowledged contents, its own previous append, append = last + 1, close Ok, and that ≥ 45/50
    runs saw an ack.
  - It was red before any work (e22d7ec: run 1's reopen failed with "already holds log segments").
  - It went green with T2's recovering open, so T3 adds no product code; no new external crates.
- Commands. The throwaway crate is identical to lr-harness.mjs (Cargo.toml with facet-core and
  facet-log path dependencies, the locked .rs copied to tests/ac_5_crash.rs), built once with
  `cargo test --release --test ac_5_crash --no-run`; then the binary is run directly with
  `--test-threads=1 --nocapture`, so the seed line is visible:

      crash test seed: 1795533833503168001 ... test result: ok. 2 passed; 0 failed ... finished in 4.81s   (wall 5.14 s)
      crash test seed: 1795533838408621001 ... test result: ok. 2 passed; 0 failed ... finished in 4.50s   (wall 4.56 s)

  Replay: `FACET_CRASH_SEED=1795533833503168001 <bin> --test-threads=1 --nocapture` →
  `crash test seed: 1795533833503168001 ... test result: ok. 2 passed ... finished in 4.75s`.
  Through the harness at T2 (b8a1e72), `node --test acceptance/log-recovery/ac-5-crash.test.mjs`
  passed 1/1 with `duration_ms` 7443, compile included.
- Wall time: about 4.5–5.1 s for 50 runs (≤ 2 minutes: met). T4 records 3 harness runs.
- Mutation check: recovery treating the newest segment's last record as torn (made in
  `recover.rs`, then reverted with `git checkout`) →
  `seed 1795533860682710001, run 10: last_durable 12232 lost the parent's LSN 12233`, FAILED.
  Restored → `2 passed`.
- Observation on test strength (the locked file cannot change; noted for the reviewer):
  - That mutation slipped past runs 1–9. After a SIGKILL the last record on disk was usually not
    yet acknowledged, or was the parent's own append, which the child then rewrote at the same
    LSN. The parent checks only its own record's LSN, not its contents.
  - The K = 0 runs (10, 20, …, 50) catch that loss deterministically, because the child is
    killed before it can append. So the test still fails on such a bug, at run 10.

### T3 verdict — DONE (evidence only; product code from 6276697)

The 50-run crash test passes (3 runs above: 2 direct and 1 replay, plus the harness run at T2) in
about 5 s. It is replayable by seed, and it catches a recovery that loses the newest record.

### T4 — regression guard (measurement only)

- Starting commit: a2d7db7; product code identical to 6276697 (T4 changes no code).
- Targets: the group-commit median of 3 ≥ 200,000 changes/s (locked acceptance/group-commit/ac-3);
  the crash test ≤ 2 minutes. Optimise only on a regression.
- The 1-minute load average was already below 10 (no wait needed). MEASURE at a2d7db7 (clean
  tree), load average 4.3 → 7.3:

      changes_per_sec=308493 commits=1542887 syncs=24151 writers=64 seconds=5.001 sync=fsync
      changes_per_sec=310908 commits=1554930 syncs=24335 writers=64 seconds=5.001 sync=fsync
      changes_per_sec=296679 commits=1483751 syncs=23219 writers=64 seconds=5.001 sync=fsync

- Median **308,493** changes/s (baseline 314,273 at log-api 30b24f4: −1.8%, within run-to-run
  noise; ~63.9 commits per sync).
- Locked `node --test acceptance/group-commit/ac-3-throughput.test.mjs` → pass 1, fail 0
  (15.8 s).
- Crash test, 3 runs of `node --test acceptance/log-recovery/ac-5-crash.test.mjs` (`duration_ms`,
  including the throwaway crate's compile):
  - run 1: pass 1, fail 0, 8271 ms;
  - run 2: pass 1, fail 0, 7404 ms;
  - run 3: pass 1, fail 0, 7759 ms.
  - Without the compile, the 50 runs take about 4.5–5 s (T3). Target ≤ 2 minutes: met.

| Point | Commit | Median changes/s |
|---|---|---|
| Log API final (baseline) | 30b24f4 | 314,273 |
| Log recovery final | a2d7db7 (code 6276697) | **308,493** |

### T4 verdict — DONE

No regression, so no optimisation and no experiments. Recovery only changes `open` (once per
open); the append and log-thread paths are unchanged.

## Audit — coverage and evidence (2026-11-24, at d7ed0da)

Environment: as in the metric contract (Intel Xeon W-3265M, 48 logical CPUs, 96 GiB, macOS 26.7,
rustc 1.94.0).

Coverage:
- T1–T4 are DONE in `docs/progress/log-recovery.md`, with nothing skipped, blocked or outstanding.
- Each has one scoped task commit: `[T1]` 40b6ce0, `[T2]` 53f9c14, `[T3]` a2d7db7, `[T4]` d7ed0da.
- The code is in bb2b323 (T1) and 6276697 (T2); T3 (evidence) and T4 (measurement) changed no code.
- The locked acceptance/log-recovery files are unchanged since e22d7ec.

Correctness, TESTS at d7ed0da (clean tree; product code identical to 6276697, `git diff --quiet
6276697 HEAD -- crates Cargo.toml Cargo.lock` → 0):
- `cargo test --workspace`: 156 passed, 0 failed.
- Locked log-recovery AC-1..AC-5 pass (1/1 each; AC-5 is the 50-run crash test).
- AC-6 set: log-segments AC-1..AC-4, group-commit AC-1/AC-2, log-api AC-1..AC-3 (2/2) pass.
- `./run_gates.sh 0`: 20 PASS / 0 FAIL.

Metrics:
- T4 is the metric-bearing task (regression guards). The baseline is the log-api final at 30b24f4
  (median 314,273, same MEASURE and machine). The final at a2d7db7 is median 308,493, raw lines in
  '### T4'.
- Crash-test wall time: 3 harness runs, 8271 / 7404 / 7759 ms; ~5 s without the compile ('### T3').
- No experiments were run, so there are no keep/revert decisions.

Final tree reproduces the result: re-measured at d7ed0da.

- Batch 1, load average 8.5 → 9.3, with other work running (a Go `ac1.test` at ~119% CPU, a
  `beam` relay at ~118%, comfy-mac Python at 100%, the Logitech agent at ~98%, and `tsc`):

      changes_per_sec=237394 commits=1187770 syncs=18610 writers=64 seconds=5.003 sync=fsync
      changes_per_sec=239698 commits=1198873 syncs=18781 writers=64 seconds=5.002 sync=fsync
      changes_per_sec=242410 commits=1212395 syncs=18995 writers=64 seconds=5.001 sync=fsync

  Median 239,698: still ≥ 200,000, but depressed by contention from those processes. Code is
  identical to the T4 measurement.

- Batch 2, immediately after, load average 9.2 → 9.1:

      changes_per_sec=289285 commits=1446862 syncs=22647 writers=64 seconds=5.002 sync=fsync
      changes_per_sec=307137 commits=1536094 syncs=24042 writers=64 seconds=5.001 sync=fsync
      changes_per_sec=325820 commits=1629556 syncs=25505 writers=64 seconds=5.001 sync=fsync

  Median **307,137**: confirms T4's 308,493 on the retained tree.

Risk carried forward (unchanged from group-commit): the throughput figure is sensitive to
concurrent CPU load on this machine. Both batches pass the 200,000 target.
