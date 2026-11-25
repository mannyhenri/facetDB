//! The Database handle: named tables over one log, with one delta per table.
//!
//! [`Database::open`] checks the table list against the catalogue file (writing it on first open),
//! opens the log in `<dir>/log/` and replays every multi-table commit it holds into the tables'
//! deltas. Transactions ([`crate::ReadTxn`], [`crate::WriteTxn`]) read and write through it.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard};

use facet_core::{ChangeBatch, Commit, Lsn, Row, Schema, TableId, Value};
use facet_delta::{DeltaError, DeltaRead, DeltaStore};
use facet_log::{CommitOptions, GroupCommitLog, LogError, Record};

use crate::catalogue::{self, Stored};
use crate::watermark::Layout;

/// The log's directory inside the database directory.
const LOG_DIR: &str = "log";

/// Why [`Database::open`] failed. Every refusal before the log is opened changes no file.
#[derive(Debug)]
pub enum DbError {
    /// The table list is empty.
    NoTables,
    /// Two tables in the list have this name.
    DuplicateTable(String),
    /// The list is too large for the catalogue format (a count or length over u32::MAX).
    CatalogueTooLarge(&'static str),
    /// The list differs from the one the database was created with.
    CatalogueMismatch,
    /// The catalogue file fails its checksum.
    CatalogueDamaged,
    /// The directory holds a log but no catalogue, so its tables are unknown.
    CatalogueMissing,
    /// Reading or writing the catalogue failed.
    Io(io::Error),
    /// The log could not be opened or read.
    Log(LogError),
    /// The log holds a single-table batch record, which names no table.
    PlainBatch { lsn: Lsn },
    /// A logged commit names a table the list does not have.
    UnknownTableId { lsn: Lsn, table: TableId },
    /// A logged commit's batch for `table` does not apply to that table's delta.
    Replay {
        lsn: Lsn,
        table: TableId,
        error: DeltaError,
    },
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbError::NoTables => write!(f, "a database needs at least one table"),
            DbError::DuplicateTable(name) => write!(f, "two tables are named {name:?}"),
            DbError::CatalogueTooLarge(reason) => write!(f, "table list too large: {reason}"),
            DbError::CatalogueMismatch => {
                write!(
                    f,
                    "the table list differs from the one the database was created with"
                )
            }
            DbError::CatalogueDamaged => write!(f, "the catalogue file fails its checksum"),
            DbError::CatalogueMissing => write!(f, "the directory holds a log but no catalogue"),
            DbError::Io(e) => write!(f, "catalogue I/O error: {e}"),
            DbError::Log(e) => write!(f, "log: {e}"),
            DbError::PlainBatch { lsn } => {
                write!(
                    f,
                    "the log record at LSN {} is a batch, not a commit",
                    lsn.0
                )
            }
            DbError::UnknownTableId { lsn, table } => write!(
                f,
                "the commit at LSN {} names table {}, which the list does not have",
                lsn.0, table.0
            ),
            DbError::Replay { lsn, table, error } => write!(
                f,
                "the commit at LSN {} does not apply to table {}: {error}",
                lsn.0, table.0
            ),
        }
    }
}

impl std::error::Error for DbError {}

impl From<io::Error> for DbError {
    fn from(e: io::Error) -> Self {
        DbError::Io(e)
    }
}

/// An open database. See the module docs.
pub struct Database {
    pub(crate) log: GroupCommitLog,
    pub(crate) tables: Vec<(String, Schema)>,
    pub(crate) deltas: RwLock<Vec<DeltaStore>>,
    /// Held by the one open write transaction.
    pub(crate) writer: Mutex<()>,
    /// The snapshot LSNs of open transactions, with how many hold each.
    pub(crate) pins: Mutex<BTreeMap<Lsn, usize>>,
    /// The last LSN applied to every delta; readers wait for it to reach their S.
    pub(crate) applied: Mutex<Lsn>,
    pub(crate) applied_changed: Condvar,
    /// The registered layouts, by [`crate::LayoutId`].
    pub(crate) layouts: Mutex<Vec<Layout>>,
}

