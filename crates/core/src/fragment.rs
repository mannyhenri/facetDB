//! Fragments: the part of a query one layout answers. The spec is `docs/layout-contract.md`.

use std::cmp::Ordering;
use std::ops::Bound;

use crate::order::cmp_values;
use crate::row::Row;
use crate::schema::ColId;
use crate::value::Value;

/// A comparison of a cell with a value: `=`, `!=`, `<`, `<=`, `>`, `>=`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CmpOp {
    /// Whether the comparison holds when the cell is `ord` relative to the operand.
    pub fn holds(self, ord: Ordering) -> bool {
        match self {
            CmpOp::Eq => ord.is_eq(),
            CmpOp::Ne => ord.is_ne(),
            CmpOp::Lt => ord.is_lt(),
            CmpOp::Le => ord.is_le(),
            CmpOp::Gt => ord.is_gt(),
            CmpOp::Ge => ord.is_ge(),
        }
    }
}

/// One condition of a filter: the cell in `column` compared with `value`.
#[derive(Clone, Debug, PartialEq)]
pub struct Predicate {
    pub column: ColId,
    pub op: CmpOp,
    pub value: Value,
}

impl Predicate {
    /// Whether `row` passes, comparing with [`cmp_values`]. A `Null` cell or operand, or a column
    /// the row does not have, never passes, whatever the operator.
    pub fn holds(&self, row: &Row) -> bool {
        match row.values().get(self.column.index()) {
            None | Some(Value::Null) => false,
            Some(_) if self.value == Value::Null => false,
            Some(cell) => self.op.holds(cmp_values(cell, &self.value)),
        }
    }
}

/// An aggregate function over one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggFunc {
    Count,
    Sum,
    Min,
    Max,
}

