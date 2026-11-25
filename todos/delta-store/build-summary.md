# Versioned delta store with tombstones: build summary

Branch `feature/delta-store`, from `feature/log-append-bench` (the unmerged Phase 1 stack). Locked
acceptance tests: `acceptance/delta-store/` (cd7f32d), unchanged since.

## What was built

- `DeltaStore` (`crates/delta/src/store.rs`), re-exported from `crates/delta/src/lib.rs` with
  `DeltaRead` and `DeltaError`.
  - Versions in one `BTreeMap<(Key, Reverse<Lsn>), Version>`; `Key` (store.rs:16) orders a primary-key
    value by `facet_core::cmp_values`, so a key's versions sit together, newest first.
  - `apply` (store.rs:109) checks the whole batch before changing anything: LSN above the last
    applied (which also rejects `Lsn::ZERO`), every inserted/updated row through
    `Schema::validate`, every deleted key against the key type, then no key twice (sorted with
    `cmp_values`, store.rs:130). Errors: `DeltaError::{LsnNotAfter, DuplicateKey, InvalidRow,
    InvalidDeleteKey}` (store.rs:59).
  - `get(&Value, Lsn)` (store.rs:149) seeks to (key, S) and returns `DeltaRead::Found(&Row)`,
    `Deleted` or `NotInDelta` (store.rs:47), checking that the entry found is still the same key.
- Benchmark `crates/delta/benches/point_read.rs`, id `delta_point_read/entries/1000000`.

## Results

- 3-run median 326.9 ns per point read at 1M entries (runs 329.3, 326.8, 326.9), target < 1,000 ns.
  Command and load averages: `docs/delta-store/runlog.md`.
- Locked AC-1..AC-4 pass; all 39 acceptance files pass; workspace 163/0; gates 0 and 1 PASS.

## Decisions and deviations

- Names follow the locked tests: `DeltaRead::{Found, Deleted, NotInDelta}` (the launch context said
  `Read { Row, ... }`).
- `get` clones the key into the seek bound (store.rs:152): free for Int keys, one allocation for
  Str/Bytes keys. Borrowing it does not compile with `BTreeMap::range` (the returned row's lifetime
  gets tied to the key's); a `Borrow<dyn Trait>` composite lookup would avoid the copy if Str-key
  reads ever need it.
- `apply` validates whole rows (arity and every column type), not only the key, because the later
  column and vector views read every column. Stricter than the brief's "missing or wrong-type key".
- An empty batch is accepted and advances the last applied LSN.
- `crate_builds` stays in `crates/delta/src/lib.rs`: the locked cargo-workspace test requires a
  `#[test]` there (removing it was a regression, fixed at 7ce4e59).

## Known issues

- The locked AC-4 harness's 15-minute timeout kills cargo but not the test binary cargo started;
  only a pathologically slow implementation hits it (seen while proving the tests with a
  linear-scan mutant). Not editable.
- Speed checks are load-sensitive; numbers here were taken at one-minute load 5-6.
