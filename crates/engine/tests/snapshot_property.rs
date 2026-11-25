//! Snapshot property test: random sequences of transactions over two tables, where every read
//! must equal a replay of the committed changes up to the reader's snapshot S.
//!
//! Each case opens a fresh Database over p(k Int key, v Int, e Vector dim 2) and q(k Str key,
//! x Float nullable) and runs up to 40 operations: begin, read through and drop read
//! transactions (held open across commits), and begin, write through, read through, commit or
//! roll back the write transaction. Writes collide on a small key space, and some are refused on
//! purpose. The oracle is the test's own record of every committed transaction, replayed into
//! plain maps; it uses no facet code beyond the `Value` and `Row` types.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use facet_core::{ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_engine::{Database, ReadTxn, TxnError, WriteTxn};
use facet_log::{CommitOptions, SyncMode};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestCaseError, TestRunner};

const CASES: u32 = 10_000;
const MAX_OPS: usize = 40;
const KEYS: i64 = 8;
/// Vector components and query coordinates: few values, so distance ties are common; never NaN.
const COORDS: [f32; 5] = [-1.0, 0.0, 0.5, 1.0, 2.0];
/// Values of q.x; `None` stands for Null.
const XS: [Option<f64>; 4] = [None, Some(-1.5), Some(0.0), Some(2.25)];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tab {
    P,
    Q,
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Tab::P => "p",
            Tab::Q => "q",
        }
    }

    /// The primary key `k` of this table, as the oracle orders it (Int numerically, Str by bytes).
    fn key(self, k: i64) -> MKey {
        match self {
            Tab::P => MKey::Int(k),
            Tab::Q => MKey::Str(format!("k{k}")),
        }
    }

    /// The row of key `k` with payload `n`: p is (k, n, [COORDS[n], COORDS[n / 5]]), q is
    /// (k, XS[n]).
    fn row(self, k: i64, n: u8) -> Row {
        let n = n as usize;
        match self {
            Tab::P => Row::new(vec![
                Value::Int(k),
                Value::Int(n as i64),
                Value::Vector(vec![
                    COORDS[n % COORDS.len()],
                    COORDS[(n / COORDS.len()) % COORDS.len()],
                ]),
            ]),
            Tab::Q => Row::new(vec![
                self.key(k).value(),
                XS[n % XS.len()].map_or(Value::Null, Value::Float),
            ]),
        }
    }

    /// A row of key `k` that does not fit the schema (wrong type in the second column).
    fn bad_row(self, k: i64) -> Row {
        match self {
            Tab::P => Row::new(vec![
                Value::Int(k),
                Value::Str("x".into()),
                Value::Vector(vec![0.0, 0.0]),
            ]),
            Tab::Q => Row::new(vec![self.key(k).value(), Value::Int(1)]),
        }
    }
}

/// A primary key in the oracle's own order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum MKey {
    Int(i64),
    Str(String),
}

impl MKey {
    fn value(&self) -> Value {
        match self {
            MKey::Int(k) => Value::Int(*k),
            MKey::Str(k) => Value::Str(k.clone()),
        }
    }
}

#[derive(Clone, Debug)]
enum Op {
    BeginRead,
    /// Read everything through reader `reader % open readers`: every key, column views at w = 0
    /// and at w = S * w_quarter / 4, and a vector search for (query, k).
    Read {
        reader: usize,
        w_quarter: u64,
        query: [usize; 2],
        k: usize,
    },
    DropReader(usize),
    BeginWrite,
    Insert(Tab, i64, u8),
    Update(Tab, i64, u8),
    Delete(Tab, i64),
    InsertBadRow(Tab, i64),
    WriterRead {
        w_quarter: u64,
        query: [usize; 2],
        k: usize,
    },
    Commit,
    Rollback,
}

fn tab() -> impl Strategy<Value = Tab> {
    prop_oneof![Just(Tab::P), Just(Tab::Q)]
}

