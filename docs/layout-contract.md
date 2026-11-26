# Layout contract

The one interface every physical layout (row, column, vector) implements, so the optimizer treats
them all alike. This file is the spec for it: the contract does not change after Phase 3 unless
this file changes with it, and `acceptance/layout-contract/ac-1-contract.test.mjs` checks that the
section 2 text below is still here.

## Section 2, as written

```rust
trait Layout {
    fn apply(&mut self, batch: &ChangeBatch) -> Result<Lsn>;
    fn scan(&self, frag: &Fragment) -> Result<BatchStream>;
    fn bid(&self, frag: &Fragment, stats: &Stats) -> Option<Bid>;
    fn watermark(&self) -> Lsn;
}

struct Bid { millis: f64, exact: bool, recall: f32, ordered_by: Option<ColId> }
```

Results come back as column batches, never row by row.

## Decisions section 2 leaves open

Settled while scoping the "Layout contract" feature (2026-11-26).

### Where the types live

- `Fragment` and `Stats` are in `facet-core`, with the other shared types
  (`facet_core::{Fragment, Stats}`). `Stats` cannot live in `facet-planner`: `bid` takes it, and
  `facet-layouts` may depend only on `facet-core` and `facet-delta`.
- `Layout`, `Bid`, `BatchStream`, `LayoutError` and the `Result` alias are in
  `facet_layouts::contract`.
- `Layout` is object-safe, so the planner can hold layouts as `Box<dyn Layout>`.

### Errors and streams

- `LayoutError` is an enum, and `Result<T>` is `std::result::Result<T, LayoutError>`.
- `BatchStream` is `Box<dyn Iterator<Item = Result<ColumnBatch>> + '_>`: a lazy, pull-based stream
  of column batches that may borrow the layout.
- The trait is written as section 2 writes it. Because `BatchStream` borrows the layout, rustc's
  `mismatched_lifetime_syntaxes` lint flags `-> Result<BatchStream>`. Code that spells the
  signature this way allows that lint locally rather than change the spec's text.

### Fragment

A fragment is the part of a query one layout answers. Each kind names the columns to return as a
projection (`Vec<ColId>`), except `Aggregate`, whose output columns are fixed. A filter is a
`Vec<Predicate>` that must all hold; an empty one is no filter.

| Kind | Fields |
|---|---|
| Point get | `Get { key: Value, projection }` |
| Key range | `Range { lower: Bound<Value>, upper: Bound<Value>, projection }`; each bound is inclusive, exclusive or unbounded (`std::ops::Bound`) |
| Filter | `Filter { predicates: Vec<Predicate>, projection }` |
| Aggregate | `Aggregate { func: AggFunc, column: ColId, filter: Vec<Predicate>, group_by: Option<ColId> }` |
| Nearest neighbours | `Nearest { column: ColId, query: Vec<f32>, k: usize, filter: Vec<Predicate>, projection }` |

- `Predicate { column: ColId, op: CmpOp, value: Value }`, with `CmpOp` one of `Eq`, `Ne`, `Lt`,
  `Le`, `Gt`, `Ge` (`=`, `!=`, `<`, `<=`, `>`, `>=`).
- Values compare with `facet_core::cmp_values`, the single total order. A predicate on a `Null`
  cell does not hold, whatever its operator (as in SQL).
- `AggFunc` is one of `Count`, `Sum`, `Min`, `Max`, over one column.
- Filters are AND only. OR and NOT, and more than one group-by column, are not part of the
  contract.

### Stats

`Stats` holds what is known about a table, every field optional: a row count, and per column a
null count, a minimum, a maximum and a distinct-count estimate. `Stats::default()` knows nothing.
The later feature "Statistics maintained from the log" fills it in.

### apply and the watermark

- A layout starts at watermark `Lsn(0)`.
- `apply` returns the new watermark, which is the batch's LSN.
- A batch whose LSN is at or below the current watermark is refused with a `LayoutError` and
  changes nothing.
- LSNs may skip values, because other tables commit in between.
- One layout holds one table (one `Schema`); a `ChangeBatch` is per table.
- Updates carry the full new row; deletes carry the key. Deleting a key that is not there is not an error.
- Checking a watermark against the log's last durable LSN is the background applier's job.

### What scan returns

- `scan` reads the layout's own data at its watermark. Merging in the delta is the "Merged
  base-plus-delta read" feature's job.
- Every batch is a `ColumnBatch` with at least `BATCH_ROWS` (1,024) rows while that many remain,
  and no batch is empty (`facet_core::invariants::check_batch_sizes`).
- Point get, key range and filter return the projected columns, in the order the projection names
  them, in primary-key order. Deleted keys never appear.
- An aggregate returns one row per group, `[group value, result]`, or a single row `[result]`
  without a group-by. `count` counts non-null values and returns `Int`. `sum` of an `Int` column
  is `Int`, and of a `Float` column is `Float`. With no input rows, `count` is 0 and `sum`, `min`
  and `max` are `Null`; with a group-by, no input means no rows.
- Group order is not part of the contract; the reference layout returns groups in value order
  (`cmp_values`, so a `Null` group comes last).
- A `sum` of `Int` values that overflows is an error (`LayoutError::Overflow`), never a wrapped
  value.

### bid

- `bid` returns `None` for a fragment the layout cannot answer, and the layout's `scan` of it
  returns an error.
- A fragment that names a column the table does not have gets no bid, and its scan fails with
  `LayoutError::BadColumn`. A `sum` over a column that is not `Int` or `Float` gets no bid, and
  its scan fails with `LayoutError::Unsupported`.
- Otherwise it returns predicted milliseconds, whether the answer is exact, its expected recall,
  and the column the answer is ordered by.
- Real costs (calibration at startup, layout bids, plan selection) come with the planner features.

## Proving a layout

- `facet_layouts::reference::ReferenceLayout` implements the contract with rows in a sorted map. It
  answers point get, key range, filter and aggregate, and bids `None` for nearest neighbours.
  Its bids are exact with recall 1.0, ordered by the primary key for point get, key range and
  filter (no order for an aggregate), and their `millis` is a fixed 0.0001 ms per row read (one
  row for a point get, every row otherwise) until cost calibration exists.
- The conformance suite in `facet-layouts` checks any layout against a plain in-memory replay:
  every fragment kind it claims to answer, its batch sizes, and `apply`'s watermark rules.
- The reference layout passes it, and the row, column and vector layouts must run it too.

## Changing the contract

Change this file in the same commit as the code, and record the change in `PROGRESS.md` at the
next gate.
