//! Physical layouts of the same data (row, column, vector) and the layout contract they share.

pub mod column;
#[cfg(test)]
mod conformance;
pub mod contract;
pub mod reference;
pub mod row;
pub mod vector;
