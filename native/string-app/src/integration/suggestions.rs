//! Playlist Suggest coordinator:
//! - In-Library suggestions (100% offline: audio fingerprints + listening/playlist co-occurrence + taste memory)
//! - Discover New via recording metadata, without streaming or saving remote audio.

use crate::{
    genres::{AudioBrainStore, GenreStore, song_genres_with_audio},
    playback::Session,
};
use chrono::Local;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread,
};
use string_extras::suggest::{
    DiscoverClients, DiscoverSeed, DiscoverSuggestion, FeedbackStore, LibrarySong,
    LibrarySuggestion, discover_new, discover_track_key, rank_library,
};

const LIB_BATCH: usize = 6;
const DISCOVER_BATCH: usize = 6;

#[derive(Debug, Clone, PartialEq)]
pub enum DiscoverState {
    Idle,
    Loading,
    Ready(Vec<DiscoverSuggestion>),
    Error(String),
}

struct LibraryCache {
    playlist_key: String,
    generation: u64,
    genre_rev: u64,
    audio_rev: u64,
    feedback_rev: u64,
    skip_rev: u64,
    items: Vec<LibrarySuggestion>,
}

pub struct Suggestions {
    pub saved: super::saved::Saved,
    pub(crate) saved_demo: Option<bool>,
    root: PathBuf,
    smoke: bool,
    pub feedback: FeedbackStore,
    feedback_rev: u64,
    /// Track IDs cycled out by clicking "Refresh" in this session for each playlist.
    skipped: HashMap<String, HashSet<String>>,
    skip_rev: u64,
    lib_cache: Option<LibraryCache>,
    discover_key: Option<String>,
    discover_state: DiscoverState,
    discover_rx: Option<Receiver<Result<Vec<DiscoverSuggestion>, String>>>,
    // The worker has only a weak handle. Dropping this cancels subsequent requests.
    discover_job: Option<std::sync::Arc<()>>,
    /// Only local library rows can be previewed.
    pub preview_key: Option<String>,
    pub(crate) ctx: Option<egui::Context>,
}

impl Suggestions {
    pub fn new(root: &Path, smoke: bool) -> Self {
        Self {
            saved: super::saved::Saved::load(root),
            saved_demo: None,
            root: root.to_path_buf(),
            smoke,
            feedback: FeedbackStore::load(root),
            feedback_rev: 0,
            skipped: HashMap::new(),
            skip_rev: 0,
            lib_cache: None,
            discover_key: None,
            discover_state: DiscoverState::Idle,
            discover_rx: None,
            discover_job: None,
            preview_key: None,
            ctx: None,
        }
    }

