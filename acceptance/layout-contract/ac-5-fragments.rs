// AC-5: after inserts, updates and deletes, every fragment kind the reference layout answers returns
// what a plain replay of the applied batches returns.
// API this contract fixes: as in ac-1-contract.rs and ac-2-batches.rs, plus facet_core::cmp_values
// (used here only to compare grouped answers without depending on group order).
// Answer shapes (from the scope's assumptions): get, key range and filter return the projected
// columns in primary-key order. An aggregate returns one row per group, [group value, result], or
// one row [result] without group-by. count counts non-null values and returns Int; sum of an Int
// column is Int; with no input rows, count is 0 and sum, min and max are Null (with group-by: no
// rows). A scan never yields an empty batch.
//
// Fixed case, table t(k Int key, a Int, b Str nullable): Lsn(1) inserts k = 1..=10 with a = k * 10,
// b = "x" for even k and Null for odd k; Lsn(2) updates k = 3 to (3, 300, Null) and deletes k = 4.
// get k = 3 → [(3, 300)]; get k = 4 → no rows; range [2, 6) → keys 2, 3, 5; filter a >= 50 AND
// a != 80 → keys 3, 5, 6, 7, 9, 10; count(b) → 4, sum(a) → 780, min(a) → 10, max(a) → 300; count(a)
// grouped by b → (Null, 5) and ("x", 4), in either order.
// (The scope's text says sum(a) → 820; the rows it describes sum to 10 + 20 + 300 + 50 + 60 + 70 +
// 80 + 90 + 100 = 780, which is what is asserted.)
//
// Replay case: 300 batches from a fixed-seed generator (inserts of absent keys, full-row updates and
// deletes of present keys, over keys 0..40, LSNs rising by 1 to 3). After each batch, a plain
// BTreeMap replay is compared with a full scan, gets of present and absent keys, key ranges with
// every bound kind, filters using every comparison, and count / sum / min / max with and without a
// filter and with and without group-by on b.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::Bound;

use facet_core::{cmp_values, AggFunc, ChangeBatch, CmpOp, ColId, Column, DataType, Fragment, Lsn, Predicate, Row, Schema, Value};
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

fn ints(values: &[i64]) -> Vec<Row> {
    values.iter().map(|&v| Row::new(vec![Value::Int(v)])).collect()
}

/// The rows of a scan; every batch must be non-empty.
fn scan(layout: &ReferenceLayout, frag: &Fragment, what: &str) -> Vec<Row> {
    let stream = layout.scan(frag).unwrap_or_else(|_| panic!("{what}: scan failed"));
    let mut rows = Vec::new();
    for batch in stream {
        let batch = batch.unwrap_or_else(|_| panic!("{what}: a batch failed"));
        assert!(batch.len() > 0, "{what}: a scan must not yield an empty batch");
        rows.extend(batch.to_rows());
    }
    rows
}

fn cmp_rows(x: &Row, y: &Row) -> Ordering {
    for (a, b) in x.values().iter().zip(y.values()) {
        let o = cmp_values(a, b);
        if o != Ordering::Equal {
            return o;
        }
    }
    x.values().len().cmp(&y.values().len())
}

fn sorted(mut rows: Vec<Row>) -> Vec<Row> {
    rows.sort_by(cmp_rows);
    rows
}

fn pred(column: u32, op: CmpOp, value: i64) -> Predicate {
    Predicate { column: ColId(column), op, value: Value::Int(value) }
}

fn agg(func: AggFunc, column: u32, filter: Vec<Predicate>, group_by: Option<u32>) -> Fragment {
    Fragment::Aggregate { func, column: ColId(column), filter, group_by: group_by.map(ColId) }
}

