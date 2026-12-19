//! Local bookmarks, shared by all playlists. No audio, preview URLs or library IDs on disk.
use crate::{model::norm, playback::Session};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};
use string_extras::suggest::DiscoverSuggestion;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: u32,
    pub link: String,
}

fn punctuation(s: &str) -> Cow<'_, str> {
    if s.is_ascii() || !s.contains(['‘', '’', '–', '—']) {
        return Cow::Borrowed(s);
    }
    let mut text = String::with_capacity(s.len());
    text.extend(s.chars().map(|c| match c {
        '‘' | '’' => '\'',
        '–' | '—' => '-',
        c => c,
    }));
    Cow::Owned(text)
}

fn key(artist: &str, title: &str) -> (String, String) {
    // Keep the version credit (live, remix, acoustic, etc.) and the full artist credit.
    let clean = |s: &str| {
        let normalized = norm(s);
        match punctuation(&normalized) {
            Cow::Borrowed(_) => normalized,
            Cow::Owned(clean) => clean,
        }
    };
    (clean(artist), clean(title))
}

fn close(a: u32, b: f64) -> bool {
    a > 0 && b > 0. && (a as f64 - b).abs() <= (a as f64 * 0.025).clamp(1., 4.)
}

pub struct Saved {
    path: PathBuf,
    items: Vec<Bookmark>,
    unreadable: bool,
    keys: Vec<(String, String)>,
    // Match again after a scan, edit or removal. Never scan the library per frame.
    matched_at: Option<u64>,
    matches: Vec<Option<String>>,
}

