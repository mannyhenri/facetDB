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