fn op() -> impl Strategy<Value = Op> {
    let key = 0..KEYS;
    let query = [0..COORDS.len(), 0..COORDS.len()];
    prop_oneof![
        2 => Just(Op::BeginRead),
        3 => (any::<usize>(), 0..=4u64, query.clone(), 0..=6usize)
            .prop_map(|(reader, w_quarter, query, k)| Op::Read { reader, w_quarter, query, k }),
        1 => any::<usize>().prop_map(Op::DropReader),
        3 => Just(Op::BeginWrite),
        4 => (tab(), key.clone(), 0..25u8).prop_map(|(t, k, n)| Op::Insert(t, k, n)),
        3 => (tab(), key.clone(), 0..25u8).prop_map(|(t, k, n)| Op::Update(t, k, n)),
        2 => (tab(), key.clone()).prop_map(|(t, k)| Op::Delete(t, k)),
        1 => (tab(), key).prop_map(|(t, k)| Op::InsertBadRow(t, k)),
        2 => (0..=4u64, query, 0..=6usize)
            .prop_map(|(w_quarter, query, k)| Op::WriterRead { w_quarter, query, k }),
        2 => Just(Op::Commit),
        1 => Just(Op::Rollback),
    ]
}

/// One committed transaction: its LSN and each changed key's state after it (None: deleted).
struct Committed {
    lsn: u64,
    changes: Vec<(Tab, MKey, Option<Row>)>,
}

/// The oracle: every committed transaction, in LSN order.
#[derive(Default)]
struct Oracle {
    commits: Vec<Committed>,
}

impl Oracle {
    fn last(&self) -> u64 {
        self.commits.last().map_or(0, |c| c.lsn)
    }

    /// Each key of `t` written at or below `s`: the LSN and state of its newest version.
    fn versions(&self, t: Tab, s: u64) -> BTreeMap<MKey, (u64, Option<Row>)> {
        let mut out = BTreeMap::new();
        for c in self.commits.iter().take_while(|c| c.lsn <= s) {
            for (tt, k, state) in &c.changes {
                if *tt == t {
                    out.insert(k.clone(), (c.lsn, state.clone()));
                }
            }
        }
        out
    }

    /// The row of `k` in `t` at `s`.
    fn get(&self, t: Tab, k: &MKey, s: u64) -> Option<Row> {
        self.versions(t, s).remove(k).and_then(|(_, state)| state)
    }

    /// The column view (W, S] of `t`: rows and deleted keys, in key order.
    fn view(&self, t: Tab, w: u64, s: u64) -> (Vec<Row>, Vec<Value>) {
        let mut rows = Vec::new();
        let mut deleted = Vec::new();
        for (k, (lsn, state)) in self.versions(t, s) {
            if lsn > w {
                match state {
                    Some(row) => rows.push(row),
                    None => deleted.push(k.value()),
                }
            }
        }
        (rows, deleted)
    }

    /// The vector search over p's (W, S]: the k nearest keys by squared L2 distance, ties in key
    /// order, and the deleted keys.
    fn search(&self, w: u64, s: u64, query: &[f32], k: usize) -> (Vec<(Value, f32)>, Vec<Value>) {
        let (rows, deleted) = self.view(Tab::P, w, s);
        let mut ranked: Vec<(f32, usize, Value)> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let Value::Vector(v) = &row.values()[2] else {
                    unreachable!("p.e is a vector")
                };
                let d: f32 = v.iter().zip(query).map(|(a, b)| (a - b) * (a - b)).sum();
                (d, i, row.values()[0].clone())
            })
            .collect();
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        ranked.truncate(k);
        (
            ranked.into_iter().map(|(d, _, key)| (key, d)).collect(),
            deleted,
        )
    }
}

