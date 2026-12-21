//! Port of `odoo/tools/intervals.py` (unit: tools-d).
//!
//! Collection of ordered disjoint intervals with some associated records.
//! Python intervals carry recordsets (any set-like value supporting ``|``);
//! here the record type is generic over [`IntervalRecords`], implemented for
//! `HashSet`/`BTreeSet` and to be implemented for ORM recordsets by the layer
//! above. The Python source has no `Interval` class in Odoo 20 — only
//! [`Intervals`], [`intervals_overlap`] and [`invert_intervals`].

use std::collections::{BTreeSet, HashSet};
use std::ops::{BitAnd, BitOr, Sub};

/// The records carried by intervals: any set-like value supporting `|`
/// (Python: recordsets, `AbstractSet`).
pub trait IntervalRecords: Clone {
    /// `set()` / an empty recordset.
    fn empty() -> Self;
    /// `self | other`
    fn union(self, other: Self) -> Self;
    /// Python truthiness (`bool(records)`).
    fn is_truthy(&self) -> bool;
}

impl<T: Clone + Eq + std::hash::Hash> IntervalRecords for HashSet<T> {
    fn empty() -> Self {
        HashSet::new()
    }
    fn union(mut self, other: Self) -> Self {
        self.extend(other);
        self
    }
    fn is_truthy(&self) -> bool {
        !self.is_empty()
    }
}

impl<T: Clone + Ord> IntervalRecords for BTreeSet<T> {
    fn empty() -> Self {
        BTreeSet::new()
    }
    fn union(mut self, other: Self) -> Self {
        self.extend(other);
        self
    }
    fn is_truthy(&self) -> bool {
        !self.is_empty()
    }
}

/// The kind of a boundary in the sweep algorithms: Python compares the flag
/// strings `'start' < 'stop' < 'switch'`, which gives this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum BoundaryKind {
    Start,
    Stop,
    Switch,
}

/// Port of `_boundaries` (intervals.py:12): iterate on the boundaries of
/// intervals, yielding `(start, opening, recs)` and `(stop, closing, recs)`
/// for every non-empty interval.
fn boundaries<T: Ord + Clone, R: IntervalRecords>(
    intervals: impl IntoIterator<Item = (T, T, R)>,
    opening: BoundaryKind,
    closing: BoundaryKind,
) -> Vec<(T, BoundaryKind, R)> {
    let mut out = Vec::new();
    for (start, stop, recs) in intervals {
        if start < stop {
            out.push((start.clone(), opening, recs.clone()));
            out.push((stop, closing, recs));
        }
    }
    out
}

/// Port of `Intervals` (intervals.py:20). Each interval is a triple
/// `(start, stop, records)` where `start`/`stop` are comparable values and
/// `records` is a [`IntervalRecords`] value. Empty intervals (`start >= stop`)
/// are discarded.
///
/// The given intervals are normalized at construction: they are sorted and
/// overlapping ones are merged, their records being united. By default,
/// adjacent intervals are merged too: `(1, 3, a)` and `(3, 5, b)` become
/// `(1, 5, a | b)`. This is prevented by setting `keep_distinct`
/// (overlapping intervals are still merged).
///
/// Supported operations: iteration ([`Intervals::iter`],
/// [`Intervals::iter_rev`]), `len()`, truth value
/// ([`Intervals::is_truthy`]), union `|`, intersection `&` and difference `-`.
/// Intersection and difference keep the records of the left operand only.
/// The result keeps the `keep_distinct` flag of the left operand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intervals<T: Ord + Clone, R: IntervalRecords> {
    items: Vec<(T, T, R)>,
    keep_distinct: bool,
}

impl<T: Ord + Clone, R: IntervalRecords> Intervals<T, R> {
    /// `Intervals(intervals)`: normalize and merge adjacent intervals.
    pub fn new(intervals: impl IntoIterator<Item = (T, T, R)>) -> Self {
        Self::with_keep_distinct(intervals, false)
    }

