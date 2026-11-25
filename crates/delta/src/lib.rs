//! Delta state: changes from the log not yet merged into the physical layouts.

mod store;

pub use store::{ColumnView, DeltaError, DeltaRead, DeltaStore};

#[cfg(test)]
mod tests {
    #[test]
    fn crate_builds() {
        assert_eq!(2 + 2, 4);
    }
}
