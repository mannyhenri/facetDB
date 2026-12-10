//! The total order on [`Value`]s shared by every caller that sorts or matches values.

use std::cmp::Ordering;

use crate::Value;

/// The one total order on values: by kind (Int < Float < Str < Bytes < Vector < Null), then by
/// value. Floats compare bitwise with `total_cmp`, so NaN equals NaN and `0.0` differs from `-0.0`;
/// vectors compare element-wise, then by length. Use it wherever values must be sorted or matched,
/// for example primary keys, so every caller agrees with [`check_same_rows`].
///
/// [`check_same_rows`]: crate::invariants::check_same_rows
pub fn cmp_values(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.total_cmp(y),
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        (Value::Bytes(x), Value::Bytes(y)) => x.cmp(y),
        (Value::Vector(x), Value::Vector(y)) => x
            .iter()
            .zip(y)
            .map(|(p, q)| p.total_cmp(q))
            .find(|o| o.is_ne())
            .unwrap_or_else(|| x.len().cmp(&y.len())),
        (Value::Null, Value::Null) => Ordering::Equal,
        _ => kind_rank(a).cmp(&kind_rank(b)),
    }
}

fn kind_rank(v: &Value) -> u8 {
    match v {
        Value::Int(_) => 0,
        Value::Float(_) => 1,
        Value::Str(_) => 2,
        Value::Bytes(_) => 3,
        Value::Vector(_) => 4,
        Value::Null => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmp_values_orders_kinds_and_is_bitwise_for_floats() {
        assert!(cmp_values(&Value::Float(f64::NAN), &Value::Float(f64::NAN)).is_eq());
        assert!(cmp_values(&Value::Float(0.0), &Value::Float(-0.0)).is_ne());
        assert!(cmp_values(&Value::Vector(vec![1.0]), &Value::Vector(vec![1.0, 0.0])).is_lt());
        assert!(cmp_values(&Value::Int(9), &Value::Str("0".into())).is_lt());
        assert!(cmp_values(&Value::Bytes(vec![1]), &Value::Bytes(vec![2])).is_lt());
        assert!(cmp_values(&Value::Null, &Value::Null).is_eq());
    }

    #[test]
    fn cmp_values_orders_every_pair_of_kinds_by_rank() {
        // One sample per kind, in rank order; kind_rank's exhaustive match breaks the build
        // when a Value variant is added.
        let kinds = [
            Value::Int(i64::MAX),
            Value::Float(f64::MIN),
            Value::Str(String::new()),
            Value::Bytes(vec![]),
            Value::Vector(vec![]),
            Value::Null,
        ];
        for (i, x) in kinds.iter().enumerate() {
            for (j, y) in kinds.iter().enumerate() {
                assert_eq!(cmp_values(x, y), i.cmp(&j), "{x:?} vs {y:?}");
            }
        }
    }
}
