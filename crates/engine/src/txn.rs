//! Transactions with snapshot isolation: any number of readers, one writer at a time.
//!
//! Every transaction reads one snapshot S, the log's last durable LSN when it began, and pins it
//! for its whole life. A write transaction first takes the writer slot, so its S includes every
//! earlier commit; it keeps its writes pending, checked one by one, and [`WriteTxn::commit`]
//! writes them as one log record, durable before it is applied and acknowledged.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, MutexGuard, PoisonError};

use facet_core::{cmp_values, ChangeBatch, ColId, Commit, Lsn, Row, RowError, TableId, Value};
use facet_delta::{ColumnView, DeltaError, VectorHits};
use facet_log::LogError;

use crate::database::{apply_commit, lock, read, Database};

/// Why a read or a write inside a transaction was refused. A refused write changes nothing.
#[derive(Debug)]
pub enum TxnError {
    /// No table has this name.
    UnknownTable(String),
    /// An insert of a key that exists at the snapshot or was written by this transaction.
    DuplicateKey(Value),
    /// An update or delete of a key that does not exist at the snapshot plus this transaction's
    /// writes.
    KeyNotFound(Value),
    /// A row that does not fit the table's schema.
    BadRow(RowError),
    /// A deleted key that is not a value of the table's primary-key type.
    BadKey(Value),
    /// A column view or vector search the delta refused (a range or query it cannot answer).
    Delta(DeltaError),
}

impl fmt::Display for TxnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TxnError::UnknownTable(name) => write!(f, "no table is named {name:?}"),
            TxnError::DuplicateKey(key) => write!(f, "key {key:?} already exists"),
            TxnError::KeyNotFound(key) => write!(f, "key {key:?} does not exist"),
            TxnError::BadRow(e) => write!(f, "row does not fit the schema: {e:?}"),
            TxnError::BadKey(key) => write!(f, "{key:?} is not a valid primary key"),
            TxnError::Delta(e) => write!(f, "delta: {e}"),
        }
    }
}

impl std::error::Error for TxnError {}

/// One transaction's hold on its snapshot LSN, released when dropped.
struct Pin<'a> {
    db: &'a Database,
    s: Lsn,
}

impl<'a> Pin<'a> {
    /// Pins the log's last durable LSN, read under the pin lock so the pin set never misses it.
    fn take(db: &'a Database) -> Pin<'a> {
        let mut pins = lock(&db.pins);
        let s = db.last_durable();
        *pins.entry(s).or_insert(0) += 1;
        Pin { db, s }
    }

    /// Blocks until every commit up to S is applied to the deltas.
    fn wait_until_applied(&self) {
        self.db.wait_until_applied(self.s);
    }

    fn table(&self, name: &str) -> Result<usize, TxnError> {
        self.db
            .table(name)
            .ok_or_else(|| TxnError::UnknownTable(name.to_string()))
    }

    fn column_view(&self, table: &str, w: Lsn) -> Result<Arc<ColumnView>, TxnError> {
        let t = self.table(table)?;
        let deltas = read(&self.db.deltas);
        // Versions at or below the table's trim point are in the base, not the delta.
        deltas[t]
            .column_view(w.max(deltas[t].trimmed()), self.s)
            .map_err(TxnError::Delta)
    }

    fn vector_search(
        &self,
        table: &str,
        w: Lsn,
        col: ColId,
        query: &[f32],
        k: usize,
    ) -> Result<VectorHits, TxnError> {
        let t = self.table(table)?;
        let deltas = read(&self.db.deltas);
        deltas[t]
            .vector_search(w.max(deltas[t].trimmed()), self.s, col, query, k)
            .map_err(TxnError::Delta)
    }
}

impl Drop for Pin<'_> {
    fn drop(&mut self) {
        let mut pins = lock(&self.db.pins);
        if let Some(n) = pins.get_mut(&self.s) {
            *n -= 1;
            if *n == 0 {
                pins.remove(&self.s);
            }
        }
    }
}

/// A read-only transaction at one snapshot; see [`Database::begin_read`].
pub struct ReadTxn<'a> {
    pin: Pin<'a>,
}

