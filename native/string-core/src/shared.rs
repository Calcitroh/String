//! A saved revision can outlive a frame. The next edit copies only the part
//! still being read, and only if that reader hasn't already finished.

use serde::Serialize;
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};

/// Owned, copy-on-write data. Serialization is identical to the wrapped type.
#[derive(Default, Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Shared<T>(Arc<T>);

impl<T> Shared<T> {
    pub(crate) fn watch(&self) -> std::sync::Weak<T> {
        Arc::downgrade(&self.0)
    }
}

impl<T> From<T> for Shared<T> {
    fn from(value: T) -> Self {
        Self(Arc::new(value))
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

impl<T> FromIterator<T> for Shared<Vec<T>> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Vec::from_iter(iter).into()
    }
}
