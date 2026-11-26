//! Statistics a layout's bid may use. The spec is `docs/layout-contract.md`.

use crate::value::Value;

/// What is known about one column; `None` means unknown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnStats {
    pub null_count: Option<u64>,
    pub min: Option<Value>,
    pub max: Option<Value>,
    pub distinct_estimate: Option<u64>,
}

/// What is known about one table: its row count and, per column in schema order, its
/// [`ColumnStats`]. The default knows nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub row_count: Option<u64>,
    pub columns: Vec<ColumnStats>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_stats_know_nothing() {
        let s = Stats::default();
        assert_eq!(s.row_count, None);
        assert!(s.columns.is_empty());
        let c = ColumnStats::default();
        assert_eq!(
            (c.null_count, c.min, c.max, c.distinct_estimate),
            (None, None, None, None)
        );
        let known = ColumnStats {
            null_count: Some(1),
            min: Some(Value::Int(0)),
            max: Some(Value::Int(9)),
            distinct_estimate: Some(10),
        };
        let s = Stats {
            row_count: Some(10),
            columns: vec![known.clone()],
        };
        assert_eq!(s.columns[0], known);
    }
}
