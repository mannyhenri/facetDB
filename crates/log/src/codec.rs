//! The record payload: a ChangeBatch's inserts, updates and deletes, or a multi-table Commit (the
//! LSN is in the header).
//!
//! Batch layout, little-endian: u32 insert count then rows, u32 update count then rows, u32 delete
//! count then values. Commit layout: the u32 [`COMMIT_MARKER`], a u32 table count, then per table
//! its u32 id and its batch in the batch layout. A row is a u32 value count then values. A value is a one-byte tag and its data:
//! Int i64, Float f64 bits, Str u32 length + UTF-8, Bytes u32 length + bytes, Vector u32 dim +
//! f32 bits, Null nothing. Floats are stored as bits, so NaN payloads and -0.0 survive.

use facet_core::{ChangeBatch, Commit, Lsn, Row, TableId, Value};

const INT: u8 = 0;
const FLOAT: u8 = 1;
const STR: u8 = 2;
const BYTES: u8 = 3;
const VECTOR: u8 = 4;
const NULL: u8 = 5;

/// The first four bytes of every commit payload. No batch payload starts with them: they would be
/// an insert count of 2^32 − 1, more rows than a payload of at most u32::MAX bytes can hold, and
/// [`encode`] refuses that count.
const COMMIT_MARKER: u32 = u32::MAX;

/// Why a payload could not be encoded or decoded.
pub(crate) type Reason = &'static str;

/// One decoded log record: a single-table batch or a multi-table commit.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Batch(ChangeBatch),
    Commit(Commit),
}

impl Record {
    /// The record's LSN.
    pub fn lsn(&self) -> Lsn {
        match self {
            Record::Batch(b) => b.lsn,
            Record::Commit(c) => c.lsn,
        }
    }
}

/// Appends the encoded changes of `batch` to `out`. Fails only if a count or length does not fit
/// in a u32.
pub(crate) fn encode(batch: &ChangeBatch, out: &mut Vec<u8>) -> Result<(), Reason> {
    if batch.inserts.len() == COMMIT_MARKER as usize {
        return Err("an insert count of u32::MAX is reserved for commit records");
    }
    put_rows(out, &batch.inserts)?;
    put_rows(out, &batch.updates)?;
    put_len(out, batch.deletes.len())?;
    for v in &batch.deletes {
        put_value(out, v)?;
    }
    Ok(())
}

/// Appends the encoding of `commit`: the marker, the table count, then each table's id and batch.
/// Fails only if a count or length does not fit in a u32.
pub(crate) fn encode_commit(commit: &Commit, out: &mut Vec<u8>) -> Result<(), Reason> {
    out.extend_from_slice(&COMMIT_MARKER.to_le_bytes());
    put_len(out, commit.tables.len())?;
    for (TableId(id), batch) in &commit.tables {
        out.extend_from_slice(&id.to_le_bytes());
        encode(batch, out)?;
    }
    Ok(())
}

/// Decodes a payload written by [`encode`] or [`encode_commit`] at `lsn`. The whole payload must be
/// used. Every table's batch in a commit gets the commit's LSN.
pub(crate) fn decode_record(lsn: Lsn, payload: &[u8]) -> Result<Record, Reason> {
    let mut r = Reader { rest: payload };
    let record = if payload.starts_with(&COMMIT_MARKER.to_le_bytes()) {
        r.u32()?;
        let mut commit = Commit::new(lsn);
        for _ in 0..r.u32()? {
            let id = TableId(r.u32()?);
            commit.tables.push((id, r.batch(lsn)?));
        }
        Record::Commit(commit)
    } else {
        Record::Batch(r.batch(lsn)?)
    };
    if !r.rest.is_empty() {
        return Err("trailing bytes after the last batch");
    }
    Ok(record)
}

fn put_len(out: &mut Vec<u8>, n: usize) -> Result<(), Reason> {
    let n = u32::try_from(n).map_err(|_| "a count or length does not fit in a u32")?;
    out.extend_from_slice(&n.to_le_bytes());
    Ok(())
}

fn put_rows(out: &mut Vec<u8>, rows: &[Row]) -> Result<(), Reason> {
    put_len(out, rows.len())?;
    for row in rows {
        put_len(out, row.values().len())?;
        for v in row.values() {
            put_value(out, v)?;
        }
    }
    Ok(())
}

