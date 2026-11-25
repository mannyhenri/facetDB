//! The catalogue file: the table list a database was created with, so a reopen can check it.
//!
//! Layout, little-endian: the magic `facet-catalogue 1\n`; a u32 table count; per table a u32
//! name length and UTF-8 name, the u32 key column, a u32 column count and per column a u32 name
//! length and name, a type tag (0 Int, 1 Float, 2 Str, 3 Bytes, 4 Vector followed by a u32
//! dimension) and a nullable byte; then the CRC32C of everything before it. Two lists are the same
//! exactly when their encodings are.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use facet_core::{DataType, Schema};
use facet_log::crc32c;

/// The catalogue's file name in the database directory.
pub(crate) const FILE: &str = "catalogue";
/// Where a new catalogue is written before it is renamed to [`FILE`].
const TEMP: &str = "catalogue.tmp";
const MAGIC: &[u8] = b"facet-catalogue 1\n";

/// How a stored catalogue compares with the list a caller opens with.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stored {
    /// No catalogue file: a new database.
    Missing,
    Same,
    Different,
    /// The file fails its checksum or is too short to hold one.
    Damaged,
}

/// The encoding of `tables`, checksum included. Fails only if a count, length or dimension does
/// not fit in a u32.
pub(crate) fn encode(tables: &[(String, Schema)]) -> Result<Vec<u8>, &'static str> {
    let mut out = MAGIC.to_vec();
    put_u32(&mut out, tables.len())?;
    for (name, schema) in tables {
        put_str(&mut out, name)?;
        put_u32(&mut out, schema.primary_key().index())?;
        put_u32(&mut out, schema.columns().len())?;
        for column in schema.columns() {
            put_str(&mut out, &column.name)?;
            match column.data_type {
                DataType::Int => out.push(0),
                DataType::Float => out.push(1),
                DataType::Str => out.push(2),
                DataType::Bytes => out.push(3),
                DataType::Vector { dim } => {
                    out.push(4);
                    put_u32(&mut out, dim)?;
                }
            }
            out.push(u8::from(column.nullable));
        }
    }
    let crc = crc32c(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    Ok(out)
}

fn put_u32(out: &mut Vec<u8>, n: usize) -> Result<(), &'static str> {
    let n = u32::try_from(n).map_err(|_| "a count, length or dimension does not fit in a u32")?;
    out.extend_from_slice(&n.to_le_bytes());
    Ok(())
}

fn put_str(out: &mut Vec<u8>, s: &str) -> Result<(), &'static str> {
    put_u32(out, s.len())?;
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

/// Compares the catalogue in `dir` with `encoded`, reading only.
pub(crate) fn check(dir: &Path, encoded: &[u8]) -> io::Result<Stored> {
    let stored = match fs::read(dir.join(FILE)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Stored::Missing),
        Err(e) => return Err(e),
    };
    if stored == encoded {
        return Ok(Stored::Same);
    }
    let intact = stored.len() >= 4 && {
        let (body, crc) = stored.split_at(stored.len() - 4);
        crc32c(body).to_le_bytes() == crc
    };
    Ok(if intact {
        Stored::Different
    } else {
        Stored::Damaged
    })
}

