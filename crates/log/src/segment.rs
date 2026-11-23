//! Segment files: records appended in LSN order, rotated at a size limit.
//!
//! A record is `[len u32][crc u32][lsn u64][payload]`, little-endian, where `len` is the payload
//! length and `crc` is the CRC32C of the 8 LSN bytes followed by the payload. A segment is a
//! plain sequence of records named `<LSN of its first record, 20 digits>.log`, so name order is
//! LSN order. A record never spans two segments.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use facet_core::{ChangeBatch, Lsn};

use crate::codec;
use crate::crc::crc32c;
use crate::error::LogError;

/// Default segment size: 64 MiB.
pub const SEGMENT_BYTES: u64 = 67_108_864;

/// Bytes before the payload: len, crc, lsn.
const HEADER_BYTES: usize = 16;

/// Appends batches to a new log directory, one fsynced record per batch.
///
/// A commit may be acknowledged once [`LogWriter::append`] returns its LSN: the record has been
/// written and `sync_data` has returned. Opening an existing log is the recovery feature's job.
#[derive(Debug)]
pub struct LogWriter {
    dir: PathBuf,
    segment_bytes: u64,
    /// The segment being appended to, and its length; `None` before the first record.
    current: Option<(File, u64)>,
    next_lsn: Lsn,
    /// Set after a failed write or sync: the segment's tail is then unknown, so no later record
    /// may be written (and acknowledged) after it.
    failed: bool,
}

impl LogWriter {
    /// Starts a log in `dir` (created if missing) with segments of at most `segment_bytes`
    /// (except a single record larger than that). Refuses a directory that already holds `.log`
    /// files. No file is written until the first append.
    pub fn create(dir: &Path, segment_bytes: u64) -> Result<LogWriter, LogError> {
        fs::create_dir_all(dir)?;
        for entry in fs::read_dir(dir)? {
            if entry?.path().extension().is_some_and(|ext| ext == "log") {
                return Err(LogError::DirectoryNotEmpty(dir.to_path_buf()));
            }
        }
        Ok(LogWriter {
            dir: dir.to_path_buf(),
            segment_bytes,
            current: None,
            next_lsn: Lsn(1),
            failed: false,
        })
    }

    /// Writes `batch` as the next record, syncs it to disk and returns its LSN. The log assigns
    /// LSNs 1, 2, 3, …; `batch.lsn` is ignored.
    pub fn append(&mut self, batch: &ChangeBatch) -> Result<Lsn, LogError> {
        if self.failed {
            return Err(LogError::Io(io::Error::other(
                "an earlier append failed; this log writer accepts no more records",
            )));
        }
        let lsn = self.next_lsn;
        let record = encode_record(lsn, batch)?;
        let result = self.write_synced(lsn, &record);
        if result.is_err() {
            self.failed = true;
        }
        result?;
        self.next_lsn = lsn.next();
        Ok(lsn)
    }

    /// Writes `record` to the current segment, or to a new one named after `lsn` if it would
    /// not fit, then syncs it.
    fn write_synced(&mut self, lsn: Lsn, record: &[u8]) -> Result<(), LogError> {
        let len = record.len() as u64;
        // A segment is never empty here (a failed first write poisons the writer), so a record
        // that does not fit always starts a new segment, which then holds it alone if oversize.
        let fits = matches!(&self.current, Some((_, size)) if size + len <= self.segment_bytes);
        if !fits {
            // The previous segment's records were each synced when written; drop closes it.
            let path = self.dir.join(format!("{:020}.log", lsn.0));
            let file = OpenOptions::new()
                .append(true)
                .create_new(true)
                .open(path)?;
            // Syncing the file's data does not persist its directory entry; without this the
            // whole segment could vanish in a crash. If the first write below then fails, an
            // empty segment stays behind and the writer is poisoned; recovery handles that.
            File::open(&self.dir)?.sync_all()?;
            self.current = Some((file, 0));
        }
        let (file, size) = self.current.as_mut().expect("a segment is open");
        file.write_all(record)?;
        file.sync_data()?;
        *size += len;
        Ok(())
    }
}

/// `[len][crc][lsn][payload]` for `batch` at `lsn`.
fn encode_record(lsn: Lsn, batch: &ChangeBatch) -> Result<Vec<u8>, LogError> {
    // Encode the payload straight after a header placeholder, then fill in len and crc.
    let mut record = vec![0u8; 8];
    record.extend_from_slice(&lsn.0.to_le_bytes());
    codec::encode(batch, &mut record).map_err(LogError::TooLarge)?;
    let len = u32::try_from(record.len() - HEADER_BYTES)
        .map_err(|_| LogError::TooLarge("the payload is longer than u32::MAX bytes"))?;
    let crc = crc32c(&record[8..]);
    record[0..4].copy_from_slice(&len.to_le_bytes());
    record[4..8].copy_from_slice(&crc.to_le_bytes());
    Ok(record)
}

/// Every batch in the segment at `path`, in order, with `lsn` taken from each record's header.
/// Fails on the first record that is cut short, fails its checksum or does not decode.
pub fn read_segment(path: &Path) -> Result<Vec<ChangeBatch>, LogError> {
    let bytes = fs::read(path)?;
    let mut batches = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let offset = at as u64;
        let truncated = || LogError::TruncatedRecord { offset };
        let header = bytes.get(at..at + HEADER_BYTES).ok_or_else(truncated)?;
        let len = u32::from_le_bytes(header[0..4].try_into().expect("4 bytes")) as usize;
        let crc = u32::from_le_bytes(header[4..8].try_into().expect("4 bytes"));
        let lsn = Lsn(u64::from_le_bytes(
            header[8..16].try_into().expect("8 bytes"),
        ));
        let end = (at + HEADER_BYTES)
            .checked_add(len)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(truncated)?;
        if crc32c(&bytes[at + 8..end]) != crc {
            return Err(LogError::ChecksumMismatch { offset, lsn });
        }
        let batch = codec::decode(lsn, &bytes[at + HEADER_BYTES..end]).map_err(|reason| {
            LogError::BadPayload {
                offset,
                lsn,
                reason,
            }
        })?;
        batches.push(batch);
        at = end;
    }
    Ok(batches)
}
