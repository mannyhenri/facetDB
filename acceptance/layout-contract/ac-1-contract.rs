// AC-1: the layout contract compiles exactly as section 2 writes it.
// API this contract fixes:
// - facet_core::{Fragment, Stats}; Stats implements Default.
// - facet_core::{Predicate, CmpOp, AggFunc}: Predicate { column: ColId, op: CmpOp, value: Value },
//   CmpOp { Eq, Ne, Lt, Le, Gt, Ge }, AggFunc { Count, Sum, Min, Max }.
// - Fragment's five kinds: Get { key, projection }, Range { lower, upper, projection } (bounds are
//   std::ops::Bound<Value>), Filter { predicates, projection }, Aggregate { func, column, filter,
//   group_by }, Nearest { column, query, k, filter, projection }. A filter is a Vec<Predicate>
//   (all must hold; empty means no filter); projection is a Vec<ColId>; group_by is Option<ColId>.
// - facet_layouts::contract::{Layout, Bid, BatchStream, LayoutError, Result}, where Result<T> is
//   std::result::Result<T, LayoutError> and a BatchStream yields Result<ColumnBatch>.
// - Layout is object-safe, so layouts can be held as Box<dyn Layout>.
// The impl below spells the four methods as section 2 does; Bid is built with its four fields only.

use std::ops::Bound;

use facet_core::{AggFunc, ChangeBatch, CmpOp, ColId, ColumnBatch, Fragment, Lsn, Predicate, Stats, Value};
use facet_layouts::contract::{BatchStream, Bid, Layout, LayoutError, Result};

struct Fixed {
    watermark: Lsn,
}

impl Layout for Fixed {
    fn apply(&mut self, batch: &ChangeBatch) -> Result<Lsn> {
        self.watermark = batch.lsn;
        Ok(batch.lsn)
    }

    fn scan(&self, frag: &Fragment) -> Result<BatchStream> {
        let _ = frag;
        Ok(Box::new(std::iter::empty()))
    }

    fn bid(&self, frag: &Fragment, stats: &Stats) -> Option<Bid> {
        let _ = (frag, stats);
        Some(Bid { millis: 1.5, exact: true, recall: 1.0, ordered_by: Some(ColId(0)) })
    }

    fn watermark(&self) -> Lsn {
        self.watermark
    }
}

// The alias is exactly std's Result with LayoutError.
fn same_result(r: Result<Lsn>) -> std::result::Result<Lsn, LayoutError> {
    r
}

// A stream yields Result<ColumnBatch> and borrows the layout for at most its own lifetime.
fn stream<'a>(layout: &'a dyn Layout, frag: &Fragment) -> Box<dyn Iterator<Item = Result<ColumnBatch>> + 'a> {
    layout.scan(frag).unwrap_or_else(|_| panic!("scan failed"))
}

fn every_fragment_kind() -> Vec<Fragment> {
    let p = |column: u32, op: CmpOp, value: i64| Predicate { column: ColId(column), op, value: Value::Int(value) };
    vec![
        Fragment::Get { key: Value::Int(7), projection: vec![ColId(0), ColId(1)] },
        Fragment::Range {
            lower: Bound::Included(Value::Int(2)),
            upper: Bound::Excluded(Value::Int(6)),
            projection: vec![ColId(0)],
        },
        Fragment::Range { lower: Bound::Unbounded, upper: Bound::Unbounded, projection: vec![ColId(0)] },
        Fragment::Filter {
            predicates: vec![
                p(1, CmpOp::Eq, 1),
                p(1, CmpOp::Ne, 2),
                p(1, CmpOp::Lt, 3),
                p(1, CmpOp::Le, 4),
                p(1, CmpOp::Gt, 5),
                p(1, CmpOp::Ge, 6),
            ],
            projection: vec![ColId(0)],
        },
        Fragment::Aggregate { func: AggFunc::Count, column: ColId(1), filter: vec![], group_by: None },
        Fragment::Aggregate { func: AggFunc::Sum, column: ColId(1), filter: vec![p(1, CmpOp::Gt, 0)], group_by: Some(ColId(2)) },
        Fragment::Aggregate { func: AggFunc::Min, column: ColId(1), filter: vec![], group_by: None },
        Fragment::Aggregate { func: AggFunc::Max, column: ColId(1), filter: vec![], group_by: None },
        Fragment::Nearest {
            column: ColId(3),
            query: vec![0.5, -1.0],
            k: 5,
            filter: vec![p(1, CmpOp::Ge, 0)],
            projection: vec![ColId(0)],
        },
    ]
}

#[test]
fn the_contract_compiles_as_section_2_writes_it() {
    let mut layouts: Vec<Box<dyn Layout>> = vec![Box::new(Fixed { watermark: Lsn(0) })];
    let layout = &mut layouts[0];
    assert_eq!(layout.watermark(), Lsn(0));
    assert_eq!(same_result(layout.apply(&ChangeBatch::new(Lsn(4)))).ok(), Some(Lsn(4)));
    assert_eq!(layout.watermark(), Lsn(4));

    let stats = Stats::default();
    for frag in every_fragment_kind() {
        let bid = layout.bid(&frag, &stats).expect("Fixed bids on everything");
        let millis: f64 = bid.millis;
        let exact: bool = bid.exact;
        let recall: f32 = bid.recall;
        let ordered_by: Option<ColId> = bid.ordered_by;
        assert_eq!((millis, exact, recall, ordered_by), (1.5, true, 1.0, Some(ColId(0))));
        assert_eq!(stream(layout.as_ref(), &frag).count(), 0);
    }
}
