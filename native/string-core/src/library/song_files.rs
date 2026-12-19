use super::{Library, Track};
use crate::{Fields, state::State};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
};

#[cfg(windows)]
pub(super) fn file_key(file: &File) -> Option<String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FileIdInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx,
    };
    let handle = file.as_raw_handle();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut id = FILE_ID_INFO::default();
    // Both calls inspect the same open file. Include creation time against ID reuse,
    // and leave multiply linked files to their individual path-based associations.
    unsafe {
        if GetFileInformationByHandle(handle, &mut info) == 0
            || info.nNumberOfLinks != 1
            || GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                (&raw mut id).cast(),
                size_of_val(&id) as u32,
            ) == 0
        {
            return None;
        }
    }
    let index = u128::from_le_bytes(id.FileId.Identifier);
    let birth = (u64::from(info.ftCreationTime.dwHighDateTime) << 32)
        | u64::from(info.ftCreationTime.dwLowDateTime);
    (index != 0).then(|| format!("{:x}-{index:x}-{birth:x}", id.VolumeSerialNumber))
}

#[cfg(not(windows))]
pub(super) fn file_key(_file: &File) -> Option<String> {
    None
}

const KEYS: &str = "savedSongFiles";

#[cfg(windows)]
pub(super) fn creation_time(metadata: &std::fs::Metadata) -> u64 {
    use std::os::windows::fs::MetadataExt;
    metadata.creation_time()
}
#[cfg(not(windows))]
pub(super) fn creation_time(_: &std::fs::Metadata) -> u64 {
    0
}

/// Directory enumeration supplies the creation time without opening the track.
pub(super) fn cached_at(key: &str, created: u64) -> bool {
    key.rsplit_once('-')
        .and_then(|(_, stamp)| u64::from_str_radix(stamp, 16).ok())
        == Some(created)
}

impl State {
    /// Remember a newly liked or playlisted track in the same document as its reference.
    pub fn remember_song_file(&mut self, track: &Track) -> bool {
        !track.file_key.is_empty() && self.remember_song_key(&track.id(), &track.file_key)
    }

    /// Same operation when the catalog already has the track's lowercase id.
    pub fn remember_song_key(&mut self, id: &str, file_key: &str) -> bool {
        // Asking for mutable access while a save is in flight would copy every
        // saved path even if the association is already recorded.
        if file_key.is_empty()
            || self
                .fields
                .get(KEYS)
                .is_some_and(|v| v.as_object().is_none_or(|m| m.contains_key(id)))
        {
            return false;
        }
        self.fields
            .object(KEYS)
            .insert(id.to_owned(), file_key.into());
        true
    }

