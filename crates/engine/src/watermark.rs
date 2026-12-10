//! Watermarks of the base layouts and the delta trim they drive.
//!
//! A layout of one table reports, through [`Database::advance_watermark`], the LSN it has absorbed up
//! to. After every advance the table's delta drops every version at or below its trim point
//! P = min(the table's lowest layout watermark, the oldest snapshot an open transaction pins): the
//! base holds those versions, and no open transaction reads below its own snapshot. A table with no
//! layout is never trimmed.

use std::fmt;
use std::sync::PoisonError;

use facet_core::Lsn;

use crate::database::{lock, read, Database};

/// A layout registered with [`Database::register_layout`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutId(pub(crate) usize);

/// Why a layout could not be registered or its watermark advanced. A refusal changes nothing.
#[derive(Debug, PartialEq, Eq)]
pub enum WatermarkError {
    /// No table has this name.
    UnknownTable(String),
    /// No layout was registered with this id on this database.
    UnknownLayout(LayoutId),
    /// A watermark never moves backwards.
    Backwards { from: Lsn, to: Lsn },
    /// A watermark never passes the log's last durable LSN.
    PastDurable { lsn: Lsn, durable: Lsn },
}

impl fmt::Display for WatermarkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WatermarkError::UnknownTable(name) => write!(f, "no table is named {name:?}"),
            WatermarkError::UnknownLayout(id) => write!(f, "no layout has id {}", id.0),
            WatermarkError::Backwards { from, to } => {
                write!(
                    f,
                    "a watermark cannot move back from {} to {}",
                    from.0, to.0
                )
            }
            WatermarkError::PastDurable { lsn, durable } => write!(
                f,
                "watermark {} is past the last durable LSN {}",
                lsn.0, durable.0
            ),
        }
    }
}

impl std::error::Error for WatermarkError {}

/// A registered layout: its table's position and the LSN it has absorbed up to.
pub(crate) struct Layout {
    table: usize,
    watermark: Lsn,
}

impl Database {
    /// Registers a base layout of `table`, at watermark [`Lsn::ZERO`]. Until it advances, it holds
    /// the table's trim point where it is.
    pub fn register_layout(&self, table: &str) -> Result<LayoutId, WatermarkError> {
        let table = self
            .table(table)
            .ok_or_else(|| WatermarkError::UnknownTable(table.to_string()))?;
        let mut layouts = lock(&self.layouts);
        layouts.push(Layout {
            table,
            watermark: Lsn::ZERO,
        });
        Ok(LayoutId(layouts.len() - 1))
    }

    /// Records that layout `id` has absorbed every change up to `lsn`, then trims its table's
    /// delta to the trim point before returning. Refuses an unknown id, a move backwards and a
    /// move past [`last_durable`](Database::last_durable), changing nothing; advancing to the same
    /// LSN is accepted.
    pub fn advance_watermark(&self, id: LayoutId, lsn: Lsn) -> Result<(), WatermarkError> {
        let mut layouts = lock(&self.layouts);
        let layout = layouts
            .get_mut(id.0)
            .ok_or(WatermarkError::UnknownLayout(id))?;
        if lsn < layout.watermark {
            return Err(WatermarkError::Backwards {
                from: layout.watermark,
                to: lsn,
            });
        }
        let durable = self.last_durable();
        if lsn > durable {
            return Err(WatermarkError::PastDurable { lsn, durable });
        }
        layout.watermark = lsn;
        let table = layout.table;
        let lowest = layouts
            .iter()
            .filter(|l| l.table == table)
            .map(|l| l.watermark)
            .min()
            .expect("the advanced layout belongs to its table");
        // A durable commit may still be on its way into the deltas; the trim must not run ahead.
        self.wait_until_applied(lowest);
        // Holding the pins lock, no transaction can pin a snapshot below P before the trim is done.
        let pins = lock(&self.pins);
        let oldest = pins.keys().next().copied();
        let point = oldest.map_or(lowest, |s| lowest.min(s));
        self.deltas.write().unwrap_or_else(PoisonError::into_inner)[table]
            .trim(point, &[])
            .expect("the trim point is at or below an applied LSN");
        Ok(())
    }

    /// The number of versions `table`'s delta holds, tombstones included; `None` for an unknown
    /// table.
    pub fn delta_versions(&self, table: &str) -> Option<usize> {
        let t = self.table(table)?;
        Some(read(&self.deltas)[t].len())
    }

