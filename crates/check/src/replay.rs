//! Replaying the log into its live rows: the oracle the checker compares layouts against.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use facet_core::{cmp_values, Lsn, Row, Schema, Value};
use facet_log::{GroupCommitLog, LogError};

/// Why [`replay`] failed.
#[derive(Debug)]
pub enum ReplayError {
    /// Reading the log failed.
    Log(LogError),
    /// A row in the record with this LSN is too short to hold the primary key.
    RowWithoutKey { lsn: Lsn },
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplayError::Log(e) => write!(f, "replay could not read the log: {e}"),
            ReplayError::RowWithoutKey { lsn } => {
                write!(f, "a row in record {} has no primary key", lsn.0)
            }
        }
    }
}

impl std::error::Error for ReplayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ReplayError::Log(e) => Some(e),
            ReplayError::RowWithoutKey { .. } => None,
        }
    }
}

impl From<LogError> for ReplayError {
    fn from(e: LogError) -> Self {
        ReplayError::Log(e)
    }
}

/// A primary-key value ordered by [`cmp_values`], so keys can index a map although `Value` has
/// no `Ord`.
struct Key(Value);

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        cmp_values(&self.0, &other.0)
    }
}

/// The live rows of `log` at its last durable LSN as of this call, sorted by primary key (the
/// shape [`check_same_rows`](facet_core::invariants::check_same_rows) takes).
///
/// Records are applied in LSN order through [`GroupCommitLog::read_from`]. Within one record,
/// inserts apply first, then updates, then deletes. An insert or an update sets the row for its key
/// (the last write wins); a delete removes it. Updating or deleting a key that is not there is not
/// an error: the update sets the row, the delete does nothing.
pub fn replay(log: &GroupCommitLog, schema: &Schema) -> Result<Vec<Row>, ReplayError> {
    let mut rows: BTreeMap<Key, Row> = BTreeMap::new();
    for record in log.read_from(Lsn(1))? {
        let batch = record?;
        for row in batch.inserts.into_iter().chain(batch.updates) {
            let key = row
                .key(schema)
                .cloned()
                .ok_or(ReplayError::RowWithoutKey { lsn: batch.lsn })?;
            rows.insert(Key(key), row);
        }
        for key in batch.deletes {
            rows.remove(&Key(key));
        }
    }
    Ok(rows.into_values().collect())
}
