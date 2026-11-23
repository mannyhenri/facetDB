//! The ordered change log: every change is stored once, in LSN order.

mod codec;
mod crc;
mod error;

pub use crc::crc32c;
pub use error::LogError;