    /// `Intervals(intervals, keep_distinct=...)`.
    pub fn with_keep_distinct(intervals: impl IntoIterator<Item = (T, T, R)>, keep_distinct: bool) -> Self {
        let mut items: Vec<(T, T, R)> = Vec::new();

        // normalize the representation of intervals
        let mut starts: Vec<T> = Vec::new();
        let mut current: Option<R> = None;
        let mut bounds: Vec<(T, BoundaryKind, R)> = if keep_distinct {
            // sorted(intervals), then boundaries sorted by value only (stable),
            // so at equal values 'stop' closes before the next 'start' opens
            let mut sorted: Vec<(T, T, R)> = intervals.into_iter().collect();
            sorted.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
            let mut bounds = boundaries(sorted, BoundaryKind::Start, BoundaryKind::Stop);
            bounds.sort_by(|a, b| a.0.cmp(&b.0));
            bounds
        } else {
            // sorted(): compares (value, flag, ...) — 'start' < 'stop'
            let bounds = boundaries(intervals, BoundaryKind::Start, BoundaryKind::Stop);
            let mut bounds = bounds;
            bounds.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
            bounds
        };
        for (value, flag, value_items) in bounds.drain(..) {
            Self::normalize_step(&mut items, &mut starts, &mut current, value, flag, value_items);
        }
        Intervals { items, keep_distinct }
    }

    /// One boundary step of the normalization loop (intervals.py:52-64).
    fn normalize_step(
        items: &mut Vec<(T, T, R)>,
        starts: &mut Vec<T>,
        current: &mut Option<R>,
        value: T,
        flag: BoundaryKind,
        value_items: R,
    ) {
        if flag == BoundaryKind::Start {
            starts.push(value);
            match current {
                None => *current = Some(value_items),
                // make sure we have a copy of items
                Some(existing) => {
                    if value_items.is_truthy() {
                        *current = Some(existing.clone().union(value_items));
                    }
                }
            }
        } else {
            let start = starts.pop().expect("unbalanced interval boundaries");
            if starts.is_empty() {
                let records = current.take().expect("interval records missing");
                items.push((start, value, records));
            }
        }
    }

    /// `bool(self)`.
    pub fn is_truthy(&self) -> bool {
        !self.items.is_empty()
    }

    /// `len(self)`.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// `iter(self)`: the triples in order.
    pub fn iter(&self) -> std::slice::Iter<'_, (T, T, R)> {
        self.items.iter()
    }

    /// `reversed(self)`: the triples in reverse order.
    pub fn iter_rev(&self) -> std::iter::Rev<std::slice::Iter<'_, (T, T, R)>> {
        self.items.iter().rev()
    }

    /// Port of `__or__` (intervals.py:78): the union of two sets of intervals,
    /// uniting the records of merged intervals.
    pub fn union_with(&self, other: &Intervals<T, R>) -> Intervals<T, R> {
        let chained = self.items.iter().cloned().chain(other.items.iter().cloned());
        Intervals::with_keep_distinct(chained, self.keep_distinct)
    }

    /// Port of `__and__` (intervals.py:82): the intersection of two sets of
    /// intervals, with the records of `self`.
    pub fn intersection_with(&self, other: &Intervals<T, R>) -> Intervals<T, R> {
        self.merge(other, false)
    }

    /// Port of `__sub__` (intervals.py:86): the parts of `self` not covered by
    /// `other`, with the records of `self`.
    pub fn difference_with(&self, other: &Intervals<T, R>) -> Intervals<T, R> {
        self.merge(other, true)
    }

    /// Port of `_merge` (intervals.py:90): the difference or intersection of
    /// two sets of intervals.
    fn merge(&self, other: &Intervals<T, R>, difference: bool) -> Intervals<T, R> {
        let mut result: Vec<(T, T, R)> = Vec::new();

        // using 'self' and 'other' below forces normalization
        let mut bounds = boundaries(self.items.clone(), BoundaryKind::Start, BoundaryKind::Stop);
        let other_normalized = Intervals::with_keep_distinct(other.items.clone(), self.keep_distinct);
        bounds.extend(boundaries(other_normalized.items, BoundaryKind::Switch, BoundaryKind::Switch));

        let mut start: Option<T> = None; // set by start/stop
        let mut recs1: Option<R> = None; // set by start
        let mut enabled = difference; // changed by switch
        if self.keep_distinct {
            bounds.sort_by(|a, b| a.0.cmp(&b.0));
        } else {
            bounds.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        }
        for (value, flag, recs) in bounds {
            match flag {
                BoundaryKind::Start => {
                    start = Some(value);
                    recs1 = Some(recs);
                }
                BoundaryKind::Stop => {
                    if enabled && start.as_ref().is_some_and(|s| *s < value) {
                        result.push((start.take().expect("start set"), value, recs1.take().expect("recs set")));
                    } else {
                        start = None;
                    }
                }
                BoundaryKind::Switch => {
                    if !enabled && start.is_some() {
                        start = Some(value.clone());
                    }
                    if enabled && start.is_some() && start.as_ref().unwrap() < &value {
                        result.push((start.clone().expect("start set"), value, recs1.clone().expect("recs set")));
                    }
                    enabled = !enabled;
                }
            }
        }

        Intervals { items: result, keep_distinct: self.keep_distinct }
    }

    /// Port of `overlapping_with` (intervals.py:123): return the whole
    /// intervals of `self` (not clipped) that overlap any interval of `other`.
    /// Intervals that only touch (`stop == start`) do not overlap. The result
    /// never uses `keep_distinct`.
    pub fn overlapping_with(&self, other: &Intervals<T, R>) -> Intervals<T, R> {
        let mut result: Vec<(T, T, R)> = Vec::new();

        let mut bounds = boundaries(self.items.clone(), BoundaryKind::Start, BoundaryKind::Stop);
        let other_normalized = Intervals::with_keep_distinct(other.items.clone(), false);
        bounds.extend(boundaries(other_normalized.items, BoundaryKind::Switch, BoundaryKind::Switch));

        // We want touching NOT to overlap, so:
        // - process 'stop' before 'start' at the same timestamp
        // - process 'switch' before 'start' at the same timestamp (so other
        //   ending at t is applied before self starting at t)
        let rank = |flag: BoundaryKind| match flag {
            BoundaryKind::Stop | BoundaryKind::Switch => 0,
            BoundaryKind::Start => 1,
        };
        bounds.sort_by(|a, b| (a.0.clone(), rank(a.1)).cmp(&(b.0.clone(), rank(b.1))));

        let mut cur: Option<(T, R)> = None; // (self_start, self_recs) if a self interval is open
        let mut overlapped = false; // did current self interval overlap at any moment?
        let mut active_other = false; // is an `other` interval currently open
        for (value, flag, recs) in bounds {
            match flag {
                BoundaryKind::Start => {
                    cur = Some((value, recs));
                    overlapped = active_other;
                }
                BoundaryKind::Stop => {
                    if overlapped {
                        let (start, s_recs) = cur.take().expect("open interval");
                        result.push((start, value, s_recs));
                    } else {
                        cur = None;
                    }
                }
                BoundaryKind::Switch => {
                    active_other = !active_other;
                    if active_other && cur.is_some() {
                        overlapped = true;
                    }
                }
            }
        }

        Intervals { items: result, keep_distinct: false }
    }
}

