//! Each song's genres and the genre buttons on Home. A song's genres are, in order: what Edit info says, else its own
//! genre tag when that is a real genre, else what Last.fm said about the song, else about its lead artist
//! (`string_extras::genres`).

use crate::{model::Song, playback::Session};
use string_core::queue::SongId;
use std::collections::HashMap;
pub use string_extras::audio_brain::AudioBrainStore;
use string_extras::genres::clean::{from_tag, split_own};
pub use string_extras::genres::store::GenreStore;

/// A genre gets a button on Home once it has this many songs.
pub const MIN_SONGS: usize = 5;

/// The first credited artist: the part before `, `, ` & `, ` feat. `, ` ft. ` or ` x ` ("Glass/House" stays whole).
pub fn lead_artist(artist: &str) -> &str {
    let artist = artist.trim();
    let bytes = artist.as_bytes();
    // Check only possible starts, in order. An ASCII match always
    // starts on a character boundary, including after a Unicode name.
    for (at, pair) in bytes.windows(2).enumerate() {
        let rest = &bytes[at + 2..];
        let matches = match pair {
            b", " => true,
            b" &" | b" x" | b" X" => rest.starts_with(b" "),
            b" f" | b" F" => {
                rest.get(..3)
                    .is_some_and(|tail| tail.eq_ignore_ascii_case(b"t. "))
                    || rest
                        .get(..5)
                        .is_some_and(|tail| tail.eq_ignore_ascii_case(b"eat. "))
            }
            _ => false,
        };
        if matches {
            return artist[..at].trim_end();
        }
    }
    artist
}

/// The genres a song has of its own: what Edit info says (every word kept), else its tag when that is a real genre.
pub fn own_genres(song: &Song) -> Vec<String> {
    tagged_genres(&song.genre, song.genre_edited)
}

fn tagged_genres(genre: &str, edited: bool) -> Vec<String> {
    if genre.is_empty() {
        Vec::new()
    } else if edited {
        split_own(genre)
    } else {
        from_tag(genre)
    }
}

/// A file tag may occur thousands of times. Keep one parsed version per
/// spelling and edit status during a pass. An empty result still falls back
/// to the individual song's sources, never to another song's genres.
#[derive(Default)]
pub(crate) struct TagCache<'a> {
    parsed: HashMap<(&'a str, bool), Vec<String>>,
}

impl<'a> TagCache<'a> {
    const MAX_TAGS: usize = 256;

    pub fn own(&mut self, song: &'a Song) -> std::borrow::Cow<'_, [String]> {
        use std::borrow::Cow;
        if song.genre.is_empty() {
            return Cow::Borrowed(&[]);
        }
        let key = (song.genre.as_ref(), song.genre_edited);
        if self.parsed.len() < Self::MAX_TAGS {
            return Cow::Borrowed(self.parsed.entry(key).or_insert_with(|| own_genres(song)));
        }
        if let Some(genres) = self.parsed.get(&key) {
            return Cow::Borrowed(genres);
        }
        Cow::Owned(own_genres(song))
    }

    /// The recommendation iterator and its seed lookup share immutable
    /// views. Prime a small sample before they start borrowing the cache.
    pub fn sample(songs: impl Iterator<Item = &'a Song>) -> Self {
        let mut tags = Self::default();
        for song in songs.take(Self::MAX_TAGS) {
            let _ = tags.own(song);
        }
        tags
    }

    pub fn resolved<'s>(
        &'s self,
        song: &'a Song,
        store: &'s GenreStore,
        audio: Option<&'s AudioBrainStore>,
    ) -> std::borrow::Cow<'s, [String]> {
        use std::borrow::Cow;
        let key = (song.genre.as_ref(), song.genre_edited);
        match self.parsed.get(&key) {
            Some(names) if names.is_empty() => Cow::Borrowed(fallback_genres(song, store, audio)),
            Some(names) => Cow::Borrowed(names),
            None => resolved_genres(song, store, audio),
        }
    }
}

