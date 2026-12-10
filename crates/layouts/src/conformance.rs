//! The conformance suite every layout in this crate runs (see `docs/layout-contract.md`). It replays
//! the same batches into a plain oracle and compares every fragment kind the layout claims, checks
//! every scan's batch sizes with `check_batch_sizes`, checks `apply`'s watermark rules, and checks
//! that the layout bids `None` for (and refuses to scan) every kind it does not claim.
//!
//! The oracle is kept apart from the layouts on purpose: rows in a `Vec` sorted by key, its own
//! predicate and aggregate code. Only `cmp_values`, the one total order, is shared.

use std::cmp::Ordering;
use std::ops::Bound;

use facet_core::invariants::check_batch_sizes;
use facet_core::{
    cmp_values, AggFunc, ChangeBatch, CmpOp, ColId, Column, DataType, Fragment, Lsn, Predicate,
    Row, Schema, Stats, Value,
};

use crate::contract::{BatchStream, Layout};

/// The fragment kinds a layout may claim to answer. Nearest neighbours has no oracle yet: the
/// vector layout feature adds it, and until then the suite only checks that it is refused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Get,
    Range,
    Filter,
    Aggregate,
}

fn kind(frag: &Fragment) -> Option<Kind> {
    match frag {
        Fragment::Get { .. } => Some(Kind::Get),
        Fragment::Range { .. } => Some(Kind::Range),
        Fragment::Filter { .. } => Some(Kind::Filter),
        Fragment::Aggregate { .. } => Some(Kind::Aggregate),
        Fragment::Nearest { .. } => None,
    }
}

/// The suite's table: t(k Int key, a Int, b Str nullable).
pub(crate) fn schema() -> Schema {
    Schema::new(
        vec![
            Column::new("k", DataType::Int, false),
            Column::new("a", DataType::Int, false),
            Column::new("b", DataType::Str, true),
        ],
        ColId(0),
    )
    .expect("the suite's schema is valid")
}

/// A row of the suite's table.
pub(crate) fn row(k: i64, a: i64, b: Option<&str>) -> Row {
    Row::new(vec![
        Value::Int(k),
        Value::Int(a),
        b.map_or(Value::Null, |s| Value::Str(s.to_string())),
    ])
}

/// A plain replay of applied batches: rows sorted by primary key.
pub(crate) struct Oracle {
    schema: Schema,
    rows: Vec<Row>,
}

impl Oracle {
    pub(crate) fn new(schema: Schema) -> Oracle {
        Oracle {
            schema,
            rows: Vec::new(),
        }
    }