impl Database {
    /// Opens the database in `dir` with `tables`, in order; a table's position is its [`TableId`].
    /// A new directory gets a catalogue of the list; an existing one must have been created with
    /// exactly this list (names, order, every column's name, type and nullability, the key column).
    /// Then the log is opened (recovering a torn tail, see
    /// [`GroupCommitLog::open`]) and every logged commit is replayed.
    pub fn open(
        dir: &Path,
        options: CommitOptions,
        tables: Vec<(String, Schema)>,
    ) -> Result<Database, DbError> {
        if tables.is_empty() {
            return Err(DbError::NoTables);
        }
        for (i, (name, _)) in tables.iter().enumerate() {
            if tables[..i].iter().any(|(other, _)| other == name) {
                return Err(DbError::DuplicateTable(name.clone()));
            }
        }
        let encoded = catalogue::encode(&tables).map_err(DbError::CatalogueTooLarge)?;
        let log_dir = dir.join(LOG_DIR);
        match catalogue::check(dir, &encoded)? {
            Stored::Same => {}
            Stored::Different => return Err(DbError::CatalogueMismatch),
            Stored::Damaged => return Err(DbError::CatalogueDamaged),
            Stored::Missing if log_dir.exists() => return Err(DbError::CatalogueMissing),
            Stored::Missing => catalogue::write(dir, &encoded)?,
        }
        let log = GroupCommitLog::open(&log_dir, options).map_err(DbError::Log)?;
        let mut deltas: Vec<DeltaStore> = tables
            .iter()
            .map(|(_, schema)| DeltaStore::new(schema.clone()))
            .collect();
        let mut applied = Lsn::ZERO;
        for record in log.read_records_from(Lsn(1)).map_err(DbError::Log)? {
            match record.map_err(DbError::Log)? {
                Record::Batch(batch) => return Err(DbError::PlainBatch { lsn: batch.lsn }),
                Record::Commit(commit) => {
                    apply_commit(&mut deltas, &commit)?;
                    applied = commit.lsn;
                }
            }
        }
        Ok(Database {
            log,
            tables,
            deltas: RwLock::new(deltas),
            writer: Mutex::new(()),
            pins: Mutex::new(BTreeMap::new()),
            applied: Mutex::new(applied),
            applied_changed: Condvar::new(),
            layouts: Mutex::new(Vec::new()),
        })
    }

    /// The highest LSN on disk: every commit acknowledged so far is at or below it.
    pub fn last_durable(&self) -> Lsn {
        self.log.last_durable()
    }

