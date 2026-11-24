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
