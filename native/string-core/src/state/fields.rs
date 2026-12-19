//! Editable top-level entries in state.json. A snapshot shares the table.
//! An edit during a save copies the short list of keys and the changed value,
//! so moving the volume slider doesn't duplicate every play and playlist.

use crate::{Fields, Shared};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    ops::{Index, IndexMut},
    sync::Weak,
};

/// A change detector for one field. Shared uses Arc::make_mut, so a write
/// detaches these weak references even when nobody holds a saved copy.
/// Watching a large field neither retains its contents nor forces a deep copy.
#[derive(Debug)]
pub struct FieldRevision(Weak<Value>);

impl PartialEq for FieldRevision {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}
impl Eq for FieldRevision {}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ProfileFields(Shared<BTreeMap<String, Shared<Value>>>);

impl From<Fields> for ProfileFields {
    fn from(fields: Fields) -> Self {
        let saved = fields
            .into_iter()
            .map(|(k, v)| (k, Shared::from(v)))
            .collect::<BTreeMap<_, _>>();
        Self(saved.into())
    }
}

impl ProfileFields {
    pub fn revision(&self, key: &str) -> FieldRevision {
        FieldRevision(self.0.get(key).map(Shared::watch).unwrap_or_default())
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key).map(|v| &**v)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.0.get_mut(key).map(|v| &mut **v)
    }

    pub fn get_or_insert_with(&mut self, key: &str, new: impl FnOnce() -> Value) -> &mut Value {
        let fields = &mut *self.0;
        if !fields.contains_key(key) {
            fields.insert(key.to_owned(), new().into());
        }
        fields.get_mut(key).unwrap()
    }

    /// Get or repair an object owned by the caller, keeping the other keys.
    pub fn object(&mut self, key: &str) -> &mut Fields {
        let value = self.get_or_insert_with(key, || Value::Object(Fields::new()));
        if !value.is_object() {
            *value = Value::Object(Fields::new());
        }
        value.as_object_mut().unwrap()
    }

    pub fn insert(&mut self, key: String, value: Value) -> Option<Shared<Value>> {
        self.0.insert(key, value.into())
    }

    pub fn remove(&mut self, key: &str) -> Option<Shared<Value>> {
        self.0.remove(key)
    }
}

impl Index<&str> for ProfileFields {
    type Output = Value;

    fn index(&self, key: &str) -> &Value {
        &self.0[key]
    }
}

impl IndexMut<&str> for ProfileFields {
    fn index_mut(&mut self, key: &str) -> &mut Value {
        self.get_mut(key).expect("missing state field")
    }
}

#[test]
fn watched_field_tracks_in_place_and_shared_writes_only_to_its_own_key() {
    let mut fields = ProfileFields::default();
    let absent = fields.revision("hidden");
    fields.object("hidden").insert("a".into(), true.into());
    let one = fields.revision("hidden");
    assert_ne!(one, absent);
    fields.object("liked").insert("b".into(), true.into());
    assert_eq!(one, fields.revision("hidden"));
    fields["hidden"]["c"] = true.into();
    let two = fields.revision("hidden");
    assert_ne!(two, one);
    assert!(one.0.upgrade().is_none());
    let saved = fields.clone();
    fields.object("hidden").clear();
    assert_ne!(two, fields.revision("hidden"));
    assert_eq!(two, saved.revision("hidden"));
    fields.remove("hidden");
    assert_eq!(absent, fields.revision("hidden"));
}
