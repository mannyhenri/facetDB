//! Commits: the changes one transaction makes to several tables, written under one LSN.

use crate::change::ChangeBatch;
use crate::lsn::Lsn;

/// A table's position in the list of tables a database was opened with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TableId(pub u32);

/// The changes of one transaction, one batch per table it changed, all at one LSN. Each table's
/// batch carries the same LSN as the commit.
#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub lsn: Lsn,
    pub tables: Vec<(TableId, ChangeBatch)>,
}

impl Commit {
    /// A commit at `lsn` that changes no table.
    pub fn new(lsn: Lsn) -> Self {
        Commit {
            lsn,
            tables: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_commit_changes_no_table() {
        let c = Commit::new(Lsn(4));
        assert_eq!(c.lsn, Lsn(4));
        assert!(c.tables.is_empty());
        assert!(TableId(0) < TableId(1));
    }
}