/// Writes `encoded` as the catalogue in `dir` (created if missing): to a temporary file, synced,
/// then renamed over [`FILE`], and the directory synced, so a crash leaves either no catalogue or
/// the whole one.
pub(crate) fn write(dir: &Path, encoded: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let temp = dir.join(TEMP);
    let mut file = File::create(&temp)?;
    file.write_all(encoded)?;
    file.sync_data()?;
    drop(file);
    fs::rename(&temp, dir.join(FILE))?;
    File::open(dir)?.sync_data()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::tests::TempDir;
    use facet_core::{ColId, Column};

    fn schema(cols: &[(&str, DataType, bool)], key: u32) -> Schema {
        let cols = cols
            .iter()
            .map(|(n, t, null)| Column::new(*n, *t, *null))
            .collect();
        Schema::new(cols, ColId(key)).unwrap()
    }

    fn a(k: (&str, DataType), v: (DataType, bool)) -> (String, Schema) {
        ("a".into(), schema(&[(k.0, k.1, false), ("v", v.0, v.1)], 0))
    }

    fn b(cols: [(&str, DataType); 3], key: u32) -> (String, Schema) {
        let cols: Vec<_> = cols.iter().map(|(n, t)| (*n, *t, false)).collect();
        ("b".into(), schema(&cols, key))
    }

    const B: [(&str, DataType); 3] = [
        ("x", DataType::Float),
        ("k", DataType::Str),
        ("y", DataType::Bytes),
    ];

    fn base() -> Vec<(String, Schema)> {
        vec![
            a(("k", DataType::Int), (DataType::Vector { dim: 3 }, true)),
            b(B, 1),
        ]
    }

    #[test]
    fn the_encoding_holds_every_part_of_the_list_in_order() {
        let mut want = MAGIC.to_vec();
        want.extend_from_slice(&2u32.to_le_bytes());
        want.extend_from_slice(&[1, 0, 0, 0, b'a', 0, 0, 0, 0, 2, 0, 0, 0]);
        want.extend_from_slice(&[1, 0, 0, 0, b'k', 0, 0]);
        want.extend_from_slice(&[1, 0, 0, 0, b'v', 4, 3, 0, 0, 0, 1]);
        want.extend_from_slice(&[1, 0, 0, 0, b'b', 1, 0, 0, 0, 3, 0, 0, 0]);
        want.extend_from_slice(&[1, 0, 0, 0, b'x', 1, 0]);
        want.extend_from_slice(&[1, 0, 0, 0, b'k', 2, 0]);
        want.extend_from_slice(&[1, 0, 0, 0, b'y', 3, 0]);
        let crc = crc32c(&want);
        want.extend_from_slice(&crc.to_le_bytes());
        assert_eq!(encode(&base()).unwrap(), want);
    }

    /// Every single change to the list changes its encoding.
    #[test]
    fn every_difference_in_the_list_changes_the_encoding() {
        let [ta, tb] = <[_; 2]>::try_from(base()).unwrap();
        let vec3 = (DataType::Vector { dim: 3 }, true);
        let variants: Vec<(&str, Vec<(String, Schema)>)> = vec![
            ("order", vec![tb.clone(), ta.clone()]),
            ("missing", vec![ta.clone()]),
            (
                "extra",
                vec![ta.clone(), tb.clone(), ("c".into(), ta.1.clone())],
            ),
            ("empty", vec![]),
            ("table name", vec![("a2".into(), ta.1.clone()), tb.clone()]),
            (
                "column name",
                vec![a(("k2", DataType::Int), vec3), tb.clone()],
            ),
            ("type", vec![a(("k", DataType::Str), vec3), tb.clone()]),
            (
                "dimension",
                vec![
                    a(("k", DataType::Int), (DataType::Vector { dim: 4 }, true)),
                    tb.clone(),
                ],
            ),
            (
                "nullability",
                vec![
                    a(("k", DataType::Int), (DataType::Vector { dim: 3 }, false)),
                    tb.clone(),
                ],
            ),
            ("key column", vec![ta.clone(), b(B, 2)]),
            ("column order", vec![ta.clone(), b([B[1], B[0], B[2]], 0)]),
        ];
        let original = encode(&base()).unwrap();
        for (what, list) in variants {
            assert_ne!(encode(&list).unwrap(), original, "{what}");
        }
    }

    #[test]
    fn check_tells_missing_same_different_and_damaged_apart_without_writing() {
        let dir = TempDir::new("catalogue-check");
        let enc = encode(&base()).unwrap();
        assert_eq!(check(dir.path(), &enc).unwrap(), Stored::Missing);
        assert!(!dir.path().exists(), "check creates nothing");
        write(dir.path(), &enc).unwrap();
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            1,
            "only the catalogue is left"
        );
        assert_eq!(check(dir.path(), &enc).unwrap(), Stored::Same);
        let other = encode(&base()[..1]).unwrap();
        assert_eq!(check(dir.path(), &other).unwrap(), Stored::Different);
        let mut damaged = enc.clone();
        damaged[MAGIC.len() + 5] ^= 1;
        fs::write(dir.path().join(FILE), &damaged).unwrap();
        assert_eq!(check(dir.path(), &enc).unwrap(), Stored::Damaged);
        fs::write(dir.path().join(FILE), [1, 2, 3]).unwrap();
        assert_eq!(check(dir.path(), &enc).unwrap(), Stored::Damaged);
        fs::write(dir.path().join(FILE), []).unwrap();
        assert_eq!(check(dir.path(), &enc).unwrap(), Stored::Damaged);
    }
}