    fn key<'a>(&self, row: &'a Row) -> &'a Value {
        &row.values()[self.schema.primary_key().index()]
    }

    fn find(&self, key: &Value) -> std::result::Result<usize, usize> {
        self.rows.binary_search_by(|r| cmp_values(self.key(r), key))
    }

    /// Applies inserts and updates (each the full row), then deletes.
    pub(crate) fn apply(&mut self, batch: &ChangeBatch) {
        for row in batch.inserts.iter().chain(&batch.updates) {
            match self.find(&row.values()[self.schema.primary_key().index()]) {
                Ok(i) => self.rows[i] = row.clone(),
                Err(i) => self.rows.insert(i, row.clone()),
            }
        }
        for key in &batch.deletes {
            if let Ok(i) = self.find(key) {
                self.rows.remove(i);
            }
        }
    }

    /// The answer to `frag`, or `None` for a kind the oracle cannot answer (nearest neighbours).
    /// Aggregate groups come back sorted by group value.
    pub(crate) fn answer(&self, frag: &Fragment) -> Option<Vec<Row>> {
        let project = |row: &Row, cols: &[ColId]| {
            Row::new(
                cols.iter()
                    .map(|c| row.values()[c.index()].clone())
                    .collect(),
            )
        };
        Some(match frag {
            Fragment::Get { key, projection } => self
                .find(key)
                .ok()
                .map(|i| project(&self.rows[i], projection))
                .into_iter()
                .collect(),
            Fragment::Range {
                lower,
                upper,
                projection,
            } => self
                .rows
                .iter()
                .filter(|r| above(self.key(r), lower) && below(self.key(r), upper))
                .map(|r| project(r, projection))
                .collect(),
            Fragment::Filter {
                predicates,
                projection,
            } => self
                .rows
                .iter()
                .filter(|r| passes(r, predicates))
                .map(|r| project(r, projection))
                .collect(),
            Fragment::Aggregate {
                func,
                column,
                filter,
                group_by,
            } => self.aggregate(*func, *column, filter, *group_by),
            Fragment::Nearest { .. } => return None,
        })
    }

    fn aggregate(
        &self,
        func: AggFunc,
        column: ColId,
        filter: &[Predicate],
        group_by: Option<ColId>,
    ) -> Vec<Row> {
        let mut groups: Vec<(Value, Vec<&Value>)> = Vec::new();
        if group_by.is_none() {
            groups.push((Value::Null, Vec::new()));
        }
        for row in self.rows.iter().filter(|r| passes(r, filter)) {
            let at = match group_by {
                None => 0,
                Some(g) => {
                    let value = &row.values()[g.index()];
                    match groups
                        .iter()
                        .position(|(v, _)| cmp_values(v, value) == Ordering::Equal)
                    {
                        Some(i) => i,
                        None => {
                            groups.push((value.clone(), Vec::new()));
                            groups.len() - 1
                        }
                    }
                }
            };
            groups[at].1.push(&row.values()[column.index()]);
        }
        groups.sort_by(|x, y| cmp_values(&x.0, &y.0));
        groups
            .into_iter()
            .map(|(group, values)| {
                let present: Vec<&Value> = values
                    .into_iter()
                    .filter(|v| !matches!(v, Value::Null))
                    .collect();
                let result = match func {
                    AggFunc::Count => Value::Int(present.len() as i64),
                    AggFunc::Sum => sum(&present),
                    AggFunc::Min => present
                        .iter()
                        .min_by(|x, y| cmp_values(x, y))
                        .map_or(Value::Null, |v| (*v).clone()),
                    AggFunc::Max => present
                        .iter()
                        .max_by(|x, y| cmp_values(x, y))
                        .map_or(Value::Null, |v| (*v).clone()),
                };
                match group_by {
                    Some(_) => Row::new(vec![group, result]),
                    None => Row::new(vec![result]),
                }
            })
            .collect()
    }
}

fn sum(values: &[&Value]) -> Value {
    let mut total: Option<Value> = None;
    for v in values {
        total = Some(match (total, v) {
            (None, v) => (*v).clone(),
            (Some(Value::Int(t)), Value::Int(x)) => {
                Value::Int(t.checked_add(*x).expect("the suite's sums fit in i64"))
            }
            (Some(Value::Float(t)), Value::Float(x)) => Value::Float(t + x),
            (Some(t), v) => panic!("sum over mixed values {t:?} and {v:?}"),
        });
    }
    total.unwrap_or(Value::Null)
}

fn above(key: &Value, lower: &Bound<Value>) -> bool {
    match lower {
        Bound::Included(l) => cmp_values(key, l) != Ordering::Less,
        Bound::Excluded(l) => cmp_values(key, l) == Ordering::Greater,
        Bound::Unbounded => true,
    }
}

fn below(key: &Value, upper: &Bound<Value>) -> bool {
    match upper {
        Bound::Included(u) => cmp_values(key, u) != Ordering::Greater,
        Bound::Excluded(u) => cmp_values(key, u) == Ordering::Less,
        Bound::Unbounded => true,
    }
}

/// Every predicate holds; a Null cell or operand never matches (as in SQL).
fn passes(row: &Row, predicates: &[Predicate]) -> bool {
    predicates.iter().all(|p| {
        let cell = &row.values()[p.column.index()];
        if matches!(cell, Value::Null) || matches!(p.value, Value::Null) {
            return false;
        }
        let o = cmp_values(cell, &p.value);
        match p.op {
            CmpOp::Eq => o == Ordering::Equal,
            CmpOp::Ne => o != Ordering::Equal,
            CmpOp::Lt => o == Ordering::Less,
            CmpOp::Le => o != Ordering::Greater,
            CmpOp::Gt => o == Ordering::Greater,
            CmpOp::Ge => o != Ordering::Less,
        }
    })
}

fn cmp_rows(x: &Row, y: &Row) -> Ordering {
    x.values()
        .iter()
        .zip(y.values())
        .map(|(a, b)| cmp_values(a, b))
        .find(|o| o.is_ne())
        .unwrap_or_else(|| x.values().len().cmp(&y.values().len()))
}

