//! Reading the log back in LSN order, bounded by a durable LSN fixed when the read starts.

use std::fs;
use std::iter::FusedIterator;
use std::path::{Path, PathBuf};
use std::vec;

use facet_core::{ChangeBatch, Lsn};

use crate::error::LogError;
use crate::segment::{read_segment_until, segment_path};

/// The records of a log from one LSN up to a durable LSN fixed when the read started, in LSN
/// order across segments; returned by [`GroupCommitLog::read_from`](crate::GroupCommitLog::read_from).
///
/// Segments are decoded one at a time, as the iterator reaches them, without any lock the writers
/// need. A record that fails its checksum or does not decode, or a durable record that is missing,
/// yields one `Err`, after which the iterator ends.
#[derive(Debug)]
pub struct ReadFrom {
    dir: PathBuf,
    /// First LSNs of the segments still to read, in order.
    segments: vec::IntoIter<u64>,
    /// The decoded records of the current segment not yet yielded.
    current: vec::IntoIter<ChangeBatch>,
    /// The LSN the next yielded record must have.
    next: u64,
    /// The last LSN to yield.
    upto: u64,
    done: bool,
}

impl ReadFrom {
    /// Reads `dir` from `from` (`Lsn(0)` meaning the start) through `upto`.
    pub(crate) fn new(dir: &Path, from: Lsn, upto: Lsn) -> Result<ReadFrom, LogError> {
        let next = from.0.max(1);
        let mut firsts = Vec::new();
        if next <= upto.0 {
            for entry in fs::read_dir(dir)? {
                let name = entry?.file_name();
                let first = name.to_str().and_then(|n| n.strip_suffix(".log"));
                // A segment that starts after `upto` holds only records the read must not see.
                if let Some(first) = first.and_then(|f| f.parse::<u64>().ok()) {
                    if first <= upto.0 {
                        firsts.push(first);
                    }
                }
            }
            firsts.sort_unstable();
            // Start at the segment holding `next`: the last one that starts at or before it.
            let start = firsts.iter().rposition(|&f| f <= next).unwrap_or(0);
            firsts.drain(..start);
        }
        Ok(ReadFrom {
            dir: dir.to_path_buf(),
            segments: firsts.into_iter(),
            current: Vec::new().into_iter(),
            next,
            upto: upto.0,
            done: false,
        })
    }

    fn fail(&mut self, e: LogError) -> Option<Result<ChangeBatch, LogError>> {
        self.done = true;
        Some(Err(e))
    }

    fn missing(&mut self) -> Option<Result<ChangeBatch, LogError>> {
        let lsn = Lsn(self.next);
        self.fail(LogError::MissingRecord { lsn })
    }
}

impl Iterator for ReadFrom {
    type Item = Result<ChangeBatch, LogError>;

    fn next(&mut self) -> Option<Self::Item> {
        while !self.done && self.next <= self.upto {
            if let Some(batch) = self.current.next() {
                if batch.lsn.0 < self.next {
                    continue; // before `from`, in the first segment read
                }
                if batch.lsn.0 != self.next {
                    return self.missing();
                }
                self.next += 1;
                return Some(Ok(batch));
            }
            let Some(first) = self.segments.next() else {
                return self.missing();
            };
            if first > self.next {
                return self.missing();
            }
            match read_segment_until(&segment_path(&self.dir, Lsn(first)), Lsn(self.upto)) {
                Ok(batches) => self.current = batches.into_iter(),
                Err(e) => return self.fail(e),
            }
        }
        None
    }
}

impl FusedIterator for ReadFrom {}
