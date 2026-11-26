// AC-4: apply moves a layout's watermark forward only. A batch at or below the watermark is refused
// and changes nothing; LSNs may skip values.
// API this contract fixes: as in ac-1-contract.rs and ac-2-batches.rs.
// Table t(k Int key, a Int, b Str nullable). A new reference layout is at Lsn(0).
// apply(Lsn(3): insert k = 1, 2) → Ok(Lsn(3)), watermark Lsn(3).
// apply(Lsn(3): insert k = 9) → Err; apply(Lsn(2): delete k = 1, insert k = 8) → Err; apply(Lsn(0):
// update k = 2) → Err. After each: watermark Lsn(3) and the full scan is still [(1, 10, Null),
// (2, 20, "x")].
// apply(Lsn(7): update k = 2 to a = 22, delete k = 1) → Ok(Lsn(7)), watermark Lsn(7), scan
// [(2, 22, "x")].

use std::ops::Bound;

use facet_core::{ChangeBatch, ColId, Column, DataType, Fragment, Lsn, Row, Schema, Value};
use facet_layouts::contract::Layout;
use facet_layouts::reference::ReferenceLayout;

fn schema() -> Schema {
    Schema::new(
        vec![
            Column::new("k", DataType::Int, false),
            Column::new("a", DataType::Int, false),
            Column::new("b", DataType::Str, true),
        ],
        ColId(0),
    )
    .unwrap()
}

fn row(k: i64, a: i64, b: Option<&str>) -> Row {
    Row::new(vec![Value::Int(k), Value::Int(a), b.map_or(Value::Null, |s| Value::Str(s.to_string()))])
}

fn everything(layout: &ReferenceLayout) -> Vec<Row> {
    let frag = Fragment::Range {
        lower: Bound::Unbounded,
        upper: Bound::Unbounded,
        projection: vec![ColId(0), ColId(1), ColId(2)],
    };
    let stream = layout.scan(&frag).unwrap_or_else(|_| panic!("full scan failed"));
    stream.flat_map(|b| b.unwrap_or_else(|_| panic!("a batch failed")).to_rows()).collect()
}

#[test]
fn the_watermark_moves_forward_only() {
    let mut layout = ReferenceLayout::new(schema());
    assert_eq!(layout.watermark(), Lsn(0), "a new layout starts at Lsn(0)");
    assert!(everything(&layout).is_empty(), "a new layout is empty");

    let mut first = ChangeBatch::new(Lsn(3));
    first.inserts = vec![row(1, 10, None), row(2, 20, Some("x"))];
    assert_eq!(layout.apply(&first).ok(), Some(Lsn(3)), "apply(Lsn(3)) returns the new watermark");
    assert_eq!(layout.watermark(), Lsn(3));
    let at_3 = vec![row(1, 10, None), row(2, 20, Some("x"))];
    assert!(everything(&layout) == at_3, "after Lsn(3): keys 1 and 2");

    let mut same = ChangeBatch::new(Lsn(3));
    same.inserts = vec![row(9, 90, None)];
    let mut older = ChangeBatch::new(Lsn(2));
    older.deletes = vec![Value::Int(1)];
    older.inserts = vec![row(8, 80, None)];
    let mut zero = ChangeBatch::new(Lsn(0));
    zero.updates = vec![row(2, 99, None)];
    for (what, batch) in [("Lsn(3) again", &same), ("Lsn(2)", &older), ("Lsn(0)", &zero)] {
        assert!(layout.apply(batch).is_err(), "apply({what}) must be refused");
        assert_eq!(layout.watermark(), Lsn(3), "a refused {what} leaves the watermark at Lsn(3)");
        assert!(everything(&layout) == at_3, "a refused {what} changes no row");
    }

    let mut later = ChangeBatch::new(Lsn(7));
    later.updates = vec![row(2, 22, Some("x"))];
    later.deletes = vec![Value::Int(1)];
    assert_eq!(layout.apply(&later).ok(), Some(Lsn(7)), "LSNs may skip values");
    assert_eq!(layout.watermark(), Lsn(7));
    assert!(everything(&layout) == vec![row(2, 22, Some("x"))], "after Lsn(7): k = 2 updated, k = 1 deleted");
}
