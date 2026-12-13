//! Each song's genres and the genre buttons on Home. A song's genres are, in order: what Edit info says, else its own
//! genre tag when that is a real genre, else what Last.fm said about the song, else about its lead artist
//! (`string_extras::genres`).

use crate::{model::Song, playback::Session};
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
    // the separators are ASCII, so a match starts on a character boundary
    let find = |sep: &str| {
        let sep = sep.as_bytes();
        bytes
            .windows(sep.len())
            .position(|w| w.eq_ignore_ascii_case(sep))
    };
    match [", ", " & ", " feat. ", " ft. ", " x "]
        .iter()
        .filter_map(|sep| find(sep))
        .min()
    {
        Some(at) => artist[..at].trim(),
        None => artist,
    }
}

/// The genres a song has of its own: what Edit info says (every word kept), else its tag when that is a real genre.
pub fn own_genres(song: &Song) -> Vec<String> {
    tagged_genres(&song.genre, song.genre_edited)
}

fn tagged_genres(genre: &str, edited: bool) -> Vec<String> {
    if edited {
        split_own(genre)
    } else {
        from_tag(genre)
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
    resolve_genres(
        &song.id,
        &song.artist,
        &song.title,
        &song.genre,
        song.genre_edited,
        store,
        audio,
    )
}

// Also used with a compact snapshot so library ranking need not copy covers or search text.
pub(crate) fn resolve_genres(
    id: &str,
    artist: &str,
    title: &str,
    genre: &str,
    edited: bool,
    store: &GenreStore,
    audio: Option<&AudioBrainStore>,
) -> Vec<String> {
    let own = tagged_genres(genre, edited);
    if !own.is_empty() {
        return own;
    }
    if let Some(e) = store.song(artist, title)
        && !e.genres.is_empty()
    {
        return e.genres.clone();
    }
    // Prefer song-specific local Discogs-EffNet audio style over broad artist fallback.
    if let Some(prof) = audio.and_then(|a| a.get(id))
        && !prof.genres.is_empty()
    {
        return prof.genres.clone();
    }
    store
        .artist(lead_artist(artist))
        .map(|e| e.genres.clone())
        .unwrap_or_default()
}

/// The genres with enough songs for a button, biggest first, each with its songs in library order.
#[derive(Default)]
pub struct GenreIndex {
    pub genres: Vec<(String, Vec<String>)>,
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
        let mut by: HashMap<String, Vec<String>> = HashMap::new();
        for id in s.models.songs.iter() {
            if s.state.hidden(id) {
                continue;
            }
            let Some(song) = s.models.by_id.get(id) else {
                continue;
            };
            for g in song_genres_with_audio(song, store, audio) {
                by.entry(g).or_default().push(id.clone());
            }
        }
        let mut genres: Vec<_> = by
            .into_iter()
            .filter(|(_, ids)| ids.len() >= MIN_SONGS)
            .collect();
        genres.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        GenreIndex { genres }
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
        assert!(!index.genres[0].1.contains(&"pop4.mp3".to_string()));
        assert_eq!(MIN_SONGS, 5);
    }
}
