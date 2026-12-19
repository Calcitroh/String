//! Short-lived index for the exact tag text shared by one scan or cache read.
//! The tracks keep just the strings. No index follows them into the player.

use crate::{slots::Slots, tags::Tags};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Labels {
    slots: Slots,
    names: Vec<Arc<str>>,
}

impl Labels {
    fn intern(&mut self, name: &str, make: impl FnOnce() -> Arc<str>) -> Arc<str> {
        if name.is_empty() {
            return Arc::default();
        }
        let i = self
            .slots
            .first_or_insert(name, self.names.len(), |i| &*self.names[i]);
        if i == self.names.len() {
            self.names.push(make());
        }
        self.names[i].clone()
    }

    pub(super) fn read(&mut self, name: &str) -> Arc<str> {
        self.intern(name, || name.into())
    }

    pub(super) fn share(&mut self, tags: &mut Tags) {
        for name in [
            &mut tags.artist,
            &mut tags.album,
            &mut tags.album_artist,
            &mut tags.format,
            &mut tags.genre,
        ] {
            if !name.is_empty() {
                *name = self.intern(name, || name.clone());
            }
        }
    }
}