    /// Blocks until every commit up to `lsn` is applied to the deltas.
    pub(crate) fn wait_until_applied(&self, lsn: Lsn) {
        let mut applied = lock(&self.applied);
        while *applied < lsn {
            applied = self
                .applied_changed
                .wait(applied)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// The position of the table called `name`.
    pub(crate) fn table(&self, name: &str) -> Option<usize> {
        self.tables.iter().position(|(n, _)| n == name)
    }

    /// The committed row of `key` in table `t` at `s`, if it exists there.
    pub(crate) fn committed(&self, t: usize, key: &Value, s: Lsn) -> Option<Row> {
        match read(&self.deltas)[t].get(key, s) {
            DeltaRead::Found(row) => Some(row.clone()),
            DeltaRead::Deleted | DeltaRead::NotInDelta => None,
        }
    }
}

// Every critical section leaves its data valid (each change is one call), so a lock poisoned by a
// panicking holder is still safe to use.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn read<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(PoisonError::into_inner)
}

/// Applies `commit` to the deltas at its LSN: each table batch to its table, and an empty batch to
/// every other table, so every delta has applied exactly the commit's LSN and a read at it never
/// finds a delta behind.
pub(crate) fn apply_commit(deltas: &mut [DeltaStore], commit: &Commit) -> Result<(), DbError> {
    let lsn = commit.lsn;
    let mut touched = vec![false; deltas.len()];
    for (table, batch) in &commit.tables {
        let delta = deltas
            .get_mut(table.0 as usize)
            .ok_or(DbError::UnknownTableId { lsn, table: *table })?;
        let mut batch = batch.clone();
        batch.lsn = lsn;
        delta.apply(&batch).map_err(|error| DbError::Replay {
            lsn,
            table: *table,
            error,
        })?;
        touched[table.0 as usize] = true;
    }
    for (i, delta) in deltas.iter_mut().enumerate() {
        if !touched[i] {
            delta
                .apply(&ChangeBatch::new(lsn))
                .map_err(|error| DbError::Replay {
                    lsn,
                    table: TableId(i as u32),
                    error,
                })?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use facet_core::{ColId, Column, DataType, Row, Value};
    use facet_delta::DeltaRead;
    use facet_log::SyncMode;

    use super::*;

    /// A fresh, not-yet-existing directory under the system temp dir, removed on drop.
    pub(crate) struct TempDir(PathBuf);
    impl TempDir {
        pub(crate) fn new(tag: &str) -> TempDir {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            TempDir(
                std::env::temp_dir()
                    .join(format!("facet-engine-{tag}-{}-{nanos}", std::process::id())),
            )
        }
        pub(crate) fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub(crate) fn options() -> CommitOptions {
        CommitOptions {
            sync: SyncMode::Fsync,
            ..Default::default()
        }
    }

    fn table(name: &str, cols: &[&str]) -> (String, Schema) {
        let cols = cols
            .iter()
            .map(|c| Column::new(*c, DataType::Int, false))
            .collect();
        (name.to_string(), Schema::new(cols, ColId(0)).unwrap())
    }

    /// t0(k, v) and t1(k, a, b), all Int.
    fn two() -> Vec<(String, Schema)> {
        vec![table("t0", &["k", "v"]), table("t1", &["k", "a", "b"])]
    }

    fn r(vals: &[i64]) -> Row {
        Row::new(vals.iter().map(|v| Value::Int(*v)).collect())
    }

    /// Every file under `dir`, by path relative to it, with its bytes.
    fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    let rel = path.strip_prefix(root).unwrap().to_path_buf();
                    out.insert(rel, fs::read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    fn refused(dir: &Path, tables: Vec<(String, Schema)>) -> DbError {
        match Database::open(dir, options(), tables) {
            Ok(_) => panic!("open was accepted"),
            Err(e) => e,
        }
    }

    fn read(db: &Database, t: usize, k: i64, at: u64) -> Option<Option<Row>> {
        match db.deltas.read().unwrap()[t].get(&Value::Int(k), Lsn(at)) {
            DeltaRead::Found(row) => Some(Some(row.clone())),
            DeltaRead::Deleted => Some(None),
            DeltaRead::NotInDelta => None,
        }
    }

    /// Appends `commits` to the log of the database in `dir` (created with [`two`]) directly.
    fn log_commits(dir: &Path, commits: &[Commit]) {
        drop(Database::open(dir, options(), two()).unwrap());
        let log = GroupCommitLog::open(&dir.join(LOG_DIR), options()).unwrap();
        for c in commits {
            log.append_commit(c).unwrap();
        }
        log.close().unwrap();
    }

    fn batch(inserts: &[Row], updates: &[Row], deletes: &[i64]) -> ChangeBatch {
        let mut b = ChangeBatch::new(Lsn(0));
        b.inserts = inserts.to_vec();
        b.updates = updates.to_vec();
        b.deletes = deletes.iter().map(|k| Value::Int(*k)).collect();
        b
    }

    fn commit(tables: Vec<(u32, ChangeBatch)>) -> Commit {
        Commit {
            lsn: Lsn(0),
            tables: tables.into_iter().map(|(t, b)| (TableId(t), b)).collect(),
        }
    }

    #[test]
    fn an_empty_or_duplicate_list_is_refused_before_the_directory_is_touched() {
        let dir = TempDir::new("bad-list");
        assert!(matches!(refused(dir.path(), vec![]), DbError::NoTables));
        let dup = vec![
            table("t0", &["k"]),
            table("t1", &["k"]),
            table("t0", &["k", "v"]),
        ];
        assert!(matches!(refused(dir.path(), dup), DbError::DuplicateTable(n) if n == "t0"));
        assert!(!dir.path().exists());
    }

    #[test]
    fn a_first_open_writes_only_the_catalogue_and_starts_an_empty_log() {
        let dir = TempDir::new("first");
        let db = Database::open(dir.path(), options(), two()).unwrap();
        assert_eq!(db.last_durable(), Lsn(0));
        assert_eq!(db.deltas.read().unwrap().len(), 2);
        drop(db);
        let names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        assert_eq!(names, ["catalogue", "log"]);
        assert_eq!(
            fs::read(dir.path().join("catalogue")).unwrap(),
            catalogue::encode(&two()).unwrap()
        );
        Database::open(dir.path(), options(), two()).expect("reopen with the same list");
    }

    #[test]
    fn a_different_damaged_or_missing_catalogue_is_refused_and_changes_no_file() {
        let dir = TempDir::new("refuse");
        log_commits(
            dir.path(),
            &[commit(vec![(0, batch(&[r(&[1, 2])], &[], &[]))])],
        );
        let before = files(dir.path());
        assert!(matches!(
            refused(dir.path(), vec![table("t0", &["k", "v"])]),
            DbError::CatalogueMismatch
        ));
        assert!(matches!(
            refused(dir.path(), vec![two()[1].clone(), two()[0].clone()]),
            DbError::CatalogueMismatch
        ));
        assert!(files(dir.path()) == before, "a mismatch changed files");

        let cat = dir.path().join("catalogue");
        let mut damaged = fs::read(&cat).unwrap();
        damaged[20] ^= 0x40;
        fs::write(&cat, &damaged).unwrap();
        let before = files(dir.path());
        assert!(matches!(
            refused(dir.path(), two()),
            DbError::CatalogueDamaged
        ));
        assert!(
            files(dir.path()) == before,
            "a damaged catalogue changed files"
        );

        fs::remove_file(&cat).unwrap();
        let before = files(dir.path());
        assert!(matches!(
            refused(dir.path(), two()),
            DbError::CatalogueMissing
        ));
        assert!(
            files(dir.path()) == before,
            "a missing catalogue changed files"
        );
    }

    #[test]
    fn replay_applies_each_commit_to_its_tables_at_its_lsn() {
        let dir = TempDir::new("replay");
        log_commits(
            dir.path(),
            &[
                // @1: both tables, table 1 listed first.
                commit(vec![
                    (1, batch(&[r(&[10, 1, 1]), r(&[11, 1, 1])], &[], &[])),
                    (0, batch(&[r(&[1, 100])], &[], &[])),
                ]),
                // @2: table 1 only.
                commit(vec![(1, batch(&[], &[r(&[10, 2, 2])], &[11]))]),
                // @3: table 0 only.
                commit(vec![(0, batch(&[r(&[2, 200])], &[r(&[1, 101])], &[]))]),
            ],
        );
        let db = Database::open(dir.path(), options(), two()).unwrap();
        assert_eq!(db.last_durable(), Lsn(3));
        assert_eq!(read(&db, 0, 1, 1), Some(Some(r(&[1, 100]))));
        assert_eq!(read(&db, 0, 1, 2), Some(Some(r(&[1, 100]))));
        assert_eq!(read(&db, 0, 1, 3), Some(Some(r(&[1, 101]))));
        assert_eq!(read(&db, 0, 2, 2), None);
        assert_eq!(read(&db, 0, 2, 3), Some(Some(r(&[2, 200]))));
        assert_eq!(read(&db, 1, 10, 1), Some(Some(r(&[10, 1, 1]))));
        assert_eq!(read(&db, 1, 10, 3), Some(Some(r(&[10, 2, 2]))));
        assert_eq!(read(&db, 1, 11, 1), Some(Some(r(&[11, 1, 1]))));
        assert_eq!(read(&db, 1, 11, 2), Some(None));
        assert_eq!(
            read(&db, 0, 10, 3),
            None,
            "table 1's keys stay out of table 0"
        );
        // Every delta has applied LSN 3, touched or not: a column view at 3 works on both.
        let deltas = db.deltas.read().unwrap();
        for (t, want) in [(0, 2), (1, 1)] {
            let view = deltas[t].column_view(Lsn(0), Lsn(3)).unwrap();
            assert_eq!(view.rows.to_rows().len(), want, "table {t}");
        }
        assert!(deltas[0].column_view(Lsn(0), Lsn(4)).is_err());
    }

    #[test]
    fn replay_refuses_a_plain_batch_an_unknown_table_or_a_batch_the_delta_refuses() {
        let dir = TempDir::new("plain");
        drop(Database::open(dir.path(), options(), two()).unwrap());
        let log = GroupCommitLog::open(&dir.path().join(LOG_DIR), options()).unwrap();
        log.append_commit(&commit(vec![(0, batch(&[r(&[1, 1])], &[], &[]))]))
            .unwrap();
        log.append(&batch(&[r(&[2, 2])], &[], &[])).unwrap();
        log.close().unwrap();
        assert!(matches!(
            refused(dir.path(), two()),
            DbError::PlainBatch { lsn: Lsn(2) }
        ));

        let dir = TempDir::new("unknown-table");
        log_commits(
            dir.path(),
            &[commit(vec![(2, batch(&[r(&[1, 1])], &[], &[]))])],
        );
        assert!(matches!(
            refused(dir.path(), two()),
            DbError::UnknownTableId {
                lsn: Lsn(1),
                table: TableId(2)
            }
        ));

        let dir = TempDir::new("bad-row");
        log_commits(
            dir.path(),
            &[
                commit(vec![(1, batch(&[r(&[1, 1, 1])], &[], &[]))]),
                commit(vec![(1, batch(&[r(&[2, 2])], &[], &[]))]),
            ],
        );
        assert!(matches!(
            refused(dir.path(), two()),
            DbError::Replay {
                lsn: Lsn(2),
                table: TableId(1),
                error: DeltaError::InvalidRow(_)
            }
        ));

        let dir = TempDir::new("twice");
        log_commits(
            dir.path(),
            &[commit(vec![
                (0, batch(&[r(&[1, 1])], &[], &[])),
                (0, batch(&[r(&[2, 2])], &[], &[])),
            ])],
        );
        assert!(matches!(
            refused(dir.path(), two()),
            DbError::Replay {
                lsn: Lsn(1),
                table: TableId(0),
                error: DeltaError::LsnNotAfter { .. }
            }
        ));
    }
}