/// The part of a query one layout answers. Row-returning kinds name the columns to return in
/// `projection`; a filter is a list of predicates that must all hold (empty: no filter).
#[derive(Clone, Debug, PartialEq)]
pub enum Fragment {
    /// The row with primary key `key`, if any.
    Get { key: Value, projection: Vec<ColId> },
    /// The rows whose primary key lies between the bounds, in key order.
    Range {
        lower: Bound<Value>,
        upper: Bound<Value>,
        projection: Vec<ColId>,
    },
    /// The rows passing every predicate, in key order.
    Filter {
        predicates: Vec<Predicate>,
        projection: Vec<ColId>,
    },
    /// `func` over `column` of the rows passing `filter`: one row per group, `[group value,
    /// result]`, or one row `[result]` without `group_by`.
    Aggregate {
        func: AggFunc,
        column: ColId,
        filter: Vec<Predicate>,
        group_by: Option<ColId>,
    },
    /// The `k` rows whose vector in `column` is nearest `query`, among the rows passing `filter`.
    Nearest {
        column: ColId,
        query: Vec<f32>,
        k: usize,
        filter: Vec<Predicate>,
        projection: Vec<ColId>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPS: [CmpOp; 6] = [
        CmpOp::Eq,
        CmpOp::Ne,
        CmpOp::Lt,
        CmpOp::Le,
        CmpOp::Gt,
        CmpOp::Ge,
    ];

    /// Every operator against every ordering of cell to operand, against an explicit table.
    #[test]
    fn every_comparison_holds_exactly_for_its_orderings() {
        use Ordering::{Equal, Greater, Less};
        for op in OPS {
            // Adding an operator breaks this match until the table covers it.
            let want: [bool; 3] = match op {
                CmpOp::Eq => [false, true, false],
                CmpOp::Ne => [true, false, true],
                CmpOp::Lt => [true, false, false],
                CmpOp::Le => [true, true, false],
                CmpOp::Gt => [false, false, true],
                CmpOp::Ge => [false, true, true],
            };
            for (ord, want) in [Less, Equal, Greater].into_iter().zip(want) {
                assert_eq!(op.holds(ord), want, "{op:?} on {ord:?}");
            }
        }
    }

    #[test]
    fn a_predicate_compares_its_column_with_cmp_values_and_never_holds_on_null() {
        let row = Row::new(vec![Value::Int(5), Value::Str("m".into()), Value::Null]);
        let p = |column: u32, op: CmpOp, value: Value| Predicate {
            column: ColId(column),
            op,
            value,
        };
        for op in OPS {
            let want = matches!(op, CmpOp::Eq | CmpOp::Le | CmpOp::Ge);
            assert_eq!(p(0, op, Value::Int(5)).holds(&row), want, "5 {op:?} 5");
            assert_eq!(
                p(1, op, Value::Str("m".into())).holds(&row),
                want,
                "\"m\" {op:?} \"m\""
            );
            assert!(
                !p(2, op, Value::Int(5)).holds(&row),
                "a Null cell never matches ({op:?})"
            );
            assert!(
                !p(0, op, Value::Null).holds(&row),
                "a Null operand never matches ({op:?})"
            );
            assert!(
                !p(9, op, Value::Int(5)).holds(&row),
                "a missing column never matches ({op:?})"
            );
        }
        assert!(p(0, CmpOp::Lt, Value::Int(6)).holds(&row));
        assert!(p(1, CmpOp::Gt, Value::Str("a".into())).holds(&row));
    }

    /// One fragment of every kind; adding a kind breaks the match until it is listed here.
    #[test]
    fn every_fragment_kind_carries_its_fields() {
        let filter = vec![Predicate {
            column: ColId(1),
            op: CmpOp::Ge,
            value: Value::Int(0),
        }];
        let all = [
            Fragment::Get {
                key: Value::Int(7),
                projection: vec![ColId(0)],
            },
            Fragment::Range {
                lower: Bound::Included(Value::Int(2)),
                upper: Bound::Excluded(Value::Int(6)),
                projection: vec![ColId(0), ColId(1)],
            },
            Fragment::Filter {
                predicates: filter.clone(),
                projection: vec![ColId(1)],
            },
            Fragment::Aggregate {
                func: AggFunc::Sum,
                column: ColId(1),
                filter: filter.clone(),
                group_by: Some(ColId(2)),
            },
            Fragment::Nearest {
                column: ColId(3),
                query: vec![0.5, 1.0],
                k: 4,
                filter,
                projection: vec![ColId(0)],
            },
        ];
        let mut seen = [false; 5];
        for frag in &all {
            let i = match frag {
                Fragment::Get { key, projection } => {
                    assert!(*key == Value::Int(7) && projection == &[ColId(0)]);
                    0
                }
                Fragment::Range {
                    lower,
                    upper,
                    projection,
                } => {
                    assert!(
                        *lower == Bound::Included(Value::Int(2))
                            && *upper == Bound::Excluded(Value::Int(6))
                    );
                    assert_eq!(projection, &[ColId(0), ColId(1)]);
                    1
                }
                Fragment::Filter {
                    predicates,
                    projection,
                } => {
                    assert!(predicates.len() == 1 && projection == &[ColId(1)]);
                    2
                }
                Fragment::Aggregate {
                    func,
                    column,
                    filter,
                    group_by,
                } => {
                    assert!(
                        *func == AggFunc::Sum
                            && *column == ColId(1)
                            && filter.len() == 1
                            && *group_by == Some(ColId(2))
                    );
                    3
                }
                Fragment::Nearest {
                    column,
                    query,
                    k,
                    filter,
                    projection,
                } => {
                    assert!(
                        *column == ColId(3)
                            && query == &[0.5, 1.0]
                            && *k == 4
                            && filter.len() == 1
                            && projection == &[ColId(0)]
                    );
                    4
                }
            };
            seen[i] = true;
            assert_eq!(frag.clone(), *frag);
        }
        assert_eq!(seen, [true; 5]);
        for func in [AggFunc::Count, AggFunc::Sum, AggFunc::Min, AggFunc::Max] {
            // Adding a function breaks this match until it is listed above.
            match func {
                AggFunc::Count | AggFunc::Sum | AggFunc::Min | AggFunc::Max => {}
            }
        }
    }
}
