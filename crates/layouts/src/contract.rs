//! The layout contract: the one interface every physical layout (row, column, vector) implements,
//! so the planner treats them all alike. The spec is `docs/layout-contract.md`; this file follows
//! its section 2 exactly and does not change without it.

use std::fmt;

use facet_core::{ChangeBatch, ColId, ColumnBatch, Fragment, Lsn, RowError, Stats};

/// Why a layout refused a batch or a fragment.
#[derive(Clone, Debug, PartialEq)]
pub enum LayoutError {
    /// `apply` got a batch at or below the watermark; nothing changed.
    Stale { watermark: Lsn, batch: Lsn },
    /// The layout does not answer this kind of fragment (it bids `None` for it).
    Unsupported,
    /// A row of the batch does not fit the layout's schema; nothing changed.
    BadRow(RowError),
    /// The fragment names a column the table does not have.
    BadColumn(ColId),
    /// A sum over this column does not fit in an `Int`.
    Overflow(ColId),
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LayoutError::Stale { watermark, batch } => {
                write!(
                    f,
                    "batch at {batch:?} is not above the watermark {watermark:?}"
                )
            }
            LayoutError::Unsupported => {
                write!(f, "this layout does not answer this kind of fragment")
            }
            LayoutError::BadRow(e) => write!(f, "a batch row does not fit the schema: {e}"),
            LayoutError::BadColumn(c) => {
                write!(
                    f,
                    "the fragment names column {}, which the table does not have",
                    c.0
                )
            }
            LayoutError::Overflow(c) => write!(f, "the sum of column {} overflows Int", c.0),
        }
    }
}

impl std::error::Error for LayoutError {}

/// The result of a contract call.
pub type Result<T> = std::result::Result<T, LayoutError>;

/// The answer to a scan: column batches, pulled one at a time, which may borrow the layout.
pub type BatchStream<'a> = Box<dyn Iterator<Item = Result<ColumnBatch>> + 'a>;

/// A layout's offer to answer a fragment: predicted milliseconds, whether the answer is exact, its
/// expected recall, and the column it comes back ordered by. It has exactly these four fields:
///
/// ```compile_fail
/// use facet_core::ColId;
/// use facet_layouts::contract::Bid;
/// let _ = Bid { millis: 1.0, exact: true, recall: 1.0, ordered_by: Some(ColId(0)), rows: 10 };
/// ```
///
/// ```
/// use facet_core::ColId;
/// use facet_layouts::contract::Bid;
/// let _ = Bid { millis: 1.0, exact: true, recall: 1.0, ordered_by: Some(ColId(0)) };
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Bid {
    pub millis: f64,
    pub exact: bool,
    pub recall: f32,
    pub ordered_by: Option<ColId>,
}

/// The layout contract (section 2). `scan` returns column batches of at least `BATCH_ROWS` rows
/// while that many remain, never row by row; `bid` returns `None` for a fragment the layout cannot
/// answer; `apply` refuses a batch at or below the watermark and changes nothing.
// Section 2 writes `-> Result<BatchStream>`; the stream borrows the layout, which this lint flags.
#[allow(mismatched_lifetime_syntaxes)]
pub trait Layout {
    fn apply(&mut self, batch: &ChangeBatch) -> Result<Lsn>;
    fn scan(&self, frag: &Fragment) -> Result<BatchStream>;
    fn bid(&self, frag: &Fragment, stats: &Stats) -> Option<Bid>;
    fn watermark(&self) -> Lsn;
}

#[cfg(test)]
mod tests {
    use facet_core::{
        ChangeBatch, ColId, Column, ColumnBatch, DataType, Fragment, Lsn, Row, Schema, Stats, Value,
    };

    use super::*;

    /// A layout that holds one fixed batch, to exercise the trait as section 2 writes it.
    struct OneBatch {
        batch: ColumnBatch,
        watermark: Lsn,
    }

