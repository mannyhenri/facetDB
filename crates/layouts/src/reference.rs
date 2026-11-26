//! The reference layout: the simplest correct implementation of the layout contract, rows in a
//! sorted map keyed by primary key. It is the yardstick for the conformance suite, not a fast
//! layout. One instance holds one table.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::Bound;

use facet_core::{
    cmp_values, AggFunc, ChangeBatch, ColId, Column, ColumnBatch, DataType, Fragment, Lsn,
    Predicate, Row, Schema, Stats, Value, BATCH_ROWS,
};

use crate::contract::{BatchStream, Bid, Layout, LayoutError, Result};

/// A primary key ordered by [`cmp_values`], so it can key a `BTreeMap` (`Value` has no `Ord`).
struct Key(Value);

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Key {}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        cmp_values(&self.0, &other.0)
    }
}

/// Predicted milliseconds per row read: a fixed estimate until cost calibration exists.
const MILLIS_PER_ROW: f64 = 0.0001;

/// Whether `lower..upper` holds no key at all (a `BTreeMap` range would panic on it).
fn empty_range(lower: &Bound<Value>, upper: &Bound<Value>) -> bool {
    let (Bound::Included(l) | Bound::Excluded(l), Bound::Included(u) | Bound::Excluded(u)) =
        (lower, upper)
    else {
        return false;
    };
    match cmp_values(l, u) {
        Ordering::Greater => true,
        Ordering::Equal => {
            matches!(lower, Bound::Excluded(_)) || matches!(upper, Bound::Excluded(_))
        }
        Ordering::Less => false,
    }
}

/// The sum of non-null Int or Float values: Null when there are none, `None` on i64 overflow.
fn sum(values: &[&Value]) -> Option<Value> {
    let mut total = Value::Null;
    for v in values {
        total = match (total, v) {
            (Value::Null, v) => (*v).clone(),
            (Value::Int(t), Value::Int(x)) => Value::Int(t.checked_add(*x)?),
            (Value::Float(t), Value::Float(x)) => Value::Float(t + x),
            (t, _) => unreachable!("a column holds one type, got {t:?}"),
        };
    }
    Some(total)
}

/// Rows of one table in a sorted map keyed by primary key, with the LSN they were applied up to.
pub struct ReferenceLayout {
    schema: Schema,
    rows: BTreeMap<Key, Row>,
    watermark: Lsn,
}

impl ReferenceLayout {
    /// An empty layout of `schema`, at watermark `Lsn(0)`.
    pub fn new(schema: Schema) -> ReferenceLayout {
        ReferenceLayout {
            schema,
            rows: BTreeMap::new(),
            watermark: Lsn(0),
        }
    }

    fn key(&self, row: &Row) -> Key {
        Key(row.values()[self.schema.primary_key().index()].clone())
    }

    /// A refusal for a fragment this layout cannot answer: nearest neighbours, a sum over a
    /// column that is not numeric, or any column the table does not have.
    fn check(&self, frag: &Fragment) -> Result<()> {
        let width = self.schema.columns().len();
        let known = |c: &ColId| {
            if c.index() < width {
                Ok(())
            } else {
                Err(LayoutError::BadColumn(*c))
            }
        };
        let filtered = |preds: &[Predicate]| preds.iter().try_for_each(|p| known(&p.column));
        match frag {
            Fragment::Get { projection, .. } | Fragment::Range { projection, .. } => {
                projection.iter().try_for_each(known)
            }
            Fragment::Filter {
                predicates,
                projection,
            } => {
                filtered(predicates)?;
                projection.iter().try_for_each(known)
            }
            Fragment::Aggregate {
                func,
                column,
                filter,
                group_by,
            } => {
                known(column)?;
                group_by.iter().try_for_each(known)?;
                filtered(filter)?;
                let numeric = matches!(
                    self.schema.columns()[column.index()].data_type,
                    DataType::Int | DataType::Float
                );
                if *func == AggFunc::Sum && !numeric {
                    return Err(LayoutError::Unsupported);
                }
                Ok(())
            }
            Fragment::Nearest { .. } => Err(LayoutError::Unsupported),
        }
    }

