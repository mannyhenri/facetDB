//! Trimming versions the base layouts have absorbed, without changing what a live snapshot reads.

use std::cmp::Reverse;

use facet_core::Lsn;

use super::{DeltaError, DeltaStore, Key};

impl DeltaStore {
    /// Drops every version with LSN at or below `w`, except that for each snapshot in `live` it
    /// keeps, per key, the newest version at or below that snapshot's S, so every read at a live S
    /// returns what it returned before. `w` above the last applied LSN is an error and changes
    /// nothing. The trim point becomes the highest `w` trimmed so far.
    /// Raising the trim point evicts the cached column views whose W is below it.
    pub fn trim(&mut self, w: Lsn, live: &[Lsn]) -> Result<(), DeltaError> {
        if w > self.last {
            return Err(DeltaError::TrimAboveApplied { w, last: self.last });
        }
        let mut live = live.to_vec();
        live.sort_unstable_by(|a, b| b.cmp(a));
        live.dedup();
        // One pass in (key, LSN descending) order. Within a key, the live S still waiting for
        // their newest version are live[next..]: a version at LSN l is the newest at or below
        // every waiting S >= l, since every newer version of the key has been seen already.
        let mut current: Option<Key> = None;
        let mut next = 0;
        self.versions.retain(|(key, Reverse(lsn)), _| {
            if current.as_ref() != Some(key) {
                current = Some(key.clone());
                next = 0;
            }
            let waiting = next;
            while next < live.len() && live[next] >= *lsn {
                next += 1;
            }
            *lsn > w || next > waiting
        });
        if w > self.trimmed {
            self.trimmed = w;
            // A cached view starting below the trim point was built from versions just dropped;
            // evict it so they are freed. Asked for again, it is rebuilt from what trim kept.
            self.cached().retain(|(view_w, _), _| *view_w >= w);
        }
        Ok(())
    }

    /// The number of versions held, tombstones included.
    pub fn len(&self) -> usize {
        self.versions.len()
    }

    /// Whether the store holds no versions.
    pub fn is_empty(&self) -> bool {
        self.versions.is_empty()
    }