    /// Run against an accepted scan. Retain unknown locations for disconnected drives.
    /// The path and its identity are saved together, so either document can be retried.
    pub fn relink_saved_songs(&mut self, library: &Library) -> bool {
        let likes = self.fields["liked"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys().map(String::as_str));
        let rows = self.fields["playlists"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|p| p["items"].as_array().into_iter().flatten())
            .filter_map(|row| row.as_str().or_else(|| row["id"].as_str()));
        let mut at_path: HashMap<_, _> = likes.chain(rows).map(|id| (id, None)).collect();
        let previous = self.fields.get(KEYS).and_then(Value::as_object);
        if at_path.is_empty() {
            return self.fields.contains_key(KEYS) && self.fields.remove(KEYS).is_some();
        }
        // Keep only saved paths, borrowing their names and the current file keys.
        // Reuse the buffer for ASCII. Unicode paths use the usual full case mapping.
        let mut id = String::new();
        for track in &library.tracks {
            if track.path.is_ascii() {
                id.clear();
                id.push_str(&track.path);
                id.make_ascii_lowercase();
            } else {
                id = track.id();
            }
            if let Some(current) = at_path.get_mut(id.as_str()) {
                *current = Some(track.file_key.as_str());
            }
        }
        let old_key = |id: &str| previous.and_then(|m| m.get(id)).and_then(Value::as_str);
        if previous.is_some_and(|m| m.len() == at_path.len())
            && at_path.iter().all(|(&id, &current)| {
                current.is_some_and(|key| !key.is_empty() && old_key(id) == Some(key))
            })
        {
            return false;
        }
        // Only a file that disappeared or changed at its saved path needs a
        // destination search. Two tracks with the same key remain ambiguous.
        let wanted: HashSet<_> = at_path
            .iter()
            .filter_map(|(&id, &current)| {
                old_key(id).filter(|key| !key.is_empty() && current != Some(*key))
            })
            .collect();
        let mut by_key = HashMap::new();
        if !wanted.is_empty() {
            for track in &library.tracks {
                if wanted.contains(track.file_key.as_str()) {
                    by_key
                        .entry(track.file_key.as_str())
                        .and_modify(|v| *v = None)
                        .or_insert_with(|| Some(track.id()));
                }
            }
        }
        let mut keys = Fields::new();
        let mut moved = HashMap::new();
        for (id, current) in at_path {
            let old = old_key(id);
            // A different file can occupy the old name, including when two files trade names.
            let destination = old
                .filter(|key| current != Some(*key))
                .and_then(|key| by_key.get(key))
                .and_then(Option::as_ref)
                .filter(|_| match current {
                    Some(key) => !key.is_empty(),
                    None => matches!(super::native_path(id).try_exists(), Ok(false)),
                });
            if let Some((to, key)) = destination.zip(old) {
                moved.insert(id.to_owned(), to.clone());
                keys.insert(to.clone(), key.into());
            } else if let Some(key) = current.or(old).filter(|s| !s.is_empty()) {
                keys.insert(id.to_owned(), key.into());
            }
        }
        let changed = previous != Some(&keys) && (!keys.is_empty() || previous.is_some());
        if changed {
            if keys.is_empty() {
                self.fields.remove(KEYS);
            } else {
                self.fields.insert(KEYS.into(), Value::Object(keys));
            }
        }
        if !moved.is_empty() {
            if let Some(likes) = self.fields["liked"].as_object_mut() {
                let transfers: Vec<_> = moved
                    .iter()
                    .filter_map(|(from, to)| likes.remove(from).map(|like| (to, like)))
                    .collect();
                for (to, like) in transfers {
                    likes.entry(to).or_insert(like);
                }
            }
            for row in self.fields["playlists"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .filter_map(|p| p.get_mut("items").and_then(Value::as_array_mut))
                .flatten()
            {
                let id = if row.is_object() {
                    row.get_mut("id")
                } else {
                    Some(row)
                };
                if let Some(Value::String(id)) = id
                    && let Some(to) = moved.get(id)
                {
                    id.clone_from(to);
                }
            }
        }
        changed || !moved.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn song(path: &str, key: &str) -> Track {
        Track {
            path: path.into(),
            file_key: key.into(),
            ..Default::default()
        }
    }

    #[test]
    fn unchanged_songs_do_not_detach_an_in_progress_save() {
        let mut state = State::default();
        let mut lib = Library::default();
        lib.tracks = vec![
            song("A.wav", "first"),
            song("a.wav", "current"),
            song("ΟΣ", "greek"),
        ];
        let greek = lib.tracks[2].id();
        state.fields["liked"] = json!({"a.wav": 13});
        state.fields["playlists"] = json!([{"items":["a.wav", {"id":greek}, "a.wav"]}]);
        assert!(state.relink_saved_songs(&lib));
        assert_eq!(
            state.fields[KEYS],
            json!({"a.wav":"current", (greek):"greek"})
        );
        let save = state.clone();
        assert!(!state.remember_song_file(&lib.tracks[0]));
        assert!(!state.remember_song_file(&song("offline.wav", "")));
        assert!(!state.relink_saved_songs(&lib));
        assert!(std::ptr::eq(&state.fields[KEYS], &save.fields[KEYS]));
        assert!(state.remember_song_key("added.wav", "new"));
        assert!(save.fields[KEYS].get("added.wav").is_none());
        assert!(state.relink_saved_songs(&lib));
        assert_eq!(state.fields[KEYS], save.fields[KEYS]);
        state.fields["liked"] = json!({});
        state.fields["playlists"] = json!([]);
        assert!(state.relink_saved_songs(&lib));
        assert!(!state.fields.contains_key(KEYS));
        assert!(!state.relink_saved_songs(&lib));
    }

    #[test]
    fn renames_keep_like_times_playlist_order_and_unknown_fields() {
        let mut state = State::default();
        let mut lib = Library::default();
        lib.tracks = vec![
            song("A", "1"),
            song("B", "2"),
            song("C", "3"),
            song("D", "4"),
        ];
        state.fields["liked"] = json!({"a":1, "b":2, "c":3, "d":4});
        state.fields["playlists"] = json!([{"items":["a",{"id":"b","extra":"keep"},"b","c","d"]}]);
        assert!(state.relink_saved_songs(&lib));
        // A and B trade places. C has two possible new locations, D is offline.
        lib.tracks = vec![
            song("B", "1"),
            song("A", "2"),
            song("X", "3"),
            song("Y", "3"),
        ];
        assert!(state.relink_saved_songs(&lib));
        assert_eq!(state.fields["liked"], json!({"b":1, "a":2, "c":3, "d":4}));
        assert_eq!(
            state.fields["playlists"][0]["items"],
            json!(["b",{"id":"a","extra":"keep"},"a","c","d"])
        );
        assert_eq!(state.fields[KEYS], json!({"b":"1","a":"2","c":"3","d":"4"}));
        assert!(!state.relink_saved_songs(&lib));
        // A present track without an identity must never follow a different location.
        lib.tracks = vec![
            song("B", "1"),
            song("A", "2"),
            song("C", ""),
            song("X", "3"),
        ];
        assert!(state.relink_saved_songs(&lib));
        assert!(state.fields[KEYS].get("c").is_none());
        assert_eq!(state.fields["liked"]["c"], 3);
    }

    #[test]
    fn missing_paths_move_only_after_the_old_file_disappears() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("Old.wav");
        std::fs::write(&original, b"test").unwrap();
        let mut state = State::default();
        let mut lib = Library::default();
        lib.tracks.push(song(original.to_str().unwrap(), "1"));
        let id = lib.tracks[0].id();
        state.fields["liked"] = json!({(id.clone()): 123});
        assert!(state.relink_saved_songs(&lib));
        lib.tracks[0].path = "New.wav".into();
        assert!(!state.relink_saved_songs(&lib));
        assert_eq!(state.fields["liked"][&id], 123);
        std::fs::remove_file(&original).unwrap();
        assert!(state.relink_saved_songs(&lib));
        assert_eq!(state.fields["liked"], json!({"new.wav": 123}));
        assert_eq!(state.fields[KEYS], json!({"new.wav":"1"}));
    }
}
