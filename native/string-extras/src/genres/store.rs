//! `genres.json` in the data folder: cached online genres (MusicBrainz, Discogs, Last.fm)
//! plus optional catalog IDs (MusicBrainz recording/artist MBIDs) so each
//! song and artist is asked once. A song or artist nothing was found for is asked again after 30 days.

use crate::snapshot_map::SnapshotMap;
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{IgnoredAny, MapAccess},
};
use serde_json::Value;
use std::{
    fmt, fs,
    io::{self, BufWriter},
    path::Path,
};

const FILE: &str = "genres.json";
const AGAIN_AFTER_MS: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Entry {
    /// When it was asked, in Unix milliseconds.
    pub at: i64,
    #[serde(rename = "g")]
    pub genres: Vec<String>,
    /// Asked, and nothing found.
    pub none: bool,
}

// The cache is keyed by song or artist, with an object at each key. Read
// those objects directly instead of materializing a second tree of values.
// Non-object or loosely typed legacy entries go to the tolerant reader.
impl<'de> Deserialize<'de> for Entry {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(field_identifier, rename_all = "lowercase")]
        enum Field {
            G,
            At,
            None,
            #[serde(other)]
            Other,
        }
        struct Read;
        impl<'de> serde::de::Visitor<'de> for Read {
            type Value = Entry;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a genre cache entry")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Entry, M::Error> {
                let mut entry = Entry::default();
                while let Some(key) = map.next_key()? {
                    match key {
                        Field::G => {
                            entry.genres =
                                map.next_value::<crate::short_list::ShortList<String>>()?.0
                        }
                        Field::At => entry.at = map.next_value()?,
                        Field::None => entry.none = map.next_value()?,
                        Field::Other => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(entry)
            }
        }
        d.deserialize_map(Read)
    }
}

/// Optional external catalog IDs saved alongside genres so Discover New can reuse them without re-querying.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct CatalogIds {
    #[serde(default)]
    pub mb_recording: Option<String>,
    #[serde(default)]
    pub mb_artist: Option<String>,
}

// Preserve the alphabetic field order of the existing JSON writer.
impl Serialize for CatalogIds {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        if let Some(id) = &self.mb_artist {
            map.serialize_entry("mb_artist", id)?;
        }
        if let Some(id) = &self.mb_recording {
            map.serialize_entry("mb_recording", id)?;
        }
        map.end()
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct GenreStore {
    songs: SnapshotMap<Entry>,
    artists: SnapshotMap<Entry>,
    ids: SnapshotMap<CatalogIds>,
    // Only provider availability. Never save tokens or keys here.
    sources: Option<u8>,
    #[serde(skip)]
    revision: u64,
    #[serde(skip)]
    song_genres: u64,
    #[serde(skip)]
    artist_genres: u64,
}

struct Sorted<'a, T>(&'a SnapshotMap<T>);

impl<T: Serialize> Serialize for Sorted<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut rows = Vec::with_capacity(self.0.len());
        rows.extend(self.0.iter());
        rows.sort_unstable_by_key(|(key, _)| *key);
        serializer.collect_map(rows)
    }
}

fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}
fn song_key(artist: &str, title: &str) -> String {
    let (artist, title) = (artist.trim(), title.trim());
    let mut key = String::with_capacity(artist.len() + 1 + title.len());
    key.push_str(artist);
    key.push('\n');
    key.push_str(title);
    if key.is_ascii() {
        key.make_ascii_lowercase();
        key
    } else {
        key.to_lowercase()
    }
}

/// Looking up a full library should not allocate a new string for each
/// title. The table owns its values, so a key is only needed for get().
/// Keep a short scratch buffer per reader and let unusually long tags
/// go straight through the normal, owned key builder.
fn lookup<'a, T>(table: &'a SnapshotMap<T>, artist: &str, title: Option<&str>) -> Option<&'a T> {
    if table.is_empty() {
        return None;
    }
    let artist = artist.trim();
    let title = title.map(str::trim);
    if artist.len() + title.map_or(0, str::len) > 256 {
        return table.get(&match title {
            Some(t) => song_key(artist, t),
            None => norm(artist),
        });
    }
    thread_local! {
        static KEY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    }
    KEY.with_borrow_mut(|key| {
        key.clear();
        key.push_str(artist);
        if let Some(t) = title {
            key.push('\n');
            key.push_str(t);
        }
        if key.is_ascii() {
            key.make_ascii_lowercase();
            table.get(key)
        } else {
            // Whole-string lowercasing has a fast ASCII prefix path and
            // preserves Unicode rules that use context (e.g. final sigma).
            table.get(&key.to_lowercase())
        }
    })
}

