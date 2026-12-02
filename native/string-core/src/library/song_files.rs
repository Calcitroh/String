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
        BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FileIdInfo,
        GetFileInformationByHandle, GetFileInformationByHandleEx,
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
        if !track.file_key.is_empty() {
            let keys = self
                .fields
                .entry(KEYS)
                .or_insert_with(|| Value::Object(Fields::new()));
            let id = track.id();
            if let Some(keys) = keys.as_object_mut()
                && !keys.contains_key(&id)
            {
                keys.insert(id, Value::String(track.file_key.clone()));
                return true;
            }
        }
        false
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
        let references: HashSet<_> = likes.chain(rows).collect();
        let previous = self.fields.get(KEYS).and_then(Value::as_object);
        if references.is_empty() {
            return self.fields.remove(KEYS).is_some();
        }
        let mut keys = Fields::new();
        let mut at_path = HashMap::new();
        let mut by_key = HashMap::new();
        for track in &library.tracks {
            let id = track.id();
            if references.contains(id.as_str()) {
                at_path.insert(id.clone(), track.file_key.as_str());
            }
            if !track.file_key.is_empty() {
                by_key
                    .entry(track.file_key.as_str())
                    .and_modify(|v| *v = None)
                    .or_insert(Some(id));
            }
        }
        let mut moved = HashMap::new();
        for id in references {
            let old = previous.and_then(|m| m.get(id)).and_then(Value::as_str);
            let current = at_path.get(id).copied();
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
