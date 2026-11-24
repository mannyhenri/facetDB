//! `cmp_values` is the one total order on `Value`, public so the layouts and the checker order
//! primary keys exactly as `check_same_rows` does.

use std::cmp::Ordering;

use facet_core::{cmp_values, Value};

#[test]
fn cmp_values_is_public_and_orders_keys_of_each_primary_key_type() {
    assert_eq!(cmp_values(&Value::Int(-3), &Value::Int(2)), Ordering::Less);
    assert_eq!(
        cmp_values(&Value::Str("b".into()), &Value::Str("a".into())),
        Ordering::Greater
    );
    assert_eq!(
        cmp_values(&Value::Bytes(vec![1, 2]), &Value::Bytes(vec![1, 2])),
        Ordering::Equal
    );
}
