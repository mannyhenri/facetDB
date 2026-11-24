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