    fn project(&self, projection: &[ColId]) -> Vec<Column> {
        projection
            .iter()
            .map(|c| self.schema.columns()[c.index()].clone())
            .collect()
    }

    /// The answer's columns and rows, in key order (aggregate groups in value order).
    fn answer(&self, frag: &Fragment) -> Result<(Vec<Column>, Vec<Row>)> {
        self.check(frag)?;
        let pick = |row: &Row, projection: &[ColId]| {
            Row::new(
                projection
                    .iter()
                    .map(|c| row.values()[c.index()].clone())
                    .collect(),
            )
        };
        Ok(match frag {
            Fragment::Get { key, projection } => {
                let found = self.rows.get(&Key(key.clone()));
                (
                    self.project(projection),
                    found.map(|r| pick(r, projection)).into_iter().collect(),
                )
            }
            Fragment::Range {
                lower,
                upper,
                projection,
            } => {
                let rows = if empty_range(lower, upper) {
                    Vec::new()
                } else {
                    let bounds = (
                        lower.as_ref().map(|v| Key(v.clone())),
                        upper.as_ref().map(|v| Key(v.clone())),
                    );
                    self.rows
                        .range(bounds)
                        .map(|(_, r)| pick(r, projection))
                        .collect()
                };
                (self.project(projection), rows)
            }
            Fragment::Filter {
                predicates,
                projection,
            } => {
                let rows = self
                    .rows
                    .values()
                    .filter(|r| predicates.iter().all(|p| p.holds(r)))
                    .map(|r| pick(r, projection))
                    .collect();
                (self.project(projection), rows)
            }
            Fragment::Aggregate {
                func,
                column,
                filter,
                group_by,
            } => self.aggregate(*func, *column, filter, *group_by)?,
            Fragment::Nearest { .. } => unreachable!("check refuses nearest neighbours"),
        })
    }

    fn aggregate(
        &self,
        func: AggFunc,
        column: ColId,
        filter: &[Predicate],
        group_by: Option<ColId>,
    ) -> Result<(Vec<Column>, Vec<Row>)> {
        let input = &self.schema.columns()[column.index()];
        let mut groups: BTreeMap<Key, Vec<&Value>> = BTreeMap::new();
        if group_by.is_none() {
            groups.insert(Key(Value::Null), Vec::new());
        }
        for row in self
            .rows
            .values()
            .filter(|r| filter.iter().all(|p| p.holds(r)))
        {
            let group = group_by.map_or(Value::Null, |g| row.values()[g.index()].clone());
            let value = &row.values()[column.index()];
            let values = groups.entry(Key(group)).or_default();
            if !matches!(value, Value::Null) {
                values.push(value);
            }
        }
        let mut rows = Vec::with_capacity(groups.len());
        for (Key(group), values) in groups {
            let result = match func {
                AggFunc::Count => Value::Int(values.len() as i64),
                AggFunc::Sum => sum(&values).ok_or(LayoutError::Overflow(column))?,
                AggFunc::Min => values
                    .iter()
                    .min_by(|x, y| cmp_values(x, y))
                    .map_or(Value::Null, |v| (*v).clone()),
                AggFunc::Max => values
                    .iter()
                    .max_by(|x, y| cmp_values(x, y))
                    .map_or(Value::Null, |v| (*v).clone()),
            };
            rows.push(match group_by {
                Some(_) => Row::new(vec![group, result]),
                None => Row::new(vec![result]),
            });
        }
        let result = match func {
            AggFunc::Count => Column::new("count", DataType::Int, false),
            _ => Column::new(input.name.clone(), input.data_type, true),
        };
        let mut columns = Vec::new();
        if let Some(g) = group_by {
            let by = &self.schema.columns()[g.index()];
            columns.push(Column::new(by.name.clone(), by.data_type, true));
        }
        columns.push(result);
        Ok((columns, rows))
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.rows.len()
    }
}

