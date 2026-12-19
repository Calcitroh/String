//! Every song in the library, looked up by id. Rows hold their own ids, so the index repeats none of them.
use super::Song;
use std::ops::Index;
use string_core::slots::Slots;

#[derive(Default)]
pub struct Songs {
    rows: Vec<Song>,
    slots: Slots,
}
fn id<'a>(rows: &'a [Song]) -> impl Fn(usize) -> &'a str {
    move |i| rows[i].id.as_str()
}
impl Songs {
    pub(super) fn with_capacity(songs: usize) -> Self {
        Self {
            rows: Vec::with_capacity(songs),
            slots: Slots::with_capacity(songs),
        }
    }
    /// A repeated id keeps its last song.
    pub(super) fn insert(&mut self, song: Song) {
        let index = self
            .slots
            .first_or_insert(song.id.as_str(), self.rows.len(), id(&self.rows));
        if index == self.rows.len() {
            self.rows.push(song);
        } else {
            self.rows[index] = song;
        }
    }
    /// The initial catalog follows insertion order, minus hidden songs.
    /// A gap or a repeated path must use the same last-wins lookup as
    /// every other operation. Resume the sequential walk after the gap.
    pub(super) fn visible_rows(&self, shown: &[super::SongId]) -> std::sync::Arc<[u32]> {
        let mut next = 0;
        shown
            .iter()
            .map(|id| {
                let pos = if self.rows.get(next).is_some_and(|s| &s.id == id) {
                    next
                } else {
                    self.row(id).expect("a visible song")
                };
                next = next.max(pos + 1);
                pos as u32
            })
            .collect()
    }
    pub(super) fn at_mut(&mut self, index: u32) -> &mut Song {
        &mut self.rows[index as usize]
    }
    pub(super) fn row(&self, name: &str) -> Option<usize> {
        self.slots.get(name, id(&self.rows))
    }
    pub(super) fn at(&self, index: u32) -> &Song {
        &self.rows[index as usize]
    }
    pub fn get<Q: AsRef<str> + ?Sized>(&self, id: &Q) -> Option<&Song> {
        self.row(id.as_ref()).map(|i| &self.rows[i])
    }
    /// Change anything but the song's id.
    pub fn get_mut<Q: AsRef<str> + ?Sized>(&mut self, id: &Q) -> Option<&mut Song> {
        self.row(id.as_ref()).map(|i| &mut self.rows[i])
    }
    pub fn contains_key<Q: AsRef<str> + ?Sized>(&self, id: &Q) -> bool {
        self.row(id.as_ref()).is_some()
    }
    pub fn values(&self) -> std::slice::Iter<'_, Song> {
        self.rows.iter()
    }
    /// Construction visits tracks in file order. Usually we can walk the two lists
    /// together, without rebuilding a lowercase id or probing the index. A repeated
    /// path still gets the last song at every occurrence, even with different case.
    pub(crate) fn in_library_order<'a>(
        &'a self,
        library: &'a string_core::library::Library,
    ) -> impl Iterator<Item = &'a Song> {
        self.tracks_with_songs(library).filter_map(|(_, song)| song)
    }
    /// Unlike in_library_order, keep files that have no current model. A
    /// scan still needs to check their own path, size and modification time.
    pub(crate) fn tracks_with_songs<'a>(
        &'a self,
        library: &'a string_core::library::Library,
    ) -> impl Iterator<Item = (&'a string_core::library::Track, Option<&'a Song>)> {
        let mut rows = self.rows.iter().peekable();
        library.tracks.iter().map(move |track| {
            if rows.peek().is_some_and(|row| {
                std::sync::Arc::ptr_eq(&row.path, &track.path) || row.path == track.path
            }) {
                return (track, rows.next());
            }
            let id = track.id();
            let song = if rows.peek().is_some_and(|row| row.id == id) {
                rows.next()
            } else {
                self.get(&id)
            };
            (track, song)
        })
    }
    pub(super) fn values_mut(&mut self) -> std::slice::IterMut<'_, Song> {
        self.rows.iter_mut()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }
}
impl<Q: AsRef<str> + ?Sized> Index<&Q> for Songs {
    type Output = Song;
    fn index(&self, id: &Q) -> &Song {
        self.get(id).expect("a song in the library")
    }
}
