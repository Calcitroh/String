//! The analysis workers append one row at a time, while saves and library
//! suggestions read snapshots. Keep the stable table shared. Only changes
//! arriving while a reader is active need a separate copy.
use serde::{Deserialize, Deserializer};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone)]
pub(crate) struct SnapshotMap<V> {
    base: Arc<HashMap<String, V>>,
    edits: HashMap<String, V>,
    len: usize,
}

impl<V> Default for SnapshotMap<V> {
    fn default() -> Self {
        HashMap::new().into()
    }
}

impl<V> From<HashMap<String, V>> for SnapshotMap<V> {
    fn from(table: HashMap<String, V>) -> Self {
        Self {
            len: table.len(),
            base: Arc::new(table),
            edits: HashMap::new(),
        }
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for SnapshotMap<V> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        HashMap::deserialize(d).map(Self::from)
    }
}

impl<V> SnapshotMap<V> {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, key: &str) -> Option<&V> {
        self.edits.get(key).or_else(|| self.base.get(key))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.base
            .iter()
            .filter(|(k, _)| !self.edits.contains_key(k.as_str()))
            .chain(&self.edits)
    }

    pub fn insert(&mut self, key: String, value: V) {
        if let Some(base) = Arc::get_mut(&mut self.base) {
            if !self.edits.is_empty() {
                base.extend(std::mem::take(&mut self.edits));
            }
            base.insert(key, value);
            self.len = base.len();
        } else {
            let new = !self.base.contains_key(&key);
            if self.edits.insert(key, value).is_none() && new {
                self.len += 1;
            }
        }
    }

    /// Bulk changes are rare. Keep in-flight checkpoints immutable.
    pub fn retain(&mut self, keep: impl Fn(&V) -> bool)
    where
        V: Clone,
    {
        let base = Arc::make_mut(&mut self.base);
        base.extend(std::mem::take(&mut self.edits));
        base.retain(|_, value| keep(value));
        self.len = base.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_save_and_suggestions_keep_their_own_final_values() {
        let mut live = SnapshotMap::default();
        live.insert("a".into(), 1);
        let save = live.clone();
        live.insert("b".into(), 2);
        live.insert("a".into(), 3);
        let picks = live.clone();
        live.insert("a".into(), 4);
        live.insert("b".into(), 5);
        assert!(Arc::ptr_eq(&live.base, &save.base));
        assert_eq!(save.get("a"), Some(&1));
        assert_eq!(save.get("b"), None);
        assert_eq!(picks.get("a"), Some(&3));
        assert_eq!(picks.get("b"), Some(&2));
        assert_eq!(live.len(), 2);
        assert_eq!(live.iter().count(), 2);
        drop(save);
        drop(picks);
        live.insert("c".into(), 6);
        assert!(live.edits.is_empty());
        assert_eq!(live.len(), 3);
        assert_eq!(live.get("a"), Some(&4));
        assert_eq!(live.get("b"), Some(&5));
        assert_eq!(live.get("c"), Some(&6));
    }
}
