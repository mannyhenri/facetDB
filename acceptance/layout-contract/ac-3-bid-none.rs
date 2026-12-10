// AC-3: a layout that cannot answer a fragment returns None from bid, and its scan of that fragment
// is an error. The reference layout does not answer nearest neighbours.
// API this contract fixes: as in ac-1-contract.rs and ac-2-batches.rs.
// Table p(k Int key, a Int, e Vector dim 2) with keys 1..=10 (a = k * 10, e = [k, -k]) at Lsn(1):
// - bid(Nearest on e, k = 5, Stats::default()) → None, and on a (an Int column) → None; scan of each
//   → Err(LayoutError);
// - bid(Get k = 7) → Some(Bid { exact: true, recall: 1.0, ordered_by: Some(ColId(0)) }) with a finite
//   millis > 0; bid of a key range, a filter and an aggregate → Some, exact, recall 1.0.

use std::ops::Bound;

use facet_core::{AggFunc, ChangeBatch, CmpOp, ColId, Column, DataType, Fragment, Lsn, Predicate, Row, Schema, Stats, Value};
use facet_layouts::contract::{Layout, LayoutError};
use facet_layouts::reference::ReferenceLayout;

fn loaded() -> ReferenceLayout {
    let schema = Schema::new(
        vec![
            Column::new("k", DataType::Int, false),
            Column::new("a", DataType::Int, false),
            Column::new("e", DataType::Vector { dim: 2 }, false),
        ],
        ColId(0),
    )
    .unwrap();
    let mut layout = ReferenceLayout::new(schema);
    let mut batch = ChangeBatch::new(Lsn(1));
    batch.inserts = (1..=10)
        .map(|k| Row::new(vec![Value::Int(k), Value::Int(k * 10), Value::Vector(vec![k as f32, -k as f32])]))
        .collect();
    assert_eq!(layout.apply(&batch).ok(), Some(Lsn(1)));
    layout
}

fn nearest(column: u32) -> Fragment {
    Fragment::Nearest { column: ColId(column), query: vec![1.0, -1.0], k: 5, filter: vec![], projection: vec![ColId(0)] }
}

#[test]
fn nearest_neighbours_get_no_bid_and_a_scan_error() {
    let layout = loaded();
    let stats = Stats::default();
    for column in [2, 1] {
        let frag = nearest(column);
        assert!(layout.bid(&frag, &stats).is_none(), "bid(nearest on column {column}) must be None");
        let scanned: Result<_, LayoutError> = layout.scan(&frag).map(|s| s.count());
        assert!(scanned.is_err(), "scan(nearest on column {column}) must be an error");
    }
}

#[test]
fn answerable_fragments_get_an_exact_bid() {
    let layout = loaded();
    let stats = Stats::default();
    let bid = layout
        .bid(&Fragment::Get { key: Value::Int(7), projection: vec![ColId(0), ColId(1)] }, &stats)
        .expect("bid(get k = 7) must be Some");
    assert!(bid.exact, "get: exact");
    assert_eq!(bid.recall, 1.0, "get: recall 1.0");
    assert_eq!(bid.ordered_by, Some(ColId(0)), "get: ordered by the primary key");
    assert!(bid.millis.is_finite() && bid.millis > 0.0, "get: millis > 0, got {}", bid.millis);

    let ge50 = || Predicate { column: ColId(1), op: CmpOp::Ge, value: Value::Int(50) };
    let others = [
        ("range", Fragment::Range { lower: Bound::Included(Value::Int(2)), upper: Bound::Unbounded, projection: vec![ColId(0)] }),
        ("filter", Fragment::Filter { predicates: vec![ge50()], projection: vec![ColId(0)] }),
        ("aggregate", Fragment::Aggregate { func: AggFunc::Sum, column: ColId(1), filter: vec![ge50()], group_by: None }),
    ];
    for (what, frag) in &others {
        let bid = layout.bid(frag, &stats).unwrap_or_else(|| panic!("bid({what}) must be Some"));
        assert!(bid.exact && bid.recall == 1.0, "{what}: exact with recall 1.0");
        assert!(bid.millis.is_finite() && bid.millis > 0.0, "{what}: millis > 0, got {}", bid.millis);
    }
}