/// Checks one scan: every batch arrives, the batch sizes pass `check_batch_sizes` (at least
/// `BATCH_ROWS` rows while that many remain, none empty), and the rows equal `want`, in order
/// unless `unordered`.
pub(crate) fn check_stream(
    stream: BatchStream,
    want: &[Row],
    unordered: bool,
) -> std::result::Result<(), String> {
    let mut sizes = Vec::new();
    let mut rows = Vec::new();
    for (i, batch) in stream.enumerate() {
        let batch = batch.map_err(|e| format!("batch {i} failed: {e}"))?;
        let batch_rows = batch.to_rows();
        sizes.push(batch_rows.len());
        rows.extend(batch_rows);
    }
    check_batch_sizes(&sizes, rows.len()).map_err(|v| format!("batch sizes {sizes:?}: {v}"))?;
    if rows.len() != want.len() {
        return Err(format!("{} rows, oracle {}", rows.len(), want.len()));
    }
    let mut want = want.to_vec();
    if unordered {
        rows.sort_by(cmp_rows);
        want.sort_by(cmp_rows);
    }
    match rows.iter().zip(&want).position(|(r, w)| r != w) {
        Some(i) => Err(format!(
            "rows differ at {i}: got {:?}, oracle {:?}",
            rows[i], want[i]
        )),
        None => Ok(()),
    }
}

/// One fragment of every kind over the suite's table, including nearest neighbours.
fn one_of_each() -> Vec<(&'static str, Fragment)> {
    vec![
        (
            "point get",
            Fragment::Get {
                key: Value::Int(1),
                projection: vec![ColId(0)],
            },
        ),
        (
            "key range",
            Fragment::Range {
                lower: Bound::Unbounded,
                upper: Bound::Unbounded,
                projection: vec![ColId(0), ColId(1), ColId(2)],
            },
        ),
        (
            "filter",
            Fragment::Filter {
                predicates: vec![],
                projection: vec![ColId(0)],
            },
        ),
        (
            "aggregate",
            Fragment::Aggregate {
                func: AggFunc::Count,
                column: ColId(1),
                filter: vec![],
                group_by: None,
            },
        ),
        (
            "nearest neighbours",
            Fragment::Nearest {
                column: ColId(1),
                query: vec![0.0],
                k: 1,
                filter: vec![],
                projection: vec![ColId(0)],
            },
        ),
    ]
}

/// Checks `frag` on `layout` against `oracle`: answered like the oracle if its kind is claimed,
/// otherwise no bid and a failed scan.
fn check_fragment(
    layout: &dyn Layout,
    oracle: &Oracle,
    kinds: &[Kind],
    what: &str,
    frag: &Fragment,
) -> std::result::Result<(), String> {
    match kind(frag).filter(|k| kinds.contains(k)) {
        Some(k) => {
            let want = oracle
                .answer(frag)
                .expect("the oracle answers every claimable kind");
            let stream = layout
                .scan(frag)
                .map_err(|e| format!("{what}: scan failed: {e}"))?;
            check_stream(stream, &want, k == Kind::Aggregate)
                .map_err(|e| format!("{what}: {e}"))?;
            if layout.bid(frag, &Stats::default()).is_none() {
                return Err(format!("{what}: no bid for a claimed kind"));
            }
            Ok(())
        }
        None => {
            if layout.bid(frag, &Stats::default()).is_some() {
                return Err(format!(
                    "{what}: bid must be None for a kind the layout does not answer"
                ));
            }
            if layout.scan(frag).is_ok() {
                return Err(format!(
                    "{what}: scan must fail for a kind the layout does not answer"
                ));
            }
            Ok(())
        }
    }
}

