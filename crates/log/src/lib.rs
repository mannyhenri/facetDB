//! The ordered change log: every change is stored once, in LSN order.

mod codec;
mod crc;
mod error;
mod segment;

pub use crc::crc32c;
pub use error::LogError;
pub use segment::{read_segment, LogWriter, SEGMENT_BYTES};
