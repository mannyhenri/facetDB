//! Delta state: changes from the log not yet merged into the physical layouts.

mod shared;
mod store;

pub use shared::{CommitError, SharedDelta, Snapshot, SnapshotRead};
pub use store::{ColumnView, DeltaError, DeltaRead, DeltaStore, VectorHits};

#[cfg(test)]
mod tests {
    #[test]
    fn crate_builds() {
        assert_eq!(2 + 2, 4);
    }
}
