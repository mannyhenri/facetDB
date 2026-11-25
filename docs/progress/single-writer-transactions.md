# Single-writer transactions: progress

Work: the "Single-writer transactions with snapshot isolation" feature (slug
`single-writer-transactions`), stage 2 task list from the launch context (T1–T3, in dependency
order). Run log: `docs/single-writer-transactions/runlog.md`. Branch:
feature/single-writer-transactions, created from feature/snapshot-reads.

| ID | Title | Status | Commit | Notes |
|---|---|---|---|---|
| T1 | Commit record: facet-core TableId and Commit; facet-log encodes a Commit as one record (u32 0xFFFF_FFFF marker, table count, per table its id and ChangeBatch), append call for Commit, read call yielding both record kinds | DONE | 0c5fe6c | Dependencies: None. ChangeBatch payload bytes and append/commit/read_from unchanged; read_from on a Commit record is a decode error; unit tests: round trip, marker collision, truncated and trailing bytes, recovery over mixed records |
| T2 | Database::open(dir, CommitOptions, Vec<(String, Schema)>): catalogue file (atomic write, full compare, refusals change no file), one log, one delta per table, replay of Commits, refusal of plain ChangeBatch records, last_durable() | DONE | e1070b8 | Dependencies: T1. Locked AC-6 (and the reopen halves of AC-1, AC-3); reuse DeltaStore and the shared.rs pin / applied-wait pattern; SharedDelta's public API unchanged |
| T3 | Transactions: begin_read (one pinned S, waits until applied), begin_write (writer slot, then S), get with read-your-own-writes, column_view / vector_search at S, validated insert / update / delete with TxnError, commit (one Commit, durable, applied, Ok(lsn)), empty commit logs nothing, drop rolls back | DONE | (this commit) | Dependencies: T2. Locked AC-1 to AC-5 |

## Log

- 2026-11-25: loaded from the launch context; three tasks. Branch feature/single-writer-transactions @ 5e6bb50 (locked acceptance/single-writer-transactions files committed unchanged).
- 2026-11-25: T1 done — Commit record; append_commit, read_records_from, Record; batch readers refuse commits after yielding the records before them.
- 2026-11-25: T2 done — Database::open with catalogue check and replay; AC-6 and the reopen halves of AC-1/AC-3 wait on T3's transactions.
- 2026-11-25: T3 done — transactions; all 6 locked single-writer-transactions tests pass.