impl Entry {
    /// A miss stays current through this millisecond. A hit never expires.
    pub fn retry_after(&self) -> Option<i64> {
        self.none.then(|| self.at.saturating_add(AGAIN_AFTER_MS))
    }
}

/// Whether to ask online sources (again): never asked, or asked, found nothing, and 30 days have passed.
pub fn due(entry: Option<&Entry>, now_ms: i64) -> bool {
    entry.is_none_or(|e| e.retry_after().is_some_and(|after| now_ms > after))
}

impl GenreStore {
    /// The 30-day miss cache only applies to providers already tried.
    /// Legacy files have no provider information. Keep their existing
    /// retry dates until a provider is added.
    pub fn configure_sources(&mut self, curated: bool, discogs: bool, lastfm: bool) -> bool {
        let mask = u8::from(curated) | (u8::from(discogs) << 1) | (u8::from(lastfm) << 2);
        if mask == 0 || self.sources == Some(mask) {
            return false;
        }
        if self.sources.is_some_and(|old| mask & !old != 0) {
            self.songs
                .retain(|entry| !entry.none || !entry.genres.is_empty());
            self.revision += 1;
        }
        self.sources = Some(mask);
        !self.songs.is_empty() || self.revision != 0
    }

    pub fn load(data: &Path) -> GenreStore {
        let Ok(text) = fs::read_to_string(data.join(FILE)) else {
            return Self::default();
        };
        if text.trim_start().starts_with('{')
            && let Ok(cache) = serde_json::from_str(&text)
        {
            return cache;
        }
        Self::read_legacy(&text)
    }

    fn read_legacy(text: &str) -> Self {
        let mut out = Self::default();
        let Ok(json) = serde_json::from_str::<Value>(text) else {
            return out;
        };
        let read = |v: &Value| Entry {
            genres: v["g"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|g| g.as_str().map(str::to_string))
                .collect(),
            at: v["at"].as_i64().unwrap_or(0),
            none: v["none"].as_bool().unwrap_or(false),
        };
        for (k, v) in json["songs"].as_object().into_iter().flatten() {
            out.songs.insert(k.clone(), read(v));
        }
        for (k, v) in json["artists"].as_object().into_iter().flatten() {
            out.artists.insert(k.clone(), read(v));
        }
        for (k, v) in json["ids"].as_object().into_iter().flatten() {
            if let Ok(cid) = serde_json::from_value::<CatalogIds>(v.clone()) {
                out.ids.insert(k.clone(), cid);
            }
        }
        out
    }