fn tables() -> Vec<(String, Schema)> {
    let p = Schema::new(
        vec![
            Column::new("k", DataType::Int, false),
            Column::new("v", DataType::Int, false),
            Column::new("e", DataType::Vector { dim: 2 }, false),
        ],
        ColId(0),
    )
    .unwrap();
    let q = Schema::new(
        vec![
            Column::new("k", DataType::Str, false),
            Column::new("x", DataType::Float, true),
        ],
        ColId(0),
    )
    .unwrap();
    vec![("p".to_string(), p), ("q".to_string(), q)]
}

/// A fresh, not-yet-existing directory for one case, removed on drop.
struct CaseDir(PathBuf);

impl CaseDir {
    fn new() -> CaseDir {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, AtomicOrdering::SeqCst);
        CaseDir(std::env::temp_dir().join(format!(
            "facet-snapshot-property-{}-{n}",
            std::process::id()
        )))
    }
}

impl Drop for CaseDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fail(msg: String) -> TestCaseError {
    TestCaseError::fail(msg)
}

fn coords(query: [usize; 2]) -> [f32; 2] {
    [COORDS[query[0]], COORDS[query[1]]]
}

/// The committed views at snapshot `s`, through `view` and `search` (closures, so readers and the
/// writer share the check): column views of both tables at w = 0 and at w = s * w_quarter / 4, and
/// a vector search on p.
#[allow(clippy::too_many_arguments)]
fn check_views(
    oracle: &Oracle,
    s: u64,
    w_quarter: u64,
    query: [usize; 2],
    k: usize,
    view: impl Fn(&str, Lsn) -> Result<(Vec<Row>, Vec<Value>), TxnError>,
    search: impl Fn(Lsn, &[f32], usize) -> Result<(Vec<(Value, f32)>, Vec<Value>), TxnError>,
    who: &str,
) -> Result<(), TestCaseError> {
    let w = s * w_quarter / 4;
    for t in [Tab::P, Tab::Q] {
        for at in [0, w] {
            let got = view(t.name(), Lsn(at))
                .map_err(|e| fail(format!("{who}: column_view({}, {at}): {e:?}", t.name())))?;
            let want = oracle.view(t, at, s);
            if got != want {
                return Err(fail(format!(
                    "{who} at S = {s}: column_view({}, {at}) = {got:?}, oracle {want:?}",
                    t.name()
                )));
            }
        }
    }
    let q = coords(query);
    let got = search(Lsn(w), &q, k).map_err(|e| fail(format!("{who}: vector_search: {e:?}")))?;
    let want = oracle.search(w, s, &q, k);
    if got.0.len() != want.0.len()
        || got.1 != want.1
        || got
            .0
            .iter()
            .zip(&want.0)
            .any(|(a, b)| a.0 != b.0 || a.1.to_bits() != b.1.to_bits())
    {
        return Err(fail(format!(
            "{who} at S = {s}: vector_search(w {w}, {q:?}, k {k}) = {got:?}, oracle {want:?}"
        )));
    }
    Ok(())
}

/// The open write transaction and what the oracle expects of it.
struct Writer<'a> {
    txn: WriteTxn<'a>,
    s: u64,
    /// Each written key's state after this transaction's writes (None: deleted).
    pending: BTreeMap<(Tab, MKey), Option<Row>>,
}

impl Writer<'_> {
    fn visible(&self, oracle: &Oracle, t: Tab, k: &MKey) -> Option<Row> {
        match self.pending.get(&(t, k.clone())) {
            Some(state) => state.clone(),
            None => oracle.get(t, k, self.s),
        }
    }

    fn check_gets(&self, oracle: &Oracle) -> Result<(), TestCaseError> {
        for t in [Tab::P, Tab::Q] {
            for k in 0..KEYS {
                let key = t.key(k);
                let got = self
                    .txn
                    .get(t.name(), &key.value())
                    .map_err(|e| fail(format!("writer get: {e:?}")))?;
                let want = self.visible(oracle, t, &key);
                if got != want {
                    return Err(fail(format!(
                        "writer at S = {}: get({}, {key:?}) = {got:?}, expected {want:?}",
                        self.s,
                        t.name()
                    )));
                }
            }
        }
        Ok(())
    }
}