// Section 2 writes `-> Result<BatchStream>`; the stream borrows the layout, which this lint flags.
#[allow(mismatched_lifetime_syntaxes)]
impl Layout for ReferenceLayout {
    /// Applies inserts and updates (each the full row), then deletes. The batch is checked whole
    /// first, so a refused batch changes nothing.
    fn apply(&mut self, batch: &ChangeBatch) -> Result<Lsn> {
        if batch.lsn <= self.watermark {
            return Err(LayoutError::Stale {
                watermark: self.watermark,
                batch: batch.lsn,
            });
        }
        for row in batch.inserts.iter().chain(&batch.updates) {
            self.schema.validate(row).map_err(LayoutError::BadRow)?;
        }
        for row in batch.inserts.iter().chain(&batch.updates) {
            self.rows.insert(self.key(row), row.clone());
        }
        for key in &batch.deletes {
            self.rows.remove(&Key(key.clone()));
        }
        self.watermark = batch.lsn;
        Ok(batch.lsn)
    }

    fn scan(&self, frag: &Fragment) -> Result<BatchStream> {
        let (columns, rows) = self.answer(frag)?;
        let batches: Vec<Vec<Row>> = rows.chunks(BATCH_ROWS).map(<[Row]>::to_vec).collect();
        Ok(Box::new(batches.into_iter().map(move |rows| {
            Ok(ColumnBatch::from_columns(&columns, &rows).expect("answers fit their columns"))
        })))
    }

    /// Predicted time in proportion to the rows read: one for a point get, every row otherwise.
    fn bid(&self, frag: &Fragment, _stats: &Stats) -> Option<Bid> {
        self.check(frag).ok()?;
        let (rows, ordered_by) = match frag {
            Fragment::Get { .. } => (1, Some(self.schema.primary_key())),
            Fragment::Range { .. } | Fragment::Filter { .. } => {
                (self.rows.len().max(1), Some(self.schema.primary_key()))
            }
            Fragment::Aggregate { .. } => (self.rows.len().max(1), None),
            Fragment::Nearest { .. } => return None,
        };
        Some(Bid {
            millis: rows as f64 * MILLIS_PER_ROW,
            exact: true,
            recall: 1.0,
            ordered_by,
        })
    }

    fn watermark(&self) -> Lsn {
        self.watermark
    }
}

#[cfg(test)]
mod tests {
    use facet_core::{CmpOp, RowError};
    use proptest::prelude::*;

    use super::*;
    use crate::conformance::{self, row, schema, Kind};
    use crate::contract::{Layout, LayoutError};

    const ALL: [Kind; 4] = [Kind::Get, Kind::Range, Kind::Filter, Kind::Aggregate];

    fn make(schema: Schema) -> Box<dyn Layout> {
        Box::new(ReferenceLayout::new(schema))
    }

    #[test]
    fn the_reference_layout_passes_the_suites_watermark_rules() {
        // With every kind claimed, the suite also checks that refused batches change no row.
        assert_eq!(conformance::run(&make, &ALL, &[], &[]), Ok(()));
    }