    pub fn cancel_discover(&mut self) {
        self.discover_job = None;
        self.discover_rx = None;
        self.discover_key = None;
        self.discover_state = DiscoverState::Idle;
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.discover_rx else {
            return;
        };
        self.discover_state = match rx.try_recv() {
            Ok(Ok(items)) => DiscoverState::Ready(items),
            Ok(Err(e)) => DiscoverState::Error(e),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                DiscoverState::Error("Discovery stopped. Try Refresh.".into())
            }
        };
        self.discover_rx = None;
        self.discover_job = None;
    }

    /// Instant offline library suggestions for a playlist, cached until library/audio/feedback changes.
    pub fn library_for(
        &mut self,
        playlist_key: &str,
        s: &Session,
        genres: &GenreStore,
        audio: &AudioBrainStore,
    ) -> &[LibrarySuggestion] {
        let g_rev = genres.revision();
        let a_rev = audio.revision();
        let fresh = self.lib_cache.as_ref().is_some_and(|c| {
            c.playlist_key == playlist_key
                && c.generation == s.generation
                && c.genre_rev == g_rev
                && c.audio_rev == a_rev
                && c.feedback_rev == self.feedback_rev
                && c.skip_rev == self.skip_rev
        });
        if !fresh {
            let items = compute_library(
                playlist_key,
                s,
                genres,
                audio,
                &self.feedback,
                self.skipped.get(playlist_key),
            );
            self.lib_cache = Some(LibraryCache {
                playlist_key: playlist_key.to_string(),
                generation: s.generation,
                genre_rev: g_rev,
                audio_rev: a_rev,
                feedback_rev: self.feedback_rev,
                skip_rev: self.skip_rev,
                items,
            });
        }
        self.lib_cache
            .as_ref()
            .map(|c| c.items.as_slice())
            .unwrap_or(&[])
    }

    pub fn refresh_library(&mut self, playlist_key: &str) {
        if let Some(cache) = &self.lib_cache
            && cache.playlist_key == playlist_key
        {
            let set = self.skipped.entry(playlist_key.to_string()).or_default();
            if cache.items.is_empty() {
                // Reached end of strong candidates: wrap back around from the top!
                set.clear();
            } else {
                for item in &cache.items {
                    set.insert(item.id.clone());
                }
            }
            self.skip_rev += 1;
        }
    }

    pub fn accept_library(&mut self, playlist_key: &str, song_id: &str) {
        self.feedback.accept(playlist_key, song_id);
        self.feedback_rev += 1;
        let _ = self.feedback.save(&self.root);
    }

    pub fn dismiss_library(&mut self, playlist_key: &str, song_id: &str, artist: &str) {
        self.feedback.dismiss(playlist_key, song_id, artist);
        self.feedback_rev += 1;
        let _ = self.feedback.save(&self.root);
    }

    pub fn dismiss_discover(&mut self, playlist_key: &str, artist: &str, title: &str) {
        let key = discover_track_key(artist, title);
        self.feedback.dismiss(playlist_key, &key, artist);
        self.feedback_rev += 1;
        let _ = self.feedback.save(&self.root);
        if let DiscoverState::Ready(list) = &mut self.discover_state {
            list.retain(|item| {
                let k = discover_track_key(&item.artist, &item.title);
                k != key && !self.feedback.is_artist_blocked(playlist_key, &item.artist)
            });
        }
    }

    pub fn discover_state(&self, playlist_key: &str) -> &DiscoverState {
        if self.discover_key.as_deref() == Some(playlist_key) {
            &self.discover_state
        } else {
            &DiscoverState::Idle
        }
    }

    /// Start a Discover New lookup for `playlist_key` on a background thread.
    pub fn request_discover(
        &mut self,
        playlist_key: &str,
        s: &Session,
        genres: &GenreStore,
        audio: &AudioBrainStore,
    ) {
        if matches!(self.discover_state(playlist_key), DiscoverState::Loading) {
            return;
        }
        self.cancel_discover();
        if self.smoke {
            self.discover_key = Some(playlist_key.to_string());
            self.discover_state = DiscoverState::Ready(Vec::new());
            return;
        }
        if !s.setting("discoverOnline").as_bool().unwrap_or(false) {
            return;
        }
        let entries = s.playlist_entries(playlist_key);
        let mut seeds = Vec::new();
        for (_, id, _) in entries {
            let Some(song) = s.models.by_id.get(&id) else {
                continue;
            };
            let ids = genres.catalog_ids(&song.artist, &song.title);
            seeds.push(DiscoverSeed {
                artist: song.artist.clone(),
                title: song.title.clone(),
                genres: song_genres_with_audio(song, genres, Some(audio)),
                mb_recording: ids.and_then(|c| c.mb_recording.clone()),
            });
        }
        let owned: HashSet<String> = s
            .models
            .songs
            .iter()
            .filter_map(|id| s.models.by_id.get(id))
            .map(|song| discover_track_key(&song.artist, &song.title))
            .collect();
        let lfm_key = s
            .setting("lfmKey")
            .as_str()
            .map(str::trim)
            .filter(|k| !k.is_empty() && s.setting("lfmGenres").as_bool().unwrap_or(false))
            .map(str::to_string);
        let fb = self.feedback.clone();
        let pl_id = playlist_key.to_string();
        let ctx = self.ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.discover_key = Some(playlist_key.to_string());
        self.discover_state = DiscoverState::Loading;
        self.discover_rx = Some(rx);
        let job = std::sync::Arc::new(());
        let handle = std::sync::Arc::downgrade(&job);
        self.discover_job = Some(job);
        if thread::Builder::new()
            .name("string-discover".into())
            .spawn(move || {
                let clients = DiscoverClients::live(lfm_key.as_deref());
                let picks = discover_new(
                    &pl_id,
                    &seeds,
                    &owned,
                    &fb,
                    &clients,
                    DISCOVER_BATCH,
                    || handle.strong_count() == 0,
                );
                let _ = tx.send(picks);
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            })
            .is_err()
        {
            self.discover_rx = None;
            self.discover_job = None;
            self.discover_state =
                DiscoverState::Error("Couldn’t start discovery. Try Refresh.".into());
        }
    }

    /// Two offscreen cases, with synthetic recommendations and no network access.
    pub(crate) fn demo_bookmarks(&mut self, key: &str, s: &Session, show_saved: bool) {
        if !self.smoke {
            return;
        }
        self.saved_demo = Some(show_saved);
        let mut track = DiscoverSuggestion {
            title: "After Midnight".into(),
            artist: "Paper Lanterns".into(),
            album: "Night Lines".into(),
            duration: 212,
            link: "https://example.invalid/track/1".into(),
            confidence: 1.,
            reason: "Close to Glass Orbit".into(),
        };
        let mut other = track.clone();
        other.title = "Another Season".into();
        other.link = "https://example.invalid/track/2".into();
        if let Err(e) = self.saved.save(&track) {
            crate::smoke::fail(e.to_string());
        }
        self.discover_key = Some(key.to_owned());
        self.discover_state = DiscoverState::Ready(vec![track.clone(), other]);
        if show_saved
            && let Some(song) = s
                .models
                .songs
                .iter()
                .filter_map(|id| s.models.by_id.get(id))
                .find(|song| !song.artist.is_empty() && song.duration >= 1.)
        {
            track.artist = song.artist.clone();
            track.title = song.title.clone();
            track.album = song.album.clone();
            track.duration = song.duration.round() as u32;
            track.link = "https://example.invalid/track/3".into();
            if let Err(e) = self.saved.save(&track) {
                crate::smoke::fail(e.to_string());
            }
            self.saved.refresh(s);
            if self.saved.matched(0).is_none() {
                crate::smoke::fail("Library recording was not marked acquired".into());
            }
        }
    }

    pub fn clear_preview(&mut self) {
        self.preview_key = None;
    }
}