    pub fn song(&self, artist: &str, title: &str) -> Option<&Entry> {
        lookup(&self.songs, artist, Some(title))
    }
    pub fn has_artists(&self) -> bool {
        !self.artists.is_empty()
    }
    pub fn artist(&self, artist: &str) -> Option<&Entry> {
        lookup(&self.artists, artist, None)
    }
    pub fn catalog_ids(&self, artist: &str, title: &str) -> Option<&CatalogIds> {
        lookup(&self.ids, artist, Some(title))
    }
    pub fn set_song(&mut self, artist: &str, title: &str, e: Entry) {
        let key = song_key(artist, title);
        if self.songs.get(&key).map_or(&[][..], |old| &old.genres) != e.genres {
            self.song_genres += 1;
        }
        self.songs.insert(key, e);
        self.revision += 1;
    }
    pub fn set_artist(&mut self, artist: &str, e: Entry) {
        let key = norm(artist);
        if self.artists.get(&key).map_or(&[][..], |old| &old.genres) != e.genres {
            self.artist_genres += 1;
        }
        self.artists.insert(key, e);
        self.revision += 1;
    }
    /// Membership of a genre is independent of lookup times and catalog IDs.
    pub fn song_genres_revision(&self) -> u64 {
        self.song_genres
    }
    pub fn artist_genres_revision(&self) -> u64 {
        self.artist_genres
    }
    pub fn set_catalog_ids(&mut self, artist: &str, title: &str, cid: CatalogIds) {
        if cid.mb_recording.is_some() || cid.mb_artist.is_some() {
            let key = song_key(artist, title);
            let mut slot = self.ids.get(&key).cloned().unwrap_or_default();
            if cid.mb_recording.is_some() {
                slot.mb_recording = cid.mb_recording;
            }
            if cid.mb_artist.is_some() {
                slot.mb_artist = cid.mb_artist;
            }
            self.ids.insert(key, slot);
            self.revision += 1;
        }
    }
    /// Goes up with every change, so what's built from the store knows when to build again.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn save(&self, data: &Path) -> io::Result<()> {
        #[derive(Serialize)]
        struct Disk<'a> {
            artists: Sorted<'a, Entry>,
            #[serde(skip_serializing_if = "Option::is_none")]
            ids: Option<Sorted<'a, CatalogIds>>,
            songs: Sorted<'a, Entry>,
            #[serde(skip_serializing_if = "Option::is_none")]
            sources: Option<u8>,
            v: u32,
        }
        let disk = Disk {
            artists: Sorted(&self.artists),
            ids: (!self.ids.is_empty()).then_some(Sorted(&self.ids)),
            songs: Sorted(&self.songs),
            sources: self.sources,
            v: 1,
        };
        let tmp = data.join(format!("{FILE}.tmp"));
        // Flush to disk before the rename, so a power cut can't leave an empty file in the cache's place.
        let mut out = BufWriter::with_capacity(64 * 1024, fs::File::create(&tmp)?);
        serde_json::to_writer(&mut out, &disk).map_err(io::Error::other)?;
        out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        fs::rename(&tmp, data.join(FILE))
    }
}

#[test]
fn song_keys_match_existing_cache_for_multilingual_names() {
    let limit = "A".repeat(256);
    let large = "Äé 東 京 ".repeat(1000);
    let samples = [
        "",
        "Artist",
        "  Title \t",
        "東京",
        "Σ",
        "ÉΣ",
        "İ",
        "ΆΛΦΑ",
        "Line\nBreak",
        "\u{301}A",
        " 🎵 ",
        "ΟΣ και AΣ’",
        "ÄŞ·İÉŁ",
        "\u{2003}Рок\u{2003}",
        " \n\r\t",
        &limit,
        &large,
    ];
    for artist in samples {
        for title in samples {
            assert_eq!(
                song_key(artist, title),
                format!("{}\n{}", norm(artist), norm(title))
            );
            let mut table = SnapshotMap::default();
            table.insert(song_key(artist, title), 1);
            assert_eq!(lookup(&table, artist, Some(title)), Some(&1));
            let mut artists = SnapshotMap::default();
            artists.insert(norm(artist), 2);
            assert_eq!(lookup(&artists, artist, None), Some(&2));
        }
    }
}

#[test]
fn scratch_keys_do_not_change_existing_results_or_other_snapshots() {
    let mut store = GenreStore::default();
    assert_eq!(store.song("Singer", "title"), None);
    store.set_song(
        " Singer ",
        "TÍTLE",
        Entry {
            at: 17,
            ..Entry::default()
        },
    );
    store.set_artist(
        "Singer",
        Entry {
            at: 20,
            ..Entry::default()
        },
    );
    let snapshot = store.clone();
    store.set_song(
        "SINGER",
        "títle",
        Entry {
            at: 19,
            ..Entry::default()
        },
    );
    let s = store.song("SINGER", " TÍTLE ").unwrap();
    let a = store.artist("singer").unwrap();
    assert_eq!(store.song("singer", ""), None);
    assert_eq!(snapshot.song("singer", "títle").unwrap().at, 17);
    assert_eq!((s.at, a.at), (19, 20));
}
