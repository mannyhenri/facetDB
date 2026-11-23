//! The record payload: a ChangeBatch's inserts, updates and deletes (its LSN is in the header).
//!
//! Little-endian layout: u32 insert count then rows, u32 update count then rows, u32 delete count
//! then values. A row is a u32 value count then values. A value is a one-byte tag and its data:
//! Int i64, Float f64 bits, Str u32 length + UTF-8, Bytes u32 length + bytes, Vector u32 dim +
//! f32 bits, Null nothing. Floats are stored as bits, so NaN payloads and -0.0 survive.

use facet_core::{ChangeBatch, Lsn, Row, Value};

const INT: u8 = 0;
const FLOAT: u8 = 1;
const STR: u8 = 2;
const BYTES: u8 = 3;
const VECTOR: u8 = 4;
const NULL: u8 = 5;

/// Why a payload could not be encoded or decoded.
pub(crate) type Reason = &'static str;

/// Appends the encoded changes of `batch` to `out`. Fails only if a count or length does not fit
/// in a u32.
pub(crate) fn encode(batch: &ChangeBatch, out: &mut Vec<u8>) -> Result<(), Reason> {
    put_rows(out, &batch.inserts)?;
    put_rows(out, &batch.updates)?;
    put_len(out, batch.deletes.len())?;
    for v in &batch.deletes {
        put_value(out, v)?;
    }
    Ok(())
}

/// Decodes a payload written by [`encode`] into a batch at `lsn`. The whole payload must be used.
pub(crate) fn decode(lsn: Lsn, payload: &[u8]) -> Result<ChangeBatch, Reason> {
    let mut r = Reader { rest: payload };
    let mut batch = ChangeBatch::new(lsn);
    batch.inserts = r.rows()?;
    batch.updates = r.rows()?;
    for _ in 0..r.u32()? {
        batch.deletes.push(r.value()?);
    }
    if !r.rest.is_empty() {
        return Err("trailing bytes after the deletes");
    }
    Ok(batch)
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
}
