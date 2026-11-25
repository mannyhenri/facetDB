# Single-writer transactions: run log

Experiment journal for the `single-writer-transactions` feature. Appended across every task and
run; state lives in `docs/progress/single-writer-transactions.md`.

## Contract

- Correctness: the locked `env -u NODE_TEST_CONTEXT node --test acceptance/single-writer-transactions/<file>.test.mjs`
  for ac-1-ack-after-durable, ac-2-one-snapshot, ac-3-atomic-multi-table, ac-4-invalid-writes,
  ac-5-one-writer and ac-6-catalogue (committed at 5e6bb50).
  Full suite: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo build --workspace`, `cargo test --workspace`, every `acceptance/*/*.test.mjs` file run one
  by one with NODE_TEST_CONTEXT unset on a committed tree, `./run_gates.sh 0` and `./run_gates.sh 1`
  with their full output kept, `cargo tree --workspace -e normal,dev` with no database crates.
- Metric: none. The brief sets no speed target and says to make no throughput claim, so there is
  no optimization loop. Regression guard only: the locked delta-store AC-4 point read must stay
  under 1,000 ns at 1M entries, measured with `pgrep -fl 'facet-ac_'` empty.
- API the locked tests pin (from the brief): `facet_engine::{Database, DbError, TxnError}`;
  `Database::open(&Path, CommitOptions, Vec<(String, Schema)>)`; `begin_read()` / `begin_write()`
  return the transaction itself; `get(&str, &Value) -> Result<Option<Row>, TxnError>`;
  `insert` / `update(&str, Row)`, `delete(&str, Value) -> Result<(), TxnError>`;
  `column_view(&str, Lsn)` on both transaction kinds, its value exposing `.rows`;
  `commit(self) -> Result<Lsn, impl Debug>`; `last_durable() -> Lsn`; `Database: Send + Sync`.
  TxnError has DuplicateKey, KeyNotFound and UnknownTable; a row that does not fit is any other
  variant. AC-5 bounds begin_read + get at 50 ms while a writer is open.

## Entries

- 2026-11-25: Load. Branch feature/single-writer-transactions @ 5e6bb50 (from feature/snapshot-reads
  @ ed98641), clean. Three tasks: T1 → T2 → T3. The locked tests were proven before locking: they
  fail to compile on ed98641 (no facet_engine::Database, DbError or TxnError), pass against a
  scratch reference engine, and 17 broken copies each fail the criterion they target.
- 2026-11-25: T1 start — Commit record in core and log. Starting commit 7d21e26. Development only
  (no TASK_TARGET). Requirements: facet-core `TableId(pub u32)` and `Commit { lsn, tables }`,
  re-exported; facet-log writes a Commit as one record (same header) whose payload is a u32
  0xFFFF_FFFF marker, the table count, then per table its u32 id and the unchanged ChangeBatch
  encoding; `GroupCommitLog::append_commit` and a read call yielding both kinds (`Record`);
  ChangeBatch payload bytes, `append`/`commit`/`read_from`/`read_segment` unchanged for batch
  records; `read_from`/`read_segment` on a Commit record → `BadPayload`, never a wrong batch;
  recovery treats a Commit record as a valid record (today it would call any checksum-valid,
  undecodable record `CorruptLog`). Plan: codec gains `Record`, `encode_commit`, `decode_record`;
  segment's record decoding returns `Record` and the batch-only readers convert; `ReadFrom` becomes
  `ReadFrom<T = ChangeBatch>` so the existing name and API keep meaning the batch reader.
  Why the marker cannot collide: a batch payload starting 0xFFFF_FFFF would claim 2^32 − 1
  inserts, at least 4 bytes each, which no u32-length payload can hold; `encode` refuses that
  insert count anyway.
- 2026-11-25: T1 build. `crates/core/src/commit.rs` (TableId, Commit, Commit::new), re-exported.
  `crates/log/src/codec.rs`: `Record { Batch, Commit }`, `COMMIT_MARKER = u32::MAX`,
  `encode_commit`, `decode_record` (a commit's table batches take the record LSN); `encode`
  refuses an insert count of u32::MAX. `segment.rs`: `decode_record` returns `Record`;
  `read_segment` and `read_from` convert with `batch_only` (commit → `BadPayload`), while
  `read_records_from` keeps both kinds. `ReadFrom<T = ChangeBatch>`. `GroupCommitLog::append_commit`
  shares `append`'s path (`append_record`). Recovery decodes either kind.
  Found while testing: a refused record used to fail its whole segment, so `read_from` lost the
  batch at LSN 1 before the commit at LSN 2. The readers now return the records before a refused
  one, then the error.
  Tests: 4 codec unit tests (round trip with ids, order and LSNs; exact layout; batch payloads
  never start with the marker; every prefix and a trailing byte refused) and
  `crates/log/tests/commit_records.rs` (mixed LSN sequence and reads from 0/2/4; batch readers
  refuse a commit at LSN 2 after yielding LSN 1; recovery keeps commits and cuts a torn one), plus
  a core unit test. 8 broken copies, each killed: marker value, inner LSN 0, no table id, no
  trailing check, marker ignored, append_commit writing only the first table, refusal dropping
  earlier records, recovery reading batches only. Untested guard: `encode`'s refusal of a
  u32::MAX insert count (it would take 2^32 rows to reach).
  Checks: `cargo fmt --all --check` OK; `cargo clippy --workspace --all-targets -- -D warnings`
  exit 0 (after naming `Kept<T>` for type_complexity); `cargo build --workspace` OK;
  `sh -c 'cargo test --workspace 2>&1'` exit 0, 202 passed, 0 failed (194 + 8 new);
  `cargo tree --workspace -e normal,dev` has no database crate.
- 2026-11-25: T1 evidence on committed 0c5fe6c (clean before and after; load 5.66 → 6.56; no
  `facet-ac_` process before or after): every `acceptance/*/*.test.mjs` file run on its own with
  NODE_TEST_CONTEXT unset — the 50 files of earlier features exit 0; the 6
  single-writer-transactions files exit 1, still failing to compile (E0432, no
  facet_engine::Database/DbError/TxnError), as expected before T2/T3. `./run_gates.sh 0` exit 0
  "phase 0: PASS"; `./run_gates.sh 1` exit 0 "phase 1: PASS" (full outputs kept in the session
  scratchpad, t1-suite/). Regression guard: delta-store AC-4 best 451.8 ns (< 1,000 ns; snapshot-reads
  ended at 457.5 ns). Verdict: T1 DONE · baseline n/a · final 451.8 ns guard · task target NOT
  APPLICABLE · commit 0c5fe6c.
- 2026-11-25: T2 start — Database::open, catalogue, replay, last_durable. Starting commit 86761aa.
  Development only (no TASK_TARGET). Requirements: refuse an empty list or a duplicate name
  before touching the directory; on first open write the catalogue atomically (temp file, sync,
  rename, directory sync) before the log exists; on later opens compare the whole list (names,
  order, every column's name, type, nullability, the key column) against the stored catalogue and
  refuse a difference, a damaged catalogue, or a log with no catalogue, changing no file; open one
  log (`<dir>/log/`), one DeltaStore per table, replay every record from LSN 1: a Commit applies
  each table batch at its LSN (tables it does not touch get an empty batch, so every delta's last
  applied LSN is the commit's and a read at S never meets SnapshotNotApplied); a plain ChangeBatch
  record, an unknown table id or a batch the delta refuses is a typed DbError.
  `Database::last_durable()`. Locked ACs needing it: AC-6 (with T3's transactions), reopen halves
  of AC-1 and AC-3. Plan: `crates/engine/src/catalogue.rs` (encoding + CRC32C, write, check) and
  `crates/engine/src/database.rs` (DbError, Database::open, replay); everything multi-table stays
  in facet-engine, so facet-delta and SharedDelta are untouched.
- 2026-11-25: T2 build. `crates/engine/src/catalogue.rs`: binary encoding of the list (magic,
  per table name, key column, columns with name, type tag (+ vector dim) and nullable byte) with a
  trailing CRC32C; `check` (read only) → Missing / Same / Different / Damaged; `write` = temp file,
  sync_data, rename, directory sync. `crates/engine/src/database.rs`: `DbError` (NoTables,
  DuplicateTable, CatalogueTooLarge, CatalogueMismatch, CatalogueDamaged, CatalogueMissing, Io,
  Log, PlainBatch, UnknownTableId, Replay), `Database::open` (list checks → catalogue → log in
  `<dir>/log/` → replay via `read_records_from(Lsn(1))`), `apply_commit` (each table batch at the
  commit LSN, an empty batch for every untouched table), `last_durable`. Multi-table state lives in
  facet-engine; facet-delta is unchanged. `tables` and `deltas` carry `expect(dead_code)` until T3
  reads them.
  Decision: a plain-batch refusal happens after `GroupCommitLog::open`, which may already have cut
  a torn tail (recovery). Every refusal decided before the log opens (list, catalogue) changes no
  file.
  Tests: 3 catalogue unit tests (exact layout; each of 11 single differences changes the
  encoding; check tells the four states apart and writes nothing) and 5 database unit tests
  (empty/duplicate refused with the directory untouched; first open writes catalogue + log only and
  reopens; mismatch, damaged and missing catalogue refused with every file byte-identical; replay of
  three commits across two tables at the right LSNs, untouched tables advanced; plain batch, unknown
  table id, a refused row and a table twice in one commit refused with typed errors). 12 broken
  copies, each killed: no empty check, no duplicate check, mismatch accepted, damaged read as
  different, catalogue rewritten when a log exists, plain batch skipped, untouched tables not
  advanced, unknown table skipped, no nullable byte, no key column, no dimension, no table name.
  Untested: crash atomicity of the catalogue write (temp + rename).
  Checks: fmt OK; clippy -D warnings exit 0; build OK; `sh -c 'cargo test --workspace 2>&1'` exit 0,
  210 passed, 0 failed (202 + 8 new); no database crate in `cargo tree`.
- 2026-11-25: T2 evidence on committed e1070b8 (clean before and after; load 4.28 → 6.26; no
  `facet-ac_` process before or after): the 50 earlier acceptance files exit 0; the 6
  single-writer-transactions files exit 1, now failing to compile on the T3 API only (2× E0432
  `TxnError`, 4× E0599 no `begin_write`/`begin_read`). `./run_gates.sh 0` exit 0 "phase 0: PASS";
  `./run_gates.sh 1` exit 0 "phase 1: PASS" (full outputs kept, t2-suite/). Guard: delta-store
  AC-4 best 440.4 ns (< 1,000 ns). Verdict: T2 DONE · baseline n/a · final 440.4 ns guard · task
  target NOT APPLICABLE · commit e1070b8.
- 2026-11-25: T3 start — transactions. Starting commit 5fd27f3. Development only (no TASK_TARGET).
  Requirements: `begin_read` takes S = last_durable(), pins it, and waits until S is applied (a
  commit is durable before it is applied); it never takes the writer slot. `begin_write` takes the
  writer slot (blocking), then pins S = last_durable(). `get` on both returns the row at S; the
  writer overlays its pending writes. `column_view` / `vector_search` read the committed snapshot
  at S. `insert` / `update` validate the row against the schema and existence against snapshot +
  pending (DuplicateKey / KeyNotFound); `delete` checks the key's type and existence; any refusal
  leaves the transaction unchanged. Pending writes are one final state per key, folded at commit
  against the snapshot into insert / update / delete per table. `commit` appends one Commit
  (durable on return), applies it under the delta lock, publishes the applied LSN, wakes waiting
  readers, returns Ok(lsn); no change → no record, Ok(S). Dropping a writer (or panicking with one
  open) frees the slot; dropping any transaction releases its pin. Locked ACs: AC-1 to AC-6.
  Plan: `crates/engine/src/txn.rs` (ReadTxn, WriteTxn, TxnError, pins), using T2's
  `apply_commit`; pending writes in a BTreeMap ordered by `cmp_values`.
- 2026-11-25: T3 build. `crates/engine/src/txn.rs`: `TxnError` (UnknownTable, DuplicateKey,
  KeyNotFound, BadRow, BadKey, Delta); `Pin` (S = last_durable under the pin lock, counted in
  `pins`, released in Drop; `wait_until_applied` on a Condvar); `ReadTxn` (get, column_view,
  vector_search at S); `WriteTxn` (writer-slot guard, pin, per-table pending map keyed by
  `cmp_values`; get overlays pending; insert / update validate the row and existence; delete checks
  the key type and existence; column_view / vector_search committed only; commit = fold → one
  `append_commit` (durable on return) → `apply_commit` under the delta write lock → publish the
  applied LSN → notify; nothing to write → no record, Ok(S)). `Database::begin_read` (pin, wait,
  never the writer slot), `begin_write` (slot, then pin, then wait). database.rs gains the writer
  slot, pins, applied LSN + Condvar, `table`, `committed`, poison-tolerant `lock` / `read`; replay
  records the last applied LSN.
  Locked acceptance: all 6 single-writer-transactions files exit 0 on the working tree.
  Tests: 6 txn unit tests (pins counted and released by readers, writers and a dropped writer; a
  reader waits until its durable S is applied; folding — insert+update → insert, insert+delete →
  nothing, delete+insert → update, update twice → last, delete → delete, unchanged tables left
  out, all-cancelling writes log nothing; a mistyped delete key → BadKey and nothing changes;
  column views and vector searches on both kinds read committed data only, plus UnknownTable /
  RangeReversed / NotVectorColumn; a panic with the writer open frees the slot and the pin).
  Rejected test: a reader beginning between a commit's log write and its apply, woken by the
  commit's notify. It cannot be staged with the delta lock, because commit reads the deltas (fold)
  before it appends: holding the lock stops the commit before the log write. Two attempts hung and
  were killed (no orphans left). The wake-up mechanism stays covered by the wait test (manual
  notify); the commit's own `notify_all` is untested.
  11 broken copies: 10 killed (pin not released; reader not waiting; fold ignoring the snapshot;
  fold keeping unchanged tables; no key type check; writer lock not poison-tolerant — by unit
  tests; snapshot taken before the writer slot (AC-5); column view at the latest applied LSN
  (AC-2); duplicate check ignoring pending writes (AC-4); commit returning an LSN without the log
  write (AC-1)). 1 survived and is equivalent: the writer's committed reads at LSN u64::MAX instead
  of S, which cannot differ while the writer holds the slot (no other commit can land).
  Checks: fmt OK; clippy -D warnings exit 0; build OK; `sh -c 'cargo test --workspace 2>&1'`
  exit 0, 216 passed, 0 failed (210 + 6 new); no database crate in `cargo tree`.
- 2026-11-25: T3 evidence on committed 8a7e7a5 (clean before and after; load 4.15 → 5.37; no
  `facet-ac_` process before or after): all 56 `acceptance/*/*.test.mjs` files exit 0, run one by
  one with NODE_TEST_CONTEXT unset — the 50 of earlier features and the 6 locked
  single-writer-transactions files (AC-1 … AC-6). `./run_gates.sh 0` exit 0 "phase 0: PASS";
  `./run_gates.sh 1` exit 0 "phase 1: PASS" (full outputs kept, t3-suite/). Guard: delta-store
  AC-4 best 417.5 ns (< 1,000 ns). Verdict: T3 DONE · baseline n/a · final 417.5 ns guard · task
  target NOT APPLICABLE · commit 8a7e7a5. All three tasks DONE.

## Audit (Verify Coverage and Evidence)

- 2026-11-25: Tasks: T1 DONE (0c5fe6c), T2 DONE (e1070b8), T3 DONE (8a7e7a5): 3/3, one scoped
  `[Tn] … — develop and optimize` commit each; evidence, progress and build-summary commits are
  separate (86761aa, 5fd27f3, adbe1c1, 415ad39). No task skipped or blocked.
- TESTS re-run (fmt, clippy, workspace tests started at adbe1c1; suite from adbe1c1 to 415ad39,
  which only adds `todos/single-writer-transactions/build-summary.md`; `git diff --stat 8a7e7a5
  HEAD -- crates acceptance` is empty, so the code is the T3 tree): `cargo fmt --all --check` exit
  0; `cargo clippy --workspace --all-targets -- -D warnings` exit 0; `sh -c 'cargo test --workspace
  2>&1'` exit 0, 216 passed, 0 failed (awk); all 56 `acceptance/*/*.test.mjs` files exit 0, one by
  one with NODE_TEST_CONTEXT unset (50 earlier + AC-1 … AC-6 of single-writer-transactions);
  `./run_gates.sh 0` exit 0 "phase 0: PASS"; `./run_gates.sh 1` exit 0 "phase 1: PASS" (full
  outputs kept in the session scratchpad, v-suite/); no `facet-ac_` process left.
- Metric: none is task-bearing (no TASK_TARGET; the brief forbids throughput claims). Guard
  (delta-store AC-4 best, ns at 1M entries, < 1,000): Load/T1 451.8 → T2 440.4 → T3 417.5 →
  audit 423.8, each taken by the locked test's own sampler on a committed tree with no
  `facet-ac_` process running. No optimization experiments were run, so there is nothing kept or
  reverted.
- Coverage walk (each new function and branch → the test reaching it): every public engine path
  is reached by the locked tests plus the 22 new unit tests (T1 8, T2 8, T3 6). Gaps, all recorded
  in the build summary: commit's `notify_all` for a reader that began mid-commit
  (`crates/engine/src/txn.rs:276`, cannot be staged: `fold` reads the deltas before the append);
  commit on a failed log write (`txn.rs:267`); log open/read errors in `Database::open`
  (`database.rs:140`, `:146`, `:147`); catalogue I/O errors (`catalogue.rs:79`, `:98`);
  `CatalogueTooLarge` (`database.rs:131`); the u32::MAX insert-count refusal
  (`crates/log/src/codec.rs:48`); the `Display` impls (`database.rs:53`, `txn.rs:37`); crash
  atomicity of the catalogue write. Unreachable by design: the `expect` after a durable commit
  (`txn.rs:274`) and the missing-pin branch of `Pin::drop` (`txn.rs:110`). One equivalent
  surviving broken copy (T3: writer's committed reads at u64::MAX instead of S).
- Citations: every `file:line` in the build summary and this run log re-checked with `sed -n`
  after the last code commit (8a7e7a5; code unchanged since).
- Build summary: `todos/single-writer-transactions/build-summary.md` (415ad39), listing every
  decision taken on the person's behalf.
