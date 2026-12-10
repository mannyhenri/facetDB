//! Errors from writing and reading log segments.

use std::fmt;
use std::io;
use std::path::PathBuf;

use facet_core::Lsn;

/// Why a log operation failed. Offsets are byte offsets of the record's header in its segment.
#[derive(Debug)]
pub enum LogError {
    /// The file system failed.
    Io(io::Error),
    /// A record's CRC32C does not match its LSN and payload.
    ChecksumMismatch { offset: u64, lsn: Lsn },
    /// The segment ends inside a record's header or payload.
    TruncatedRecord { offset: u64 },
    /// A record's checksum is right but its payload is not a valid batch encoding.
    BadPayload {
        offset: u64,
        lsn: Lsn,
        reason: &'static str,
    },
    /// `LogWriter::create` found segment files in the directory.
    DirectoryNotEmpty(PathBuf),
    /// A batch has a count or length that does not fit the record format's u32 fields.
    TooLarge(&'static str),
    /// A durable record is not where the log should hold it (its segment is missing, or the
    /// records skip it).
    MissingRecord { lsn: Lsn },
    /// Damage a torn write cannot explain: in a segment other than the newest, a segment whose
    /// name is not its first record's LSN, a gap between segments, or a checksum-valid record that
    /// does not decode. `lsn` is the LSN expected at `offset` in `segment`. Recovery refuses it and
    /// changes nothing.
    CorruptLog {
        segment: PathBuf,
        offset: u64,
        lsn: Lsn,
    },
}

impl fmt::Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LogError::Io(e) => write!(f, "log I/O error: {e}"),
            LogError::ChecksumMismatch { offset, lsn } => write!(
                f,
                "checksum mismatch in the record at byte {offset} (LSN {})",
                lsn.0
            ),
            LogError::TruncatedRecord { offset } => {
                write!(f, "truncated record at byte {offset}")
            }
            LogError::BadPayload {
                offset,
                lsn,
                reason,
            } => write!(
                f,
                "bad payload in the record at byte {offset} (LSN {}): {reason}",
                lsn.0
            ),
            LogError::DirectoryNotEmpty(dir) => {
                write!(f, "{} already holds log segments", dir.display())
            }
            LogError::TooLarge(reason) => write!(f, "batch too large for a log record: {reason}"),
            LogError::CorruptLog {
                segment,
                offset,
                lsn,
            } => write!(
                f,
                "the log is corrupt at byte {offset} of {} (expected LSN {}); refusing to recover",
                segment.display(),
                lsn.0
            ),
            LogError::MissingRecord { lsn } => {
                write!(f, "the durable record with LSN {} is missing", lsn.0)
            }
        }
    }
}

impl std::error::Error for LogError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LogError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for LogError {
    fn from(e: io::Error) -> Self {
        LogError::Io(e)
    }
}
