//! Snapshots: every read of one query at one LSN S, while the writer keeps committing.
//!
//! A snapshot takes S from the log's last durable LSN and pins it, so trim keeps every version a
//! read at S returns. It also remembers how far the delta had been trimmed when it was taken:
//! versions at or below that point are in the base layouts, and trim may keep some of them only
//! for older snapshots, so this snapshot's reads skip them.

use std::sync::{Arc, PoisonError};

use facet_core::{ColId, Lsn, Row, Value};

use super::{lock, read, SharedDelta};
use crate::{ColumnView, DeltaError, DeltaRead, VectorHits};

/// What [`Snapshot::get`] found, owned (the delta is locked only for the read).
#[derive(Clone, Debug, PartialEq)]
pub enum SnapshotRead {
    /// The newest version at or below S is this row.
    Row(Row),
    /// The newest version at or below S is a delete.
    Deleted,
    /// The delta has no version of the key that this snapshot reads: the base layout decides.
    NotInDelta,
}

/// One query's view of the table at LSN S. Not `Clone`: each snapshot is one pin, released when
/// it is dropped.
pub struct Snapshot {
    shared: SharedDelta,
    s: Lsn,
    /// The delta's trim point when the snapshot was taken.
    trimmed: Lsn,
}

impl SharedDelta {
    /// A snapshot at the log's last durable LSN, pinned until it is dropped.
    pub fn snapshot(&self) -> Snapshot {
        // Under the pin lock, as trim is: a snapshot sees the trim point that matches its S, and a
        // trim sees every snapshot taken before it.
        let mut pins = lock(&self.inner.pins);
        let s = self.last_durable();
        let trimmed = read(&self.inner.delta).trimmed();
        *pins.entry(s).or_insert(0) += 1;
        Snapshot {
            shared: self.clone(),
            s,
            trimmed,
        }
    }
}

impl Snapshot {
    /// The snapshot's LSN S.
    pub fn lsn(&self) -> Lsn {
        self.s
    }

    /// The newest version of `key` at or below S.
    pub fn get(&self, key: &Value) -> SnapshotRead {
        self.wait_until_applied();
        match read(&self.shared.inner.delta).get_above(key, self.trimmed, self.s) {
            DeltaRead::Found(row) => SnapshotRead::Row(row.clone()),
            DeltaRead::Deleted => SnapshotRead::Deleted,
            DeltaRead::NotInDelta => SnapshotRead::NotInDelta,
        }
    }

    /// The changes in (W, S] as one column batch; see [`crate::DeltaStore::column_view`].
    pub fn column_view(&self, w: Lsn) -> Result<Arc<ColumnView>, DeltaError> {
        self.wait_until_applied();
        read(&self.shared.inner.delta).column_view(w.max(self.trimmed), self.s)
    }

    /// The `k` nearest vectors changed in (W, S]; see [`crate::DeltaStore::vector_search`].
    pub fn vector_search(
        &self,
        w: Lsn,
        col: ColId,
        query: &[f32],
        k: usize,
    ) -> Result<VectorHits, DeltaError> {
        self.wait_until_applied();
        read(&self.shared.inner.delta).vector_search(w.max(self.trimmed), self.s, col, query, k)
    }