    /// The highest `w` passed to [`DeltaStore::trim`] so far ([`Lsn::ZERO`] before the first).
    /// Versions at or below it are in the base; only snapshots older than the trim still read them.
    pub fn trimmed(&self) -> Lsn {
        self.trimmed
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::tests::{batch, key, layouts, row, schema};
    use super::*;
    use crate::DeltaRead;
    use facet_core::{DataType, Row, Value};

    /// Last applied LSN 12. Key 1: inserted @3, updated @7, deleted @9, re-inserted @12. Key 2:
    /// inserted @2, deleted @10. Key 3: inserted @1. Key 0: inserted @5, updated @11.
    fn history(t: DataType, pk: u32) -> DeltaStore {
        let mut s = DeltaStore::new(schema(t, pk));
        let batches = [
            batch(1, vec![row(t, pk, 3, "x")], vec![], vec![]),
            batch(2, vec![row(t, pk, 2, "p")], vec![], vec![]),
            batch(3, vec![row(t, pk, 1, "a")], vec![], vec![]),
            batch(5, vec![row(t, pk, 0, "z")], vec![], vec![]),
            batch(7, vec![], vec![row(t, pk, 1, "b")], vec![]),
            batch(9, vec![], vec![], vec![key(t, 1)]),
            batch(10, vec![], vec![], vec![key(t, 2)]),
            batch(11, vec![], vec![row(t, pk, 0, "y")], vec![]),
            batch(12, vec![row(t, pk, 1, "c")], vec![], vec![]),
        ];
        for b in &batches {
            s.apply(b).unwrap();
        }
        s
    }

    /// Every (key, LSN) the store holds, in map order.
    fn held(s: &DeltaStore) -> Vec<(Value, Lsn)> {
        s.versions
            .keys()
            .map(|(k, Reverse(lsn))| (k.0.clone(), *lsn))
            .collect()
    }

    /// The rule, written out directly: a version survives trim(w, live) when its LSN is above w,
    /// or when it is the newest version of its key at or below some live S.
    fn oracle(before: &[(Value, Lsn)], w: Lsn, live: &[Lsn]) -> Vec<(Value, Lsn)> {
        let newest_at = |k: &Value, s: Lsn| {
            before
                .iter()
                .filter(|(k2, l)| k2 == k && *l <= s)
                .map(|(_, l)| *l)
                .max()
        };
        before
            .iter()
            .filter(|(k, l)| *l > w || live.iter().any(|&s| newest_at(k, s) == Some(*l)))
            .cloned()
            .collect()
    }

    /// What a read of key `i` at `at` returns, owned.
    fn read(s: &DeltaStore, t: DataType, i: u8, at: Lsn) -> Option<Option<Row>> {
        match s.get(&key(t, i), at) {
            DeltaRead::Found(r) => Some(Some(r.clone())),
            DeltaRead::Deleted => Some(None),
            DeltaRead::NotInDelta => None,
        }
    }

    /// Every live set of up to two snapshots at LSNs 0..=12, plus a duplicate and an unsorted one.
    fn live_sets() -> Vec<Vec<Lsn>> {
        let mut sets = vec![vec![]];
        for a in 0..=12 {
            sets.push(vec![Lsn(a)]);
            for b in a + 1..=12 {
                sets.push(vec![Lsn(a), Lsn(b)]);
            }
        }
        sets.push(vec![Lsn(4), Lsn(4)]);
        sets.push(vec![Lsn(10), Lsn(2), Lsn(6)]);
        sets
    }

    #[test]
    fn keeps_exactly_what_the_rule_keeps_for_every_w_and_live_set() {
        for (t, pk) in layouts() {
            let before = held(&history(t, pk));
            assert_eq!(before.len(), 9);
            for w in 0..=12 {
                for live in live_sets() {
                    let mut s = history(t, pk);
                    let reads: Vec<_> = live
                        .iter()
                        .flat_map(|&at| (0..=3).map(move |i| (i, at)))
                        .map(|(i, at)| read(&s, t, i, at))
                        .collect();
                    s.trim(Lsn(w), &live).unwrap();
                    let want = oracle(&before, Lsn(w), &live);
                    let case = format!("{t:?} pk@{pk}: trim({w}, {live:?})");
                    assert_eq!(held(&s), want, "{case}: versions held");
                    assert_eq!(s.len(), want.len(), "{case}: len");
                    assert_eq!(s.is_empty(), want.is_empty(), "{case}: is_empty");
                    assert_eq!(s.trimmed(), Lsn(w), "{case}: trim point");
                    let after: Vec<_> = live
                        .iter()
                        .flat_map(|&at| (0..=3).map(move |i| (i, at)))
                        .map(|(i, at)| read(&s, t, i, at))
                        .collect();
                    assert_eq!(after, reads, "{case}: reads at every live S");
                }
            }
        }
    }

    #[test]
    fn spot_checks_of_the_rule() {
        let t = DataType::Int;
        let lsns = |s: &DeltaStore, i: u8| -> Vec<u64> {
            held(s)
                .into_iter()
                .filter(|(k, _)| *k == key(t, i))
                .map(|(_, l)| l.0)
                .collect()
        };
        // No live snapshot: everything at or below w goes, everything above stays.
        let mut s = history(t, 0);
        s.trim(Lsn(9), &[]).unwrap();
        assert_eq!(held(&s).len(), 3);
        assert_eq!(
            (lsns(&s, 0), lsns(&s, 1), lsns(&s, 2)),
            (vec![11], vec![12], vec![10])
        );
        // S = 8 keeps key 1's update @7 (its newest at or below 8), not its insert @3; key 2's
        // insert @2 and key 3's insert @1 are their newest at or below 8 too.
        let mut s = history(t, 0);
        s.trim(Lsn(12), &[Lsn(8)]).unwrap();
        assert_eq!(
            (lsns(&s, 0), lsns(&s, 1), lsns(&s, 2), lsns(&s, 3)),
            (vec![5], vec![7], vec![2], vec![1])
        );
        // A tombstone that is the newest at or below S is kept: S = 9 reads key 1 as deleted.
        let mut s = history(t, 0);
        s.trim(Lsn(12), &[Lsn(9)]).unwrap();
        assert_eq!(lsns(&s, 1), vec![9]);
        assert!(matches!(s.get(&key(t, 1), Lsn(9)), DeltaRead::Deleted));
        // A version above w shadows older ones for S at or above it: S = 12 with w = 11 keeps
        // key 1's @12 (above w) and needs nothing older for that key.
        let mut s = history(t, 0);
        s.trim(Lsn(11), &[Lsn(12)]).unwrap();
        assert_eq!(
            (lsns(&s, 0), lsns(&s, 1), lsns(&s, 2), lsns(&s, 3)),
            (vec![11], vec![12], vec![10], vec![1])
        );
    }

    #[test]
    fn refuses_w_above_the_last_applied_lsn_and_changes_nothing() {
        let mut s = history(DataType::Int, 0);
        s.trim(Lsn(4), &[]).unwrap();
        let before = held(&s);
        for w in [13, 100, u64::MAX] {
            assert_eq!(
                s.trim(Lsn(w), &[]).unwrap_err(),
                DeltaError::TrimAboveApplied {
                    w: Lsn(w),
                    last: Lsn(12)
                }
            );
            assert_eq!(held(&s), before, "trim({w})");
            assert_eq!(s.trimmed(), Lsn(4), "trim({w})");
        }
        let mut empty = DeltaStore::new(schema(DataType::Int, 0));
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);
        assert_eq!(
            empty.trim(Lsn(1), &[]).unwrap_err(),
            DeltaError::TrimAboveApplied {
                w: Lsn(1),
                last: Lsn(0)
            }
        );
        empty.trim(Lsn(0), &[]).unwrap();
        assert_eq!(empty.trimmed(), Lsn(0));
    }