#[test]
fn every_fragment_kind_matches_the_fixed_replay() {
    let mut layout = ReferenceLayout::new(schema());
    let mut first = ChangeBatch::new(Lsn(1));
    first.inserts = (1..=10).map(|k| row(k, k * 10, (k % 2 == 0).then_some("x"))).collect();
    assert_eq!(layout.apply(&first).ok(), Some(Lsn(1)));
    let mut second = ChangeBatch::new(Lsn(2));
    second.updates = vec![row(3, 300, None)];
    second.deletes = vec![Value::Int(4)];
    assert_eq!(layout.apply(&second).ok(), Some(Lsn(2)));

    let ka = vec![ColId(0), ColId(1)];
    let got = scan(&layout, &Fragment::Get { key: Value::Int(3), projection: ka.clone() }, "get k = 3");
    assert!(got == vec![Row::new(vec![Value::Int(3), Value::Int(300)])], "get k = 3 → [(3, 300)], got {got:?}");
    let got = scan(&layout, &Fragment::Get { key: Value::Int(4), projection: ka }, "get k = 4");
    assert!(got.is_empty(), "get k = 4 → no rows (deleted), got {got:?}");

    let frag = Fragment::Range {
        lower: Bound::Included(Value::Int(2)),
        upper: Bound::Excluded(Value::Int(6)),
        projection: vec![ColId(0)],
    };
    let got = scan(&layout, &frag, "range [2, 6)");
    assert!(got == ints(&[2, 3, 5]), "range [2, 6) → keys 2, 3, 5, got {got:?}");

    let frag = Fragment::Filter {
        predicates: vec![pred(1, CmpOp::Ge, 50), pred(1, CmpOp::Ne, 80)],
        projection: vec![ColId(0)],
    };
    let got = scan(&layout, &frag, "filter");
    assert!(got == ints(&[3, 5, 6, 7, 9, 10]), "filter a >= 50 AND a != 80 → keys 3, 5, 6, 7, 9, 10, got {got:?}");

    for (what, frag, want) in [
        ("count(b)", agg(AggFunc::Count, 2, vec![], None), 4),
        ("sum(a)", agg(AggFunc::Sum, 1, vec![], None), 780),
        ("min(a)", agg(AggFunc::Min, 1, vec![], None), 10),
        ("max(a)", agg(AggFunc::Max, 1, vec![], None), 300),
    ] {
        let got = scan(&layout, &frag, what);
        assert!(got == ints(&[want]), "{what} → {want}, got {got:?}");
    }

    let got = sorted(scan(&layout, &agg(AggFunc::Count, 1, vec![], Some(2)), "count(a) by b"));
    let want = sorted(vec![
        Row::new(vec![Value::Null, Value::Int(5)]),
        Row::new(vec![Value::Str("x".to_string()), Value::Int(4)]),
    ]);
    assert!(got == want, "count(a) grouped by b → (Null, 5) and (\"x\", 4), got {got:?}");
}

/// A fixed-seed generator (64-bit LCG), so the case is the same on every run.
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn int(&mut self, lo: i64, hi: i64) -> i64 {
        lo + self.below((hi - lo + 1) as u64) as i64
    }
}

type Oracle = BTreeMap<i64, (i64, Option<String>)>;

fn oracle_row(k: i64, (a, b): &(i64, Option<String>), projection: &[u32]) -> Row {
    let full = [Value::Int(k), Value::Int(*a), b.clone().map_or(Value::Null, Value::Str)];
    Row::new(projection.iter().map(|&c| full[c as usize].clone()).collect())
}

/// The six comparisons, numbered 0..6: Eq, Ne, Lt, Le, Gt, Ge.
fn op(i: u8) -> CmpOp {
    match i {
        0 => CmpOp::Eq,
        1 => CmpOp::Ne,
        2 => CmpOp::Lt,
        3 => CmpOp::Le,
        4 => CmpOp::Gt,
        _ => CmpOp::Ge,
    }
}

fn holds(a: i64, p: &(u8, i64)) -> bool {
    match p.0 {
        0 => a == p.1,
        1 => a != p.1,
        2 => a < p.1,
        3 => a <= p.1,
        4 => a > p.1,
        _ => a >= p.1,
    }
}