impl<T: Ord + Clone, R: IntervalRecords> BitOr for Intervals<T, R> {
    type Output = Intervals<T, R>;
    /// `self | other` ([`Intervals::union_with`]).
    fn bitor(self, rhs: Intervals<T, R>) -> Intervals<T, R> {
        self.union_with(&rhs)
    }
}

impl<T: Ord + Clone, R: IntervalRecords> BitAnd for Intervals<T, R> {
    type Output = Intervals<T, R>;
    /// `self & other` ([`Intervals::intersection_with`]).
    fn bitand(self, rhs: Intervals<T, R>) -> Intervals<T, R> {
        self.intersection_with(&rhs)
    }
}

impl<T: Ord + Clone, R: IntervalRecords> Sub for Intervals<T, R> {
    type Output = Intervals<T, R>;
    /// `self - other` ([`Intervals::difference_with`]).
    fn sub(self, rhs: Intervals<T, R>) -> Intervals<T, R> {
        self.difference_with(&rhs)
    }
}

impl<T: Ord + Clone, R: IntervalRecords> BitOr for &Intervals<T, R> {
    type Output = Intervals<T, R>;
    fn bitor(self, rhs: &Intervals<T, R>) -> Intervals<T, R> {
        self.union_with(rhs)
    }
}

impl<T: Ord + Clone, R: IntervalRecords> BitAnd for &Intervals<T, R> {
    type Output = Intervals<T, R>;
    fn bitand(self, rhs: &Intervals<T, R>) -> Intervals<T, R> {
        self.intersection_with(rhs)
    }
}

impl<T: Ord + Clone, R: IntervalRecords> Sub for &Intervals<T, R> {
    type Output = Intervals<T, R>;
    fn sub(self, rhs: &Intervals<T, R>) -> Intervals<T, R> {
        self.difference_with(rhs)
    }
}

