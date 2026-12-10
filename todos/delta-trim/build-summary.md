# Delta trim: build summary

Branch `feature/delta-trim`, from `feature/single-writer-transactions` (the unmerged Phase 1 and
Phase 2 stack). Locked acceptance tests: `acceptance/delta-trim/` (6cf79dd).

## What was built

- T1 (c242e55): `DeltaStore::trim` (`crates/delta/src/store/trim.rs`) evicts, when it raises the
  trim point (`:38`), every cached column view whose W is below the new point (`:42`), so the
  versions those views copied are freed. An evicted range is rebuilt from what trim kept. The cache
  accessor is `pub(super)` (`crates/delta/src/store/column_view.rs:46`) so the sibling `trim` module
  reaches it. Which versions trim keeps is unchanged.
- T2 (047f357): `crates/engine/src/watermark.rs`, exported from `crates/engine/src/lib.rs:14`:
  - `LayoutId` (`:18`) and `WatermarkError` (`:22`).
  - `register_layout` (`:65`) starts a layout at Lsn(0).
  - `advance_watermark` (`:81`) refuses an unknown id, a backwards move or a move past
    `last_durable()`, and changes nothing when it does.
  - Otherwise `advance_watermark` waits until the deltas have applied the table's lowest watermark
    (`:105`). It then takes the pins lock (`:107`), computes P = min(lowest watermark, oldest
    pinned S) (`:109`) and trims the table with `DeltaStore::trim(P, &[])` (`:111`) before
    returning.
  - `delta_versions` (`:118`) and `trim_point` (`:125`).
  - In `Database` (`crates/engine/src/database.rs`): the registered layouts (`:112`) and
    `wait_until_applied` (`:176`), which transactions share.
  - Transaction `column_view` and `vector_search` read from max(w, trim point)
    (`crates/engine/src/txn.rs:83`, `:98`).
- Tests: 1 new and 1 extended delta unit test (T1), and 5 engine unit tests (T2).

## Results

- Workspace: 222 passed, 0 failed (summed with awk); fmt, clippy and build are clean.
- Acceptance: 59 of 59 files pass, including delta-trim AC-1 to AC-3. `run_gates.sh 0` and
  `run_gates.sh 1` PASS (full output kept).
- Delta-store AC-4 point read: 439.4 ns at 1M entries (limit 1,000 ns).

## Decisions taken on the person's behalf

- Trimmed keys read as absent. The trim drops every version at or below P, as the person chose,
  so until the "Merged base-plus-delta read" feature exists, a transaction that reads a trimmed
  key from the delta alone gets `None`. That includes a key whose only version is at or below its
  own snapshot. No production code registers a layout yet, so nothing is trimmed outside tests.
- The engine calls `DeltaStore::trim(P, &[])`. `SharedDelta::trim` and the keep-for-live-snapshots
  rule are unchanged, so the snapshot-reads locked tests are unaffected.
- A trim evicts cached views only when it raises the trim point. A view built after a trim, from
  the kept versions, stays cached.
- `advance_watermark` waits for the deltas to apply the table's lowest watermark before trimming. A
  watermark may be durable but not yet applied (a commit between its log write and its apply), and
  `DeltaStore::trim` refuses a point above the last applied LSN.
- Lock order: layouts, then (no lock held) the apply wait, then pins, then the delta write lock.
  Advances are serialised by the layouts lock, and new transactions wait for the pins lock while a
  trim runs.
- Holding the pins lock during the trim is kept as the brief asks, but it is not needed for
  correctness. A new pin's S is `last_durable()`, which is at or above every watermark and so never
  below P.
- An open writer never holds the trim point below a watermark: while it is open no commit happens,
  so its S equals `last_durable()`, which every watermark is at or below.
- `LayoutId` is `Copy`. A layout id from another `Database` is not detected, unless its index is
  out of range (`UnknownLayout`).
- Watermarks live in memory only: after a reopen no layout is registered and the delta is
  untrimmed. Trim runs only on watermark advances, not when a snapshot is released.

## Known gaps

- The view clamp to max(w, trim point) behaves the same as no clamp once T1 evicts the views, so no
  test tells them apart. Its only effect is that (0, S] keys stay out of the cache.
- Two broken copies are caught only by hanging until the test time limit, not by a failed
  assertion: removing the last-durable check, which then waits forever for an LSN that is never
  applied, and removing the commit's `notify_all`.
- No layout is ever unregistered, so a stale layout holds its table's trim point forever. Lazy
  catch-up and layout removal belong to later features.