    #[test]
    fn a_batch_with_a_bad_row_is_refused_and_changes_nothing() {
        let mut layout = ReferenceLayout::new(schema());
        let mut first = ChangeBatch::new(Lsn(1));
        first.inserts = vec![row(1, 10, None), row(2, 20, Some("x"))];
        assert_eq!(layout.apply(&first), Ok(Lsn(1)));

        let mut bad = ChangeBatch::new(Lsn(2));
        bad.deletes = vec![Value::Int(1)];
        bad.inserts = vec![row(3, 30, None)];
        bad.updates = vec![
            row(2, 22, None),
            facet_core::Row::new(vec![Value::Int(4), Value::Str("no".into()), Value::Null]),
        ];
        let refused = layout.apply(&bad);
        assert!(
            matches!(
                refused,
                Err(LayoutError::BadRow(RowError::Mismatch {
                    column: ColId(1),
                    ..
                }))
            ),
            "{refused:?}"
        );
        assert_eq!(layout.watermark(), Lsn(1));
        assert_eq!(
            layout.len(),
            2,
            "no insert, update or delete of the refused batch applied"
        );

        let mut deletes = ChangeBatch::new(Lsn(5));
        deletes.deletes = vec![Value::Int(1), Value::Int(99)];
        assert_eq!(
            layout.apply(&deletes),
            Ok(Lsn(5)),
            "deleting an absent key is not an error"
        );
        assert_eq!(layout.len(), 1);
    }
    fn p(column: u32, op: CmpOp, value: i64) -> Predicate {
        Predicate {
            column: ColId(column),
            op,
            value: Value::Int(value),
        }
    }

    fn agg(func: AggFunc, column: u32, filter: Vec<Predicate>, group_by: Option<u32>) -> Fragment {
        Fragment::Aggregate {
            func,
            column: ColId(column),
            filter,
            group_by: group_by.map(ColId),
        }
    }

    fn range(lower: Bound<i64>, upper: Bound<i64>) -> Fragment {
        let v = |b: Bound<i64>| b.map(Value::Int);
        Fragment::Range {
            lower: v(lower),
            upper: v(upper),
            projection: vec![ColId(2), ColId(0)],
        }
    }

    /// Fragments of every kind the reference layout answers, including the edges: inverted and
    /// empty ranges, a filter on a nullable column, empty aggregates and every function.
    fn fragments() -> Vec<Fragment> {
        use Bound::{Excluded, Included, Unbounded};
        let mut out = vec![
            Fragment::Get {
                key: Value::Int(7),
                projection: vec![ColId(1), ColId(0)],
            },
            Fragment::Get {
                key: Value::Int(-1),
                projection: vec![ColId(0)],
            },
            range(Included(2), Excluded(6)),
            range(Excluded(100), Included(1600)),
            range(Unbounded, Excluded(1030)),
            range(Included(9), Included(3)),
            range(Excluded(5), Excluded(5)),
            range(Included(5), Included(5)),
            Fragment::Filter {
                predicates: vec![p(1, CmpOp::Ge, 50), p(1, CmpOp::Ne, 80)],
                projection: vec![ColId(0)],
            },
            Fragment::Filter {
                predicates: vec![p(1, CmpOp::Lt, 12_000), p(1, CmpOp::Gt, 10)],
                projection: vec![ColId(0), ColId(2)],
            },
            Fragment::Filter {
                predicates: vec![Predicate {
                    column: ColId(2),
                    op: CmpOp::Eq,
                    value: Value::Str("x".into()),
                }],
                projection: vec![ColId(0)],
            },
            Fragment::Filter {
                predicates: vec![],
                projection: vec![ColId(0)],
            },
        ];
        for func in [AggFunc::Count, AggFunc::Sum, AggFunc::Min, AggFunc::Max] {
            for filter in [
                vec![],
                vec![p(1, CmpOp::Le, 400)],
                vec![p(1, CmpOp::Lt, -1)],
            ] {
                for group_by in [None, Some(2)] {
                    out.push(agg(func, 1, filter.clone(), group_by));
                }
            }
        }
        out.push(agg(AggFunc::Count, 2, vec![], None));
        out.push(agg(AggFunc::Min, 2, vec![], Some(2)));
        out.push(agg(AggFunc::Max, 2, vec![], None));
        out
    }

