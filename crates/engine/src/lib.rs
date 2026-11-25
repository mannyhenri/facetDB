//! The engine: ties log, delta, layouts and planner together so every query reads one consistent snapshot.
//!
//! [`Database`] holds named tables over one log, with one delta per table, and runs transactions
//! with snapshot isolation: [`ReadTxn`]s at any time, one [`WriteTxn`] at a time.

mod catalogue;
mod database;
mod txn;

pub use database::{Database, DbError};
pub use txn::{ReadTxn, TxnError, WriteTxn};

#[cfg(test)]
mod tests {
    #[test]
    fn crate_builds() {
        assert_eq!(2 + 2, 4);
    }
}
