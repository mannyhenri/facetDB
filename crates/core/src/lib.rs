//! Shared core types for Facet: LSN, ChangeBatch, Commit, values, schema, rows, column batches,
//! and the Fragment and Stats of the layout contract (`docs/layout-contract.md`).

mod bitmap;
mod change;
mod column;
mod commit;
mod fragment;
pub mod invariants;
mod lsn;
mod order;
mod row;
mod schema;
mod stats;
mod value;

pub use bitmap::Bitmap;
pub use change::ChangeBatch;
pub use column::{BatchError, ColumnBatch, ColumnData, SelectionMut};
pub use commit::{Commit, TableId};
pub use fragment::{AggFunc, CmpOp, Fragment, Predicate};
pub use lsn::Lsn;
pub use order::cmp_values;
pub use row::Row;
pub use schema::{ColId, Column, RowError, Schema, SchemaError};
pub use stats::{ColumnStats, Stats};
pub use value::{DataType, Value};

/// Target number of rows per batch passed across the layout contract.
pub const BATCH_ROWS: usize = 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_rows_is_1024() {
        assert_eq!(BATCH_ROWS, 1024);
    }
}
