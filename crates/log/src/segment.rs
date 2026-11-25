//! Segment files: records appended in LSN order, rotated at a size limit.
//!
//! A record is `[len u32][crc u32][lsn u64][payload]`, little-endian, where `len` is the payload
//! length and `crc` is the CRC32C of the 8 LSN bytes followed by the payload. A segment is a
//! plain sequence of records named `<LSN of its first record, 20 digits>.log`, so name order is
//! LSN order. A record never spans two segments.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

use facet_core::{ChangeBatch, Commit, Lsn};

use crate::codec::{self, Record};
use crate::crc::crc32c;
use crate::error::LogError;

/// Default segment size: 64 MiB.
pub const SEGMENT_BYTES: u64 = 67_108_864;

/// Bytes before the payload: len, crc, lsn.
pub(crate) const HEADER_BYTES: usize = 16;

/// How a sync reaches the disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncMode {
    /// `File::sync_data`: F_FULLFSYNC on macOS (Rust std), so the drive flushes its cache too.
    /// Survives power loss. The default.
    #[default]
    Full,
    /// Plain `fsync(2)`. On macOS it does not flush the drive's cache: survives a process or OS
    /// crash but not a power cut. Any throughput figure measured with it must say so.
    Fsync,
}

/// Syncs `file` (a segment or a directory) to disk in `mode`.
pub(crate) fn sync_file(file: &File, mode: SyncMode) -> io::Result<()> {
    match mode {
        SyncMode::Full => file.sync_data(),
        SyncMode::Fsync => {
            // SAFETY: `file` owns an open descriptor for the whole call; fsync only reads it.
            if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }
    }
}

/// A log directory's segment files: creation, rotation and syncing, shared by [`LogWriter`] and
/// the group commit thread. Nothing here assigns LSNs or decides when a record is acknowledged.
#[derive(Debug)]
pub(crate) struct Segments {
    dir: PathBuf,
    segment_bytes: u64,
    sync: SyncMode,
    /// The segment being appended to, and its length; `None` before the first record.
    current: Option<(File, u64)>,
}

impl Segments {
    /// Opens `dir` (created if missing) for a new log; refuses a directory with `.log` files.
    pub(crate) fn create(
        dir: &Path,
        segment_bytes: u64,
        sync: SyncMode,
    ) -> Result<Segments, LogError> {
        fs::create_dir_all(dir)?;
        for entry in fs::read_dir(dir)? {
            if entry?.path().extension().is_some_and(|ext| ext == "log") {
                return Err(LogError::DirectoryNotEmpty(dir.to_path_buf()));
            }
        }
        Ok(Segments {
            dir: dir.to_path_buf(),
            segment_bytes,
            sync,
            current: None,
        })
    }

    /// Continues a recovered log in `dir`: there is no current segment, so the next write starts a
    /// new one named after its LSN, and a recovered segment is never written again.
    pub(crate) fn recovered(dir: &Path, segment_bytes: u64, sync: SyncMode) -> Segments {
        Segments {
            dir: dir.to_path_buf(),
            segment_bytes,
            sync,
            current: None,
        }
    }

    /// Writes `record` (whose LSN is `lsn`) to the current segment, or to a new one named after
    /// `lsn` if it would not fit. The record is written but not synced; see [`Segments::sync`].
    pub(crate) fn write(&mut self, lsn: Lsn, record: &[u8]) -> Result<(), LogError> {
        if !self.fits(record.len() as u64) {
            self.rotate(lsn)?;
        }
        self.append_bytes(record)
    }

    /// Writes several records, in order, with one `write_all` per segment they land in, using
    /// `buf` as scratch space. Rotation is exactly as for [`Segments::write`].
    pub(crate) fn write_group<'a>(
        &mut self,
        records: impl IntoIterator<Item = (Lsn, &'a [u8])>,
        buf: &mut Vec<u8>,
    ) -> Result<(), LogError> {
        buf.clear();
        for (lsn, record) in records {
            if !self.fits(buf.len() as u64 + record.len() as u64) {
                self.append_bytes(buf)?;
                buf.clear();
                self.rotate(lsn)?;
            }
            buf.extend_from_slice(record);
        }
        self.append_bytes(buf)
    }

    /// Whether `len` more bytes fit in the current segment. A segment is never empty here (a
    /// failed first write poisons the caller), so a record that does not fit always starts a new
    /// segment, which then holds it alone if oversize.
    fn fits(&self, len: u64) -> bool {
        matches!(&self.current, Some((_, size)) if size + len <= self.segment_bytes)
    }

    /// Starts a new segment named after `lsn`, first syncing the old one.
    fn rotate(&mut self, lsn: Lsn) -> Result<(), LogError> {
        // Records written to the old segment since the last sync must be durable before it is
        // closed: a later sync only covers the new segment.
        self.sync()?;
        let path = segment_path(&self.dir, lsn);
        let file = OpenOptions::new()
            .append(true)
            .create_new(true)
            .open(path)?;
        // Syncing the file's data does not persist its directory entry; without this the whole
        // segment could vanish in a crash. If the first write then fails, an empty segment stays
        // behind and the caller is poisoned; recovery handles that.
        sync_file(&File::open(&self.dir)?, self.sync)?;
        self.current = Some((file, 0));
        Ok(())
    }

    fn append_bytes(&mut self, bytes: &[u8]) -> Result<(), LogError> {
        if bytes.is_empty() {
            return Ok(());
        }
        let (file, size) = self.current.as_mut().expect("a segment is open");
        file.write_all(bytes)?;
        *size += bytes.len() as u64;
        Ok(())
    }

    /// Syncs the current segment, making every record written to it durable.
    pub(crate) fn sync(&mut self) -> Result<(), LogError> {
        if let Some((file, _)) = &self.current {
            sync_file(file, self.sync)?;
        }
        Ok(())
    }
}

