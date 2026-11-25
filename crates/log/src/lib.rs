//! The ordered change log: every change is stored once, in LSN order.
//!
//! [`LogWriter`] appends each [`ChangeBatch`](facet_core::ChangeBatch) as one record
//! `[len u32][crc32c u32][lsn u64][payload]` (little-endian) and syncs it before returning its LSN.
//! Records go into segment files of at most [`SEGMENT_BYTES`], named after their first LSN;
//! [`read_segment`] decodes one segment and checks every record's [`crc32c`].
//!
//! [`GroupCommitLog`] is the log the engine uses: many threads [`append`](GroupCommitLog::append)
//! at once and share syncs, [`last_durable`](GroupCommitLog::last_durable) is the highest LSN on
//! disk, and [`read_from`](GroupCommitLog::read_from) reads the durable records back in LSN order.
//! [`append_commit`](GroupCommitLog::append_commit) writes a multi-table
//! [`Commit`](facet_core::Commit) as one record; [`read_records_from`](GroupCommitLog::read_records_from)
//! reads both kinds back as [`Record`]s.

mod codec;
mod crc;
mod error;
mod group;
mod read;
mod recover;
mod segment;

pub use codec::Record;
pub use crc::crc32c;
pub use error::LogError;
pub use group::{CommitOptions, GroupCommitLog};
pub use read::ReadFrom;
pub use recover::{inspect, RecoveryReport, TornTail};
pub use segment::{read_segment, LogWriter, SyncMode, SEGMENT_BYTES};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_bytes_is_64_mib() {
        assert_eq!(SEGMENT_BYTES, 64 * 1024 * 1024);
    }
}