    /// The cached ranges, by (W, S).
    fn cached_ranges(s: &DeltaStore) -> Vec<(u64, u64)> {
        s.cached().keys().map(|(w, s)| (w.0, s.0)).collect()
    }

    #[test]
    fn a_trim_evicts_the_cached_views_that_start_below_the_trim_point() {
        let t = DataType::Int;
        let mut s = history(t, 0);
        let before: Vec<_> = [(0, 12), (4, 12), (8, 12), (9, 12), (10, 12), (9, 9)]
            .iter()
            .map(|&(w, at)| ((w, at), s.column_view(Lsn(w), Lsn(at)).unwrap()))
            .collect();
        assert_eq!(cached_ranges(&s).len(), 6);
        // A refused trim evicts nothing.
        s.trim(Lsn(13), &[]).unwrap_err();
        assert_eq!(cached_ranges(&s).len(), 6);

        s.trim(Lsn(9), &[]).unwrap();
        assert_eq!(
            cached_ranges(&s),
            [(9, 9), (9, 12), (10, 12)],
            "W below 9 evicted"
        );
        for ((w, at), view) in &before {
            let again = s.column_view(Lsn(*w), Lsn(*at)).unwrap();
            assert_eq!(
                Arc::ptr_eq(view, &again),
                *w >= 9,
                "({w}, {at}]: same Arc only if kept"
            );
        }
        // Rebuilt from what trim kept: (0, 12] now holds what (9, 12] holds.
        let rebuilt = s.column_view(Lsn(0), Lsn(12)).unwrap();
        let kept = s.column_view(Lsn(9), Lsn(12)).unwrap();
        assert_eq!(rebuilt.rows.to_rows(), kept.rows.to_rows());
        assert_eq!(rebuilt.deleted, kept.deleted);

        // A trim that does not raise the trim point evicts nothing.
        s.trim(Lsn(5), &[]).unwrap();
        assert!(
            cached_ranges(&s).contains(&(0, 12)),
            "W = 0 is below 9 but was rebuilt after the trim"
        );
        assert_eq!(s.trimmed(), Lsn(9));
        let mut s2 = history(t, 0);
        s2.column_view(Lsn(0), Lsn(12)).unwrap();
        s2.trim(Lsn(0), &[]).unwrap();
        assert_eq!(cached_ranges(&s2), [(0, 12)], "trim(0) evicts nothing");
    }

    #[test]
    fn the_trim_point_never_moves_back_and_later_batches_apply_above_it() {
        let t = DataType::Int;
        let mut s = history(t, 0);
        assert_eq!(s.trimmed(), Lsn(0));
        s.trim(Lsn(10), &[]).unwrap();
        s.trim(Lsn(6), &[]).unwrap();
        assert_eq!(s.trimmed(), Lsn(10));
        s.trim(Lsn(12), &[]).unwrap();
        assert!(s.is_empty());
        assert_eq!(s.trimmed(), Lsn(12));
        s.apply(&batch(13, vec![row(t, 0, 1, "d")], vec![], vec![]))
            .unwrap();
        assert_eq!(s.len(), 1);
        assert!(
            matches!(s.get(&key(t, 1), Lsn(13)), DeltaRead::Found(r) if *r == row(t, 0, 1, "d"))
        );
    }
}