    #[allow(mismatched_lifetime_syntaxes)]
    impl Layout for OneBatch {
        fn apply(&mut self, batch: &ChangeBatch) -> Result<Lsn> {
            if batch.lsn <= self.watermark {
                return Err(LayoutError::Stale {
                    watermark: self.watermark,
                    batch: batch.lsn,
                });
            }
            self.watermark = batch.lsn;
            Ok(batch.lsn)
        }

        fn scan(&self, frag: &Fragment) -> Result<BatchStream> {
            match frag {
                Fragment::Nearest { .. } => Err(LayoutError::Unsupported),
                _ => Ok(Box::new(std::iter::once(Ok(self.batch.clone())))),
            }
        }

        fn bid(&self, frag: &Fragment, _stats: &Stats) -> Option<Bid> {
            match frag {
                Fragment::Nearest { .. } => None,
                _ => Some(Bid {
                    millis: 0.5,
                    exact: true,
                    recall: 1.0,
                    ordered_by: Some(ColId(0)),
                }),
            }
        }

        fn watermark(&self) -> Lsn {
            self.watermark
        }
    }

    fn one_batch() -> OneBatch {
        let schema = Schema::new(vec![Column::new("k", DataType::Int, false)], ColId(0)).unwrap();
        let batch = ColumnBatch::from_rows(&schema, &[Row::new(vec![Value::Int(1)])]).unwrap();
        OneBatch {
            batch,
            watermark: Lsn(0),
        }
    }

    #[test]
    fn layouts_are_used_through_the_trait_object() {
        let mut layouts: Vec<Box<dyn Layout>> = vec![Box::new(one_batch())];
        let layout = &mut layouts[0];
        assert_eq!(layout.apply(&ChangeBatch::new(Lsn(2))), Ok(Lsn(2)));
        assert_eq!(
            layout.apply(&ChangeBatch::new(Lsn(2))),
            Err(LayoutError::Stale {
                watermark: Lsn(2),
                batch: Lsn(2)
            })
        );
        assert_eq!(layout.watermark(), Lsn(2));

        let get = Fragment::Get {
            key: Value::Int(1),
            projection: vec![ColId(0)],
        };
        let bid = layout.bid(&get, &Stats::default()).unwrap();
        assert_eq!(
            bid,
            Bid {
                millis: 0.5,
                exact: true,
                recall: 1.0,
                ordered_by: Some(ColId(0))
            }
        );
        let batches: Vec<ColumnBatch> = layout.scan(&get).unwrap().collect::<Result<_>>().unwrap();
        assert_eq!(batches.len(), 1);
        assert!(batches[0].to_rows() == vec![Row::new(vec![Value::Int(1)])]);

        let nearest = Fragment::Nearest {
            column: ColId(0),
            query: vec![0.0],
            k: 1,
            filter: vec![],
            projection: vec![],
        };
        assert_eq!(layout.bid(&nearest, &Stats::default()), None);
        assert!(matches!(
            layout.scan(&nearest),
            Err(LayoutError::Unsupported)
        ));
    }

    /// Every error says what went wrong; adding a variant breaks this match until it is listed.
    #[test]
    fn every_error_has_a_message() {
        let row_error = Schema::new(vec![Column::new("k", DataType::Int, false)], ColId(0))
            .unwrap()
            .validate(&Row::new(vec![]))
            .unwrap_err();
        let all = [
            LayoutError::Stale {
                watermark: Lsn(3),
                batch: Lsn(2),
            },
            LayoutError::Unsupported,
            LayoutError::BadRow(row_error),
            LayoutError::BadColumn(ColId(9)),
            LayoutError::Overflow(ColId(1)),
        ];
        for e in &all {
            let want = match e {
                LayoutError::Stale { .. } => "batch at Lsn(2) is not above the watermark Lsn(3)",
                LayoutError::Unsupported => "this layout does not answer this kind of fragment",
                LayoutError::BadRow(_) => "a batch row does not fit the schema: ",
                LayoutError::BadColumn(_) => {
                    "the fragment names column 9, which the table does not have"
                }
                LayoutError::Overflow(_) => "the sum of column 1 overflows Int",
            };
            assert!(e.to_string().starts_with(want), "{e:?}: {e}");
        }
        let _: &dyn std::error::Error = &all[1];
    }
}
