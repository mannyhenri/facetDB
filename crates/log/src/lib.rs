//! The ordered change log: every change is stored once, in LSN order.

mod codec;
mod crc;

pub use crc::crc32c;