fn put_value(out: &mut Vec<u8>, value: &Value) -> Result<(), Reason> {
    match value {
        Value::Int(i) => {
            out.push(INT);
            out.extend_from_slice(&i.to_le_bytes());
        }
        Value::Float(x) => {
            out.push(FLOAT);
            out.extend_from_slice(&x.to_le_bytes());
        }
        Value::Str(s) => {
            out.push(STR);
            put_len(out, s.len())?;
            out.extend_from_slice(s.as_bytes());
        }
        Value::Bytes(b) => {
            out.push(BYTES);
            put_len(out, b.len())?;
            out.extend_from_slice(b);
        }
        Value::Vector(v) => {
            out.push(VECTOR);
            put_len(out, v.len())?;
            for x in v {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        Value::Null => out.push(NULL),
    }
    Ok(())
}

/// Reads a payload front to back. Every length is checked against the bytes left before it is
/// used, and nothing is pre-allocated from a count, so a corrupt length cannot cause a huge
/// allocation or a panic.
struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Reason> {
        if n > self.rest.len() {
            return Err("a value runs past the end of the payload");
        }
        let (head, tail) = self.rest.split_at(n);
        self.rest = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Reason> {
        Ok(self.take(N)?.try_into().expect("take returned N bytes"))
    }

    fn u32(&mut self) -> Result<u32, Reason> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn len(&mut self) -> Result<usize, Reason> {
        usize::try_from(self.u32()?).map_err(|_| "a length does not fit in memory")
    }

    fn batch(&mut self, lsn: Lsn) -> Result<ChangeBatch, Reason> {
        let mut batch = ChangeBatch::new(lsn);
        batch.inserts = self.rows()?;
        batch.updates = self.rows()?;
        for _ in 0..self.u32()? {
            batch.deletes.push(self.value()?);
        }
        Ok(batch)
    }

    fn rows(&mut self) -> Result<Vec<Row>, Reason> {
        let mut rows = Vec::new();
        for _ in 0..self.u32()? {
            let mut values = Vec::new();
            for _ in 0..self.u32()? {
                values.push(self.value()?);
            }
            rows.push(Row::new(values));
        }
        Ok(rows)
    }

    fn value(&mut self) -> Result<Value, Reason> {
        let [tag] = self.array()?;
        Ok(match tag {
            INT => Value::Int(i64::from_le_bytes(self.array()?)),
            FLOAT => Value::Float(f64::from_le_bytes(self.array()?)),
            STR => {
                let n = self.len()?;
                let bytes = self.take(n)?;
                Value::Str(String::from_utf8(bytes.to_vec()).map_err(|_| "a string is not UTF-8")?)
            }
            BYTES => {
                let n = self.len()?;
                Value::Bytes(self.take(n)?.to_vec())
            }
            VECTOR => {
                let dim = self.len()?;
                let n = dim.checked_mul(4).ok_or("a vector is too long")?;
                let raw = self.take(n)?;
                Value::Vector(
                    raw.chunks_exact(4)
                        .map(|c| f32::from_le_bytes(c.try_into().expect("4 bytes")))
                        .collect(),
                )
            }
            NULL => Value::Null,
            _ => return Err("unknown value tag"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(lsn: Lsn, payload: &[u8]) -> Result<ChangeBatch, Reason> {
        match decode_record(lsn, payload)? {
            Record::Batch(batch) => Ok(batch),
            Record::Commit(c) => panic!("decoded a commit: {c:?}"),
        }
    }

    #[test]
    fn empty_batch_is_three_zero_counts() {
        let mut bytes = Vec::new();
        encode(&ChangeBatch::new(Lsn(5)), &mut bytes).unwrap();
        assert_eq!(bytes, [0u8; 12]);
        assert_eq!(decode(Lsn(5), &bytes).unwrap(), ChangeBatch::new(Lsn(5)));
    }

    #[test]
    fn every_tag_round_trips() {
        let mut batch = ChangeBatch::new(Lsn(1));
        batch.deletes = vec![
            Value::Int(-1),
            Value::Float(-0.0),
            Value::Str("é".into()),
            Value::Bytes(vec![1]),
            Value::Vector(vec![2.0]),
            Value::Null,
        ];
        let mut bytes = Vec::new();
        encode(&batch, &mut bytes).unwrap();
        let back = decode(Lsn(1), &bytes).unwrap();
        assert_eq!(back, batch);
        // -0.0 == 0.0, so check the bits too.
        assert!(matches!(back.deletes[1], Value::Float(x) if x.to_bits() == (-0.0f64).to_bits()));
    }

    fn order(k: i64) -> Row {
        Row::new(vec![
            Value::Int(k),
            Value::Str(format!("o{k}")),
            Value::Float(-0.0),
        ])
    }

    /// Three tables out of id order (one with every kind of change, one empty batch, one delete
    /// only), at a commit LSN that differs from the table batches' LSNs before encoding.
    fn commit() -> Commit {
        let mut a = ChangeBatch::new(Lsn(99));
        a.inserts = vec![order(1), order(2)];
        a.updates = vec![order(3)];
        a.deletes = vec![Value::Int(4)];
        let mut c = ChangeBatch::new(Lsn(0));
        c.deletes = vec![Value::Str("k".into())];
        Commit {
            lsn: Lsn(12),
            tables: vec![
                (TableId(2), a),
                (TableId(0), ChangeBatch::new(Lsn(5))),
                (TableId(7), c),
            ],
        }
    }

    fn encoded(c: &Commit) -> Vec<u8> {
        let mut bytes = Vec::new();
        encode_commit(c, &mut bytes).unwrap();
        bytes
    }

    #[test]
    fn a_commit_round_trips_with_every_table_at_the_commit_lsn() {
        let c = commit();
        let Record::Commit(back) = decode_record(Lsn(40), &encoded(&c)).unwrap() else {
            panic!("a commit payload decoded as a batch");
        };
        assert_eq!(back.lsn, Lsn(40));
        let ids: Vec<TableId> = back.tables.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            ids,
            [TableId(2), TableId(0), TableId(7)],
            "table order and ids kept"
        );
        for ((_, got), (_, sent)) in back.tables.iter().zip(&c.tables) {
            assert_eq!(got.lsn, Lsn(40), "each table batch takes the record's LSN");
            let mut want = sent.clone();
            want.lsn = Lsn(40);
            assert_eq!(*got, want);
        }
        assert!(
            matches!(back.tables[0].1.inserts[0].values()[2], Value::Float(x) if x.to_bits() == (-0.0f64).to_bits())
        );
        let empty = Commit::new(Lsn(1));
        assert_eq!(
            decode_record(Lsn(3), &encoded(&empty)).unwrap(),
            Record::Commit(Commit::new(Lsn(3)))
        );
        assert_eq!(Record::Commit(Commit::new(Lsn(3))).lsn(), Lsn(3));
    }

    #[test]
    fn a_commit_payload_is_the_marker_the_count_then_each_id_and_its_batch_encoding() {
        let c = commit();
        let mut want = vec![0xff, 0xff, 0xff, 0xff, 3, 0, 0, 0];
        for (TableId(id), batch) in &c.tables {
            want.extend_from_slice(&id.to_le_bytes());
            encode(batch, &mut want).unwrap();
        }
        assert_eq!(encoded(&c), want);
        assert_eq!(
            encoded(&Commit::new(Lsn(1))),
            [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]
        );
    }

    #[test]
    fn a_batch_payload_decodes_as_a_batch_and_never_starts_with_the_marker() {
        let c = commit();
        for (_, batch) in &c.tables {
            let mut bytes = Vec::new();
            encode(batch, &mut bytes).unwrap();
            assert_ne!(bytes[..4], COMMIT_MARKER.to_le_bytes());
            let mut want = batch.clone();
            want.lsn = Lsn(8);
            assert_eq!(
                decode_record(Lsn(8), &bytes).unwrap(),
                Record::Batch(want.clone())
            );
            assert_eq!(Record::Batch(want).lsn(), Lsn(8));
        }
    }

    #[test]
    fn every_cut_short_or_extended_commit_payload_is_refused() {
        let bytes = encoded(&commit());
        for len in 0..bytes.len() {
            assert!(
                decode_record(Lsn(1), &bytes[..len]).is_err(),
                "prefix of {len} bytes decoded"
            );
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(
            decode_record(Lsn(1), &longer),
            Err("trailing bytes after the last batch")
        );
        let mut extra_table = bytes;
        extra_table[4] = 4;
        assert!(
            decode_record(Lsn(1), &extra_table).is_err(),
            "a table count past the end"
        );
    }
}