/// The watermark rules: start at Lsn(0); apply returns the batch's LSN and moves there; a batch at
/// or below the watermark is refused and changes nothing; LSNs may skip values.
fn check_watermark(
    make: &dyn Fn(Schema) -> Box<dyn Layout>,
    kinds: &[Kind],
) -> std::result::Result<(), String> {
    let mut layout = make(schema());
    let mut oracle = Oracle::new(schema());
    if layout.watermark() != Lsn(0) {
        return Err(format!(
            "a new layout starts at {:?}, not Lsn(0)",
            layout.watermark()
        ));
    }
    let mut first = ChangeBatch::new(Lsn(3));
    first.inserts = vec![row(1, 10, None), row(2, 20, Some("x"))];
    let mut same = ChangeBatch::new(Lsn(3));
    same.inserts = vec![row(9, 90, None)];
    let mut older = ChangeBatch::new(Lsn(2));
    older.deletes = vec![Value::Int(1)];
    let mut later = ChangeBatch::new(Lsn(7));
    later.updates = vec![row(2, 22, None)];

    let steps = [
        ("apply(Lsn(3))", &first, true),
        ("apply(Lsn(3)) again", &same, false),
        ("apply(Lsn(2))", &older, false),
        ("apply(Lsn(7))", &later, true),
    ];
    for (what, batch, accepted) in steps {
        let before = layout.watermark();
        match (layout.apply(batch), accepted) {
            (Ok(lsn), true) if lsn == batch.lsn => oracle.apply(batch),
            (Ok(lsn), true) => return Err(format!("{what} returned {lsn:?}, not {:?}", batch.lsn)),
            (Err(e), true) => return Err(format!("{what} was refused: {e}")),
            (Ok(_), false) => return Err(format!("{what} was accepted at watermark {before:?}")),
            (Err(_), false) => {}
        }
        let want = if accepted { batch.lsn } else { before };
        if layout.watermark() != want {
            return Err(format!(
                "watermark {:?} after {what}, expected {want:?}",
                layout.watermark()
            ));
        }
        for (name, frag) in one_of_each() {
            check_fragment(
                layout.as_ref(),
                &oracle,
                kinds,
                &format!("{name} after {what}"),
                &frag,
            )?;
        }
    }
    Ok(())
}

