//! Correctness checking: verifies that every layout answers queries consistently with the log.
//!
//! [`replay`] rebuilds the live rows of a log from [`read_from`](facet_log::GroupCommitLog::read_from):
//! the oracle the layouts are compared against.

mod replay;

pub use replay::{replay, ReplayError};

#[cfg(test)]
mod tests {
    #[test]
    fn crate_builds() {
        assert_eq!(2 + 2, 4);
    }
}
