# Single-writer transactions: build summary

Branch `feature/single-writer-transactions`, from `feature/snapshot-reads` (the unmerged Phase 1
and Phase 2 stack). Locked acceptance tests: `acceptance/single-writer-transactions/` (5e6bb50).

## What was built

- T1 (0c5fe6c): `TableId` and `Commit` (`crates/core/src/commit.rs:8`, `:13`), re-exported
  (`crates/core/src/lib.rs:18`). In facet-log a commit is one record whose payload starts with
  `COMMIT_MARKER = u32::MAX` (`crates/log/src/codec.rs:22`), then the table count and per table its
  id and the unchanged batch encoding (`encode_commit`, `:61`); `decode_record` (`:73`) yields
  `Record` (`:29`, exported `crates/log/src/lib.rs:23`). `GroupCommitLog::append_commit`
  (`crates/log/src/group.rs:159`) shares `append`'s path; `read_records_from` (`:213`) yields both
  kinds as `ReadFrom<Record>` (`crates/log/src/read.rs:24`, `ReadFrom<T = ChangeBatch>`). The batch
  readers (`read_from`, `read_segment`, `crates/log/src/segment.rs:254`) refuse a commit record
  with `BadPayload` (`batch_only`, `:277`) after yielding the records before it (`:305`). Recovery
  accepts commit records (`decode_record`, `:318`).
- T2 (e1070b8): `crates/engine/src/catalogue.rs` encodes the table list with a CRC32C (`encode`,
  `:35`), compares it read-only (`check`, `:75`) and writes it atomically (`write`, `:98`).
  `Database::open` (`crates/engine/src/database.rs:118`) checks the list, the catalogue
  (`:137`–`:138`), opens the log under `<dir>/log` and replays every commit (`apply_commit`,
  `:198`); a plain batch record is refused (`:148`). `DbError` (`:24`).
- T3 (8a7e7a5): `crates/engine/src/txn.rs`. `TxnError` (`:21`). `Pin` (`:53`): S taken under the
  pin lock (`take`, `:60`), Condvar wait until applied (`:68`), released on drop (`:107`).
  `ReadTxn` (`:120`) and `WriteTxn` (`:172`) with `insert` / `update` / `delete` (`:204`, `:215`,
  `:226`), `commit` (`:262`) and `fold` (`:282`); `begin_read` (`:307`), `begin_write` (`:315`).
- Tests: 8 for T1 (1 core, 4 codec, 3 in `crates/log/tests/commit_records.rs`), 8 for T2 (3
  catalogue, 5 database), 6 for T3 (`txn.rs`).

## Results

- Workspace: 216 passed, 0 failed (summed with awk); fmt, clippy and build are clean.
- Acceptance: 56 of 56 files pass, including single-writer-transactions AC-1 to AC-6.
  `run_gates.sh 0` and `run_gates.sh 1` PASS (full output kept).
- Delta-store AC-4 point read: 417.5 ns at 1M entries (limit 1,000 ns).

## Decisions taken on the person's behalf

- Engine API as the locked tests pin it: `Database::open(&Path, CommitOptions, Vec<(String,
  Schema)>)`; `begin_read()` / `begin_write()` return the transaction (no `Result`); tables by
  name; `commit() -> Result<Lsn, LogError>` (the commit error is the log's own error, since a
  commit can only fail on log I/O).
- All multi-table state lives in facet-engine (one log, `RwLock<Vec<DeltaStore>>`, writer slot,
  pins, applied LSN). facet-delta and `SharedDelta` are unchanged, rather than adding a shared
  multi-table handle there.
- `ReadFrom` became generic with a default (`ReadFrom<T = ChangeBatch>`), so existing callers and
  the name keep meaning the batch reader.
- The batch readers now return the records before a refused (commit) record, then the error.
  Before, one refused record failed its whole segment.
- `encode` refuses an insert count of u32::MAX, so the commit marker can never start a batch
  payload (it is unreachable in practice: 2^32 rows).
- The catalogue is a binary file with a CRC32C, at `<dir>/catalogue`; the log is in `<dir>/log/`.
  A catalogue that fails its checksum is `CatalogueDamaged`; a log with no catalogue is
  `CatalogueMissing`. Catalogue writes sync with `sync_data` (F_FULLFSYNC on macOS) whatever the
  log's `SyncMode`: once per database.
- Every refusal decided before the log opens (list, catalogue) changes no file. A plain-batch
  refusal comes after `GroupCommitLog::open`, whose recovery may already have cut a torn tail.
- Every commit advances every table's delta to its LSN (an empty batch for untouched tables), so a
  column view or vector search at S never meets `SnapshotNotApplied`.
- Pending writes are one final state per key (a `BTreeMap` ordered by `cmp_values`), folded at
  commit against the snapshot: insert+update → insert, insert+delete → nothing, delete+insert →
  update. A transaction whose writes cancel out writes no record and returns its S.
- `delete` with a key not of the primary-key type is `TxnError::BadKey`; a row that does not fit is
  `TxnError::BadRow`; a refused view or search is `TxnError::Delta`.
- `commit` panics (`expect`) if a checked commit fails to apply after it is durable: it cannot
  happen while the writer holds the slot, and an error there would leave the log ahead of the
  deltas.
- Readers wait for S to be applied once, in `begin_read` (a durable commit is applied right
  after); the writer waits too, after taking the slot. Readers never take the writer slot.
- No trim is called. Read transactions pin S so the Delta trim feature can respect them; the
  per-snapshot trim point of `Snapshot` is not needed until then.

## Known gaps

- No test reaches a commit's `notify_all` (`crates/engine/src/txn.rs:276`) waking a reader that
  began between the log write and the apply. It cannot be staged with the delta lock, because
  `commit` reads the deltas (`fold`) before it appends. The wait itself is tested with a manual
  notify.
- Untested error paths: `commit` on a failed log write (`txn.rs:267`); log open and read errors in
  `Database::open` (`database.rs:140`, `:146`, `:147`); catalogue I/O errors (`catalogue.rs:79`,
  `write` `:98`); `CatalogueTooLarge` (`database.rs:131`); the u32::MAX insert-count refusal
  (`crates/log/src/codec.rs:48`); the `Display` impls of `DbError` and `TxnError`
  (`database.rs:53`, `txn.rs:37`).
- Crash atomicity of the catalogue write (temp file + rename) is not tested.
- No throughput figure: commits hold the writer slot across the log write, so no two commits use
  the same group-commit sync. SyncMode::Full allows about 44 commits per second on this Mac; the Phase 8
  transaction benchmark will measure it.