/// Runs the whole suite on layouts built by `make`: the watermark rules, then `batches` applied in
/// order with every fragment of `fragments` (and one of each kind) checked after each batch.
pub(crate) fn run(
    make: &dyn Fn(Schema) -> Box<dyn Layout>,
    kinds: &[Kind],
    batches: &[ChangeBatch],
    fragments: &[Fragment],
) -> std::result::Result<(), String> {
    check_watermark(make, kinds)?;
    let mut layout = make(schema());
    let mut oracle = Oracle::new(schema());
    for batch in batches {
        match layout.apply(batch) {
            Ok(lsn) if lsn == batch.lsn => oracle.apply(batch),
            other => return Err(format!("apply({:?}) gave {other:?}", batch.lsn)),
        }
        let at = |what: &str| format!("{what} at {:?}", batch.lsn);
        for (name, frag) in one_of_each() {
            check_fragment(layout.as_ref(), &oracle, kinds, &at(name), &frag)?;
        }
        for (i, frag) in fragments.iter().enumerate() {
            check_fragment(
                layout.as_ref(),
                &oracle,
                kinds,
                &at(&format!("fragment {i} {frag:?}")),
                frag,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use facet_core::ColumnBatch;

    use super::*;
    use crate::contract::{Bid, LayoutError, Result};

    fn keys(range: std::ops::RangeInclusive<i64>) -> Vec<Row> {
        range.map(|k| row(k, k * 10, None)).collect()
    }

    fn stream_of(sizes: &[usize], rows: &[Row]) -> BatchStream<'static> {
        let schema = schema();
        let mut batches = Vec::new();
        let mut at = 0;
        for &n in sizes {
            batches.push(Ok(
                ColumnBatch::from_rows(&schema, &rows[at..at + n]).unwrap()
            ));
            at += n;
        }
        Box::new(batches.into_iter())
    }

    /// The 1,024-row batch invariant, through `check_stream` on hand-built streams.
    #[test]
    fn a_stream_passes_only_with_full_batches_and_the_oracles_rows() {
        let rows = keys(1..=2500);
        assert_eq!(
            check_stream(stream_of(&[1024, 1024, 452], &rows), &rows, false),
            Ok(())
        );
        assert_eq!(
            check_stream(stream_of(&[2500], &rows), &rows, false),
            Ok(())
        );
        let small = keys(1..=10);
        assert_eq!(
            check_stream(stream_of(&[10], &small), &small, false),
            Ok(())
        );
        assert_eq!(check_stream(stream_of(&[], &[]), &[], false), Ok(()));

        let too_small =
            check_stream(stream_of(&[1000, 1024, 476], &rows), &rows, false).unwrap_err();
        assert!(too_small.contains("batch 0 has 1000 rows"), "{too_small}");
        let one_by_one = check_stream(stream_of(&vec![1; 2500], &rows), &rows, false).unwrap_err();
        assert!(one_by_one.contains("batch 0 has 1 rows"), "{one_by_one}");
        let short_not_final =
            check_stream(stream_of(&[1024, 1024, 451, 1], &rows), &rows, false).unwrap_err();
        assert!(short_not_final.contains("batch 2"), "{short_not_final}");
        let empty =
            check_stream(stream_of(&[1024, 0, 1024, 452], &rows), &rows, false).unwrap_err();
        assert!(empty.contains("batch 1 is empty"), "{empty}");

        let mut other = rows.clone();
        other[2000] = row(2001, 0, None);
        let wrong = check_stream(stream_of(&[1024, 1024, 452], &other), &rows, false).unwrap_err();
        assert!(wrong.contains("rows differ"), "{wrong}");
        let missing = check_stream(stream_of(&[1024, 1024, 451], &rows), &rows, false).unwrap_err();
        assert!(missing.contains("2499 rows, oracle 2500"), "{missing}");

        let failing: BatchStream<'static> =
            Box::new(std::iter::once(Err(LayoutError::Unsupported)));
        assert!(check_stream(failing, &rows, false)
            .unwrap_err()
            .contains("batch 0 failed"));
    }

    #[test]
    fn unordered_streams_match_in_any_order_but_not_with_other_rows() {
        let want = vec![row(1, 10, None), row(2, 20, Some("x"))];
        let reversed = vec![want[1].clone(), want[0].clone()];
        assert_eq!(
            check_stream(stream_of(&[2], &reversed), &want, true),
            Ok(())
        );
        assert!(check_stream(stream_of(&[2], &reversed), &want, false).is_err());
        let other = vec![row(1, 10, None), row(2, 20, None)];
        assert!(check_stream(stream_of(&[2], &other), &want, true).is_err());
    }

    /// The oracle answers the scope's fixed case (sum 780; see the locked AC-5) and the edges.
    #[test]
    fn the_oracle_answers_the_fixed_case() {
        let mut oracle = Oracle::new(schema());
        let mut first = ChangeBatch::new(Lsn(1));
        first.inserts = (1..=10)
            .map(|k| row(k, k * 10, (k % 2 == 0).then_some("x")))
            .collect();
        oracle.apply(&first);
        let mut second = ChangeBatch::new(Lsn(2));
        second.updates = vec![row(3, 300, None)];
        second.deletes = vec![Value::Int(4)];
        oracle.apply(&second);

        let int = |v: i64| Row::new(vec![Value::Int(v)]);
        let k = vec![ColId(0)];
        let p = |op: CmpOp, v: i64| Predicate {
            column: ColId(1),
            op,
            value: Value::Int(v),
        };
        let agg = |func: AggFunc, column: u32, filter: Vec<Predicate>, group_by: Option<u32>| {
            Fragment::Aggregate {
                func,
                column: ColId(column),
                filter,
                group_by: group_by.map(ColId),
            }
        };
        let cases: Vec<(Fragment, Vec<Row>)> = vec![
            (
                Fragment::Get {
                    key: Value::Int(3),
                    projection: vec![ColId(0), ColId(1)],
                },
                vec![Row::new(vec![Value::Int(3), Value::Int(300)])],
            ),
            (
                Fragment::Get {
                    key: Value::Int(4),
                    projection: k.clone(),
                },
                vec![],
            ),
            (
                Fragment::Range {
                    lower: Bound::Included(Value::Int(2)),
                    upper: Bound::Excluded(Value::Int(6)),
                    projection: k.clone(),
                },
                vec![int(2), int(3), int(5)],
            ),
            (
                Fragment::Range {
                    lower: Bound::Excluded(Value::Int(8)),
                    upper: Bound::Unbounded,
                    projection: k.clone(),
                },
                vec![int(9), int(10)],
            ),
            (
                Fragment::Range {
                    lower: Bound::Included(Value::Int(6)),
                    upper: Bound::Included(Value::Int(2)),
                    projection: k.clone(),
                },
                vec![],
            ),
            (
                Fragment::Filter {
                    predicates: vec![p(CmpOp::Ge, 50), p(CmpOp::Ne, 80)],
                    projection: k.clone(),
                },
                vec![int(3), int(5), int(6), int(7), int(9), int(10)],
            ),
            (
                Fragment::Filter {
                    predicates: vec![Predicate {
                        column: ColId(2),
                        op: CmpOp::Ne,
                        value: Value::Str("x".into()),
                    }],
                    projection: k.clone(),
                },
                vec![],
            ),
            (agg(AggFunc::Count, 2, vec![], None), vec![int(4)]),
            (agg(AggFunc::Count, 1, vec![], None), vec![int(9)]),
            (agg(AggFunc::Sum, 1, vec![], None), vec![int(780)]),
            (agg(AggFunc::Min, 1, vec![], None), vec![int(10)]),
            (agg(AggFunc::Max, 1, vec![], None), vec![int(300)]),
            (
                agg(AggFunc::Count, 1, vec![p(CmpOp::Lt, 0)], None),
                vec![int(0)],
            ),
            (
                agg(AggFunc::Sum, 1, vec![p(CmpOp::Lt, 0)], None),
                vec![Row::new(vec![Value::Null])],
            ),
            (
                agg(AggFunc::Max, 1, vec![p(CmpOp::Lt, 0)], None),
                vec![Row::new(vec![Value::Null])],
            ),
            (
                agg(AggFunc::Count, 1, vec![p(CmpOp::Lt, 0)], Some(2)),
                vec![],
            ),
            (
                agg(AggFunc::Count, 1, vec![], Some(2)),
                vec![
                    Row::new(vec![Value::Str("x".into()), Value::Int(4)]),
                    Row::new(vec![Value::Null, Value::Int(5)]),
                ],
            ),
        ];
        for (frag, want) in cases {
            assert!(
                oracle.answer(&frag) == Some(want.clone()),
                "{frag:?}: got {:?}, want {want:?}",
                oracle.answer(&frag)
            );
        }
        let nearest = Fragment::Nearest {
            column: ColId(1),
            query: vec![0.0],
            k: 1,
            filter: vec![],
            projection: k,
        };
        assert_eq!(
            oracle.answer(&nearest),
            None,
            "the oracle has no nearest-neighbour answer yet"
        );
    }

    /// Doubles for the watermark rules: each one breaks one rule.
    #[derive(Clone, Copy, PartialEq)]
    enum Rule {
        Correct,
        AcceptsEqual,
        MovesWhenRefusing,
        DoesNotMove,
        StartsAtOne,
        BidsOnNearest,
    }

    struct Double {
        rule: Rule,
        watermark: Lsn,
    }

    #[allow(mismatched_lifetime_syntaxes)]
    impl Layout for Double {
        fn apply(&mut self, batch: &ChangeBatch) -> Result<Lsn> {
            let stale = match self.rule {
                Rule::AcceptsEqual => batch.lsn < self.watermark,
                _ => batch.lsn <= self.watermark,
            };
            if stale {
                if self.rule == Rule::MovesWhenRefusing {
                    self.watermark = batch.lsn;
                }
                return Err(LayoutError::Stale {
                    watermark: self.watermark,
                    batch: batch.lsn,
                });
            }
            if self.rule != Rule::DoesNotMove {
                self.watermark = batch.lsn;
            }
            Ok(batch.lsn)
        }

        fn scan(&self, _frag: &Fragment) -> Result<BatchStream> {
            Err(LayoutError::Unsupported)
        }

        fn bid(&self, frag: &Fragment, _stats: &Stats) -> Option<Bid> {
            (self.rule == Rule::BidsOnNearest && matches!(frag, Fragment::Nearest { .. }))
                .then_some(Bid {
                    millis: 1.0,
                    exact: true,
                    recall: 1.0,
                    ordered_by: None,
                })
        }

        fn watermark(&self) -> Lsn {
            if self.rule == Rule::StartsAtOne {
                Lsn(self.watermark.0.max(1))
            } else {
                self.watermark
            }
        }
    }

    #[test]
    fn the_suite_catches_every_broken_watermark_rule() {
        for (rule, want) in [
            (Rule::Correct, None),
            (Rule::AcceptsEqual, Some("apply(Lsn(3)) again")),
            (Rule::MovesWhenRefusing, Some("watermark")),
            (Rule::DoesNotMove, Some("watermark")),
            (Rule::StartsAtOne, Some("starts at")),
            (Rule::BidsOnNearest, Some("nearest")),
        ] {
            let make = move |_| -> Box<dyn Layout> {
                Box::new(Double {
                    rule,
                    watermark: Lsn(0),
                })
            };
            let got = run(&make, &[], &[], &[]);
            match want {
                None => assert_eq!(got, Ok(())),
                Some(text) => {
                    let e = got.expect_err("a broken rule must fail the suite");
                    assert!(e.contains(text), "{e}");
                }
            }
        }
    }
}