/// Port of `intervals_overlap` (intervals.py:163). Check whether intervals
/// intersect: true if two non-zero intervals overlap (touching ones do not).
pub fn intervals_overlap<T: PartialOrd>(interval_a: (T, T), interval_b: (T, T)) -> bool {
    let (start_a, stop_a) = interval_a;
    let (start_b, stop_b) = interval_b;
    start_a < stop_b && stop_a > start_b
}

/// Port of `invert_intervals` (intervals.py:175): return the intervals between
/// the intervals that were passed in, inside `[first_start, last_stop]`.
///
/// The expected use case is to turn "available intervals" into "unavailable
/// intervals": `([(1, 2), (4, 5)], 0, 10) -> [(0, 1), (2, 4), (5, 10)]`.
pub fn invert_intervals<T: Ord + Clone, R: IntervalRecords>(
    intervals: impl IntoIterator<Item = (T, T)>,
    first_start: T,
    last_stop: T,
) -> Vec<(T, T)> {
    let mut items: Vec<(T, T)> = Vec::new();
    let mut prev_stop = first_start.clone();
    let mut sorted: Vec<(T, T)> = intervals.into_iter().collect();
    sorted.sort();
    for (start, stop) in sorted {
        if start > last_stop {
            break;
        }
        if prev_stop < start {
            items.push((prev_stop.clone(), start.clone()));
        }
        if stop > prev_stop {
            prev_stop = stop.clone();
        }
        if stop >= last_stop {
            break;
        }
    }
    if prev_stop < last_stop {
        items.push((prev_stop, last_stop));
    }
    // abuse Intervals to merge contiguous intervals
    Intervals::<T, R>::new(items.into_iter().map(|(start, stop)| (start, stop, R::empty())))
        .into_iter()
        .map(|(start, stop, _)| (start, stop))
        .collect()
}

impl<T: Ord + Clone, R: IntervalRecords> IntoIterator for Intervals<T, R> {
    type Item = (T, T, R);
    type IntoIter = std::vec::IntoIter<(T, T, R)>;
    fn into_iter(self) -> Self::IntoIter {
        self.items.into_iter()
    }
}

impl<'a, T: Ord + Clone, R: IntervalRecords> IntoIterator for &'a Intervals<T, R> {
    type Item = &'a (T, T, R);
    type IntoIter = std::slice::Iter<'a, (T, T, R)>;
    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Iv = Intervals<i64, BTreeSet<i64>>;

    fn recs(values: &[i64]) -> BTreeSet<i64> {
        values.iter().copied().collect()
    }

    #[test]
    fn normalization_merges_overlapping_and_adjacent() {
        let iv = Iv::new(vec![(1, 3, recs(&[1])), (3, 5, recs(&[2])), (4, 8, recs(&[3])), (10, 11, recs(&[4]))]);
        let got: Vec<(i64, i64, Vec<i64>)> = iv.into_iter().map(|(s, e, r)| (s, e, r.into_iter().collect())).collect();
        assert_eq!(got, vec![(1, 8, vec![1, 2, 3]), (10, 11, vec![4])]);
    }

    #[test]
    fn keep_distinct_keeps_adjacent() {
        let iv = Iv::with_keep_distinct(vec![(1, 3, recs(&[1])), (3, 5, recs(&[2]))], true);
        let got: Vec<(i64, i64, Vec<i64>)> = iv.into_iter().map(|(s, e, r)| (s, e, r.into_iter().collect())).collect();
        assert_eq!(got, vec![(1, 3, vec![1]), (3, 5, vec![2])]);
        // overlapping ones are still merged, with united records
        let iv = Iv::with_keep_distinct(vec![(1, 4, recs(&[1])), (3, 5, recs(&[2]))], true);
        let got: Vec<(i64, i64, Vec<i64>)> = iv.into_iter().map(|(s, e, r)| (s, e, r.into_iter().collect())).collect();
        assert_eq!(got, vec![(1, 5, vec![1, 2])]);
    }

    #[test]
    fn empty_intervals_are_discarded() {
        let iv = Iv::new(vec![(5, 5, recs(&[1])), (7, 3, recs(&[2])), (0, 1, recs(&[3]))]);
        assert_eq!(iv.len(), 1);
        assert!(iv.is_truthy());
        let empty: Iv = Iv::new(Vec::new());
        assert!(!empty.is_truthy());
        assert_eq!(empty.len(), 0);
    }