pub fn song_genres(song: &Song, store: &GenreStore) -> Vec<String> {
    song_genres_with_audio(song, store, None)
}

pub fn song_genres_with_audio(
    song: &Song,
    store: &GenreStore,
    audio: Option<&AudioBrainStore>,
) -> Vec<String> {
    resolved_genres(song, store, audio).into_owned()
}

/// Tag splitting creates new text. The other sources already own the
/// resolved names, so a reader can use them for the lifetime of the stores.
fn resolved_genres<'a>(
    song: &Song,
    store: &'a GenreStore,
    audio: Option<&'a AudioBrainStore>,
) -> std::borrow::Cow<'a, [String]> {
    use std::borrow::Cow;
    let own = own_genres(song);
    if !own.is_empty() {
        return Cow::Owned(own);
    }
    Cow::Borrowed(fallback_genres(song, store, audio))
}

pub(crate) fn fallback_genres<'a>(
    song: &Song,
    store: &'a GenreStore,
    audio: Option<&'a AudioBrainStore>,
) -> &'a [String] {
    fallback(song, store, audio).1
}

/// In lookup order. A match also depends on the absence of a higher
/// priority match. Even an unanswered song has checked through Artist.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum GenreSource {
    Tag,
    Song,
    Audio,
    Artist,
}

fn fallback<'a>(
    song: &Song,
    store: &'a GenreStore,
    audio: Option<&'a AudioBrainStore>,
) -> (GenreSource, &'a [String]) {
    if let Some(e) = store.song(&song.artist, &song.title)
        && !e.genres.is_empty()
    {
        return (GenreSource::Song, &e.genres);
    }
    // Prefer song-specific local Discogs-EffNet audio style over broad artist fallback.
    if let Some(prof) = audio.and_then(|a| a.get(&song.id))
        && !prof.genres.is_empty()
    {
        return (GenreSource::Audio, &prof.genres);
    }
    if !store.has_artists() {
        return (GenreSource::Artist, &[]);
    }
    let names = store
        .artist(lead_artist(&song.artist))
        .map(|e| e.genres.as_slice())
        .unwrap_or_default();
    (GenreSource::Artist, names)
}

/// The genres with enough songs for a button, biggest first, each with its songs in library order.
#[derive(Default)]
pub struct GenreIndex {
    pub genres: Vec<(String, Vec<SongId>)>,
}

impl GenreIndex {
    pub fn build(s: &Session, store: &GenreStore) -> GenreIndex {
        Self::build_with_audio(s, store, None)
    }

    pub fn build_with_audio(
        s: &Session,
        store: &GenreStore,
        audio: Option<&AudioBrainStore>,
    ) -> GenreIndex {
        Self::with_sources(s, store, audio).0
    }

