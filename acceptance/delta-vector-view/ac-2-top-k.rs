// AC-2: k smaller than, zero, or larger than the candidate count gives exactly the k nearest in
// order, nothing, or every candidate.
// One batch @15 inserts keys 1..=1000 with emb [i, 0]; last applied = 15. From [500, 0.5] key i is at
// (i - 500)² + 0.25, exact in f32. k = 3 -> [(500, 0.25), (499, 1.25), (501, 1.25)]; k = 0 -> no
// hits, no deleted keys; k = 5000 -> all 1000, nearest first with ties by key, ending (1000, 250000.25).

use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_delta::{DeltaError, DeltaStore, VectorHits};

fn store() -> DeltaStore {
    let schema = Schema::new(
        vec![
            Column::new("id", DataType::Int, false),
            Column::new("emb", DataType::Vector { dim: 2 }, false),
        ],
        ColId(0),
    )
    .unwrap();
    let mut store = DeltaStore::new(schema);
    let mut b = ChangeBatch::new(Lsn(15));
    for i in 1..=1000i64 {
        b.inserts.push(Row::new(vec![Value::Int(i), Value::Vector(vec![i as f32, 0.0])]));
    }
    store.apply(&b).expect("apply @15");
    store
}

/// vector_search with its signature pinned: Result<VectorHits, DeltaError>.
fn search(store: &DeltaStore, k: usize) -> Result<VectorHits, DeltaError> {
    store.vector_search(Lsn(10), Lsn(15), ColId(1), &[500.0, 0.5], k)
}

fn dist(i: i64) -> f32 {
    ((i - 500) * (i - 500)) as f32 + 0.25
}

/// All 1000 keys, nearest first, ties (499/501, 498/502, ...) broken by the smaller key.
fn all_ranked() -> Vec<(Value, f32)> {
    let mut keys: Vec<i64> = (1..=1000).collect();
    keys.sort_by_key(|&i| ((i - 500).abs(), i));
    keys.into_iter().map(|i| (Value::Int(i), dist(i))).collect()
}

#[test]
fn ac_2_k_nearest_none_or_all() {
    let store = store();
    let ranked = all_ranked();
    assert_eq!(ranked.len(), 1000);
    assert_eq!(ranked[..3], [(Value::Int(500), 0.25), (Value::Int(499), 1.25), (Value::Int(501), 1.25)]);
    assert_eq!(ranked[999], (Value::Int(1000), 250000.25));

    let got = search(&store, 3).expect("vector_search(k = 3)");
    assert_eq!(
        got.hits,
        vec![(Value::Int(500), 0.25), (Value::Int(499), 1.25), (Value::Int(501), 1.25)],
        "k = 3: hits"
    );
    assert!(got.deleted.is_empty(), "k = 3: deleted, got {:?}", got.deleted);

    let got = search(&store, 0).expect("vector_search(k = 0)");
    assert!(got.hits.is_empty(), "k = 0: hits, got {:?}", got.hits);
    assert!(got.deleted.is_empty(), "k = 0: deleted, got {:?}", got.deleted);

    let got = search(&store, 10).expect("vector_search(k = 10)");
    assert_eq!(got.hits, ranked[..10].to_vec(), "k = 10: hits");

    for k in [1000, 5000] {
        let got = search(&store, k).unwrap_or_else(|e| panic!("vector_search(k = {k}): {e:?}"));
        assert_eq!(got.hits.len(), 1000, "k = {k}: every candidate");
        assert_eq!(got.hits[..3], ranked[..3], "k = {k}: first three");
        assert_eq!(got.hits[999], (Value::Int(1000), 250000.25), "k = {k}: last");
        for (key, d) in &got.hits {
            let Value::Int(i) = key else { panic!("k = {k}: non-Int key {key:?}") };
            assert_eq!(*d, dist(*i), "k = {k}: distance of key {i}");
        }
        assert_eq!(got.hits, ranked, "k = {k}: hits");
        assert!(got.deleted.is_empty(), "k = {k}: deleted, got {:?}", got.deleted);
    }
}
