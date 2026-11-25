//! Delta state: changes from the log not yet merged into the physical layouts.

mod store;

pub use store::{DeltaError, DeltaRead, DeltaStore};