/// Appends batches to a new log directory, one fsynced record per batch.
///
/// A commit may be acknowledged once [`LogWriter::append`] returns its LSN: the record has been
/// written and synced with [`SyncMode::Full`]. Opening an existing log is the recovery feature's
/// job.
#[derive(Debug)]
pub struct LogWriter {
    segments: Segments,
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
        Ok(LogWriter {
            segments: Segments::create(dir, segment_bytes, SyncMode::Full)?,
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
        let mut record = encode_payload(batch)?;
        seal_record(&mut record, lsn);
        let result = self
            .segments
            .write(lsn, &record)
            .and_then(|()| self.segments.sync());
        if result.is_err() {
            self.failed = true;
        }
        result?;
        self.next_lsn = lsn.next();
        Ok(lsn)
    }
}

/// A record for `batch` with its payload and `len` filled in, LSN and CRC still zero: the CPU-heavy
/// part, done before an LSN is assigned. [`seal_record`] completes it.
pub(crate) fn encode_payload(batch: &ChangeBatch) -> Result<Vec<u8>, LogError> {
    let mut record = vec![0u8; HEADER_BYTES];
    codec::encode(batch, &mut record).map_err(LogError::TooLarge)?;
    set_len(record)
}

/// Like [`encode_payload`], for a multi-table commit.
pub(crate) fn encode_commit_payload(commit: &Commit) -> Result<Vec<u8>, LogError> {
    let mut record = vec![0u8; HEADER_BYTES];
    codec::encode_commit(commit, &mut record).map_err(LogError::TooLarge)?;
    set_len(record)
}

fn set_len(mut record: Vec<u8>) -> Result<Vec<u8>, LogError> {
    let len = u32::try_from(record.len() - HEADER_BYTES)
        .map_err(|_| LogError::TooLarge("the payload is longer than u32::MAX bytes"))?;
    record[0..4].copy_from_slice(&len.to_le_bytes());
    Ok(record)
}

/// Writes `lsn` into a record from [`encode_payload`] and its CRC32C over the LSN and payload.
pub(crate) fn seal_record(record: &mut [u8], lsn: Lsn) {
    record[8..16].copy_from_slice(&lsn.0.to_le_bytes());
    let crc = crc32c(&record[8..]);
    record[4..8].copy_from_slice(&crc.to_le_bytes());
}

/// The path of the segment in `dir` whose first record has LSN `first`.
pub(crate) fn segment_path(dir: &Path, first: Lsn) -> PathBuf {
    dir.join(format!("{:020}.log", first.0))
}

/// Every batch in the segment at `path`, in order, with `lsn` taken from each record's header.
/// Fails on the first record that is cut short, fails its checksum or does not decode, and on a
/// commit record ([`LogError::BadPayload`]), which is not a single batch.
pub fn read_segment(path: &Path) -> Result<Vec<ChangeBatch>, LogError> {
    read_records(path, None, batch_only)?
        .into_iter()
        .map(|(_, batch)| batch)
        .collect()
}

/// Like [`read_segment`], but stops after the first record whose LSN is at least `upto`, so
/// bytes after it (a record still being written in the active segment) are never parsed. `keep`
/// turns each decoded record, at its byte offset, into what the caller reads; when it refuses one,
/// that refusal is the last entry, after the records before it.
pub(crate) fn read_segment_until<T>(
    path: &Path,
    upto: Lsn,
    keep: fn(Record, u64) -> Result<T, LogError>,
) -> Result<Vec<Kept<T>>, LogError> {
    read_records(path, Some(upto), keep)
}

/// A record's LSN and what the reader's `keep` made of it.
pub(crate) type Kept<T> = (Lsn, Result<T, LogError>);

/// Reads a batch record as its batch; a commit record is a [`LogError::BadPayload`].
pub(crate) fn batch_only(record: Record, offset: u64) -> Result<ChangeBatch, LogError> {
    match record {
        Record::Batch(batch) => Ok(batch),
        Record::Commit(c) => Err(LogError::BadPayload {
            offset,
            lsn: c.lsn,
            reason: "a multi-table commit record, not a single batch",
        }),
    }
}

/// Reads either kind of record as it is.
pub(crate) fn any_record(record: Record, _offset: u64) -> Result<Record, LogError> {
    Ok(record)
}

fn read_records<T>(
    path: &Path,
    upto: Option<Lsn>,
    keep: fn(Record, u64) -> Result<T, LogError>,
) -> Result<Vec<Kept<T>>, LogError> {
    let bytes = fs::read(path)?;
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let (record, end) = decode_record(&bytes, at)?;
        let lsn = record.lsn();
        let kept = keep(record, at as u64);
        let refused = kept.is_err();
        out.push((lsn, kept));
        at = end;
        if refused || upto.is_some_and(|upto| lsn >= upto) {
            break;
        }
    }
    Ok(out)
}

/// Decodes the record whose header starts at byte `at` of a segment's `bytes`, returning it and
/// the offset just past it. Fails if the record is cut short (its length is checked before any
/// slicing), fails its checksum, or does not decode as a batch or a commit.
pub(crate) fn decode_record(bytes: &[u8], at: usize) -> Result<(Record, usize), LogError> {
    let offset = at as u64;
    let truncated = || LogError::TruncatedRecord { offset };
    let header = bytes
        .get(at..at.saturating_add(HEADER_BYTES))
        .ok_or_else(truncated)?;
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
    let record = codec::decode_record(lsn, &bytes[at + HEADER_BYTES..end]).map_err(|reason| {
        LogError::BadPayload {
            offset,
            lsn,
            reason,
        }
    })?;
    Ok((record, end))
}
