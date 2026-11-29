//! `genres.json` in the data folder: what Last.fm said about each song and artist, so each is asked once. A song or
//! artist it had nothing for is asked again after 30 days; a lookup that failed is never written here.

use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs, io, path::Path};

const FILE: &str = "genres.json";
const AGAIN_AFTER_MS: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub genres: Vec<String>,
    /// When it was asked, in Unix milliseconds.
    pub at: i64,
    /// Asked, and nothing found.
    pub none: bool,
}

#[derive(Default)]
pub struct GenreStore {
    songs: HashMap<String, Entry>,
    artists: HashMap<String, Entry>,
    revision: u64,
}

fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}
fn song_key(artist: &str, title: &str) -> String {
    format!("{}\n{}", norm(artist), norm(title))
}

/// Whether to ask Last.fm (again): never asked, or asked, found nothing, and 30 days have passed.
pub fn due(entry: Option<&Entry>, now_ms: i64) -> bool {
    entry.is_none_or(|e| e.none && now_ms - e.at > AGAIN_AFTER_MS)
}

impl GenreStore {
    pub fn load(data: &Path) -> GenreStore {
        let mut out = GenreStore::default();
        let Some(json) = fs::read_to_string(data.join(FILE))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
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
        out
    }

    pub fn song(&self, artist: &str, title: &str) -> Option<&Entry> {
        self.songs.get(&song_key(artist, title))
    }
    pub fn artist(&self, artist: &str) -> Option<&Entry> {
        self.artists.get(&norm(artist))
    }
    pub fn set_song(&mut self, artist: &str, title: &str, e: Entry) {
        self.songs.insert(song_key(artist, title), e);
        self.revision += 1;
    }
    pub fn set_artist(&mut self, artist: &str, e: Entry) {
        self.artists.insert(norm(artist), e);
        self.revision += 1;
    }
    /// Goes up with every change, so what's built from the store knows when to build again.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn save(&self, data: &Path) -> io::Result<()> {
        let write = |all: &HashMap<String, Entry>| {
            let mut keys: Vec<_> = all.keys().collect();
            keys.sort();
            let mut map = Map::new();
            for k in keys {
                let e = &all[k];
                map.insert(
                    k.clone(),
                    json!({ "g": e.genres, "at": e.at, "none": e.none }),
                );
            }
            Value::Object(map)
        };
        let text = json!({ "v": 1, "songs": write(&self.songs), "artists": write(&self.artists) })
            .to_string();
        let tmp = data.join(format!("{FILE}.tmp"));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, data.join(FILE))
    }
}
