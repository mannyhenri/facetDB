//! The engine: ties log, delta, layouts and planner together so every query reads one consistent snapshot.
//!
//! [`Database`] holds named tables over one log, with one delta per table, and runs transactions
//! with snapshot isolation: [`ReadTxn`]s at any time, one [`WriteTxn`] at a time. Registered base
//! layouts report watermarks, and each advance trims the delta ([`Database::advance_watermark`]).

mod catalogue;
mod database;
mod txn;
mod watermark;

pub use database::{Database, DbError};
pub use txn::{ReadTxn, TxnError, WriteTxn};
pub use watermark::{LayoutId, WatermarkError};

#[cfg(test)]
mod tests {
    #[test]
    fn crate_builds() {
        assert_eq!(2 + 2, 4);
    }
}