    /// Waits until the delta has applied S: the log can make a batch durable just before the
    /// writer applies it.
    fn wait_until_applied(&self) {
        let inner = &self.shared.inner;
        let mut applied = lock(&inner.applied);
        while *applied < self.s {
            applied = inner
                .applied_changed
                .wait(applied)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        let mut pins = lock(&self.shared.inner.pins);
        if let Some(count) = pins.get_mut(&self.s) {
            *count -= 1;
            if *count == 0 {
                pins.remove(&self.s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::super::tests::{options, TempDir};
    use super::*;
    use facet_core::{ChangeBatch, Column, DataType, Schema};

    fn schema() -> Schema {
        Schema::new(
            vec![
                Column::new("id", DataType::Int, false),
                Column::new("v", DataType::Int, false),
                Column::new("emb", DataType::Vector { dim: 2 }, false),
            ],
            ColId(0),
        )
        .unwrap()
    }

    fn row(k: i64, v: i64) -> Row {
        Row::new(vec![
            Value::Int(k),
            Value::Int(v),
            Value::Vector(vec![v as f32, 0.0]),
        ])
    }

    fn commit(s: &SharedDelta, f: impl FnOnce(&mut ChangeBatch)) -> Lsn {
        let mut b = ChangeBatch::new(Lsn(0));
        f(&mut b);
        s.commit(&b).unwrap()
    }

    fn pins(s: &SharedDelta) -> Vec<(Lsn, usize)> {
        lock(&s.inner.pins).iter().map(|(l, n)| (*l, *n)).collect()
    }

    #[test]
    fn a_snapshot_can_move_to_another_thread() {
        fn sendable<T: Send + 'static>() {}
        sendable::<Snapshot>();
    }

    #[test]
    fn s_is_the_last_durable_lsn_and_reads_ignore_later_commits() {
        let dir = TempDir::new("snap-s");
        let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
        let empty = s.snapshot();
        assert_eq!(empty.lsn(), Lsn(0));
        assert_eq!(empty.get(&Value::Int(1)), SnapshotRead::NotInDelta);
        assert!(empty.column_view(Lsn(0)).unwrap().rows.is_empty());

        commit(&s, |b| b.inserts.push(row(1, 1)));
        commit(&s, |b| b.inserts.push(row(2, 2)));
        let snap = s.snapshot();
        assert_eq!(snap.lsn(), Lsn(2));
        commit(&s, |b| b.updates.push(row(1, 10)));
        commit(&s, |b| b.deletes.push(Value::Int(2)));
        commit(&s, |b| b.inserts.push(row(3, 3)));

        assert_eq!(snap.get(&Value::Int(1)), SnapshotRead::Row(row(1, 1)));
        assert_eq!(snap.get(&Value::Int(2)), SnapshotRead::Row(row(2, 2)));
        assert_eq!(snap.get(&Value::Int(3)), SnapshotRead::NotInDelta);
        assert_eq!(
            snap.column_view(Lsn(0)).unwrap().rows.to_rows(),
            [row(1, 1), row(2, 2)]
        );
        assert_eq!(
            snap.column_view(Lsn(1)).unwrap().rows.to_rows(),
            [row(2, 2)]
        );
        let hits = snap
            .vector_search(Lsn(0), ColId(2), &[0.0, 0.0], 5)
            .unwrap();
        assert_eq!(hits.hits, [(Value::Int(1), 1.0), (Value::Int(2), 4.0)]);

        let now = s.snapshot();
        assert_eq!(now.lsn(), Lsn(5));
        assert_eq!(now.get(&Value::Int(1)), SnapshotRead::Row(row(1, 10)));
        assert_eq!(now.get(&Value::Int(2)), SnapshotRead::Deleted);
        assert_eq!(now.column_view(Lsn(2)).unwrap().deleted, [Value::Int(2)]);
        // Range errors pass through unchanged.
        assert_eq!(
            now.column_view(Lsn(6)).unwrap_err(),
            DeltaError::RangeReversed {
                w: Lsn(6),
                s: Lsn(5)
            }
        );
    }

    #[test]
    fn pins_are_a_multiset_released_on_drop() {
        let dir = TempDir::new("snap-pins");
        let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
        commit(&s, |b| b.inserts.push(row(1, 1)));
        let a = s.snapshot();
        let b = s.snapshot();
        commit(&s, |b| b.inserts.push(row(2, 2)));
        let c = s.snapshot();
        assert_eq!(pins(&s), [(Lsn(1), 2), (Lsn(2), 1)]);
        drop(a);
        assert_eq!(pins(&s), [(Lsn(1), 1), (Lsn(2), 1)]);
        drop(c);
        assert_eq!(pins(&s), [(Lsn(1), 1)]);
        drop(b);
        assert_eq!(pins(&s), []);
    }

    #[test]
    fn a_panicking_reader_still_releases_its_pin() {
        let dir = TempDir::new("snap-panic");
        let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
        commit(&s, |b| b.inserts.push(row(1, 1)));
        let reader = {
            let s = s.clone();
            std::thread::spawn(move || {
                let _snap = s.snapshot();
                panic!("reader fails mid-query");
            })
        };
        assert!(reader.join().is_err());
        assert_eq!(pins(&s), []);
        // The handle still works: the pin lock was not left poisoned in a way that matters.
        let snap = s.snapshot();
        assert_eq!(pins(&s), [(Lsn(1), 1)]);
        assert_eq!(snap.get(&Value::Int(1)), SnapshotRead::Row(row(1, 1)));
    }

    #[test]
    fn a_read_waits_until_the_delta_has_applied_s() {
        let dir = TempDir::new("snap-wait");
        let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
        commit(&s, |b| b.inserts.push(row(1, 1)));
        // Make @2 durable in the log without applying it, as a commit does for a moment.
        let mut logged = ChangeBatch::new(Lsn(0));
        logged.updates.push(row(1, 20));
        logged.lsn = s.inner.log.append(&logged).unwrap();
        assert_eq!(logged.lsn, Lsn(2));
        let snap = s.snapshot();
        assert_eq!(snap.lsn(), Lsn(2));

        let (tx, rx) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            tx.send(snap.get(&Value::Int(1))).unwrap();
            tx.send(SnapshotRead::Row(
                snap.column_view(Lsn(1)).unwrap().rows.to_rows()[0].clone(),
            ))
            .unwrap();
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(200)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "the read must wait while S = 2 is not applied"
        );
        s.apply_logged(&logged);
        assert_eq!(rx.recv().unwrap(), SnapshotRead::Row(row(1, 20)));
        assert_eq!(rx.recv().unwrap(), SnapshotRead::Row(row(1, 20)));
        reader.join().unwrap();
    }

    #[test]
    fn a_snapshot_taken_after_a_trim_skips_what_the_base_now_holds() {
        let dir = TempDir::new("snap-trimmed");
        let s = SharedDelta::open(&dir.0, options(), schema()).unwrap();
        commit(&s, |b| b.inserts.push(row(1, 1)));
        commit(&s, |b| b.inserts.push(row(2, 2)));
        let old = s.snapshot();
        commit(&s, |b| b.updates.push(row(1, 3)));
        let mid = s.snapshot();
        commit(&s, |b| b.inserts.push(row(3, 4)));
        s.trim(Lsn(4)).unwrap();
        // Kept for `old` (S = 2): @1 and @2; for `mid` (S = 3): @3 and @2. @4 is at w and unpinned.
        assert_eq!(s.versions(), 3);

        let new = s.snapshot();
        assert_eq!(new.lsn(), Lsn(4));
        for k in 1..=3 {
            assert_eq!(
                new.get(&Value::Int(k)),
                SnapshotRead::NotInDelta,
                "new: get({k})"
            );
        }
        assert!(new.column_view(Lsn(0)).unwrap().rows.is_empty());
        assert!(new
            .vector_search(Lsn(0), ColId(2), &[0.0, 0.0], 5)
            .unwrap()
            .hits
            .is_empty());

        // Snapshots taken before the trim read what they read before it.
        assert_eq!(old.get(&Value::Int(1)), SnapshotRead::Row(row(1, 1)));
        assert_eq!(mid.get(&Value::Int(1)), SnapshotRead::Row(row(1, 3)));
        assert_eq!(mid.get(&Value::Int(2)), SnapshotRead::Row(row(2, 2)));
        assert_eq!(
            mid.column_view(Lsn(0)).unwrap().rows.to_rows(),
            [row(1, 3), row(2, 2)]
        );

        // Changes after the trim point are read as usual.
        commit(&s, |b| b.updates.push(row(2, 5)));
        let newer = s.snapshot();
        assert_eq!(newer.get(&Value::Int(2)), SnapshotRead::Row(row(2, 5)));
        assert_eq!(newer.get(&Value::Int(1)), SnapshotRead::NotInDelta);
        assert_eq!(
            newer.column_view(Lsn(0)).unwrap().rows.to_rows(),
            [row(2, 5)]
        );

        // A view cached before a trim is evicted by it and rebuilt with the same rows.
        let cached = mid.column_view(Lsn(0)).unwrap();
        commit(&s, |b| b.inserts.push(row(4, 6)));
        s.trim(Lsn(6)).unwrap();
        let rebuilt = mid.column_view(Lsn(0)).unwrap();
        assert!(!Arc::ptr_eq(&cached, &rebuilt), "the view was evicted");
        assert_eq!(rebuilt.rows.to_rows(), cached.rows.to_rows());
        assert_eq!(rebuilt.deleted, cached.deleted);
        assert_eq!(
            old.column_view(Lsn(0)).unwrap().rows.to_rows(),
            [row(1, 1), row(2, 2)]
        );

        // A version exactly at the trim point, kept for a live snapshot, is in the base for
        // snapshots taken after the trim: trim(5) keeps @5 for `newer` (S = 5) only.
        s.trim(Lsn(5)).unwrap();
        let after = s.snapshot();
        assert_eq!(after.get(&Value::Int(2)), SnapshotRead::NotInDelta);
        assert_eq!(newer.get(&Value::Int(2)), SnapshotRead::Row(row(2, 5)));
    }
}