fn check_reader(oracle: &Oracle, reader: &ReadTxn<'_>, s: u64) -> Result<(), TestCaseError> {
    for t in [Tab::P, Tab::Q] {
        for k in 0..KEYS {
            let key = t.key(k);
            let got = reader
                .get(t.name(), &key.value())
                .map_err(|e| fail(format!("reader get: {e:?}")))?;
            let want = oracle.get(t, &key, s);
            if got != want {
                return Err(fail(format!(
                    "reader at S = {s}: get({}, {key:?}) = {got:?}, oracle {want:?}",
                    t.name()
                )));
            }
        }
    }
    Ok(())
}

/// Runs one case: `ops` against a fresh Database and the oracle.
fn run_case(ops: &[Op]) -> Result<(), TestCaseError> {
    let dir = CaseDir::new();
    let options = CommitOptions {
        sync: SyncMode::Fsync,
        ..CommitOptions::default()
    };
    let db = Database::open(&dir.0, options, tables()).map_err(|e| fail(format!("open: {e:?}")))?;
    let mut oracle = Oracle::default();
    let mut readers: Vec<(ReadTxn<'_>, u64)> = Vec::new();
    let mut writer: Option<Writer<'_>> = None;

    for (step, op) in ops.iter().enumerate() {
        let at = |msg: String| fail(format!("step {step} ({op:?}): {msg}"));
        match op {
            Op::BeginRead => readers.push((db.begin_read(), oracle.last())),
            Op::Read {
                reader,
                w_quarter,
                query,
                k,
            } => {
                if readers.is_empty() {
                    continue;
                }
                let (txn, s) = &readers[reader % readers.len()];
                check_reader(&oracle, txn, *s).map_err(|e| at(e.to_string()))?;
                check_views(
                    &oracle,
                    *s,
                    *w_quarter,
                    *query,
                    *k,
                    |t, w| {
                        txn.column_view(t, w)
                            .map(|v| (v.rows.to_rows(), v.deleted.clone()))
                    },
                    |w, q, k| {
                        txn.vector_search("p", w, ColId(2), q, k)
                            .map(|h| (h.hits, h.deleted))
                    },
                    "reader",
                )
                .map_err(|e| at(e.to_string()))?;
            }
            Op::DropReader(i) => {
                if !readers.is_empty() {
                    let n = readers.len();
                    readers.remove(i % n);
                }
            }
            Op::BeginWrite => {
                if writer.is_none() {
                    writer = Some(Writer {
                        txn: db.begin_write(),
                        s: oracle.last(),
                        pending: BTreeMap::new(),
                    });
                }
            }
            Op::Insert(t, k, n) | Op::Update(t, k, n) => {
                let Some(w) = writer.as_mut() else { continue };
                let key = t.key(*k);
                let row = t.row(*k, *n);
                let exists = w.visible(&oracle, *t, &key).is_some();
                let is_insert = matches!(op, Op::Insert(..));
                let result = if is_insert {
                    w.txn.insert(t.name(), row.clone())
                } else {
                    w.txn.update(t.name(), row.clone())
                };
                match (is_insert, exists, result) {
                    (true, false, Ok(())) | (false, true, Ok(())) => {
                        w.pending.insert((*t, key), Some(row));
                    }
                    (true, true, Err(TxnError::DuplicateKey(_)))
                    | (false, false, Err(TxnError::KeyNotFound(_))) => {}
                    (_, _, r) => return Err(at(format!("exists = {exists}: got {r:?}"))),
                }
                w.check_gets(&oracle).map_err(|e| at(e.to_string()))?;
            }
            Op::Delete(t, k) => {
                let Some(w) = writer.as_mut() else { continue };
                let key = t.key(*k);
                let exists = w.visible(&oracle, *t, &key).is_some();
                match (exists, w.txn.delete(t.name(), key.value())) {
                    (true, Ok(())) => {
                        w.pending.insert((*t, key), None);
                    }
                    (false, Err(TxnError::KeyNotFound(_))) => {}
                    (_, r) => return Err(at(format!("exists = {exists}: got {r:?}"))),
                }
                w.check_gets(&oracle).map_err(|e| at(e.to_string()))?;
            }
            Op::InsertBadRow(t, k) => {
                let Some(w) = writer.as_mut() else { continue };
                match w.txn.insert(t.name(), t.bad_row(*k)) {
                    Err(TxnError::BadRow(_)) => {}
                    r => return Err(at(format!("a mistyped row: got {r:?}"))),
                }
                w.check_gets(&oracle).map_err(|e| at(e.to_string()))?;
            }
            Op::WriterRead {
                w_quarter,
                query,
                k,
            } => {
                let Some(w) = writer.as_ref() else { continue };
                w.check_gets(&oracle).map_err(|e| at(e.to_string()))?;
                let txn = &w.txn;
                check_views(
                    &oracle,
                    w.s,
                    *w_quarter,
                    *query,
                    *k,
                    |t, wl| {
                        txn.column_view(t, wl)
                            .map(|v| (v.rows.to_rows(), v.deleted.clone()))
                    },
                    |wl, q, k| {
                        txn.vector_search("p", wl, ColId(2), q, k)
                            .map(|h| (h.hits, h.deleted))
                    },
                    "writer",
                )
                .map_err(|e| at(e.to_string()))?;
            }
            Op::Commit => {
                let Some(w) = writer.take() else { continue };
                let mut changes = Vec::new();
                for ((t, key), state) in &w.pending {
                    let before = oracle.get(*t, key, w.s).is_some();
                    if before || state.is_some() {
                        changes.push((*t, key.clone(), state.clone()));
                    }
                }
                let lsn = w.txn.commit().map_err(|e| at(format!("commit: {e:?}")))?;
                if changes.is_empty() {
                    if lsn != Lsn(w.s) {
                        return Err(at(format!(
                            "a commit with no change returned {lsn:?}, expected its S {}",
                            w.s
                        )));
                    }
                } else {
                    let want = oracle.last() + 1;
                    if lsn != Lsn(want) {
                        return Err(at(format!("commit returned {lsn:?}, expected Lsn({want})")));
                    }
                    oracle.commits.push(Committed { lsn: want, changes });
                }
                if db.last_durable() != Lsn(oracle.last()) {
                    return Err(at(format!(
                        "last_durable {:?}, expected Lsn({})",
                        db.last_durable(),
                        oracle.last()
                    )));
                }
            }
            Op::Rollback => {
                writer = None;
                if db.last_durable() != Lsn(oracle.last()) {
                    return Err(at(format!(
                        "a rollback changed last_durable to {:?}",
                        db.last_durable()
                    )));
                }
            }
        }
    }
    // Every reader still open reads its snapshot at the end, after every later commit.
    for (txn, s) in &readers {
        check_reader(&oracle, txn, *s).map_err(|e| fail(format!("at the end: {e}")))?;
    }
    drop(writer);
    drop(readers);
    Ok(())
}

/// 10,000 cases take several minutes (each opens a Database, whose catalogue write is synced), so
/// debug builds (`cargo test --workspace`) skip it; the release run is the one that counts
/// (`cargo test -p facet-engine --release --test snapshot_property`, run by the phase 2 gate).
#[test]
#[cfg_attr(debug_assertions, ignore = "10,000 cases: run in release")]
fn snapshot_reads_equal_a_replay_of_the_committed_changes() {
    let config = Config {
        cases: CASES,
        failure_persistence: None,
        ..Config::default()
    };
    let mut runner = TestRunner::new(config);
    let result = runner.run(&prop::collection::vec(op(), 0..=MAX_OPS), |ops| {
        run_case(&ops)
    });
    if let Err(e) = result {
        panic!("snapshot property failed: {e}");
    }
    println!("snapshot property: {CASES} cases passed");
}
