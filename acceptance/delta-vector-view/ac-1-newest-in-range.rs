// AC-1: vector_search(W, S, col, query, k) brute-forces the newest vector of every key changed in
// (W, S] and returns (key, squared L2 distance) pairs, nearest first and ties broken by key, plus
// the keys whose newest version in (W, S] is a delete.
// Schema (id Int key, emb Vector dim 2, non-null). Batches: @5 insert id1 [0,0]; @12 insert id4
// [3,4]; @14 insert id5 [0,0]; @15 insert id2 [1,0]; @16 delete id5; @18 update id4 [0,1];
// @25 insert id3 [0,0]. vector_search(10, 20, ColId(1), [0,0], 10) -> hits [(2, 1.0), (4, 1.0)],
// deleted [5]. id1 (<= W) and id3 (> S) are absent, id5 (deleted) is no hit, and id4 is searched
// with its @18 vector, not its @12 one.

use facet_core::{ChangeBatch, ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_delta::{DeltaError, DeltaStore, VectorHits};

fn schema() -> Schema {
    Schema::new(
        vec![
            Column::new("id", DataType::Int, false),
            Column::new("emb", DataType::Vector { dim: 2 }, false),
        ],
        ColId(0),
    )
    .unwrap()
}

fn r(k: i64, v: [f32; 2]) -> Row {
    Row::new(vec![Value::Int(k), Value::Vector(v.to_vec())])
}

fn store() -> DeltaStore {
    let mut store = DeltaStore::new(schema());
    let mut apply = |lsn: u64, f: &dyn Fn(&mut ChangeBatch)| {
        let mut b = ChangeBatch::new(Lsn(lsn));
        f(&mut b);
        store.apply(&b).unwrap_or_else(|e| panic!("apply @{lsn}: {e:?}"));
    };
    apply(5, &|b| b.inserts.push(r(1, [0.0, 0.0])));
    apply(12, &|b| b.inserts.push(r(4, [3.0, 4.0])));
    apply(14, &|b| b.inserts.push(r(5, [0.0, 0.0])));
    apply(15, &|b| b.inserts.push(r(2, [1.0, 0.0])));
    apply(16, &|b| b.deletes.push(Value::Int(5)));
    apply(18, &|b| b.updates.push(r(4, [0.0, 1.0])));
    apply(25, &|b| b.inserts.push(r(3, [0.0, 0.0])));
    store
}

/// vector_search with its signature pinned: Result<VectorHits, DeltaError>.
fn search(store: &DeltaStore, w: u64, s: u64, col: u32, q: &[f32], k: usize) -> Result<VectorHits, DeltaError> {
    store.vector_search(Lsn(w), Lsn(s), ColId(col), q, k)
}

fn hits(pairs: &[(i64, f32)]) -> Vec<(Value, f32)> {
    pairs.iter().map(|&(k, d)| (Value::Int(k), d)).collect()
}

#[test]
fn ac_1_searches_the_newest_vector_per_key_in_w_s_and_reports_deletes() {
    let store = store();

    let got = search(&store, 10, 20, 1, &[0.0, 0.0], 10).expect("vector_search(10, 20, emb, [0,0], 10)");
    assert_eq!(got.hits, hits(&[(2, 1.0), (4, 1.0)]), "vector_search(10, 20, [0,0], 10): hits");
    assert_eq!(got.deleted, vec![Value::Int(5)], "vector_search(10, 20, [0,0], 10): deleted");

    // Nearest first by distance, not by key: from [3,4], id4 @18 [0,1] is 9+9 = 18 and id2 [1,0] is
    // 4+16 = 20. (id4's stale @12 vector [3,4] would be at 0.)
    let got = search(&store, 10, 20, 1, &[3.0, 4.0], 10).expect("vector_search(10, 20, emb, [3,4], 10)");
    assert_eq!(got.hits, hits(&[(4, 18.0), (2, 20.0)]), "vector_search(10, 20, [3,4], 10): hits");
    assert_eq!(got.deleted, vec![Value::Int(5)], "vector_search(10, 20, [3,4], 10): deleted");

    // The tie at 1.0 is broken by key: k = 1 keeps id2, not id4.
    let got = search(&store, 10, 20, 1, &[0.0, 0.0], 1).expect("vector_search(10, 20, emb, [0,0], 1)");
    assert_eq!(got.hits, hits(&[(2, 1.0)]), "vector_search(10, 20, [0,0], 1): hits");
    assert_eq!(got.deleted, vec![Value::Int(5)], "vector_search(10, 20, [0,0], 1): deleted");
}