    #[test]
    fn union_intersection_difference() {
        let a = Iv::new(vec![(1, 5, recs(&[1])), (7, 9, recs(&[2]))]);
        let b = Iv::new(vec![(4, 8, recs(&[3]))]);
        // | : union with united records — everything overlaps after normalization
        let got: Vec<(i64, i64, Vec<i64>)> = (&a | &b).into_iter().map(|(s, e, r)| (s, e, r.into_iter().collect())).collect();
        assert_eq!(got, vec![(1, 9, vec![1, 2, 3])]);
        // & : intersection keeps the records of the left operand
        let got: Vec<(i64, i64, Vec<i64>)> = (&a & &b).into_iter().map(|(s, e, r)| (s, e, r.into_iter().collect())).collect();
        assert_eq!(got, vec![(4, 5, vec![1]), (7, 8, vec![2])]);
        // - : difference keeps the records of the left operand
        let got: Vec<(i64, i64, Vec<i64>)> = (&a - &b).into_iter().map(|(s, e, r)| (s, e, r.into_iter().collect())).collect();
        assert_eq!(got, vec![(1, 4, vec![1]), (8, 9, vec![2])]);
        // b - a
        let got: Vec<(i64, i64, Vec<i64>)> = (&b - &a).into_iter().map(|(s, e, r)| (s, e, r.into_iter().collect())).collect();
        assert_eq!(got, vec![(5, 7, vec![3])]);
    }

    #[test]
    fn overlapping_with() {
        let a = Iv::new(vec![(1, 3, recs(&[1])), (5, 7, recs(&[2])), (10, 12, recs(&[3]))]);
        let b = Iv::new(vec![(2, 6, recs(&[9])), (9, 11, recs(&[8]))]);
        // whole intervals of a that overlap b (not clipped)
        let got: Vec<(i64, i64, Vec<i64>)> = a.overlapping_with(&b).into_iter().map(|(s, e, r)| (s, e, r.into_iter().collect())).collect();
        assert_eq!(got, vec![(1, 3, vec![1]), (5, 7, vec![2]), (10, 12, vec![3])]);
        let b2 = Iv::new(vec![(6, 8, recs(&[9]))]);
        let got: Vec<(i64, i64, Vec<i64>)> = a.overlapping_with(&b2).into_iter().map(|(s, e, r)| (s, e, r.into_iter().collect())).collect();
        assert_eq!(got, vec![(5, 7, vec![2])]);
        // only touching: no overlap
        let b3 = Iv::new(vec![(3, 5, recs(&[9])), (7, 10, recs(&[8]))]);
        let got: Vec<(i64, i64, Vec<i64>)> = a.overlapping_with(&b3).into_iter().map(|(s, e, r)| (s, e, r.into_iter().collect())).collect();
        assert!(got.is_empty());
    }

    #[test]
    fn intervals_overlap_examples() {
        assert!(intervals_overlap((1, 3), (2, 4)));
        assert!(intervals_overlap((1, 5), (3, 4)));
        assert!(!intervals_overlap((1, 3), (3, 5))); // touching
        assert!(!intervals_overlap((1, 3), (4, 5)));
        assert!(!intervals_overlap((3, 1), (2, 4))); // empty interval
    }

    #[test]
    fn invert_intervals_docstring_example() {
        // ([(1, 2), (4, 5)], 0, 10) -> [(0, 1), (2, 4), (5, 10)]
        let got = invert_intervals::<i64, BTreeSet<i64>>(vec![(1, 2), (4, 5)], 0, 10);
        assert_eq!(got, vec![(0, 1), (2, 4), (5, 10)]);
        // contiguous and out-of-range intervals get merged/dropped
        let got = invert_intervals::<i64, BTreeSet<i64>>(vec![(0, 2), (2, 4), (8, 20)], 0, 10);
        assert_eq!(got, vec![(4, 8)]);
        let got = invert_intervals::<i64, BTreeSet<i64>>(Vec::<(i64, i64)>::new(), 2, 5);
        assert_eq!(got, vec![(2, 5)]);
    }

    #[test]
    fn iteration_and_reversal() {
        let iv = Iv::new(vec![(1, 2, recs(&[1])), (3, 4, recs(&[2]))]);
        let forward: Vec<i64> = iv.iter().map(|(s, _, _)| *s).collect();
        assert_eq!(forward, vec![1, 3]);
        let backward: Vec<i64> = iv.iter_rev().map(|(s, _, _)| *s).collect();
        assert_eq!(backward, vec![3, 1]);
    }
}