impl ReadTxn<'_> {
    /// The snapshot LSN, for tests.
    #[cfg(test)]
    pub(crate) fn lsn(&self) -> Lsn {
        self.pin.s
    }

    /// The row with primary key `key` in `table` at the snapshot, or `None`.
    pub fn get(&self, table: &str, key: &Value) -> Result<Option<Row>, TxnError> {
        let t = self.pin.table(table)?;
        Ok(self.pin.db.committed(t, key, self.pin.s))
    }

    /// The changes to `table` in (W, S] as one column view (see `DeltaStore::column_view`).
    pub fn column_view(&self, table: &str, w: Lsn) -> Result<Arc<ColumnView>, TxnError> {
        self.pin.column_view(table, w)
    }

    /// The `k` keys of `table` nearest to `query` in (W, S] (see `DeltaStore::vector_search`).
    pub fn vector_search(
        &self,
        table: &str,
        w: Lsn,
        col: ColId,
        query: &[f32],
        k: usize,
    ) -> Result<VectorHits, TxnError> {
        self.pin.vector_search(table, w, col, query, k)
    }
}

/// A primary key ordered by [`cmp_values`], so pending writes can be a map.
#[derive(Debug)]
struct Key(Value);

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        cmp_values(&self.0, &other.0)
    }
}

/// The write transaction; see [`Database::begin_write`]. Dropping it without
/// [`commit`](WriteTxn::commit) discards its writes.
pub struct WriteTxn<'a> {
    pin: Pin<'a>,
    _slot: MutexGuard<'a, ()>,
    /// Per table, each written key's state after this transaction's writes (`None`: deleted).
    pending: Vec<BTreeMap<Key, Option<Row>>>,
}

impl WriteTxn<'_> {
    /// The row with primary key `key` in `table`: this transaction's own write if it made one,
    /// else the snapshot's.
    pub fn get(&self, table: &str, key: &Value) -> Result<Option<Row>, TxnError> {
        let t = self.pin.table(table)?;
        Ok(self.visible(t, key))
    }

    fn visible(&self, t: usize, key: &Value) -> Option<Row> {
        match self.pending[t].get(&Key(key.clone())) {
            Some(state) => state.clone(),
            None => self.pin.db.committed(t, key, self.pin.s),
        }
    }

    /// The table position and primary key of `row`, after checking it fits the table's schema.
    fn checked(&self, table: &str, row: &Row) -> Result<(usize, Value), TxnError> {
        let t = self.pin.table(table)?;
        let schema = &self.pin.db.tables[t].1;
        schema.validate(row).map_err(TxnError::BadRow)?;
        let key = row.key(schema).expect("a validated row has its key");
        Ok((t, key.clone()))
    }

    /// Inserts `row` into `table`. Refused if it does not fit the schema or its key exists.
    pub fn insert(&mut self, table: &str, row: Row) -> Result<(), TxnError> {
        let (t, key) = self.checked(table, &row)?;
        if self.visible(t, &key).is_some() {
            return Err(TxnError::DuplicateKey(key));
        }
        self.pending[t].insert(Key(key), Some(row));
        Ok(())
    }

    /// Replaces the row with `row`'s key in `table`. Refused if it does not fit the schema or its
    /// key does not exist.
    pub fn update(&mut self, table: &str, row: Row) -> Result<(), TxnError> {
        let (t, key) = self.checked(table, &row)?;
        if self.visible(t, &key).is_none() {
            return Err(TxnError::KeyNotFound(key));
        }
        self.pending[t].insert(Key(key), Some(row));
        Ok(())
    }

    /// Deletes the row with primary key `key` from `table`. Refused if `key` is not of the key
    /// type or does not exist.
    pub fn delete(&mut self, table: &str, key: Value) -> Result<(), TxnError> {
        let t = self.pin.table(table)?;
        let schema = &self.pin.db.tables[t].1;
        let column = &schema.columns()[schema.primary_key().index()];
        if !key.fits(column.data_type, column.nullable) {
            return Err(TxnError::BadKey(key));
        }
        if self.visible(t, &key).is_none() {
            return Err(TxnError::KeyNotFound(key));
        }
        self.pending[t].insert(Key(key), None);
        Ok(())
    }

    /// The committed changes to `table` in (W, S] as one column view, without this transaction's
    /// pending writes.
    pub fn column_view(&self, table: &str, w: Lsn) -> Result<Arc<ColumnView>, TxnError> {
        self.pin.column_view(table, w)
    }

    /// The committed `k` keys of `table` nearest to `query` in (W, S], without this transaction's
    /// pending writes.
    pub fn vector_search(
        &self,
        table: &str,
        w: Lsn,
        col: ColId,
        query: &[f32],
        k: usize,
    ) -> Result<VectorHits, TxnError> {
        self.pin.vector_search(table, w, col, query, k)
    }

    /// Writes every pending change as one log record, waits until it is durable, applies it, and
    /// returns its LSN. A transaction that changes nothing writes no record and returns its
    /// snapshot LSN. Fails only if the log cannot be written or synced; nothing is applied then.
    pub fn commit(self) -> Result<Lsn, LogError> {
        let commit = self.fold();
        if commit.tables.is_empty() {
            return Ok(self.pin.s);
        }
        let lsn = self.pin.db.log.append_commit(&commit)?;
        let db = self.pin.db;
        let logged = Commit { lsn, ..commit };
        apply_commit(
            &mut db.deltas.write().unwrap_or_else(PoisonError::into_inner),
            &logged,
        )
        .expect("every write was checked against the snapshot this writer holds");
        // Release this writer's pin (and the writer slot) before anyone can see the commit as
        // applied: an advance woken by it must not find the finished writer's snapshot still
        // pinned. A writer or reader that begins meanwhile waits for the apply.
        drop(self);
        *lock(&db.applied) = lsn;
        db.applied_changed.notify_all();
        Ok(lsn)
    }

    /// The pending writes as one batch per changed table, in table order: each key's final state
    /// against the snapshot is an insert, an update, a delete or nothing.
    fn fold(&self) -> Commit {
        let mut commit = Commit::new(Lsn::ZERO);
        for (t, writes) in self.pending.iter().enumerate() {
            let mut batch = ChangeBatch::new(Lsn::ZERO);
            for (Key(key), state) in writes {
                let before = self.pin.db.committed(t, key, self.pin.s).is_some();
                match (before, state) {
                    (false, Some(row)) => batch.inserts.push(row.clone()),
                    (true, Some(row)) => batch.updates.push(row.clone()),
                    (true, None) => batch.deletes.push(key.clone()),
                    (false, None) => {}
                }
            }
            if !(batch.inserts.is_empty() && batch.updates.is_empty() && batch.deletes.is_empty()) {
                commit.tables.push((TableId(t as u32), batch));
            }
        }
        commit
    }
}