impl Saved {
    pub fn load(root: &Path) -> Self {
        let path = root.join("saved-for-later.json");
        let read = match fs::read(&path) {
            Ok(data) => serde_json::from_slice::<Vec<Bookmark>>(&data).ok(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(Vec::new()),
            Err(_) => None,
        };
        Self {
            path,
            unreadable: read.is_none(),
            keys: read
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(|b| key(&b.artist, &b.title))
                .collect(),
            items: read.unwrap_or_default(),
            matched_at: None,
            matches: Vec::new(),
        }
    }

    pub fn unreadable(&self) -> bool {
        self.unreadable
    }
    pub fn items(&self) -> &[Bookmark] {
        &self.items
    }
    pub fn matched(&self, i: usize) -> Option<&str> {
        self.matches.get(i)?.as_deref()
    }

    pub fn find(&self, track: &DiscoverSuggestion) -> Option<usize> {
        let wanted = key(&track.artist, &track.title);
        self.items.iter().zip(&self.keys).position(|(b, k)| {
            if !b.link.is_empty() && b.link == track.link {
                return true;
            }
            *k == wanted
                && (b.duration == track.duration || close(b.duration, track.duration as f64))
        })
    }

    fn commit(&mut self, next: Vec<Bookmark>) -> io::Result<()> {
        if self.unreadable {
            return Err(io::Error::other("Cannot read saved songs"));
        }
        let mut tmp = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        serde_json::to_writer(&mut tmp, &next)?;
        tmp.persist(&self.path).map_err(|e| e.error)?;
        self.keys = next.iter().map(|b| key(&b.artist, &b.title)).collect();
        self.items = next;
        self.matches.clear();
        self.matched_at = None;
        Ok(())
    }

    pub fn save(&mut self, d: &DiscoverSuggestion) -> io::Result<()> {
        if self.find(d).is_some() {
            return Ok(());
        }
        let mut next = self.items.clone();
        next.insert(
            0,
            Bookmark {
                artist: d.artist.trim().to_owned(),
                title: d.title.trim().to_owned(),
                album: d.album.clone(),
                duration: d.duration,
                link: d.link.clone(),
            },
        );
        self.commit(next)
    }

    pub fn remove(&mut self, index: usize) -> io::Result<()> {
        let mut next = self.items.clone();
        if index >= next.len() {
            return Err(io::Error::other("Missing bookmark"));
        }
        next.remove(index);
        self.commit(next)
    }

    pub fn refresh(&mut self, s: &Session) {
        // The first matching recording in Songs wins. Likes, playlists
        // and the Albums sort do not change that order.
        let revision = s.models.song_order_revision;
        if self.matched_at == Some(revision) || self.items.is_empty() {
            return;
        }
        let mut wanted: HashMap<_, Vec<usize>> = HashMap::new();
        for (i, (artist, title)) in self.keys.iter().enumerate() {
            wanted
                .entry((artist.as_str(), title.as_str()))
                .or_default()
                .push(i);
        }
        self.matches.clear();
        self.matches.resize(self.items.len(), None);
        let mut remaining = self.items.len();
        for track in s.models.ordered_songs() {
            if track.artist.trim().is_empty() || track.title.trim().is_empty() {
                continue;
            }
            let artist = punctuation(&track.artist_key);
            let title = track.normalized_title();
            let title = punctuation(&title);
            let Some(indices) = wanted.get(&(artist.as_ref(), title.as_ref())) else {
                continue;
            };
            for &i in indices {
                if self.matches[i].is_none() && close(self.items[i].duration, track.duration) {
                    self.matches[i] = Some(track.id.to_string());
                    remaining -= 1;
                }
            }
            if remaining == 0 {
                break;
            }
        }
        self.matched_at = Some(revision);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn example() -> DiscoverSuggestion {
        DiscoverSuggestion {
            artist: "Signal".into(),
            title: "Night’s End".into(),
            album: "North".into(),
            duration: 180,
            link: "https://musicbrainz.org/recording/01234567-1234-1234-1234-0123456789ab".into(),
            confidence: 1.,
            reason: "example".into(),
        }
    }
    #[test]
    fn acquired_tracks_follow_sort_order_and_full_credit_normalization() {
        let dir = tempfile::tempdir().unwrap();
        let mut saved = Saved::load(dir.path());
        let names = [
            ("Ｓignal", "Night’s End", 180),
            ("Signal", "NIGHT'S END", 220),
            ("Signal", "Night‘s End (Live)", 181),
            ("ELÁN—Σ", "A – B", 98),
            ("漢字", "語", 110),
            ("ΣΣ", "ΟΔΟΣ", 160),
            ("", "Unknown", 90),
        ];
        saved
            .commit(
                names
                    .into_iter()
                    .map(|(a, t, d)| Bookmark {
                        artist: a.into(),
                        title: t.into(),
                        duration: d,
                        album: String::new(),
                        link: String::new(),
                    })
                    .collect(),
            )
            .unwrap();
        let lib = serde_json::from_value(json!({"v":1,"tracks":[
            {"path":"1.flac","artist":"Signal","title":"Night's End","duration":179},
            {"path":"2.flac","artist":"Signal","title":"Night's End","duration":183},
            {"path":"3.flac","artist":"Signal","title":"Night’s End","duration":220},
            {"path":"4.flac","artist":"Signal","title":"Night’s End (Live)","duration":181},
            {"path":"5.flac","artist":"Elan-Σ","title":"A - B","duration":98},
            {"path":"6.flac","artist":"漢字","title":"語","duration":110},
            {"path":"7.flac","artist":"ΣΣ","title":"ΟΔΟΣ","duration":160},
            {"path":"8.flac","artist":" ","title":"Unknown","duration":90}
        ]}))
        .unwrap();
        let mut s = Session::new(Default::default(), Default::default(), lib);
        let clean = |x: &str| norm(x).replace(['‘', '’'], "'").replace(['–', '—'], "-");
        for dir in [1, -1, 1] {
            s.set_field("sort", json!({"key":"duration","dir":dir}));
            s.models.sort_songs(&s.state);
            saved.refresh(&s);
            for (i, (artist, title, secs)) in names.into_iter().enumerate() {
                let expected = s.models.songs.iter().find(|id| {
                    let song = &s.models.by_id[*id];
                    !song.artist.trim().is_empty()
                        && !song.title.trim().is_empty()
                        && clean(artist) == clean(&song.artist)
                        && clean(title) == clean(&song.title)
                        && close(secs, song.duration)
                });
                assert_eq!(saved.matched(i), expected.map(|id| id.as_str()));
            }
            assert_eq!(
                saved.matched(0),
                Some(if dir == 1 { "1.flac" } else { "2.flac" })
            );
            let matched = saved.matched_at;
            s.toggle_like(&["1.flac"]);
            saved.refresh(&s);
            assert_eq!(saved.matched_at, matched);
        }
    }

    #[test]
    fn bookmarks_survive_restarts_without_audio_or_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let mut saved = Saved::load(dir.path());
        let d = example();
        saved.save(&d).unwrap();
        saved.save(&d).unwrap();
        let mut reloaded = Saved::load(dir.path());
        assert_eq!(reloaded.items().len(), 1);
        let b = &reloaded.items()[0];
        assert_eq!(
            (&b.title, &b.artist, &b.link),
            (&d.title, &d.artist, &d.link)
        );
        assert!(
            !fs::read_to_string(&saved.path)
                .unwrap()
                .contains("preview_url")
        );
        reloaded.remove(0).unwrap();
        assert!(Saved::load(dir.path()).items().is_empty());
    }
    #[test]
    fn audit42_bookmark_punctuation_variants_share_a_row_but_live_versions_do_not() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Saved::load(dir.path());
        let mut d = example();
        s.save(&d).unwrap();
        d.link.clear();
        d.title = "Night's End".into();
        s.save(&d).unwrap();
        assert_eq!(s.items().len(), 1);
        d.title.push_str(" (Live)");
        s.save(&d).unwrap();
        assert_eq!(s.items().len(), 2);
        s.remove(0).unwrap();
        assert_eq!(s.find(&d), None);
        assert_eq!(Saved::load(dir.path()).find(&example()), Some(0));
    }
    #[test]
    fn failed_bookmark_writes_keep_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Saved::load(dir.path());
        let d = example();
        s.save(&d).unwrap();
        s.path = dir.path().join("missing").join("test");
        assert!(s.remove(0).is_err());
        assert_eq!(s.find(&d), Some(0));
        let path = dir.path().join("saved-for-later.json");
        fs::write(&path, "damaged").unwrap();
        let mut broken = Saved::load(dir.path());
        assert!(broken.save(&d).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "damaged");
    }
    #[test]
    fn library_additions_and_removals_update_acquired_without_matching_other_versions() {
        let dir = tempfile::tempdir().unwrap();
        let mut saved = Saved::load(dir.path());
        saved.save(&example()).unwrap();
        let session = |include: bool, generation| {
            let mut rows = vec![
                json!({"path":"cover.flac","title":"Night's End","artist":"Other","duration":180}),
                json!({"path":"mix.flac","title":"Night's End (Live)","artist":"Signal","duration":180}),
                json!({"path":"short.flac","title":"Night's End","artist":"Signal","duration":30}),
            ];
            if include {
                rows.push(json!({"path":"real.flac","title":"NIGHT'S END","artist":"signal","duration":181.5}));
            }
            let library = serde_json::from_value(json!({"v":1,"tracks":rows})).unwrap();
            let mut s = Session::new(Default::default(), Default::default(), library);
            s.generation = generation;
            s
        };
        saved.refresh(&session(false, 0));
        assert_eq!(saved.matched(0), None);
        saved.refresh(&session(true, 1));
        assert_eq!(saved.matched(0), Some("real.flac"));
        saved.refresh(&session(false, 2));
        assert_eq!(saved.matched(0), None);
        assert_eq!(saved.items().len(), 1);
    }
}
