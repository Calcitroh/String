//! Scan selected roots and loose files; keep the sparse library.json cache used by the desktop app.

mod cache;
mod labels;
mod scan;
mod song_files;
pub use scan::{is_song_name, saved_path, scan_enters};
use crate::{
    Fields,
    state::State,
    tags::{Tags, zero},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{io, path::PathBuf};

/// Whether a file carries its own picture, as the cache says it. A scan writes only `{"p":1}`, which needs no JSON
/// map here; any other shape (early caches say where the picture's bytes are) is kept as it was.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Art {
    #[default]
    None,
    Present,
    Other(Box<Value>),
}
impl Art {
    fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
    /// Whether the song's file can be asked for its picture.
    pub fn embedded(&self) -> bool {
        match self {
            Self::None => false,
            Self::Present => true,
            Self::Other(value) => value.is_object(),
        }
    }
    /// Where the picture's bytes start in the file and how many there are, when the cache knows.
    pub fn offset(&self) -> Option<(u64, u64)> {
        let Self::Other(value) = self else {
            return None;
        };
        value["o"].as_u64().zip(value["n"].as_u64())
    }
}
impl From<Value> for Art {
    fn from(value: Value) -> Self {
        let scanned = |fields: &Fields| fields.len() == 1 && fields.get("p") == Some(&1.into());
        if value.is_null() {
            Self::None
        } else if value.as_object().is_some_and(scanned) {
            Self::Present
        } else {
            Self::Other(Box::new(value))
        }
    }
}
impl Serialize for Art {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::None => serializer.serialize_unit(),
            Self::Present => serializer.collect_map([("p", 1)]),
            Self::Other(value) => value.serialize(serializer),
        }
    }
}
impl<'de> Deserialize<'de> for Art {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Value::deserialize(d)?.into())
    }
}

pub fn track_id(path: &str) -> String {
    path.to_lowercase()
}

/// Convert the path kept in a profile to the operating system's filename.
pub fn native_path(saved: &str) -> PathBuf {
    #[cfg(windows)]
    if saved.contains('\0') {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        return OsString::from_wide(&crate::data::text::units(saved)).into();
    }
    PathBuf::from(saved)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    /// Preserve the original spelling once for the cache, UI and embedded
    /// artwork. A rename replaces this value without mutating earlier scans.
    pub path: std::sync::Arc<str>,
    /// Filesystem identity used to reconnect saved songs after a rename.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file_key: String,
    #[serde(default, skip_serializing_if = "zero")]
    pub size: u64,
    #[serde(default, skip_serializing_if = "zero")]
    pub mtime: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<i64>,
    /// A folder picture is usually shared by all the tracks on an album.
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub cover: std::sync::Arc<str>,
    #[serde(default, skip_serializing_if = "Art::is_none")]
    pub art: Art,
    #[serde(default, skip_serializing_if = "zero")]
    pub read_error: u8,
    #[serde(flatten)]
    pub tags: Tags,
    #[serde(flatten)]
    pub extra: Fields,
}
impl Track {
    pub fn id(&self) -> String {
        track_id(&self.path)
    }
    /// Directory enumeration may skip a name with an unpaired code unit. Check the cached
    /// name itself before dropping it, including loose files passed in as native wide paths.
    #[cfg(windows)]
    fn selected_wide_path_exists(&self, roots: &[PathBuf], loose: &[PathBuf]) -> bool {
        if !self.path.contains('\0') {
            return false;
        }
        let id = self.id();
        let key = |p: &PathBuf| track_id(&saved_path(p));
        if !loose.iter().any(|p| key(p) == id)
            && !roots.iter().any(|p| {
                id.strip_prefix(key(p).trim_end_matches(['\\', '/']))
                    .is_some_and(|suffix| suffix.starts_with(['\\', '/']))
            })
        {
            return false;
        }
        match std::fs::metadata(native_path(&self.path)) {
            Ok(meta) => meta.is_file(),
            Err(e) => e.kind() != io::ErrorKind::NotFound,
        }
    }
    #[cfg(not(windows))]
    fn selected_wide_path_exists(&self, _: &[PathBuf], _: &[PathBuf]) -> bool {
        false
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Library {
    pub v: u32,
    #[serde(
        default,
        deserialize_with = "saved_time",
        skip_serializing_if = "Option::is_none"
    )]
    pub saved: Option<i64>,
    #[serde(default, deserialize_with = "cached_tracks")]
    pub tracks: Vec<Track>,
    #[serde(flatten)]
    pub extra: Fields,
    #[serde(skip)]
    scanned: bool,
}

fn saved_time<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(Value::deserialize(d)?.as_i64())
}

