# Log recovery: build summary

- Branch: `feature/log-recovery` in `/Users/mannyhenri/code/facetDB`, from `feature/log-api` @
  fba311f (main ba72ce1 lacks the log API). Not pushed.
- Progress: `docs/progress/log-recovery.md`. Journal with every command and raw output:
  `docs/log-recovery/runlog.md`.
- Result:
  - all five locked acceptance/log-recovery tests pass, including the 50-run SIGKILL crash test
    (about 5 s);
  - `cargo test --workspace` 156/0; `./run_gates.sh 0` 20/20;
  - group-commit throughput median 308,493 changes/s (Fsync, 64 writers, 3 × 5 s; baseline
    314,273); the locked group-commit AC-3 passes.

## Review points (file:line at 6276697, the last code commit; re-checked with sed -n)

- **Shared scan**: `crates/log/src/recover.rs:89` (`scan`), used by both `inspect` (`:46`) and
  `recover` (`:53`), so open applies exactly what inspect reports.
  - Segment listing: `segment_firsts` (`:71`) keeps only `<20 digits>.log`.
  - Records are parsed by the one parser shared with `read_segment`: `decode_record`
    (`crates/log/src/segment.rs:271`), which bounds-checks the length before slicing.
- **Torn-tail rule** (newest segment only): in `scan`, any `decode_record` failure other than
  BadPayload, or an LSN that is not the next one (`recover.rs:115`), starts the tail. It is built at
  `:120`: offset, bytes to EOF, and `dropped_records` from `count_valid_after` (`:160`, a bounded
  filter on len and LSN before any checksum). An empty newest segment is a 0-byte tail (`:132`).
- **Refusal rule (CorruptLog)**: `LogError::CorruptLog { segment, offset, lsn }`
  (`crates/log/src/error.rs:35`). It is returned for:
  - a segment whose name ≠ the expected LSN, i.e. misnamed or a gap (`recover.rs:99`);
  - a checksum-valid undecodable record, in any segment (`:113`);
  - any damage, or an empty file, in an older segment (`:117`).
  - A refusal returns before `recover` writes anything.
- **Truncation and its syncs**: `recover` (`recover.rs:53`) does `set_len(offset)` (`:60`), then
  `sync_file(file, sync)` (`:61`), then `sync_file(dir, sync)` (`:64`), in the log's SyncMode.
- **Empty-segment deletion**: a tail at offset 0 removes the segment (`recover.rs:57`), followed
  by the directory sync (`:64`).
- **Post-recovery start**:
  - `GroupCommitLog::open` (`crates/log/src/group.rs:114`): no segments → a new log, `recovery`
    None (`:116`); else `Some(recover(dir, options.sync)?)` (`:119`);
  - `Segments::recovered` (`:122`, `segment.rs:86`) holds no current segment, so the next append
    rotates into a new segment named after its LSN;
  - `next_lsn: last + 1` (`:125`), `durable: AtomicU64::new(last)` (`:129`).
- **recovery()**: `group.rs:199`. Re-exports: `crates/log/src/lib.rs:24`
  (`inspect, RecoveryReport, TornTail`).
- **LogWriter unchanged**: `Segments::create` (`segment.rs:65`) still refuses a directory with
  segments; tested by `log_writer_still_refuses_a_directory_with_segments`.
- **Crash test** (the locked `acceptance/log-recovery/ac-5-crash.rs`):
  - child: `crash_child_process` (`:60`), the re-executed test binary;
  - parent: `every_acknowledged_write_survives_50_consecutive_sigkill_crashes` (`:94`), with the
    seeded K (`:111`) and SIGKILL (`:147`);
  - it requires ≥ 45/50 runs with acks (`:191`).

## Results at a2d7db7 (product code = 6276697)

| Check | Result |
|---|---|
| Locked log-recovery AC-1..AC-4 | pass 1/1 each |
| Locked log-recovery AC-5 (50-run crash test) | pass, 3 runs: 8271 / 7404 / 7759 ms incl. compile |
| AC-6: log-segments AC-1..4, group-commit AC-1/AC-2, log-api AC-1..3 | pass |
| Locked group-commit AC-3 | pass (median 308,493 measured separately) |
| `cargo test --workspace` | 156 passed, 0 failed (at b8a1e72, same code) |
| `./run_gates.sh 0` | 20 PASS / 0 FAIL |
| clippy `-D warnings`, fmt | clean |

## Tests added

- `crates/log/tests/recovery.rs`, 15 tests:
  - inspect (8): missing or empty directory and junk files; clean multi-segment log; torn header,
    payload, checksum, LSN, garbage length and damage at offset 0; empty newest segment; holes;
    older damage (checksum, cut, empty); misnamed segment and gaps; an undecodable record in older
    and newest segments.
  - open (7): fresh directory; clean reopen; torn tail then reopen twice; empty or offset-0
    newest segment deleted; refused open unchanged; Full mode; LogWriter still refusing.
- `crates/log/tests/group_commit.rs`: the test that expected open to refuse existing segments now
  expects a reopen to continue (scoping decision; recorded in the run log).

## Deviations and decisions

1. The crash test is the locked AC-5 (the test binary re-executed as the child), not a separate
   example. The scope allows either.
2. `recovery()` is `None` for a new log (no segments found) and `Some(report)` whenever segments
   were found, including a clean reopen.
3. An empty segment that is not the newest is refused (CorruptLog at offset 0). Only rotation can
   create an empty file, and only as the newest one.
4. The record parser in `read_segment` is now the shared `decode_record`; read_segment's behaviour
   is unchanged (the locked log-segments tests pass).
5. Observation, not changed (locked file): the crash test checks only the LSN of the parent's
   own previous append, not its contents. A recovery that drops the newest record is still caught
   deterministically, at run 10, by the K = 0 runs (see T3 in the run log).
