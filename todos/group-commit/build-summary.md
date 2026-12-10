# Group commit: build summary

- Branch: `feature/group-commit` in `/Users/mannyhenri/code/facetDB`, base `feature/log-segments` @
  eb91d1a (main 220a393 lacks `crates/log/src/segment.rs`). Not pushed.
- Progress: `docs/progress/group-commit.md`. Experiment journal with every command and raw output:
  `docs/group-commit/runlog.md`.
- Result: median **291,862 changes/s** (Fsync mode, 64 writers, one orders row per commit, 3 × 5 s;
  locked AC-3 passes). Baseline was 69,434. Full mode: ~2,650/s (≈ 33 commits per ~22 ms sync).

## AC-4 evidence for the independent reviewer

Lines at 979ffee:
- Default is Full: `crates/log/src/segment.rs:30` (`#[default] Full` on `SyncMode`) and
  `crates/log/src/group.rs:36` (`CommitOptions::default()` sets `sync: SyncMode::Full`). The unit test
  `default_options_are_full_sync_64_mib_segments_and_no_trace` pins it.
- Full is a real full flush: `segment.rs:40` `SyncMode::Full => file.sync_data()` (F_FULLFSYNC on
  Apple in Rust std).
- Fsync is a real fsync: `segment.rs:43` `unsafe { libc::fsync(file.as_raw_fd()) }`, with its
  errno checked.
- Rotation syncs the old segment first: `segment.rs:120-132` (`rotate`), where `self.sync()?`
  (`:123`) runs before the new file is created, then the directory is fsynced in the same mode
  (`:132`). The group path flushes its buffer before rotating (`segment.rs:95-110`, `write_group`).
- Nothing is acknowledged beyond the last successful sync:
  - a writer returns Ok only after `durable >= lsn` (`group.rs:148-153`);
  - `durable` is stored only after a successful write and sync (`group.rs:217`, inside the `Ok` arm
    of `write_group`, which ends with `segments.sync()` at `:249`);
  - on failure the log thread sets `failed` under the lock (`:226-227`), drains the queue (`:228`)
    and unparks every waiter (`:231`); waiters return Err (`:149-150`); new commits are refused
    (`:134`).
  - Tests: `a_failed_write_poisons_the_log_and_no_later_commit_succeeds` and
    `concurrent_waiters_are_released_with_err_when_the_log_fails` (read-only dir injection).
- close/Drop drain and leave no writer blocked:
  - `shut_down` (`group.rs:178-188`) sets `closing` and joins the thread; `Drop` calls it (`:190`);
  - the log thread exits only when the queue is empty and closing (`:206`), so everything queued is
    written, synced and unparked first;
  - tests: `close_after_concurrent_commits_leaves_every_record_on_disk`,
    `drop_without_close_also_joins_and_keeps_every_record`.
- Ack invariant: `check_ack_after_durable` passes on the trace. `Durable` is traced (`:216`) before
  `durable` is published (`:217`), and `Acked` is traced by the writer after it observes it (`:154`).
  Locked AC-1 and the unit test `invariant_every_ack_follows_the_sync_that_covers_it` check it.

## Results at 979ffee (clean tree)

| Check | Result |
|---|---|
| Locked AC-1 `ac-1-grouped-acks` | pass 1, fail 0 |
| Locked AC-2 `ac-2-segments-in-order` | pass 1, fail 0 |
| Locked AC-3 `ac-3-throughput` | pass 1, fail 0 (median ≥ 200,000; this run 15.8 s) |
| AC-5 `./run_gates.sh 0` | 20 PASS / 0 FAIL |
| `acceptance/log-segments` AC-1..AC-4 | pass |
| `cargo test --workspace` | 122 passed, 0 failed |
| clippy `-D warnings`, fmt | clean |

## Files changed (vs eb91d1a)

- `crates/log/src/group.rs` (new): GroupCommitLog, CommitOptions, log thread, park/unpark.
- `crates/log/src/segment.rs`:
  - `SyncMode`, `sync_file`;
  - the shared `Segments` (write, write_group, rotate);
  - `encode_payload` / `seal_record`;
  - LogWriter on top of Segments.
- `crates/log/src/lib.rs` (exports), `crates/log/Cargo.toml` (libc, `[[example]] test = true`),
  `Cargo.toml` (`libc = "0.2"` in `[workspace.dependencies]`), `Cargo.lock`.
- `crates/log/examples/group_commit_throughput.rs` (new, 5 tests);
  `crates/log/tests/group_commit.rs` (new, 11 tests).
- `acceptance/group-commit/*` (6 locked files, unchanged).
- `docs/progress/group-commit.md`, `docs/group-commit/runlog.md`, this file.

## Deviations

1. Worked in the repo path, not a separate worktree (stage focus). Optimisation experiments ran in
   throwaway worktrees and were cherry-picked in.
2. `SyncMode` lives in `segment.rs` (next to `sync_file` and `Segments`, which use it) and is
   re-exported from the crate root.
3. Full mode uses `File::sync_data` for both segment files and the directory (on Apple both
   sync_data and sync_all are F_FULLFSYNC). LogWriter's directory sync was `sync_all` before.
4. `syncs()` counts group syncs only (one per Durable event), not rotation syncs of the old segment,
   as the locked AC-1 requires.
5. Fsync-mode numbers are not power-loss safe on macOS; every printed line says `sync=fsync`.