fn in_bound(k: i64, lower: &Bound<i64>, upper: &Bound<i64>) -> bool {
    let above = match lower {
        Bound::Included(l) => k >= *l,
        Bound::Excluded(l) => k > *l,
        Bound::Unbounded => true,
    };
    let below = match upper {
        Bound::Included(u) => k <= *u,
        Bound::Excluded(u) => k < *u,
        Bound::Unbounded => true,
    };
    above && below
}

fn value_bound(b: &Bound<i64>) -> Bound<Value> {
    match b {
        Bound::Included(v) => Bound::Included(Value::Int(*v)),
        Bound::Excluded(v) => Bound::Excluded(Value::Int(*v)),
        Bound::Unbounded => Bound::Unbounded,
    }
}

fn random_bound(g: &mut Gen) -> Bound<i64> {
    match g.below(3) {
        0 => Bound::Included(g.int(-2, 42)),
        1 => Bound::Excluded(g.int(-2, 42)),
        _ => Bound::Unbounded,
    }
}

/// The oracle's answer to an aggregate of column `column` (1 = a, 2 = b) over the rows passing `filter`.
fn oracle_aggregate(oracle: &Oracle, func: &AggFunc, column: u32, filter: &[(u8, i64)], by_b: bool) -> Vec<Row> {
    let mut groups: Vec<(Value, Vec<Value>)> = Vec::new();
    if !by_b {
        groups.push((Value::Null, Vec::new()));
    }
    for (k, (a, b)) in oracle {
        if !filter.iter().all(|p| holds(*a, p)) {
            continue;
        }
        let value = oracle_row(*k, &(*a, b.clone()), &[column]).into_values().remove(0);
        let slot = if by_b {
            let key = b.clone().map_or(Value::Null, Value::Str);
            match groups.iter().position(|(g, _)| cmp_values(g, &key) == Ordering::Equal) {
                Some(i) => i,
                None => {
                    groups.push((key, Vec::new()));
                    groups.len() - 1
                }
            }
        } else {
            0
        };
        groups[slot].1.push(value);
    }
    groups
        .into_iter()
        .map(|(group, values)| {
            let present: Vec<i64> = values
                .iter()
                .filter_map(|v| match v {
                    Value::Int(i) => Some(*i),
                    _ => None,
                })
                .collect();
            let non_null = values.iter().filter(|v| !matches!(v, Value::Null)).count() as i64;
            let result = match func {
                AggFunc::Count => Value::Int(non_null),
                AggFunc::Sum => present.iter().copied().reduce(|x, y| x + y).map_or(Value::Null, Value::Int),
                AggFunc::Min => present.iter().copied().min().map_or(Value::Null, Value::Int),
                AggFunc::Max => present.iter().copied().max().map_or(Value::Null, Value::Int),
            };
            if by_b {
                Row::new(vec![group, result])
            } else {
                Row::new(vec![result])
            }
        })
        .collect()
}

