//! `genres.json` in the data folder: cached online genres (MusicBrainz, Discogs, Last.fm)
//! plus optional catalog IDs (MusicBrainz recording/artist MBIDs) so each
//! song and artist is asked once. A song or artist nothing was found for is asked again after 30 days.

use serde::{Deserialize, Serialize};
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

/// Optional external catalog IDs saved alongside genres so Discover New can reuse them without re-querying.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogIds {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mb_recording: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mb_artist: Option<String>,
}

#[derive(Clone, Default)]
pub struct GenreStore {
    songs: HashMap<String, Entry>,
    artists: HashMap<String, Entry>,
    ids: HashMap<String, CatalogIds>,
    revision: u64,
}

fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}
fn song_key(artist: &str, title: &str) -> String {
    format!("{}\n{}", norm(artist), norm(title))
}

/// Whether to ask online sources (again): never asked, or asked, found nothing, and 30 days have passed.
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
        for (k, v) in json["ids"].as_object().into_iter().flatten() {
            if let Ok(cid) = serde_json::from_value::<CatalogIds>(v.clone()) {
                out.ids.insert(k.clone(), cid);
            }
        }
        out
    }

    pub fn song(&self, artist: &str, title: &str) -> Option<&Entry> {
        self.songs.get(&song_key(artist, title))
    }
    pub fn artist(&self, artist: &str) -> Option<&Entry> {
        self.artists.get(&norm(artist))
    }
    pub fn catalog_ids(&self, artist: &str, title: &str) -> Option<&CatalogIds> {
        self.ids.get(&song_key(artist, title))
    }
    pub fn set_song(&mut self, artist: &str, title: &str, e: Entry) {
        self.songs.insert(song_key(artist, title), e);
        self.revision += 1;
    }
    pub fn set_artist(&mut self, artist: &str, e: Entry) {
        self.artists.insert(norm(artist), e);
        self.revision += 1;
    }
    pub fn set_catalog_ids(&mut self, artist: &str, title: &str, cid: CatalogIds) {
        if cid.mb_recording.is_some() || cid.mb_artist.is_some() {
            let key = song_key(artist, title);
            let slot = self.ids.entry(key).or_default();
            if cid.mb_recording.is_some() {
                slot.mb_recording = cid.mb_recording;
            }
            if cid.mb_artist.is_some() {
                slot.mb_artist = cid.mb_artist;
            }
            self.revision += 1;
        }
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
        let mut root = json!({
            "v": 1,
            "songs": write(&self.songs),
            "artists": write(&self.artists),
        });
        if !self.ids.is_empty() {
            let mut keys: Vec<_> = self.ids.keys().collect();
            keys.sort();
            let mut map = Map::new();
            for k in keys {
                if let Ok(v) = serde_json::to_value(&self.ids[k]) {
                    map.insert(k.clone(), v);
                }
            }
            root["ids"] = Value::Object(map);
        }
        let text = root.to_string();
        let tmp = data.join(format!("{FILE}.tmp"));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, data.join(FILE))
    }
}
