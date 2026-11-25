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