fn compute_library(
    playlist_key: &str,
    s: &Session,
    genres: &GenreStore,
    audio: &AudioBrainStore,
    feedback: &FeedbackStore,
    skipped: Option<&HashSet<String>>,
) -> Vec<LibrarySuggestion> {
    let entries = s.playlist_entries(playlist_key);
    let pl_ids: Vec<String> = entries
        .into_iter()
        .map(|(_, id, _)| id)
        .filter(|id| s.models.by_id.contains_key(id))
        .collect();
    if pl_ids.is_empty() {
        return Vec::new();
    }
    let pl_set: HashSet<&str> = pl_ids.iter().map(String::as_str).collect();
    let today = Local::now().date_naive();

    // 1. Listening stats + same-day session co-occurrence (String + imported Spotify history).
    let mut heard_secs: HashMap<String, f64> = HashMap::new();
    let mut last_day: HashMap<String, chrono::NaiveDate> = HashMap::new();
    let mut session_hits: HashMap<String, f32> = HashMap::new();
    for listening in std::iter::once(&s.listening).chain(s.spotify_view()) {
        let ids: Vec<&str> = listening.tracks().map(|t| t.0.as_str()).collect();
        for (&day, d) in listening.days() {
            let mut pl_on_day = 0usize;
            for (&i, &secs) in &d.t {
                let Some(&id) = ids.get(i) else { continue };
                *heard_secs.entry(id.to_owned()).or_default() += secs;
                last_day
                    .entry(id.to_owned())
                    .and_modify(|prev| *prev = (*prev).max(day))
                    .or_insert(day);
                if pl_set.contains(id) {
                    pl_on_day += 1;
                }
            }
            if pl_on_day > 0 {
                let weight = (pl_on_day as f32).min(3.0) * 0.25;
                for &i in d.t.keys() {
                    if let Some(&id) = ids.get(i)
                        && !pl_set.contains(id)
                    {
                        *session_hits.entry(id.to_owned()).or_default() += weight;
                    }
                }
            }
        }
    }

    // 2. Other-playlist co-occurrence.
    let mut pl_hits: HashMap<String, f32> = HashMap::new();
    for other in &s.models.playlists {
        if other.id == playlist_key {
            continue;
        }
        let other_ids: Vec<String> = s
            .playlist_entries(&other.id)
            .into_iter()
            .map(|(_, id, _)| id)
            .collect();
        let overlap = other_ids
            .iter()
            .filter(|id| pl_set.contains(id.as_str()))
            .count();
        if overlap > 0 {
            let weight = (overlap as f32 * 0.35).min(1.0);
            for id in other_ids {
                if !pl_set.contains(id.as_str()) {
                    *pl_hits.entry(id).or_default() += weight;
                }
            }
        }
    }

    let all: Vec<LibrarySong> = s
        .models
        .songs
        .iter()
        .filter(|id| !s.state.hidden(id))
        .filter_map(|id| {
            let song = s.models.by_id.get(id)?;
            Some(LibrarySong {
                id: song.id.clone(),
                title: song.title.clone(),
                artist: song.artist.clone(),
                genres: song_genres_with_audio(song, genres, Some(audio)),
                heard_secs: heard_secs.get(&song.id).copied().unwrap_or(0.0),
                days_since_played: last_day.get(&song.id).map(|&d| (today - d).num_days()),
                session_affinity: session_hits.get(&song.id).copied().unwrap_or(0.0).min(1.0),
                playlist_affinity: pl_hits.get(&song.id).copied().unwrap_or(0.0).min(1.0),
            })
        })
        .collect();

    let empty = HashSet::new();
    rank_library(
        playlist_key,
        &pl_ids,
        &all,
        audio,
        feedback,
        LIB_BATCH,
        skipped.unwrap_or(&empty),
    )
}
