//! Playback order, manual entries and list history shared by the player and screens.

mod continuation;
mod edits;
pub use continuation::{AdvancePlan, NextAction, PlaybackOptions};

use crate::{Fields, Shared};
use rand::{RngExt, seq::SliceRandom};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

/// Immutable library path shared by the lookup table, album, artist, queue
/// and preloaded continuation. Each list slot is one pointer. Paths are still
/// serialized as strings and compare by value across scans and snapshots.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct SongId(Arc<String>);

impl From<String> for SongId {
    fn from(id: String) -> Self {
        Self(Arc::new(id))
    }
}
impl From<&str> for SongId {
    fn from(id: &str) -> Self {
        id.to_owned().into()
    }
}
impl std::ops::Deref for SongId {
    type Target = String;
    fn deref(&self) -> &String {
        &self.0
    }
}
impl AsRef<str> for SongId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}
impl std::fmt::Display for SongId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_str().fmt(f)
    }
}
impl std::borrow::Borrow<str> for SongId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}
impl std::borrow::Borrow<String> for SongId {
    fn borrow(&self) -> &String {
        self
    }
}
impl PartialEq<str> for SongId {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}
impl PartialEq<&str> for SongId {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}
impl PartialEq<String> for SongId {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: SongId,
    pub manual: bool,
}
impl Item {
    pub(crate) fn song(id: SongId) -> Self {
        Self { id, manual: false }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Boundary {
    pub start: usize,
    pub ctx: Value,
    #[serde(flatten)]
    pub extra: Fields,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Position {
    pub at: isize,
    pub pos: f64,
    pub ctx: Value,
    pub list_start: usize,
    pub past: Vec<Boundary>,
    pub shuffle: bool,
    pub repeat: Repeat,
    #[serde(flatten)]
    pub extra: Fields,
}
impl Default for Position {
    fn default() -> Self {
        Self {
            at: -1,
            pos: 0.,
            ctx: Value::Null,
            list_start: 0,
            past: vec![],
            shuffle: false,
            repeat: Repeat::Off,
            extra: Fields::new(),
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Song {
    pub artist_key: Arc<str>,
    pub hidden: bool,
    pub unplayable: bool,
}
#[derive(Debug, Clone)]
pub struct Group {
    pub key: Arc<str>,
    pub name: Arc<str>,
    pub ids: Vec<SongId>,
}

/// Supply the same displayed order as the sorted Songs, Albums and Artists pages.
#[derive(Debug, Default)]
pub struct Catalog {
    pub tracks: HashMap<SongId, Song>,
    /// Shared with the Songs page, which shows this order.
    pub songs: Arc<[SongId]>,
    pub albums: Vec<Group>,
    pub artists: Vec<Group>,
    /// A key a song's album had on its own → the key of the album it was joined into.
    pub album_aliases: HashMap<String, String>,
}
impl Catalog {
    fn playable_id(&self, id: &str) -> Option<&SongId> {
        let (key, song) = self.tracks.get_key_value(id)?;
        (!song.hidden && !song.unplayable).then_some(key)
    }
    fn playable(&self, id: &str) -> bool {
        self.playable_id(id).is_some()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Queue {
    // Position changes on every save, but the orders usually survive many
    // songs. Keep both arrays independent of position and of each other.
    pub(crate) items: Shared<Vec<Item>>,
    pub(crate) orig: Shared<Vec<SongId>>,
    pub(crate) position: Position,
    pub(crate) legacy_missing_order: bool,
    revision: u64,
    history: Shared<Vec<String>>,
    history_revision: u64,
}

impl Queue {
    /// Changes with the order, contents, or current place, but not every time
    /// playback advances within a song. UI snapshots can safely reuse indices.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Saved queues and fresh scans can own different copies of the same
    /// path. Reconnect only exact matches. This doesn't edit the queue or
    /// invalidate preloads, and missing IDs remain available for recovery.
    pub fn share_catalog_ids(&mut self, lib: &Catalog) {
        for id in self
            .items
            .iter_mut()
            .map(|item| &mut item.id)
            .chain(self.orig.iter_mut())
        {
            if let Some((canonical, _)) = lib.tracks.get_key_value(id) {
                *id = canonical.clone();
            }
        }
    }

    pub(crate) fn changed(&mut self) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: std::sync::LazyLock<AtomicU64> =
            std::sync::LazyLock::new(|| AtomicU64::new(rand::random::<u64>() | 1));
        self.revision = NEXT.fetch_add(1, Ordering::Relaxed);
    }
    pub fn history(&self) -> &[String] {
        &self.history
    }
    /// Recent songs follow confirmed audio starts. The order revision also
    /// changes when a request is queued and does not track confirmations.
    pub fn history_revision(&self) -> u64 {
        self.history_revision
    }
    /// Call only after the active output confirms it started or resumed this song.
    pub fn confirm_playing(&mut self, id: &str) {
        if self.current() == Some(id) && !self.history.first().is_some_and(|last| last == id) {
            let history = &mut *self.history;
            history.insert(0, id.to_owned());
            history.truncate(80);
            // Two independent edits of cloned queues must not reuse the same key.
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            self.history_revision = NEXT.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub fn items(&self) -> &[Item] {
        &self.items
    }
    pub fn original(&self) -> &[SongId] {
        &self.orig
    }
    pub fn at(&self) -> Option<usize> {
        usize::try_from(self.position.at).ok()
    }
    pub fn current(&self) -> Option<&str> {
        self.current_id().map(|id| id.as_str())
    }
    /// A view can retain the current id across a queue change without
    /// copying its path on every frame.
    pub fn current_id(&self) -> Option<&SongId> {
        self.items.get(self.at()?).map(|x| &x.id)
    }
    pub fn pos(&self) -> f64 {
        self.position.pos
    }
    pub fn seek(&mut self, seconds: f64) {
        if seconds.is_finite() {
            self.position.pos = seconds.max(0.);
        }
    }
    pub fn shuffled(&self) -> bool {
        self.position.shuffle
    }
    pub fn repeat(&self) -> Repeat {
        self.position.repeat
    }
    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.position.repeat = repeat;
        self.changed();
    }
    pub fn cycle_repeat(&mut self) {
        self.set_repeat(match self.repeat() {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        });
    }
    fn ahead(&self) -> usize {
        self.at().map_or(0, |i| i + 1)
    }
    pub fn upcoming(&self) -> &[Item] {
        &self.items[self.ahead()..]
    }

    fn list(&self, i: usize) -> (usize, usize, &Value) {
        let p = &self.position;
        if i >= p.list_start || p.past.is_empty() {
            return (p.list_start, self.items.len(), &p.ctx);
        }
        let mut end = p.list_start;
        for b in p.past.iter().rev() {
            if i >= b.start {
                return (b.start, end, &b.ctx);
            }
            end = b.start;
        }
        (0, end, &Value::Null)
    }
    pub fn context(&self, index: Option<usize>) -> &Value {
        self.list(index.or(self.at()).unwrap_or(0)).2
    }

    fn start(&mut self, i: usize) {
        self.position.at = i as isize;
        self.position.pos = 0.;
        self.changed();
    }
    pub fn jump(&mut self, i: usize, lib: &Catalog) -> bool {
        if self.items.get(i).is_some_and(|x| lib.playable(&x.id)) {
            self.start(i);
            true
        } else {
            false
        }
    }
    pub fn previous(&mut self, seconds: f64, lib: &Catalog) -> Option<&str> {
        if let Some(at) = self.at()
            && seconds <= 3.5
        {
            let mut prev = (0..at).rev().find(|i| lib.playable(&self.items[*i].id));
            if prev.is_none() && self.repeat() == Repeat::All {
                prev = (at..self.list(at).1)
                    .rev()
                    .find(|i| lib.playable(&self.items[*i].id));
            }
            if let Some(i) = prev {
                self.start(i);
                return self.current();
            }
        }
        self.seek(0.);
        self.current()
    }
    pub fn play_ids(
        &mut self,
        given: &[impl AsRef<str>],
        start_at: isize,
        ctx: Value,
        lib: &Catalog,
    ) -> bool {
        let requested = usize::try_from(start_at).ok().filter(|&i| i < given.len());
        let mut ids = Vec::with_capacity(given.len());
        let mut prefix = 0;
        for (i, id) in given.iter().enumerate() {
            if Some(i) == requested {
                prefix = ids.len();
            }
            if let Some(key) = lib.playable_id(id.as_ref()) {
                ids.push(key.clone());
            }
        }
        if ids.is_empty() {
            return false;
        }
        let manual: Vec<_> = self
            .upcoming()
            .iter()
            .filter(|x| x.manual)
            .cloned()
            .collect();
        let mut at = if requested.is_some() {
            prefix.min(ids.len() - 1)
        } else {
            rand::rng().random_range(0..ids.len())
        };
        self.orig = ids.into();
        self.legacy_missing_order = false;
        self.items = self.orig.iter().cloned().map(Item::song).collect();
        if self.shuffled() {
            self.items.swap(0, at);
            self.items[1..].shuffle(&mut rand::rng());
            at = 0;
        }
        self.items.splice(at + 1..at + 1, manual);
        self.position.ctx = ctx;
        self.position.list_start = 0;
        self.position.past.clear();
        self.start(at);
        true
    }
}
