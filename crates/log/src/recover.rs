//! Recovering a log directory after a crash: one scan, shared by the read-only [`inspect`] and by
//! [`GroupCommitLog::open`](crate::GroupCommitLog::open), which then applies what it found.
//!
//! A crash can only tear the end of the newest segment: a group is written, then synced, and
//! rotation syncs the old segment before the next one starts. So the scan cuts the newest segment
//! from its first bad record to the end, and refuses (changing nothing) any damage elsewhere.

use std::fs;
use std::path::{Path, PathBuf};

use facet_core::Lsn;

use crate::error::LogError;
use crate::segment::{decode_record, segment_path, sync_file, SyncMode, HEADER_BYTES};

/// What recovery finds in a log directory, and would do to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryReport {
    /// The last record that survives recovery, or [`Lsn::ZERO`] if none does.
    pub last_lsn: Lsn,
    /// Segment files found, including the one the torn tail is in.
    pub segments: usize,
    /// The torn end of the newest segment, if it has one.
    pub torn_tail: Option<TornTail>,
}

/// The torn end of the newest segment: everything from its first bad record to the end of file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TornTail {
    /// The newest segment.
    pub segment: PathBuf,
    /// Where the first bad record starts; the segment is cut back to this length (and deleted if
    /// it is 0).
    pub offset: u64,
    /// Bytes from `offset` to the end of the segment.
    pub bytes_cut: u64,
    /// Records after the damage that still look valid (checksum and decoding right, LSN beyond the
    /// last surviving one). After a power cut the unsynced end of a segment can come back with
    /// holes; none of these records were acknowledged, and recovery cuts them with the rest.
    pub dropped_records: u64,
}

/// What recovery would do to the log in `dir`, without changing anything. A missing or empty
/// directory has nothing to recover. Damage a torn write cannot explain is
/// [`LogError::CorruptLog`].
pub fn inspect(dir: &Path) -> Result<RecoveryReport, LogError> {
    scan(dir)
}

/// Recovers the log in `dir`: scans it, then applies exactly the report, durably, in `sync` mode.
/// A torn tail is cut back to its offset (or its segment deleted if no valid record is left), and
/// the file and the directory are synced before this returns. A refusal changes nothing.
pub(crate) fn recover(dir: &Path, sync: SyncMode) -> Result<RecoveryReport, LogError> {
    let report = scan(dir)?;
    if let Some(tail) = &report.torn_tail {
        if tail.offset == 0 {
            fs::remove_file(&tail.segment)?;
        } else {
            let file = fs::OpenOptions::new().write(true).open(&tail.segment)?;
            file.set_len(tail.offset)?;
            sync_file(&file, sync)?;
        }
        // The new length, or the removed name, must survive a crash too.
        sync_file(&fs::File::open(dir)?, sync)?;
    }
    Ok(report)
}

/// First LSNs of the segment files in `dir` (named `<20 digits>.log`), sorted; other files are not
/// segments and are ignored.
pub(crate) fn segment_firsts(dir: &Path) -> Result<Vec<u64>, LogError> {
    let mut firsts = Vec::new();
    if !dir.exists() {
        return Ok(firsts);
    }
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        let stem = name.to_str().and_then(|n| n.strip_suffix(".log"));
        if let Some(stem) = stem.filter(|s| s.len() == 20 && s.bytes().all(|b| b.is_ascii_digit()))
        {
            firsts.push(stem.parse().expect("20 ASCII digits fit a u64"));
        }
    }
    firsts.sort_unstable();
    Ok(firsts)
}

/// The scan behind [`inspect`] and recovery.
pub(crate) fn scan(dir: &Path) -> Result<RecoveryReport, LogError> {
    let firsts = segment_firsts(dir)?;
    let mut next = 1u64;
    for (i, &first) in firsts.iter().enumerate() {
        let segment = segment_path(dir, Lsn(first));
        let corrupt = |offset: usize, lsn: u64| LogError::CorruptLog {
            segment: segment.clone(),
            offset: offset as u64,
            lsn: Lsn(lsn),
        };
        if first != next {
            return Err(corrupt(0, next));
        }
        let newest = i + 1 == firsts.len();
        let bytes = fs::read(&segment)?;
        let mut at = 0;
        while at < bytes.len() {
            let damage_at = match decode_record(&bytes, at) {
                Ok((record, end)) if record.lsn().0 == next => {
                    next += 1;
                    at = end;
                    continue;
                }
                // A checksum-valid record that does not decode was written whole: not a torn write.
                Err(LogError::BadPayload { .. }) => return Err(corrupt(at, next)),
                // Cut short, a checksum mismatch, or an LSN out of sequence.
                _ => at,
            };
            if !newest {
                return Err(corrupt(damage_at, next));
            }
            let tail = TornTail {
                segment: segment.clone(),
                offset: damage_at as u64,
                bytes_cut: (bytes.len() - damage_at) as u64,
                dropped_records: count_valid_after(&bytes, damage_at + 1, next - 1),
            };
            return Ok(RecoveryReport {
                last_lsn: Lsn(next - 1),
                segments: firsts.len(),
                torn_tail: Some(tail),
            });
        }
        if newest && bytes.is_empty() {
            // Created by a rotation, then the crash came before its first record was written.
            let tail = TornTail {
                segment,
                offset: 0,
                bytes_cut: 0,
                dropped_records: 0,
            };
            return Ok(RecoveryReport {
                last_lsn: Lsn(next - 1),
                segments: firsts.len(),
                torn_tail: Some(tail),
            });
        }
        if bytes.is_empty() {
            return Err(corrupt(0, next));
        }
    }
    Ok(RecoveryReport {
        last_lsn: Lsn(next - 1),
        segments: firsts.len(),
        torn_tail: None,
    })
}

/// Records from byte `from` on that look valid: decodable, and with an LSN after `last` that the
/// remaining bytes could hold. A report field only; candidates are filtered on the header before
/// any checksum is computed, so a damaged 64 MiB segment is not a quadratic scan.
fn count_valid_after(bytes: &[u8], from: usize, last: u64) -> u64 {
    // Every record takes at least a header, so the span after the damage holds at most this many.
    let max_lsn = last.saturating_add((bytes.len().saturating_sub(from) / HEADER_BYTES) as u64 + 1);
    let mut count = 0;
    let mut at = from;
    while at + HEADER_BYTES <= bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes")) as usize;
        let lsn = u64::from_le_bytes(bytes[at + 8..at + 16].try_into().expect("8 bytes"));
        let plausible = len <= bytes.len() - at - HEADER_BYTES && lsn > last && lsn <= max_lsn;
        if plausible {
            if let Ok((_, end)) = decode_record(bytes, at) {
                count += 1;
                at = end;
                continue;
            }
        }
        at += 1;
    }
    count
}