impl Database {
    /// Begins a read-only transaction at S = [`last_durable`](Database::last_durable). It never
    /// waits for the writer; it waits only until the commits up to S, already durable, are
    /// applied.
    pub fn begin_read(&self) -> ReadTxn<'_> {
        let pin = Pin::take(self);
        pin.wait_until_applied();
        ReadTxn { pin }
    }

    /// Begins the write transaction, blocking while another one is open. Its snapshot is taken
    /// after it holds the writer slot, so it includes every earlier commit.
    pub fn begin_write(&self) -> WriteTxn<'_> {
        let slot = lock(&self.writer);
        let pin = Pin::take(self);
        pin.wait_until_applied();
        WriteTxn {
            pin,
            _slot: slot,
            pending: self.tables.iter().map(|_| BTreeMap::new()).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Duration;

    use facet_core::{Column, DataType, Schema};
    use facet_log::Record;

    use super::*;
    use crate::database::tests::{options, TempDir};

    const LONG: Duration = Duration::from_secs(10);

    /// t0(k Int, v Int) and t1(k Int, e Vector dim 2).
    fn open(dir: &TempDir) -> Database {
        let t0 = Schema::new(
            vec![
                Column::new("k", DataType::Int, false),
                Column::new("v", DataType::Int, false),
            ],
            ColId(0),
        )
        .unwrap();
        let t1 = Schema::new(
            vec![
                Column::new("k", DataType::Int, false),
                Column::new("e", DataType::Vector { dim: 2 }, false),
            ],
            ColId(0),
        )
        .unwrap();
        Database::open(
            dir.path(),
            options(),
            vec![("t0".into(), t0), ("t1".into(), t1)],
        )
        .unwrap()
    }

    fn r(k: i64, v: i64) -> Row {
        Row::new(vec![Value::Int(k), Value::Int(v)])
    }

    fn e(k: i64, x: f32) -> Row {
        Row::new(vec![Value::Int(k), Value::Vector(vec![x, 0.0])])
    }

    fn pins(db: &Database) -> Vec<(u64, usize)> {
        lock(&db.pins).iter().map(|(l, n)| (l.0, *n)).collect()
    }

    /// The last commit in the log, its batches by table.
    fn last_commit(db: &Database) -> Commit {
        let records: Vec<Record> = db
            .log
            .read_records_from(Lsn(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        match records.last() {
            Some(Record::Commit(c)) => c.clone(),
            other => panic!("last record: {other:?}"),
        }
    }

    fn batch(lsn: u64, inserts: Vec<Row>, updates: Vec<Row>, deletes: Vec<i64>) -> ChangeBatch {
        let mut b = ChangeBatch::new(Lsn(lsn));
        b.inserts = inserts;
        b.updates = updates;
        b.deletes = deletes.into_iter().map(Value::Int).collect();
        b
    }

    #[test]
    fn every_open_transaction_pins_its_snapshot_until_dropped() {
        let dir = TempDir::new("pins");
        let db = open(&dir);
        let r1 = db.begin_read();
        let r2 = db.begin_read();
        assert_eq!(pins(&db), [(0, 2)]);
        let mut w = db.begin_write();
        assert_eq!(pins(&db), [(0, 3)]);
        w.insert("t0", r(1, 1)).unwrap();
        assert_eq!(w.commit().unwrap(), Lsn(1));
        assert_eq!(pins(&db), [(0, 2)], "a committed writer releases its pin");
        let r3 = db.begin_read();
        assert_eq!(pins(&db), [(0, 2), (1, 1)]);
        drop(r1);
        assert_eq!(pins(&db), [(0, 1), (1, 1)]);
        drop((r2, r3));
        assert_eq!(pins(&db), []);
        drop(db.begin_write());
        assert_eq!(pins(&db), [], "a dropped writer releases its pin");
    }

    #[test]
    fn a_reader_waits_until_its_durable_snapshot_is_applied() {
        let dir = TempDir::new("wait");
        let db = Arc::new(open(&dir));
        // A commit that is durable but not yet applied: what a reader can meet mid-commit.
        let mut c = Commit::new(Lsn::ZERO);
        c.tables
            .push((TableId(0), batch(0, vec![r(5, 50)], vec![], vec![])));
        let lsn = db.log.append_commit(&c).unwrap();
        assert_eq!(db.last_durable(), Lsn(1));
        let (tx, rx) = mpsc::channel();
        let reader_db = Arc::clone(&db);
        std::thread::spawn(move || {
            let reader = reader_db.begin_read();
            let _ = tx.send(reader.get("t0", &Value::Int(5)).unwrap());
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(200)),
            Err(RecvTimeoutError::Timeout)
        );
        let logged = Commit { lsn, ..c };
        apply_commit(&mut db.deltas.write().unwrap(), &logged).unwrap();
        *lock(&db.applied) = lsn;
        db.applied_changed.notify_all();
        assert_eq!(rx.recv_timeout(LONG).unwrap(), Some(r(5, 50)));
    }

    #[test]
    fn pending_writes_fold_into_one_change_per_key_against_the_snapshot() {
        let dir = TempDir::new("fold");
        let db = open(&dir);
        let mut w = db.begin_write();
        for k in [1, 2, 3] {
            w.insert("t0", r(k, k)).unwrap();
        }
        w.commit().unwrap();

        let mut w = db.begin_write();
        w.insert("t0", r(10, 1)).unwrap(); // insert then update → one insert
        w.update("t0", r(10, 2)).unwrap();
        w.insert("t0", r(11, 1)).unwrap(); // insert then delete → nothing
        w.delete("t0", Value::Int(11)).unwrap();
        w.delete("t0", Value::Int(1)).unwrap(); // delete then insert → one update
        w.insert("t0", r(1, 9)).unwrap();
        w.update("t0", r(2, 7)).unwrap(); // update twice → the last update
        w.update("t0", r(2, 8)).unwrap();
        w.delete("t0", Value::Int(3)).unwrap(); // delete → delete
        w.insert("t1", e(4, 1.0)).unwrap();
        assert_eq!(w.commit().unwrap(), Lsn(2));
        let c = last_commit(&db);
        assert_eq!(
            c.tables,
            vec![
                (
                    TableId(0),
                    batch(2, vec![r(10, 2)], vec![r(1, 9), r(2, 8)], vec![3])
                ),
                (TableId(1), batch(2, vec![e(4, 1.0)], vec![], vec![])),
            ]
        );

        let mut w = db.begin_write();
        w.insert("t0", r(20, 1)).unwrap();
        w.delete("t0", Value::Int(20)).unwrap();
        assert_eq!(
            w.commit().unwrap(),
            Lsn(2),
            "writes that cancel out commit nothing"
        );
        assert_eq!(db.last_durable(), Lsn(2));
        let read = db.begin_read();
        let got: Vec<_> = [1, 2, 3, 10, 11, 20]
            .iter()
            .map(|k| read.get("t0", &Value::Int(*k)).unwrap())
            .collect();
        assert_eq!(
            got,
            [
                Some(r(1, 9)),
                Some(r(2, 8)),
                None,
                Some(r(10, 2)),
                None,
                None
            ]
        );
    }

    #[test]
    fn a_delete_key_of_the_wrong_type_is_refused_and_changes_nothing() {
        let dir = TempDir::new("bad-key");
        let db = open(&dir);
        let mut w = db.begin_write();
        w.insert("t0", r(1, 1)).unwrap();
        for key in [Value::Str("1".into()), Value::Null, Value::Float(1.0)] {
            assert!(matches!(w.delete("t0", key.clone()), Err(TxnError::BadKey(k)) if k == key));
        }
        assert_eq!(w.get("t0", &Value::Int(1)).unwrap(), Some(r(1, 1)));
        assert!(
            matches!(w.get("nope", &Value::Int(1)), Err(TxnError::UnknownTable(n)) if n == "nope")
        );
        assert_eq!(w.commit().unwrap(), Lsn(1));
    }

    #[test]
    fn column_views_and_vector_searches_read_the_committed_snapshot_only() {
        let dir = TempDir::new("views");
        let db = open(&dir);
        let mut w = db.begin_write();
        w.insert("t1", e(1, 1.0)).unwrap();
        w.insert("t1", e(2, 5.0)).unwrap();
        w.commit().unwrap();
        let reader = db.begin_read();

        let mut w = db.begin_write();
        w.insert("t1", e(3, 0.0)).unwrap();
        w.delete("t1", Value::Int(1)).unwrap();
        for (what, view, hits) in [
            (
                "reader",
                reader.column_view("t1", Lsn(0)),
                reader.vector_search("t1", Lsn(0), ColId(1), &[0.0, 0.0], 5),
            ),
            (
                "writer",
                w.column_view("t1", Lsn(0)),
                w.vector_search("t1", Lsn(0), ColId(1), &[0.0, 0.0], 5),
            ),
        ] {
            assert_eq!(
                view.unwrap().rows.to_rows(),
                [e(1, 1.0), e(2, 5.0)],
                "{what}: committed rows only"
            );
            let keys: Vec<Value> = hits.unwrap().hits.into_iter().map(|(k, _)| k).collect();
            assert_eq!(
                keys,
                [Value::Int(1), Value::Int(2)],
                "{what}: nearest first, pending writes ignored"
            );
        }
        assert!(matches!(
            reader.column_view("nope", Lsn(0)),
            Err(TxnError::UnknownTable(_))
        ));
        assert!(matches!(
            w.column_view("t1", Lsn(2)),
            Err(TxnError::Delta(DeltaError::RangeReversed { .. }))
        ));
        assert!(matches!(
            reader.vector_search("t1", Lsn(0), ColId(0), &[0.0, 0.0], 1),
            Err(TxnError::Delta(DeltaError::NotVectorColumn(ColId(0))))
        ));
        assert!(matches!(
            w.vector_search("nope", Lsn(0), ColId(1), &[0.0, 0.0], 1),
            Err(TxnError::UnknownTable(_))
        ));
    }

    #[test]
    fn a_panic_with_the_writer_open_frees_the_writer_slot() {
        let dir = TempDir::new("panic");
        let db = Arc::new(open(&dir));
        let crasher = Arc::clone(&db);
        let crashed = std::thread::spawn(move || {
            let mut w = crasher.begin_write();
            w.insert("t0", r(1, 1)).unwrap();
            panic!("writer crashes mid-transaction");
        })
        .join();
        assert!(crashed.is_err());
        let (tx, rx) = mpsc::channel();
        let next = Arc::clone(&db);
        let second = std::thread::spawn(move || {
            let w = next.begin_write();
            let _ = tx.send(w.get("t0", &Value::Int(1)).unwrap());
        });
        assert_eq!(
            rx.recv_timeout(LONG)
                .expect("begin_write blocked after a panic"),
            None
        );
        // The second writer drops its pin only after sending, so wait for it before counting pins.
        second.join().unwrap();
        assert_eq!(db.last_durable(), Lsn(0));
        assert_eq!(pins(&db), []);
    }
}
