// AC-2: scan returns column batches of at least BATCH_ROWS (1,024) rows while that many remain, never
// an empty batch, and never rows one by one.
// API this contract fixes (beyond ac-1-contract.rs): facet_layouts::reference::ReferenceLayout, built
// with ReferenceLayout::new(schema: Schema) and implementing facet_layouts::contract::Layout.
// Table t(k Int key, a Int, b Str nullable); keys 1..=2500 with a = k * 10 and b = "x" for even k,
// Null for odd, in one ChangeBatch at Lsn(1). Every scan's batch sizes go through
// facet_core::invariants::check_batch_sizes with the number of rows the answer holds:
// - unbounded key range, projection [k, a] → 2,500 rows, keys 1..=2500 in order, a = k * 10;
// - filter a >= 10000 (k >= 1000), projection [k] → 1,501 rows, keys 1000..=2500;
// - filter a > 0, projection [b, k] → all 2,500 rows, columns in projection order;
// - point get k = 2500, projection [k, a] → one batch of one row.

use std::ops::Bound;

use facet_core::invariants::check_batch_sizes;
use facet_core::{ChangeBatch, CmpOp, ColId, Column, DataType, Fragment, Lsn, Predicate, Row, Schema, Value};
use facet_layouts::contract::Layout;
use facet_layouts::reference::ReferenceLayout;

const N: i64 = 2500;

fn schema() -> Schema {
    Schema::new(
        vec![
            Column::new("k", DataType::Int, false),
            Column::new("a", DataType::Int, false),
            Column::new("b", DataType::Str, true),
        ],
        ColId(0),
    )
    .unwrap()
}

fn b(k: i64) -> Value {
    if k % 2 == 0 {
        Value::Str("x".to_string())
    } else {
        Value::Null
    }
}

fn loaded() -> ReferenceLayout {
    let mut layout = ReferenceLayout::new(schema());
    let mut batch = ChangeBatch::new(Lsn(1));
    batch.inserts = (1..=N).map(|k| Row::new(vec![Value::Int(k), Value::Int(k * 10), b(k)])).collect();
    assert_eq!(layout.apply(&batch).ok(), Some(Lsn(1)), "applying the 2,500 rows");
    layout
}

/// Scans `frag`, checks the batch sizes against the rows returned, and returns those rows.
fn scan_checked(layout: &ReferenceLayout, frag: &Fragment, what: &str) -> Vec<Row> {
    let stream = layout.scan(frag).unwrap_or_else(|_| panic!("{what}: scan failed"));
    let mut sizes = Vec::new();
    let mut rows = Vec::new();
    for batch in stream {
        let batch = batch.unwrap_or_else(|_| panic!("{what}: a batch failed"));
        let batch_rows = batch.to_rows();
        assert_eq!(batch.len(), batch_rows.len(), "{what}: every row of a batch is selected");
        sizes.push(batch.len());
        rows.extend(batch_rows);
    }
    if let Err(v) = check_batch_sizes(&sizes, rows.len()) {
        panic!("{what}: batch sizes {sizes:?} for {} rows: {v}", rows.len());
    }
    rows
}

fn ge(column: u32, value: i64) -> Predicate {
    Predicate { column: ColId(column), op: CmpOp::Ge, value: Value::Int(value) }
}

#[test]
fn a_full_key_range_comes_back_in_batches_of_at_least_1024_rows() {
    let layout = loaded();
    let frag = Fragment::Range { lower: Bound::Unbounded, upper: Bound::Unbounded, projection: vec![ColId(0), ColId(1)] };
    let rows = scan_checked(&layout, &frag, "range");
    let want: Vec<Row> = (1..=N).map(|k| Row::new(vec![Value::Int(k), Value::Int(k * 10)])).collect();
    assert_eq!(rows.len(), 2500);
    assert!(rows == want, "range: keys 1..=2500 in order with a = k * 10, projected to [k, a]");
}

#[test]
fn filters_over_more_than_1024_rows_come_back_in_full_batches() {
    let layout = loaded();

    let frag = Fragment::Filter { predicates: vec![ge(1, 10_000)], projection: vec![ColId(0)] };
    let rows = scan_checked(&layout, &frag, "filter a >= 10000");
    let want: Vec<Row> = (1000..=N).map(|k| Row::new(vec![Value::Int(k)])).collect();
    assert_eq!(rows.len(), 1501);
    assert!(rows == want, "filter a >= 10000: keys 1000..=2500 in order");

    let gt0 = Predicate { column: ColId(1), op: CmpOp::Gt, value: Value::Int(0) };
    let frag = Fragment::Filter { predicates: vec![gt0], projection: vec![ColId(2), ColId(0)] };
    let rows = scan_checked(&layout, &frag, "filter a > 0");
    let want: Vec<Row> = (1..=N).map(|k| Row::new(vec![b(k), Value::Int(k)])).collect();
    assert_eq!(rows.len(), 2500);
    assert!(rows == want, "filter a > 0: every row, projected to [b, k] in that order");
}

#[test]
fn a_point_get_is_one_batch_of_one_row() {
    let layout = loaded();
    let frag = Fragment::Get { key: Value::Int(N), projection: vec![ColId(0), ColId(1)] };
    let stream = layout.scan(&frag).unwrap_or_else(|_| panic!("get: scan failed"));
    let batches: Vec<_> = stream.map(|b| b.unwrap_or_else(|_| panic!("get: a batch failed"))).collect();
    assert_eq!(batches.len(), 1, "one batch");
    assert!(batches[0].to_rows() == vec![Row::new(vec![Value::Int(N), Value::Int(N * 10)])]);
}