    /// The LSN up to which `table`'s delta has been trimmed ([`Lsn::ZERO`] before any trim); `None`
    /// for an unknown table.
    pub fn trim_point(&self, table: &str) -> Option<Lsn> {
        let t = self.table(table)?;
        Some(read(&self.deltas)[t].trimmed())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use facet_core::{ColId, Column, DataType, Row, Schema, Value};

    use super::*;
    use crate::database::tests::{options, TempDir};

    /// Tables a(k, v), b(k, v) and c(k, v), all Int.
    fn open(dir: &TempDir) -> Database {
        let t = |name: &str| {
            let cols = vec![
                Column::new("k", DataType::Int, false),
                Column::new("v", DataType::Int, false),
            ];
            (name.to_string(), Schema::new(cols, ColId(0)).unwrap())
        };
        Database::open(dir.path(), options(), vec![t("a"), t("b"), t("c")]).unwrap()
    }

    /// Commit `i` inserts (i, i) into every table named in `tables`.
    fn commit(db: &Database, i: i64, tables: &[&str]) {
        let mut w = db.begin_write();
        for t in tables {
            w.insert(t, Row::new(vec![Value::Int(i), Value::Int(i)]))
                .unwrap();
        }
        assert_eq!(w.commit().unwrap(), Lsn(i as u64));
    }

    fn state(db: &Database, t: &str) -> (u64, usize) {
        (db.trim_point(t).unwrap().0, db.delta_versions(t).unwrap())
    }

    #[test]
    fn each_table_trims_to_its_own_lowest_layout_watermark() {
        let dir = TempDir::new("wm-tables");
        let db = open(&dir);
        for i in 1..=20 {
            commit(&db, i, &["a", "b", "c"]);
        }
        let a1 = db.register_layout("a").unwrap();
        let a2 = db.register_layout("a").unwrap();
        let b1 = db.register_layout("b").unwrap();
        assert_ne!(a1, a2);
        db.advance_watermark(a1, Lsn(15)).unwrap();
        db.advance_watermark(a2, Lsn(10)).unwrap();
        db.advance_watermark(b1, Lsn(5)).unwrap();
        assert_eq!(state(&db, "a"), (10, 10), "a: min(15, 10)");
        assert_eq!(state(&db, "b"), (5, 15), "b: its one layout");
        assert_eq!(state(&db, "c"), (0, 20), "c: no layout, never trimmed");
        // A layout registered later starts at 0 and holds its table's point where it is.
        let a3 = db.register_layout("a").unwrap();
        db.advance_watermark(a2, Lsn(18)).unwrap();
        assert_eq!(state(&db, "a"), (10, 10), "a3 at 0 holds the trim point");
        db.advance_watermark(a3, Lsn(20)).unwrap();
        assert_eq!(state(&db, "a"), (15, 5), "now min(15, 18, 20)");
        assert_eq!(
            state(&db, "b"),
            (5, 15),
            "advancing a's layouts leaves b alone"
        );
    }

    #[test]
    fn the_oldest_open_snapshot_holds_the_trim_point() {
        let dir = TempDir::new("wm-pins");
        let db = open(&dir);
        let a = db.register_layout("a").unwrap();
        for i in 1..=10 {
            commit(&db, i, &["a"]);
        }
        // An open writer's S is the last durable LSN, never below a watermark: it holds nothing back.
        let writer = db.begin_write();
        db.advance_watermark(a, Lsn(10)).unwrap();
        assert_eq!(state(&db, "a"), (10, 0));
        drop(writer);
        for i in 11..=20 {
            commit(&db, i, &["a"]);
        }
        let older = db.begin_read(); // S = 20
        for i in 21..=30 {
            commit(&db, i, &["a"]);
        }
        let newer = db.begin_read(); // S = 30
        for i in 31..=40 {
            commit(&db, i, &["a"]);
        }
        db.advance_watermark(a, Lsn(40)).unwrap();
        assert_eq!(state(&db, "a"), (20, 20), "held at the oldest snapshot, 20");
        drop(older);
        db.advance_watermark(a, Lsn(40)).unwrap();
        assert_eq!(state(&db, "a"), (30, 10), "then at the next oldest, 30");
        drop(newer);
        db.advance_watermark(a, Lsn(40)).unwrap();
        assert_eq!(state(&db, "a"), (40, 0), "then at the watermark");
    }

    #[test]
    fn refused_advances_change_nothing() {
        let dir = TempDir::new("wm-refuse");
        let db = open(&dir);
        for i in 1..=10 {
            commit(&db, i, &["a"]);
        }
        let a = db.register_layout("a").unwrap();
        db.advance_watermark(a, Lsn(6)).unwrap();
        assert_eq!(state(&db, "a"), (6, 4));
        assert_eq!(
            db.advance_watermark(a, Lsn(5)),
            Err(WatermarkError::Backwards {
                from: Lsn(6),
                to: Lsn(5)
            })
        );
        assert_eq!(
            db.advance_watermark(a, Lsn(11)),
            Err(WatermarkError::PastDurable {
                lsn: Lsn(11),
                durable: Lsn(10)
            })
        );
        assert_eq!(
            db.advance_watermark(LayoutId(7), Lsn(8)),
            Err(WatermarkError::UnknownLayout(LayoutId(7)))
        );
        assert_eq!(
            db.register_layout("zz"),
            Err(WatermarkError::UnknownTable("zz".into()))
        );
        assert_eq!(state(&db, "a"), (6, 4));
        // The refused moves left the watermark at 6: advancing to 6 again is accepted.
        db.advance_watermark(a, Lsn(6)).unwrap();
        db.advance_watermark(a, Lsn(10)).unwrap();
        assert_eq!(state(&db, "a"), (10, 0));
        assert_eq!(db.trim_point("zz"), None);
        assert_eq!(db.delta_versions("zz"), None);
    }

    /// A commit held between its log write and its apply: an advance to its LSN waits for the apply
    /// before trimming, and a reader that begins meanwhile is woken by the commit.
    #[test]
    fn an_advance_and_a_reader_wait_for_a_durable_commit_to_be_applied() {
        use std::sync::mpsc::{self, RecvTimeoutError};
        use std::time::Duration;
        const LONG: Duration = Duration::from_secs(10);

        let dir = TempDir::new("wm-mid-commit");
        let db = Arc::new(open(&dir));
        let a = db.register_layout("a").unwrap();
        for i in 1..=5 {
            commit(&db, i, &["a"]);
        }
        // A read guard lets the commit read the deltas and write its record, and stops it at the
        // apply, which needs the write lock.
        let stall = db.deltas.read().unwrap();
        let (done_tx, done_rx) = mpsc::channel();
        let writer_db = Arc::clone(&db);
        std::thread::spawn(move || {
            let mut w = writer_db.begin_write();
            w.insert("a", Row::new(vec![Value::Int(6), Value::Int(6)]))
                .unwrap();
            let _ = done_tx.send(w.commit().unwrap());
        });
        while db.last_durable() < Lsn(6) {
            std::thread::yield_now();
        }
        let (adv_tx, adv_rx) = mpsc::channel();
        let advance_db = Arc::clone(&db);
        std::thread::spawn(move || {
            let _ = adv_tx.send(advance_db.advance_watermark(a, Lsn(6)));
        });
        let (read_tx, read_rx) = mpsc::channel();
        let reader_db = Arc::clone(&db);
        std::thread::spawn(move || {
            let r = reader_db.begin_read();
            let _ = read_tx.send(r.lsn());
        });
        assert_eq!(
            adv_rx.recv_timeout(Duration::from_millis(200)),
            Err(RecvTimeoutError::Timeout)
        );
        assert_eq!(
            read_rx.recv_timeout(Duration::from_millis(1)),
            Err(RecvTimeoutError::Timeout)
        );
        assert_eq!(
            done_rx.try_recv(),
            Err(mpsc::TryRecvError::Empty),
            "the commit is not applied yet"
        );
        drop(stall);
        assert_eq!(
            done_rx.recv_timeout(LONG).expect("the commit finished"),
            Lsn(6)
        );
        assert_eq!(
            adv_rx.recv_timeout(LONG).expect("the advance finished"),
            Ok(())
        );
        assert_eq!(
            read_rx.recv_timeout(LONG).expect("the reader was woken"),
            Lsn(6)
        );
        assert_eq!(state(&db, "a"), (6, 0));
    }

    /// Readers come and go while commits and advances run: no reader ever sees the trim point
    /// pass its own snapshot while it is open.
    #[test]
    fn the_trim_point_never_passes_an_open_snapshot() {
        let dir = TempDir::new("wm-race");
        let db = Arc::new(open(&dir));
        let a = db.register_layout("a").unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let readers: Vec<_> = (0..3)
            .map(|_| {
                let (db, done) = (Arc::clone(&db), Arc::clone(&done));
                std::thread::spawn(move || {
                    let mut held = 0;
                    while !done.load(Ordering::SeqCst) {
                        let r = db.begin_read();
                        let s = r.lsn();
                        // Stay open while the writer moves 10 commits past S.
                        while !done.load(Ordering::SeqCst) && db.last_durable() < Lsn(s.0 + 10) {
                            let p = db.trim_point("a").unwrap();
                            assert!(p <= s, "trim point {p:?} passed open snapshot {s:?}");
                        }
                        held += 1;
                    }
                    held
                })
            })
            .collect();
        for i in 1..=300i64 {
            commit(&db, i, &["a"]);
            let w = (i as u64).saturating_sub(5);
            db.advance_watermark(a, Lsn(w)).unwrap();
            assert!(
                db.trim_point("a").unwrap() <= Lsn(w),
                "the trim point passed the watermark"
            );
        }
        done.store(true, Ordering::SeqCst);
        let held: usize = readers.into_iter().map(|r| r.join().expect("reader")).sum();
        assert!(held > 0, "the readers held snapshots");
        db.advance_watermark(a, Lsn(295)).unwrap();
        assert_eq!(state(&db, "a"), (295, 5));
    }
}
