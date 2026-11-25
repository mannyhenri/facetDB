// AC-6: a reopen accepts the same table list and refuses a different one without changing any file.
// First open with [district(d_id, next_o_id), orders(o_id, d_id, lines)] (all Int, non-null, key
// column 0), SyncMode::Fsync, and one commit: district (1, 3001), orders (7, 1, 3).
// Reopen with the same list -> Ok, data present. Then each of these is refused with a DbError and
// leaves every file under the directory byte-identical (same paths, same contents):
// [orders, district] (order); [district] (missing); [district, orders, stock] (extra); orders.lines
// Float (type); orders.d_id nullable (nullability); orders.d_id renamed to w_id (column name);
// orders with key column lines instead of o_id (key); district renamed to districts (table name);
// [district, district] (duplicate); [] (empty).
// A final reopen with the original list -> Ok, last_durable() unchanged and data present.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use facet_core::{ColId, Column, DataType, Lsn, Row, Schema, Value};
use facet_engine::{Database, DbError};
use facet_log::{CommitOptions, SyncMode};

fn options() -> CommitOptions {
    CommitOptions { sync: SyncMode::Fsync, ..CommitOptions::default() }
}

fn schema(cols: &[(&str, DataType, bool)], key: u32) -> Schema {
    Schema::new(cols.iter().map(|(n, t, null)| Column::new(*n, t.clone(), *null)).collect(), ColId(key)).unwrap()
}

fn district() -> (String, Schema) {
    ("district".to_string(), schema(&[("d_id", DataType::Int, false), ("next_o_id", DataType::Int, false)], 0))
}

fn orders_with(d_id: (&str, bool), lines: DataType, key: u32) -> (String, Schema) {
    let cols = [("o_id", DataType::Int, false), (d_id.0, DataType::Int, d_id.1), ("lines", lines, false)];
    ("orders".to_string(), schema(&cols, key))
}

fn orders() -> (String, Schema) {
    orders_with(("d_id", false), DataType::Int, 0)
}

fn stock() -> (String, Schema) {
    ("stock".to_string(), schema(&[("s_id", DataType::Int, false), ("qty", DataType::Int, false)], 0))
}

fn r(vals: &[i64]) -> Row {
    Row::new(vals.iter().map(|v| Value::Int(*v)).collect())
}

/// Every file under `dir`, by path relative to it, with its bytes.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(path.strip_prefix(root).unwrap().to_path_buf(), std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn assert_data(db: &Database) {
    let r0 = db.begin_read();
    assert_eq!(r0.get("district", &Value::Int(1)).unwrap(), Some(r(&[1, 3001])));
    assert_eq!(r0.get("orders", &Value::Int(7)).unwrap(), Some(r(&[7, 1, 3])));
}

#[test]
fn ac_6_reopen_accepts_the_same_tables_and_refuses_others_untouched() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("swt-ac6");
    let _ = std::fs::remove_dir_all(&dir);
    let lsn = {
        let db = Database::open(&dir, options(), vec![district(), orders()]).expect("first open");
        let mut w = db.begin_write();
        w.insert("district", r(&[1, 3001])).unwrap();
        w.insert("orders", r(&[7, 1, 3])).unwrap();
        w.commit().unwrap()
    };
    {
        let db = Database::open(&dir, options(), vec![district(), orders()]).expect("reopen with the same list");
        assert_eq!(db.last_durable(), lsn);
        assert_data(&db);
    }

    let renamed_table = ("districts".to_string(), district().1);
    let cases: Vec<(&str, Vec<(String, Schema)>)> = vec![
        ("order", vec![orders(), district()]),
        ("missing", vec![district()]),
        ("extra", vec![district(), orders(), stock()]),
        ("type", vec![district(), orders_with(("d_id", false), DataType::Float, 0)]),
        ("nullability", vec![district(), orders_with(("d_id", true), DataType::Int, 0)]),
        ("column name", vec![district(), orders_with(("w_id", false), DataType::Int, 0)]),
        ("key column", vec![district(), orders_with(("d_id", false), DataType::Int, 2)]),
        ("table name", vec![renamed_table, orders()]),
        ("duplicate", vec![district(), district()]),
        ("empty", vec![]),
    ];
    for (what, tables) in cases {
        let before = files(&dir);
        assert!(!before.is_empty());
        let opened: Result<Database, DbError> = Database::open(&dir, options(), tables);
        match opened {
            Ok(_) => panic!("reopen with a different table list ({what}) was accepted"),
            Err(e) => println!("{what}: refused with {e:?}"),
        }
        assert!(files(&dir) == before, "a refused reopen ({what}) changed files under the directory");
    }

    let db = Database::open(&dir, options(), vec![district(), orders()]).expect("final reopen with the original list");
    assert_eq!(db.last_durable(), lsn);
    assert_ne!(lsn, Lsn(0));
    assert_data(&db);
}
