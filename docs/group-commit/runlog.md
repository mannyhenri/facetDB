# Group commit: run log

Experiment journal, appended across tasks. Each entry lists the exact command, the commit it ran at,
the machine load, the three last lines, the median, and commits per sync.

## Metric contract

- Metric: `changes_per_sec`, committed single-row changes per second. Higher is better.
- Target: median of three runs ≥ 200,000 (locked `acceptance/group-commit/ac-3-throughput.test.mjs`).
- Workload: 64 writers; each loops committing a one-row orders batch (6 small columns) for 5 s;
  `SyncMode::Fsync` (plain fsync(2): OS-crash safe, not power-loss safe on macOS). The default mode
  stays `Full`.
- Measure: `cargo build --release -p facet-log --example group_commit_throughput`, then three times
  `target/release/examples/group_commit_throughput --writers 64 --seconds 5 --sync fsync`; take the
  median of `changes_per_sec` from each last stdout line.
- Correctness after every experiment: `cargo test -p facet-log`, and locked AC-1 and AC-2.

## Prior evidence (acceptance-test proof, scratch clone, not this branch)

- A reference with Mutex + Condvar `notify_all` reached ~110,000–122,000/s; spin-then-sleep and a
  50–400 µs coalescing wait did no better (80,000–114,000/s).
- Writers parking on an atomic durable LSN, with the log thread unparking only the synced group,
  reached ~301,000–305,000/s.
- A 4 KB append + fsync costs ~0.085 ms here (~740,000/s ceiling): the limit was wake-up cost,
  not the disk.

## Entries

### T1 start — correct slice (development)

- Starting commit: 5a4a454 (`feature/group-commit`).
- Acceptance:
  - Locked AC-1 (`ac-1-grouped-acks`) and AC-2 (`ac-2-segments-in-order`) pass.
  - `./run_gates.sh 0` is green.
  - `acceptance/log-segments/*` still pass.
  - Unit tests cover: the ack invariant (written first), a single writer, rotation under
    concurrency, close/Drop draining, an injected write failure poisoning the log, the default
    options, and the open() directory rules.
- No TASK_TARGET; throughput is measured only as a regression baseline (T3 owns the target).

### T1 verdict — DONE (9af96e1)

Implementation (`crates/log/src/group.rs`, `crates/log/src/segment.rs`):
- `GroupCommitLog`, `CommitOptions` and `SyncMode` (Full = `sync_data`, Fsync = `libc::fsync`).
- Shared crate-private `Segments` (write / rotate / sync); the old segment is synced before rotation.
- Writer-side payload encoding (`encode_payload`); the log thread seals the record with LSN + CRC.
- One Mutex + one Condvar with `notify_all` (the simple design; T3 tunes it).
- The log is poisoned on any write or sync failure, and close/Drop drain and join.
- `LogWriter` keeps its behaviour on top of `Segments` (Full).

Tests written first (`crates/log/tests/group_commit.rs`, 11): they failed with E0432 before the code
existed. They cover: the ack invariant via `check_ack_after_durable`, trace off by default, the
default options, open() rules, a single writer (Full, 5 syncs for 5 commits), rotation under
concurrency (32×30 commits, 4 KiB segments), close and Drop draining, an unused log, and an injected
write failure (read-only dir) poisoning the log for one writer and for 16 concurrent waiters.

Correctness at 9af96e1 (clean tree):
- locked AC-1 `ac-1-grouped-acks`: pass 1 fail 0 (4.1 s, Full)
- locked AC-2 `ac-2-segments-in-order`: pass 1 fail 0 (3.1 s)
- `acceptance/log-segments/ac-1..ac-4`: pass 1 fail 0 each
- `cargo test --workspace`: 117 passed, 0 failed (summed by awk)
- `./run_gates.sh 0`: exit 0, 20 PASS / 0 FAIL

Measurement: not run. MEASURE needs `examples/group_commit_throughput`, which is T2; T1 has no task
target. The baseline is taken in T2 on this code (the design matches the scratch reference that
measured ~110,000–122,000/s).

### T2 start — throughput runner (development, plus the first baseline)

- Starting commit: 948a483.
- Requirements, from the brief:
  - Command: `cargo run --release -p facet-log --example group_commit_throughput -- --writers 64 --seconds 5 --sync fsync`; `--sync full` is accepted too.
  - Runs in a fresh temp directory, removed afterwards.
  - Each writer loops committing a one-row orders batch (6 small columns, generated in-process) until time is up.
  - The last stdout line is exactly `changes_per_sec=<n> commits=<c> syncs=<s> writers=<w> seconds=<elapsed> sync=<fsync|full>`.
  - Bad arguments exit 2 with a usage message.
- No TASK_TARGET; this task records the baseline for T3.
