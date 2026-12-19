//! A name → row index for rows that already hold their own names, so no name is stored twice.

use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hash},
};

/// Open addressing over one flat table. Each used cell is the name's 32-bit hash above its row number plus one;
/// zero is an empty cell. The caller supplies a row's name, which must not change while the row is listed.
#[derive(Debug, Clone, Default)]
pub struct Slots {
    hasher: RandomState,
    cells: Vec<u64>,
    len: usize,
}
impl Slots {
    pub fn with_capacity(rows: usize) -> Self {
        let mut slots = Self::default();
        if rows > 0 {
            slots.cells = vec![0; Self::size(rows)];
        }
        slots
    }
    /// The smallest table that keeps an eighth of its cells empty, so every probe ends.
    fn size(rows: usize) -> usize {
        (rows * 8 / 7 + 1).next_power_of_two().max(8)
    }
    fn hash(&self, name: impl Hash) -> u32 {
        self.hasher.hash_one(name) as u32
    }
    /// The cell holding `name`, or the empty one where its probe ended.
    fn find<K: Eq>(&self, hash: u32, name: K, at: impl Fn(usize) -> K) -> Result<usize, usize> {
        let mask = self.cells.len() - 1;
        let mut i = hash as usize & mask;
        loop {
            match self.cells[i] {
                0 => return Err(i),
                cell if (cell >> 32) as u32 == hash && at(row(cell)) == name => return Ok(i),
                _ => i = (i + 1) & mask,
            }
        }
    }
    pub fn get<'a>(&self, name: &str, at: impl Fn(usize) -> &'a str) -> Option<usize> {
        self.get_by(name, |i| at(i))
    }
    /// Look up a borrowed key, including a pair of names. Use the same
    /// key projection for every operation on one index.
    pub fn get_by<K: Eq + Hash + Copy>(&self, name: K, at: impl Fn(usize) -> K) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        let i = self.find(self.hash(name), name, at).ok()?;
        Some(row(self.cells[i]))
    }
    /// Point `name` at `index`, in place of any row it had. `at` is only asked about rows already listed.
    pub fn insert<'a>(&mut self, name: &str, index: usize, at: impl Fn(usize) -> &'a str) {
        self.put(name, index, |i| at(i), true);
    }
    /// Keep the first row with this key. Later rows can be grouped under
    /// the returned index without storing another copy of their names.
    pub fn first_or_insert<K: Eq + Hash + Copy>(
        &mut self,
        name: K,
        index: usize,
        at: impl Fn(usize) -> K,
    ) -> usize {
        self.put(name, index, at, false)
    }
    fn put<K: Eq + Hash + Copy>(
        &mut self,
        name: K,
        index: usize,
        at: impl Fn(usize) -> K,
        replace: bool,
    ) -> usize {
        let number = u32::try_from(index + 1).expect("fewer than four billion rows");
        if Self::size(self.len + 1) > self.cells.len() {
            let bigger = vec![0; Self::size(self.len + 1)];
            for cell in std::mem::replace(&mut self.cells, bigger) {
                self.place(cell);
            }
        }
        let hash = self.hash(name);
        let i = match self.find(hash, name, at) {
            Ok(i) if !replace => return row(self.cells[i]),
            Ok(i) => i,
            Err(i) => {
                self.len += 1;
                i
            }
        };
        self.cells[i] = (u64::from(hash) << 32) | u64::from(number);
        index
    }
    /// Put a cell known to be absent in the first empty place its probe reaches.
    fn place(&mut self, cell: u64) {
        if cell == 0 {
            return;
        }
        let mask = self.cells.len() - 1;
        let mut i = (cell >> 32) as usize & mask;
        while self.cells[i] != 0 {
            i = (i + 1) & mask;
        }
        self.cells[i] = cell;
    }
    pub fn remove<'a>(&mut self, name: &str, at: impl Fn(usize) -> &'a str) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        let mut i = self.find(self.hash(name), name, |i| at(i)).ok()?;
        let removed = row(std::mem::take(&mut self.cells[i]));
        self.len -= 1;
        // A later cell may have probed past this one, so place the rest of the run again.
        let mask = self.cells.len() - 1;
        loop {
            i = (i + 1) & mask;
            match std::mem::take(&mut self.cells[i]) {
                0 => return Some(removed),
                cell => self.place(cell),
            }
        }
    }
}
fn row(cell: u64) -> usize {
    (cell as u32 - 1) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn borrowed_pairs_keep_the_first_exact_row_as_the_table_grows() {
        let mut rows: Vec<_> = (0..4000)
            .map(|n| (format!("title {}", n % 31), format!("artist {}", n % 13)))
            .collect();
        rows.extend([("a".into(), "bc".into()), ("ab".into(), "c".into())]);
        let pair = |i: usize| (rows[i].0.as_str(), rows[i].1.as_str());
        let mut slots = Slots::default();
        let mut expected = HashMap::new();
        for i in 0..rows.len() {
            assert_eq!(
                slots.first_or_insert(pair(i), i, pair),
                *expected.entry(pair(i)).or_insert(i)
            );
        }
        for (key, index) in expected {
            assert_eq!(slots.get_by(key, pair), Some(index));
        }
        assert_eq!(slots.get_by(("ABC", ""), pair), None);
    }

    #[test]
    fn slots_answer_like_a_map_through_growth_replacement_and_removal() {
        let names: Vec<String> = (0..5000)
            .map(|i| format!("id {}", i * 7919 % 2600))
            .collect();
        let at = |i: usize| names[i].as_str();
        let mut slots = Slots::default();
        let mut map: HashMap<&str, usize> = HashMap::new();
        assert_eq!(slots.get("id 0", at), None);
        assert_eq!(slots.remove("id 0", at), None);
        for (i, name) in names.iter().enumerate() {
            slots.insert(name, i, at);
            map.insert(name, i);
            if i % 3 == 0 {
                let gone = names[i / 2].as_str();
                assert_eq!(slots.remove(gone, at), map.remove(gone), "{gone}");
            }
        }
        assert_eq!(slots.len, map.len());
        for name in names.iter().map(String::as_str).chain(["", "missing"]) {
            assert_eq!(slots.get(name, at), map.get(name).copied(), "{name}");
        }
        let copy = slots.clone();
        for name in &names {
            assert_eq!(slots.remove(name, at), map.remove(name.as_str()));
        }
        assert!(slots.cells.iter().all(|&cell| cell == 0));
        assert!(copy.len > 0);
    }

    #[test]
    fn a_sized_table_never_grows_and_names_that_share_a_hash_stay_apart() {
        for rows in [1, 7, 8, 100, 14_207] {
            let names: Vec<String> = (0..rows).map(|i| i.to_string()).collect();
            let at = |i: usize| names[i].as_str();
            let mut slots = Slots::with_capacity(rows);
            let cells = slots.cells.len();
            for (i, name) in names.iter().enumerate() {
                slots.insert(name, i, at);
            }
            assert_eq!(slots.cells.len(), cells);
            assert!(
                names
                    .iter()
                    .enumerate()
                    .all(|(i, n)| slots.get(n, at) == Some(i))
            );
        }
        // Both cells carry one hash: only the names tell them apart.
        let names = ["one", "two"];
        let mut slots = Slots::with_capacity(2);
        let hash = u64::from(slots.hash("two")) << 32;
        slots.place(hash | 1);
        slots.place(hash | 2);
        slots.len = 2;
        assert_eq!(slots.get("two", |i| names[i]), Some(1));
        assert_eq!(slots.remove("two", |i| names[i]), Some(1));
        assert_eq!(slots.get("two", |i| names[i]), None);
    }
}
