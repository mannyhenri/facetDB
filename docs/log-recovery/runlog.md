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