    /// 2,500 rows, then updates and deletes that cross batch boundaries, with skipped LSNs.
    #[test]
    fn the_reference_layout_passes_the_full_suite_on_fixed_batches() {
        let mut big = ChangeBatch::new(Lsn(1));
        big.inserts = (1..=2500)
            .map(|k| row(k, k * 10, (k % 2 == 0).then_some("x")))
            .collect();
        let mut changes = ChangeBatch::new(Lsn(2));
        changes.updates = vec![row(3, 300, None), row(1500, -5, Some("y"))];
        changes.deletes = vec![Value::Int(4)];
        let mut drop_many = ChangeBatch::new(Lsn(5));
        drop_many.deletes = (1000..=2200).map(Value::Int).collect();
        drop_many.inserts = vec![row(-1, 1, None), row(5000, 7, Some("z"))];
        let batches = [big, changes, drop_many];
        assert_eq!(
            conformance::run(&make, &ALL, &batches, &fragments()),
            Ok(())
        );
    }

    /// One change: a key, a value for a, b's choice (0 = Null), and whether a present key is deleted.
    type Change = (i64, i64, u8, bool);

    /// Turns generated changes into valid batches: an absent key is inserted, a present key updated
    /// or deleted; a key changes at most once per batch.
    fn batches(changes: Vec<Vec<Change>>) -> Vec<ChangeBatch> {
        let mut present = std::collections::BTreeSet::new();
        let mut lsn = 0;
        changes
            .into_iter()
            .map(|step| {
                lsn += 1 + (step.len() as u64 % 3);
                let mut batch = ChangeBatch::new(Lsn(lsn));
                let mut touched = std::collections::BTreeSet::new();
                for (k, a, b, delete) in step {
                    if !touched.insert(k) {
                        continue;
                    }
                    let b = ["x", "y", "z"].get(b as usize).copied();
                    match (present.contains(&k), delete) {
                        (false, _) => {
                            batch.inserts.push(row(k, a, b));
                            present.insert(k);
                        }
                        (true, false) => batch.updates.push(row(k, a, b)),
                        (true, true) => {
                            batch.deletes.push(Value::Int(k));
                            present.remove(&k);
                        }
                    }
                }
                batch
            })
            .collect()
    }

    fn any_bound() -> impl Strategy<Value = Bound<i64>> {
        prop_oneof![
            (-2i64..42).prop_map(Bound::Included),
            (-2i64..42).prop_map(Bound::Excluded),
            Just(Bound::Unbounded)
        ]
    }

    fn any_op() -> impl Strategy<Value = CmpOp> {
        prop_oneof![
            Just(CmpOp::Eq),
            Just(CmpOp::Ne),
            Just(CmpOp::Lt),
            Just(CmpOp::Le),
            Just(CmpOp::Gt),
            Just(CmpOp::Ge)
        ]
    }

    fn any_func() -> impl Strategy<Value = AggFunc> {
        prop_oneof![
            Just(AggFunc::Count),
            Just(AggFunc::Sum),
            Just(AggFunc::Min),
            Just(AggFunc::Max)
        ]
    }

    fn any_filter() -> impl Strategy<Value = Vec<Predicate>> {
        prop::collection::vec((any_op(), -60i64..60).prop_map(|(op, v)| p(1, op, v)), 0..3)
    }