#[test]
fn every_fragment_kind_matches_a_plain_replay_of_300_random_batches() {
    let mut g = Gen(0x5eed_1a40_07c0_47ac);
    let mut layout = ReferenceLayout::new(schema());
    let mut oracle: Oracle = BTreeMap::new();
    let mut lsn = 0u64;
    let names = ["x", "y", "z"];

    for step in 0..300 {
        lsn += 1 + g.below(3);
        let mut batch = ChangeBatch::new(Lsn(lsn));
        let mut touched = Vec::new();
        for _ in 0..1 + g.below(6) {
            let k = g.int(0, 39);
            if touched.contains(&k) {
                continue;
            }
            touched.push(k);
            let a = g.int(-50, 50);
            let b = match g.below(4) {
                0 => None,
                i => Some(names[i as usize - 1].to_string()),
            };
            match (oracle.contains_key(&k), g.below(2)) {
                (false, _) => {
                    batch.inserts.push(row(k, a, b.as_deref()));
                    oracle.insert(k, (a, b));
                }
                (true, 0) => {
                    batch.updates.push(row(k, a, b.as_deref()));
                    oracle.insert(k, (a, b));
                }
                (true, _) => {
                    batch.deletes.push(Value::Int(k));
                    oracle.remove(&k);
                }
            }
        }
        assert_eq!(layout.apply(&batch).ok(), Some(Lsn(lsn)), "step {step}: apply");
        let at = |what: &str| format!("step {step} (Lsn({lsn})): {what}");

        let all = vec![ColId(0), ColId(1), ColId(2)];
        let frag = Fragment::Range { lower: Bound::Unbounded, upper: Bound::Unbounded, projection: all };
        let want: Vec<Row> = oracle.iter().map(|(k, v)| oracle_row(*k, v, &[0, 1, 2])).collect();
        assert!(scan(&layout, &frag, &at("full scan")) == want, "{}", at("full scan"));

        for _ in 0..3 {
            let k = g.int(-1, 40);
            let frag = Fragment::Get { key: Value::Int(k), projection: vec![ColId(2), ColId(0)] };
            let want: Vec<Row> = oracle.get(&k).map(|v| oracle_row(k, v, &[2, 0])).into_iter().collect();
            assert!(scan(&layout, &frag, &at("get")) == want, "{}", at(&format!("get k = {k}")));
        }

        let (lower, upper) = (random_bound(&mut g), random_bound(&mut g));
        let frag = Fragment::Range { lower: value_bound(&lower), upper: value_bound(&upper), projection: vec![ColId(0), ColId(1)] };
        let want: Vec<Row> = oracle
            .iter()
            .filter(|(k, _)| in_bound(**k, &lower, &upper))
            .map(|(k, v)| oracle_row(*k, v, &[0, 1]))
            .collect();
        assert!(scan(&layout, &frag, &at("range")) == want, "{}", at(&format!("range {lower:?}..{upper:?}")));

        let filter: Vec<(u8, i64)> = (0..1 + g.below(2)).map(|_| (g.below(6) as u8, g.int(-55, 55))).collect();
        let preds = |f: &[(u8, i64)]| f.iter().map(|(i, v)| pred(1, op(*i), *v)).collect::<Vec<_>>();
        let frag = Fragment::Filter { predicates: preds(&filter), projection: vec![ColId(0), ColId(2)] };
        let want: Vec<Row> = oracle
            .iter()
            .filter(|(_, (a, _))| filter.iter().all(|p| holds(*a, p)))
            .map(|(k, v)| oracle_row(*k, v, &[0, 2]))
            .collect();
        assert!(scan(&layout, &frag, &at("filter")) == want, "{}", at("filter"));

        for (func, name) in [(AggFunc::Count, "count"), (AggFunc::Sum, "sum"), (AggFunc::Min, "min"), (AggFunc::Max, "max")] {
            let columns: &[u32] = if matches!(func, AggFunc::Count) { &[1, 2] } else { &[1] };
            for &column in columns {
                for with_filter in [false, true] {
                    let f: &[(u8, i64)] = if with_filter { &filter } else { &[] };
                    for by_b in [false, true] {
                        let what = at(&format!("{name}(col {column}) filter={with_filter} by_b={by_b}"));
                        let frag = agg(match func {
                            AggFunc::Count => AggFunc::Count,
                            AggFunc::Sum => AggFunc::Sum,
                            AggFunc::Min => AggFunc::Min,
                            AggFunc::Max => AggFunc::Max,
                        }, column, preds(f), by_b.then_some(2));
                        let got = sorted(scan(&layout, &frag, &what));
                        let want = sorted(oracle_aggregate(&oracle, &func, column, f, by_b));
                        assert!(got == want, "{what}: got {got:?}, oracle {want:?}");
                    }
                }
            }
        }
    }
}
