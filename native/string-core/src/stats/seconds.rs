//! One day's seconds by dictionary index: a sorted array that history layers can share.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{collections::BTreeMap, fmt, ops::Index, sync::Arc};

/// Reads and saves like a `BTreeMap<usize, f64>`. Clones share their rows until one changes.
#[derive(Clone, Default)]
pub struct Seconds(Arc<[(usize, f64)]>);

impl Seconds {
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// In index order.
    pub fn iter<'a>(&'a self) -> Iter<'a> {
        let pair: fn(&'a (usize, f64)) -> (&'a usize, &'a f64) = |row| (&row.0, &row.1);
        self.0.iter().map(pair)
    }
    fn find(&self, index: usize) -> Result<usize, usize> {
        self.0.binary_search_by_key(&index, |row| row.0)
    }
    pub fn get(&self, index: &usize) -> Option<&f64> {
        self.find(*index).ok().map(|at| &self.0[at].1)
    }
    pub(super) fn add(&mut self, index: usize, secs: f64) {
        match self.find(index) {
            Ok(at) => Arc::make_mut(&mut self.0)[at].1 += secs,
            Err(at) => {
                let mut rows = Vec::with_capacity(self.0.len() + 1);
                rows.extend_from_slice(&self.0[..at]);
                // As a map's new entry did: a first -0.0 is saved as 0.0.
                rows.push((index, 0. + secs));
                rows.extend_from_slice(&self.0[at..]);
                self.0 = rows.into();
            }
        }
    }
    /// Add many rows at once, in any order, summing each index in the order its rows came.
    pub(super) fn add_all(&mut self, more: impl IntoIterator<Item = (usize, f64)>) {
        let mut rows: Vec<_> = more.into_iter().collect();
        if rows.is_empty() {
            return;
        }
        rows.sort_by_key(|row| row.0);
        let mut out: Vec<(usize, f64)> = Vec::with_capacity(self.0.len() + rows.len());
        let mut old = self.0.iter().copied().peekable();
        for (index, secs) in rows {
            while let Some(row) = old.next_if(|row| row.0 <= index) {
                out.push(row);
            }
            match out.last_mut() {
                Some(last) if last.0 == index => last.1 += secs,
                _ => out.push((index, 0. + secs)),
            }
        }
        out.extend(old);
        self.0 = out.into();
    }
    /// Map one day's plays to new song or artist indices. The saved rows are
    /// sorted and unique. Matching them in order proves no rows merged or moved.
    pub(super) fn remapped(
        &self,
        to: &[usize],
        saved: &Self,
        rows: &mut Vec<(usize, f64)>,
    ) -> Self {
        if self.len() == saved.len()
            && self.0.iter().zip(&*saved.0).all(|(&(i, x), &(j, y))| {
                to.get(i) == Some(&j) && (0. + x).to_bits() == y.to_bits()
            })
        {
            return saved.clone();
        }
        rows.clear();
        rows.reserve(self.len());
        rows.extend(
            self.0
                .iter()
                .filter_map(|&(i, x)| Some((*to.get(i)?, 0. + x))),
        );
        // Stable order matters for rounding. Reuse this buffer across both
        // tables and all days, copying only genuinely changed rows into the result.
        rows.sort_by_key(|r| r.0);
        rows.dedup_by(|next, kept| {
            if next.0 == kept.0 {
                kept.1 += next.1;
                true
            } else {
                false
            }
        });
        if saved.same_rows(rows) {
            saved.clone()
        } else {
            Self(rows.as_slice().into())
        }
    }

    pub(super) fn remove(&mut self, index: usize) -> Option<f64> {
        let at = self.find(index).ok()?;
        let secs = self.0[at].1;
        let mut rows = self.0.to_vec();
        rows.remove(at);
        self.0 = rows.into();
        Some(secs)
    }
    /// Drop the rows a dictionary of `len` names doesn't have.
    pub(super) fn keep_below(&mut self, len: usize) {
        let keep = self.0.partition_point(|row| row.0 < len);
        if keep < self.0.len() {
            self.0 = self.0[..keep].into();
        }
    }
    /// Equal to the last bit, so sharing one for the other can't change a saved number.
    pub(super) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.same_rows(&other.0)
    }
    fn same_rows(&self, other: &[(usize, f64)]) -> bool {
        self.len() == other.len()
            && self
                .0
                .iter()
                .zip(other)
                .all(|(a, b)| a.0 == b.0 && a.1.to_bits() == b.1.to_bits())
    }
    #[cfg(test)]
    pub(super) fn shares(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
/// Like collecting a map: the last row of a repeated index is the one kept.
impl FromIterator<(usize, f64)> for Seconds {
    fn from_iter<I: IntoIterator<Item = (usize, f64)>>(rows: I) -> Self {
        let mut rows: Vec<_> = rows.into_iter().collect();
        Self::from_scratch(&mut rows)
    }
}
impl Seconds {
    /// Keep the last value of each index as when collecting. The caller can
    /// immediately reuse the buffer to read the next dictionary.
    pub(super) fn from_scratch(rows: &mut Vec<(usize, f64)>) -> Self {
        rows.sort_by_key(|row| row.0);
        rows.dedup_by(|next, kept| {
            let same = next.0 == kept.0;
            if same {
                kept.1 = next.1;
            }
            same
        });
        Self(rows.as_slice().into())
    }
}
pub type Iter<'a> = std::iter::Map<
    std::slice::Iter<'a, (usize, f64)>,
    fn(&'a (usize, f64)) -> (&'a usize, &'a f64),
>;
impl<'a> IntoIterator for &'a Seconds {
    type Item = (&'a usize, &'a f64);
    type IntoIter = Iter<'a>;
    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}
impl Index<&usize> for Seconds {
    type Output = f64;
    fn index(&self, index: &usize) -> &f64 {
        self.get(index).expect("a listed index")
    }
}
impl fmt::Debug for Seconds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self).finish()
    }
}
impl Serialize for Seconds {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self)
    }
}
impl<'de> Deserialize<'de> for Seconds {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(BTreeMap::<usize, f64>::deserialize(d)?
            .into_iter()
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remapping_reuses_only_exact_rows_and_keeps_the_order_of_summation() {
        let mut scratch = Vec::new();
        // Dates need not have the same length, index order or number of artists.
        for n in [0usize, 10, 81, 600, 9, 2, 101, 8] {
            let plays = Seconds::from_iter(
                (0..n).map(|i| (i, [1e18, 1., -1e18, 2., -0., 0.125, 0.3][i % 7])),
            );
            for range in [n + 1, n.max(1), 13, 2, 1] {
                let to: Vec<_> = (0..n).map(|i| i * 97 % range).collect();
                for map in [&to[..], &to[..n / 2]] {
                    let mut expected = Seconds::default();
                    expected.add_all(plays.iter().filter_map(|(&i, &s)| Some((*map.get(i)?, s))));
                    let result = plays.remapped(map, &plays, &mut scratch);
                    assert!(expected.same(&result));
                    assert!(
                        plays
                            .remapped(map, &expected, &mut scratch)
                            .shares(&expected)
                    );
                }
            }
        }
        let zero = Seconds::from_iter([(0, -0.)]);
        let saved = zero.remapped(&[0], &zero, &mut scratch);
        assert!(!saved.shares(&zero));
        assert_eq!(saved[&0].to_bits(), 0f64.to_bits());
        assert!(saved.remapped(&[0], &saved, &mut scratch).shares(&saved));
    }

    #[test]
    fn seconds_keep_the_maps_order_sums_and_saved_text() {
        let mut map = BTreeMap::new();
        let mut one = Seconds::default();
        for n in 0..500usize {
            let (i, s) = (n * 37 % 90, 0.1 * n as f64);
            *map.entry(i).or_insert(0.) += s;
            one.add(i, s);
        }
        let mut all = Seconds::default();
        all.add_all((0..250).map(|n: usize| (n * 37 % 90, 0.1 * n as f64)));
        all.add_all((250..500).map(|n: usize| (n * 37 % 90, 0.1 * n as f64)));
        let text = serde_json::to_string(&map).unwrap();
        for seconds in [&one, &all] {
            assert!(seconds.iter().eq(map.iter()));
            assert_eq!(serde_json::to_string(seconds).unwrap(), text);
        }
        assert!(one.same(&all));
        let back: Seconds = serde_json::from_str(&text).unwrap();
        assert!(back.same(&one));
        assert_eq!((one.get(&89), one.get(&90)), (map.get(&89), None));

        let copy = one.clone();
        assert_eq!(one.remove(40), map.remove(&40));
        assert_eq!(one.remove(40), None);
        one.keep_below(60);
        map.retain(|&i, _| i < 60);
        assert!(one.iter().eq(map.iter()));
        assert!(copy.same(&all));
        assert_eq!(Seconds::from_iter([(3, 1.), (1, 2.), (3, 5.)])[&3], 5.);
    }
}
