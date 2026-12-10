# Log API: build summary

- Branch: `feature/log-api` in `/Users/mannyhenri/code/facetDB`, from `feature/group-commit` @
  1ed9c2e (main ba72ce1 lacks GroupCommitLog). Not pushed.
- Progress: `docs/progress/log-api.md`. Journal with every command and raw output:
  `docs/log-api/runlog.md`.
- Result: all three locked acceptance/log-api tests pass, `cargo test --workspace` 141/0, and
  `./run_gates.sh 0` 20/20. Group-commit throughput median 314,273 changes/s (Fsync, 64 writers,
  3 × 5 s); the locked group-commit AC-3 passes.

## Review points (file:line at 4425c0a, re-checked with sed -n after the last code commit)

- `append`: `crates/log/src/group.rs:134` holds the commit body (encode, queue under the lock,
  park until durable). `commit` (`:162-163`) calls `self.append(batch)`: one implementation, one
  LSN sequence.
- `last_durable`: `group.rs:169-170`, `Lsn(self.shared.durable.load(Ordering::Acquire))`. That
  atomic is stored only after a successful write and sync, so the value is `Lsn::ZERO` on a fresh
  log, never decreases, and stays at the last successful sync after a failure.
- `read_from`: `group.rs:178-179`. **S is taken here**, once (`self.last_durable()`), and passed
  to `ReadFrom::new`. The log directory is kept on GroupCommitLog (`:93`, `:125`).
- `ReadFrom` (`crates/log/src/read.rs:20`, exported at `crates/log/src/lib.rs:22`):
  - **start-segment choice**: `new` (`read.rs:35`) keeps segments whose first LSN ≤ S (`:44`),
    then starts at the last one whose first LSN ≤ max(from, 1) (`:51`);
  - `next` (`:78`) decodes one segment at a time with no writer lock held, skips records below
    `from` (`:81`), requires gapless LSNs (`:84`, `:93`), and stops at S;
  - one `Err`, then the end (`FusedIterator`, `:105`).
- **Bounded reader**: `read_segment_until` (`crates/log/src/segment.rs:237`) stops after the
  record with LSN ≥ S (`:270`), so bytes after S in the active segment are never parsed.
  `read_segment` (`:231-232`) still reads to EOF, unchanged. `segment_path` (`:225`) is shared
  with rotation.
- `LogError::MissingRecord { lsn }` (`crates/log/src/error.rs:30`): a gap or a missing segment.
- **Poisoned-log behaviour**: read_from still yields every record up to `last_durable()` after a
  failed write or sync. This is documented on read_from (`group.rs:176`) and tested by
  `a_failed_log_still_reads_up_to_its_last_successful_sync`.
- **Replay helper**: `crates/check/src/replay.rs:73` (`pub fn replay`), re-exported at
  `crates/check/src/lib.rs:8`:
  - it iterates `log.read_from(Lsn(1))` (`:75`) into a `BTreeMap<Key, Row>`;
  - `Key(Value)` (`:47`) is ordered by `cmp_values` (`:60`);
  - inserts, then updates, use `insert` (`:82`); deletes use `remove` (`:85`); `into_values`
    (`:88`) returns rows in key order;
  - errors are `ReplayError` (`:12`).
- **Promoted cmp_values**: `crates/core/src/order.rs:13` (`pub fn cmp_values`), re-exported at
  `crates/core/src/lib.rs:18`, and used by `check_same_rows` through `invariants.rs:22`. Its set
  tests moved with it (`order.rs` tests, including the 6×6 kind test). It remains the only order.

## Results at 640f0a4 (last code state; T5 changed no code)

| Check | Result |
|---|---|
| Locked log-api AC-1 `ac-1-append-last-durable` | pass 1, fail 0 |
| Locked log-api AC-2 `ac-2-read-from` | pass 1, fail 0 |
| Locked log-api AC-3 `ac-3-replay` | pass 2, fail 0 |
| acceptance/group-commit AC-1, AC-2 (and AC-3 at a57653a) | pass |
| acceptance/log-segments AC-1..AC-4 | pass |
| `cargo test --workspace` | 141 passed, 0 failed |
| `./run_gates.sh 0` | 20 PASS / 0 FAIL |
| clippy `-D warnings`, fmt, forbidden crates | clean |

## Tests added

- `crates/core/tests/cmp_values.rs` (1).
- `crates/log/tests/log_api.rs` (12):
  - append/last_durable: fresh log, shared sequence, 64 writers, after a failure;
  - read_from: fresh log, every start point, concurrent reads, an open reader, a failed log,
    a corrupt record, a missing segment, a torn tail.
- `crates/check/tests/replay.rs` (6).

## Deviations and decisions

1. Within one ChangeBatch, replay applies inserts, then updates, then deletes. An update of a
   missing key sets the row, as an insert would.
2. A row too short to hold the primary key fails the replay with `ReplayError::RowWithoutKey`.
3. read_from returns the named type `facet_log::ReadFrom`, not `impl Iterator`, so callers can
   store it.
4. New public error variant `LogError::MissingRecord`.
5. CLAUDE.md's taste note says `cmp_values` stays private until a second caller needs it. It is now
   promoted, so the note describes history; updating it is left to the docs step.
