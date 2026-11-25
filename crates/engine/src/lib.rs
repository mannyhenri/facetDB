//! The engine: ties log, delta, layouts and planner together so every query reads one consistent snapshot.
//!
//! [`Database`] holds named tables over one log, with one delta per table.

mod catalogue;
mod database;

pub use database::{Database, DbError};

#[cfg(test)]
mod tests {
    #[test]
    fn crate_builds() {
        assert_eq!(2 + 2, 4);
    }
}