    pub(crate) fn with_sources(
        s: &Session,
        store: &GenreStore,
        audio: Option<&AudioBrainStore>,
    ) -> (GenreIndex, GenreSource) {
        let mut last = GenreSource::Tag;
        let mut by: HashMap<String, Vec<SongId>> = HashMap::new();
        let songs = s.models.visible_songs(&s.state);
        let mut tags = TagCache::default();
        for song in songs.iter() {
            let own = tags.own(song);
            let names = if own.is_empty() {
                let (source, names) = fallback(song, store, audio);
                last = last.max(source);
                names
            } else {
                own.as_ref()
            };
            for g in names {
                if let Some(ids) = by.get_mut(g) {
                    ids.push(song.id.clone());
                } else {
                    by.insert(g.clone(), vec![song.id.clone()]);
                }
            }
        }
        let mut genres: Vec<_> = by
            .into_iter()
            .filter(|(_, ids)| ids.len() >= MIN_SONGS)
            .collect();
        genres.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        (GenreIndex { genres }, last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::Session;
    use serde_json::json;
    use string_core::library::Library;
    use string_extras::genres::store::Entry;

    fn session(tracks: &[(&str, &str, &str)], edits: serde_json::Value) -> Session {
        let mut library = Library::default();
        for (path, artist, genre) in tracks {
            library.tracks.push(
                serde_json::from_value(
                    json!({"path": path, "title": path, "artist": artist, "genre": genre}),
                )
                .unwrap(),
            );
        }
        let mut state = string_core::state::State::default();
        state.fields.insert("edits".into(), edits);
        Session::new(state, Default::default(), library)
    }
    fn found(genres: &[&str]) -> Entry {
        Entry {
            genres: genres.iter().map(|g| g.to_string()).collect(),
            at: 1,
            none: genres.is_empty(),
        }
    }
    fn genres_of(s: &Session, store: &GenreStore, id: &str) -> Vec<String> {
        song_genres(&s.models.by_id[id], store)
    }

    #[test]
    fn edit_genre_is_kept_even_if_a_catch_all() {
        let s = session(
            &[("a.mp3", "Band", "Rock")],
            json!({"a.mp3": {"genre": "Comedy"}}),
        );
        let mut store = GenreStore::default();
        store.set_song("Band", "a.mp3", found(&["metal"]));
        assert_eq!(genres_of(&s, &store, "a.mp3"), ["comedy"]);
    }

    #[test]
    fn search_finds_the_edited_genre() {
        let s = session(
            &[("a.mp3", "Band", "Rock")],
            json!({"a.mp3": {"genre": "Jazz"}}),
        );
        let song = &s.models.by_id["a.mp3"];
        assert!(song.matches("jazz"));
        assert!(!song.matches("rock"));
    }

    #[test]
    fn edit_genre_wins() {
        let s = session(
            &[("a.mp3", "Band", "Rock")],
            json!({"a.mp3": {"genre": "Jazz; Funk"}}),
        );
        let mut store = GenreStore::default();
        store.set_song("Band", "a.mp3", found(&["metal"]));
        assert_eq!(genres_of(&s, &store, "a.mp3"), ["jazz", "funk"]);
    }

    #[test]
    fn file_tag_beats_lastfm() {
        let s = session(&[("a.mp3", "Band", "Rock")], json!({}));
        let mut store = GenreStore::default();
        store.set_song("Band", "a.mp3", found(&["metal"]));
        assert_eq!(genres_of(&s, &store, "a.mp3"), ["rock"]);
    }

    #[test]
    fn junk_tag_uses_lastfm() {
        let s = session(&[("a.mp3", "Band", "People & Blogs")], json!({}));
        let mut store = GenreStore::default();
        store.set_song("Band", "a.mp3", found(&["metal"]));
        assert_eq!(genres_of(&s, &store, "a.mp3"), ["metal"]);
    }

    #[test]
    fn lead_artist_preserves_the_earliest_complete_credit_separator() {
        let pieces = [
            "", "(", "Bé", "音", "H", " ft. ", " FT. ", " FeAt. ", " & ", ", ", " X ", " x ",
            " ft.", " fEaT.", " x", "&", ",", "/",
        ];
        for a in pieces {
            for b in pieces {
                for c in pieces {
                    let raw = format!(" \t{a}{b}{c}  ");
                    let credit = raw.trim();
                    let at = [", ", " & ", " feat. ", " ft. ", " x "]
                        .iter()
                        .filter_map(|sep| {
                            credit
                                .as_bytes()
                                .windows(sep.len())
                                .position(|w| w.eq_ignore_ascii_case(sep.as_bytes()))
                        })
                        .min()
                        .unwrap_or(credit.len());
                    assert_eq!(lead_artist(&raw), credit[..at].trim(), "{raw:?}");
                }
            }
        }
    }

    #[test]
    fn artist_fallback() {
        let s = session(&[("a.mp3", "Band & Friend feat. Guest", "")], json!({}));
        let mut store = GenreStore::default();
        store.set_song("Band & Friend feat. Guest", "a.mp3", found(&[]));
        store.set_artist("Band", found(&["post-rock"]));
        assert_eq!(genres_of(&s, &store, "a.mp3"), ["post-rock"]);
        assert_eq!(lead_artist("Band & Friend feat. Guest"), "Band");
        assert_eq!(lead_artist("A, B"), "A");
        assert_eq!(lead_artist("Lone x Pair"), "Lone");
        assert_eq!(lead_artist("Glass/House"), "Glass/House");
        assert_eq!(lead_artist(" Solo "), "Solo");
        assert_eq!(lead_artist("İSTANBUL FEAT. Guest"), "İSTANBUL");
        assert_eq!(lead_artist("Ab"), "Ab");
    }

    #[test]
    fn sampled_tags_and_unsampled_rows_match_individual_lookups() {
        let s = session(
            &[
                ("a.mp3", "One", "Music"),
                ("b.mp3", "Two", "Music"),
                ("c.mp3", "One", "Music"),
                ("d.mp3", "Three", "Rock; Hip-hop"),
                ("e.mp3", "Four", "R&B"),
                ("f.mp3", "Two", ""),
            ],
            json!({"c.mp3":{"genre":"Music"}}),
        );
        let mut store = GenreStore::default();
        store.set_song("One", "a.mp3", found(&["blues"]));
        store.set_artist("Two", found(&["pop"]));
        let visible = s.models.visible_songs(&s.state);
        let tags = TagCache::sample(visible.iter().take(4));
        for song in visible.iter() {
            assert_eq!(tags.resolved(song, &store, None), song_genres(song, &store));
        }
    }

    #[test]
    fn shared_tag_spelling_keeps_edits_and_per_song_fallbacks_separate() {
        let paths: Vec<_> = (0..15).map(|i| format!("m{i:02}.mp3")).collect();
        let tracks: Vec<_> = paths
            .iter()
            .map(|p| (p.as_str(), "Band", "Music"))
            .collect();
        let mut edits = json!({});
        let mut store = GenreStore::default();
        for (i, path) in paths.iter().enumerate() {
            if i < 5 {
                edits[path] = json!({"genre":"Music"});
            }
            let style = if i < 10 { "jazz" } else { "funk" };
            store.set_song("Band", path, found(&[style]));
        }
        let s = session(&tracks, edits);
        let index = GenreIndex::build(&s, &store);
        assert_eq!(index.genres.len(), 3);
        for (name, offset) in [("music", 0), ("jazz", 5), ("funk", 10)] {
            let (_, ids) = index.genres.iter().find(|(g, _)| g == name).unwrap();
            let selected: Vec<_> = ids.iter().map(|id| id.as_str()).collect();
            assert_eq!(selected, paths[offset..offset + 5]);
        }
    }

    #[test]
    fn index_needs_five_songs_and_skips_hidden() {
        let mut tracks = Vec::new();
        for i in 0..6 {
            tracks.push((
                format!("rock{i}.mp3"),
                "Band".to_string(),
                "Rock".to_string(),
            ));
        }
        for i in 0..4 {
            tracks.push((
                format!("jazz{i}.mp3"),
                "Trio".to_string(),
                "Jazz".to_string(),
            ));
        }
        for i in 0..5 {
            tracks.push((
                format!("pop{i}.mp3"),
                "Star".to_string(),
                "Pop; Rock".to_string(),
            ));
        }
        let refs: Vec<(&str, &str, &str)> = tracks
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        let mut s = session(&refs, json!({}));
        s.state
            .fields
            .insert("hidden".into(), json!({"pop4.mp3": true}));
        let index = GenreIndex::build(&s, &GenreStore::default());
        let names: Vec<(&str, usize)> = index
            .genres
            .iter()
            .map(|(g, ids)| (g.as_str(), ids.len()))
            .collect();
        assert_eq!(
            names,
            [("rock", 10)],
            "jazz has 4, pop 4 once a hidden one is left out"
        );
        assert!(!index.genres[0].1.contains(&"pop4.mp3".into()));
        assert_eq!(MIN_SONGS, 5);
    }
}