fn cached_tracks<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Track>, D::Error> {
    let rows = crate::data::array(Value::deserialize(d)?);
    let mut tracks = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(path) = row["path"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if let Ok(track) = Track::deserialize(&row) {
            tracks.push(track);
        } else {
            // Keep recognizable fields and extensions even if a drive is currently offline.
            // readError makes the next scan read this song again regardless of size and mtime.
            let mut repaired = serde_json::json!({"path":path});
            for (key, value) in crate::data::object(row) {
                let mut probe = serde_json::json!({"path":""});
                probe[&key] = value;
                if Track::deserialize(&probe).is_ok() {
                    repaired[&key] = probe[&key].take();
                }
            }
            repaired["readError"] = 1.into();
            if let Ok(track) = serde_json::from_value(repaired) {
                tracks.push(track);
            }
        }
    }
    Ok(tracks)
}
impl Default for Library {
    fn default() -> Self {
        Self {
            v: 1,
            saved: None,
            tracks: vec![],
            extra: Fields::new(),
            scanned: false,
        }
    }
}
#[derive(Debug)]
pub struct Issue {
    pub path: PathBuf,
    pub error: io::Error,
}
#[derive(Debug, Default)]
pub struct ScanReport {
    /// Case-folded directory paths (without a trailing separator) whose subtrees were enumerated.
    pub complete_folders: std::collections::HashSet<String>,
    pub read: usize,
    pub reused: usize,
    pub removed: usize,
    pub covers_changed: usize,
    pub(crate) identities_changed: bool,
    pub issues: Vec<Issue>,
}
impl ScanReport {
    pub fn changed(&self) -> bool {
        self.identities_changed || self.read + self.removed + self.covers_changed > 0
    }
}

impl Library {
    /// Build playback lookup from the shared cache and current display artist keys.
    /// Screens can order songs and supply album and artist groups in their displayed order.
    pub fn catalog(
        &self,
        state: &State,
        artist_key: impl Fn(&Track) -> String,
    ) -> crate::queue::Catalog {
        self.catalog_with_ids(state, |_, t| (t.id().into(), artist_key(t).into()))
    }

    /// Let a caller building its own row at the same time reuse that row's
    /// normalized path and artist. The last copy of a repeated id still wins.
    pub fn catalog_with_ids(
        &self,
        state: &State,
        mut row: impl FnMut(usize, &Track) -> (crate::queue::SongId, std::sync::Arc<str>),
    ) -> crate::queue::Catalog {
        use crate::queue::{Catalog, Song};
        let mut catalog = Catalog::default();
        catalog.tracks.reserve(self.tracks.len());
        let mut songs = Vec::with_capacity(self.tracks.len());
        for (i, t) in self.tracks.iter().enumerate() {
            let (id, artist_key) = row(i, t);
            let hidden = state.hidden(&id);
            if !hidden {
                songs.push(id.clone());
            }
            catalog.tracks.insert(
                id,
                Song {
                    artist_key,
                    hidden,
                    unplayable: false,
                },
            );
        }
        catalog.songs = songs.into();
        catalog
    }
    /// Hidden tracks stay in the cache and remain addressable by saved playlists.
    pub fn visible<'a>(&'a self, state: &'a State) -> impl Iterator<Item = &'a Track> {
        self.tracks.iter().filter(|t| !state.hidden(&t.id()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_saved_picture_note_keeps_its_shape() {
        for (art, want, embedded, offset) in [
            (json!({"p":1}), Art::Present, true, None),
            (Value::Null, Art::None, false, None),
            (json!({"o":8,"n":6,"m":"image/png"}), json!({"o":8,"n":6,"m":"image/png"}).into(), true, Some((8, 6))),
            (json!({"p":1,"later":2}), json!({"p":1,"later":2}).into(), true, None),
            (json!({"p":2}), json!({"p":2}).into(), true, None),
            (json!({}), json!({}).into(), true, None),
            (json!(1), json!(1).into(), false, None),
        ] {
            let row = json!({"path":"a.mp3","art":art});
            let track: Track = serde_json::from_value(row.clone()).unwrap();
            assert_eq!(track.art, want, "{row}");
            assert_eq!((track.art.embedded(), track.art.offset()), (embedded, offset), "{row}");
            let text = serde_json::to_string(&track).unwrap();
            let saved: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(saved["art"], row["art"], "{row}");
            assert_eq!(saved.get("art").is_some(), !art.is_null());
        }
        assert!(Track::default().art.is_none());
        assert!(std::mem::size_of::<Art>() < std::mem::size_of::<Value>());
    }
}