    fn any_fragment() -> impl Strategy<Value = Fragment> {
        prop_oneof![
            (-2i64..42).prop_map(|k| Fragment::Get {
                key: Value::Int(k),
                projection: vec![ColId(0), ColId(2), ColId(1)]
            }),
            (any_bound(), any_bound()).prop_map(|(l, u)| range(l, u)),
            any_filter().prop_map(|predicates| Fragment::Filter {
                predicates,
                projection: vec![ColId(1), ColId(0)]
            }),
            (any_func(), any_filter(), any::<bool>()).prop_map(|(f, filter, by_b)| agg(
                f,
                1,
                filter,
                by_b.then_some(2)
            )),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

        /// Random batches and fragments: the reference layout always equals the suite's replay.
        #[test]
        fn the_reference_layout_matches_a_replay_of_random_batches(
            changes in prop::collection::vec(prop::collection::vec((0i64..40, -50i64..50, 0u8..4, any::<bool>()), 1..8), 1..12),
            frags in prop::collection::vec(any_fragment(), 1..12),
        ) {
            prop_assert_eq!(conformance::run(&make, &ALL, &batches(changes), &frags), Ok(()));
        }
    }

    #[test]
    fn bids_follow_the_rows_read_and_refuse_what_cannot_be_answered() {
        let mut layout = ReferenceLayout::new(schema());
        let mut batch = ChangeBatch::new(Lsn(1));
        batch.inserts = (1..=100).map(|k| row(k, k, None)).collect();
        layout.apply(&batch).unwrap();
        let stats = Stats::default();

        let get = layout
            .bid(
                &Fragment::Get {
                    key: Value::Int(7),
                    projection: vec![ColId(0)],
                },
                &stats,
            )
            .unwrap();
        let scan_all = layout
            .bid(&range(Bound::Unbounded, Bound::Unbounded), &stats)
            .unwrap();
        for b in [&get, &scan_all] {
            assert_eq!(
                (b.exact, b.recall, b.ordered_by),
                (true, 1.0, Some(ColId(0)))
            );
        }
        assert!(
            get.millis > 0.0 && scan_all.millis == 100.0 * get.millis,
            "{} vs {}",
            get.millis,
            scan_all.millis
        );
        let sum = layout
            .bid(&agg(AggFunc::Sum, 1, vec![], Some(2)), &stats)
            .unwrap();
        assert_eq!((sum.exact, sum.recall, sum.ordered_by), (true, 1.0, None));

        let refused = [
            (
                Fragment::Nearest {
                    column: ColId(1),
                    query: vec![0.0],
                    k: 3,
                    filter: vec![],
                    projection: vec![ColId(0)],
                },
                LayoutError::Unsupported,
            ),
            (agg(AggFunc::Sum, 2, vec![], None), LayoutError::Unsupported),
            (
                Fragment::Get {
                    key: Value::Int(1),
                    projection: vec![ColId(3)],
                },
                LayoutError::BadColumn(ColId(3)),
            ),
            (
                Fragment::Filter {
                    predicates: vec![p(7, CmpOp::Eq, 1)],
                    projection: vec![ColId(0)],
                },
                LayoutError::BadColumn(ColId(7)),
            ),
            (
                agg(AggFunc::Count, 5, vec![], None),
                LayoutError::BadColumn(ColId(5)),
            ),
            (
                agg(AggFunc::Count, 1, vec![], Some(4)),
                LayoutError::BadColumn(ColId(4)),
            ),
        ];
        for (frag, error) in refused {
            assert_eq!(layout.bid(&frag, &stats), None, "{frag:?}");
            assert_eq!(layout.scan(&frag).err(), Some(error), "{frag:?}");
        }
    }

    #[test]
    fn a_sum_that_overflows_is_an_error_not_a_wrapped_value() {
        let schema = Schema::new(
            vec![
                Column::new("k", DataType::Int, false),
                Column::new("a", DataType::Int, false),
            ],
            ColId(0),
        )
        .unwrap();
        let mut layout = ReferenceLayout::new(schema);
        let mut batch = ChangeBatch::new(Lsn(1));
        batch.inserts = vec![
            Row::new(vec![Value::Int(1), Value::Int(i64::MAX)]),
            Row::new(vec![Value::Int(2), Value::Int(1)]),
        ];
        layout.apply(&batch).unwrap();
        let frag = agg(AggFunc::Sum, 1, vec![], None);
        assert_eq!(
            layout.scan(&frag).err(),
            Some(LayoutError::Overflow(ColId(1)))
        );
        let frag = agg(AggFunc::Max, 1, vec![], None);
        let rows: Vec<Row> = layout
            .scan(&frag)
            .unwrap()
            .flat_map(|b| b.unwrap().to_rows())
            .collect();
        assert_eq!(rows, vec![Row::new(vec![Value::Int(i64::MAX)])]);
    }
}
