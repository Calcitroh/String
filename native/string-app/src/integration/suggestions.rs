//! Playlist Suggest coordinator:
//! - In-Library suggestions (100% offline: audio fingerprints + listening/playlist co-occurrence + taste memory)
//! - Discover New via recording metadata, without streaming or saving remote audio.

use crate::{
    genres::{AudioBrainStore, GenreStore, TagCache, song_genres_with_audio},
    model::{Ids, Song, VisibleSongs},
    playback::Session,
};
use chrono::Local;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    sync::{Arc,OnceLock},
    time::{Instant,Duration},
    thread,
};
use string_core::stats::Listening;
use string_extras::suggest::{
    DiscoverClients, DiscoverSeed, DiscoverSuggestion, FeedbackStore, LibrarySong,
    LibrarySuggestion, discover_new, discover_track_key, LibrarySource, rank_library_from,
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
    completed: Instant,
    spotify_rev: u64,
    local_rev: u64,
    playlist_key: String,
    playlist_revision: u64,
    song_order: std::sync::Weak<[string_core::queue::SongId]>,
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
    lib_rx: Option<Receiver<LibraryCache>>,
    lib_retry: Option<Instant>,
    spotify_index: Option<(u64, Arc<OnceLock<HistoryIndex>>)>,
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
            lib_rx: None,
            lib_retry: None,
            spotify_index: None,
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
        let matches = |c: &LibraryCache| {
            c.playlist_key == playlist_key
                && c.playlist_revision == s.models.playlist_content_revision
                && c.song_order.ptr_eq(&Arc::downgrade(&s.models.songs))
                && c.spotify_rev == s.spotify_revision
                && c.feedback_rev == self.feedback_rev
                && c.skip_rev == self.skip_rev
        };
        if let Some(rx) = &self.lib_rx {
            match rx.try_recv() {
                Ok(mut result) => {
                    self.lib_rx = None;
                    if matches(&result) {
                        result.completed = Instant::now();
                        self.lib_cache = Some(result);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.lib_rx = None;
                    self.lib_retry = Some(Instant::now());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.lib_cache.as_ref().is_some_and(|c| !matches(c)) {
            self.lib_cache = None;
        }
        let due = self.lib_cache.as_ref().is_none_or(|c| {
            let interval = if (c.genre_rev, c.audio_rev) != (genres.revision(), audio.revision()) {
                Duration::from_secs(3)
            } else if c.local_rev != s.listening.revision() {
                Duration::from_secs(30)
            } else {
                return false;
            };
            let left = interval.saturating_sub(c.completed.elapsed());
            if !left.is_zero()
                && let Some(ctx) = &self.ctx
            {
                ctx.request_repaint_after(left);
            }
            left.is_zero()
        });
        if let Some(failed) = self.lib_retry {
            let delay = Duration::from_secs(3).saturating_sub(failed.elapsed());
            if !delay.is_zero() {
                if let Some(ctx) = &self.ctx {
                    ctx.request_repaint_after(delay);
                }
                return self.lib_cache.as_ref().map_or(&[], |c| c.items.as_slice());
            }
            self.lib_retry = None;
        }
        if due && self.lib_rx.is_none() {
            if self
                .spotify_index
                .as_ref()
                .is_none_or(|(rev, _)| *rev != s.spotify_revision)
            {
                self.spotify_index = Some((s.spotify_revision, Arc::new(OnceLock::new())));
            }
            let index = Arc::clone(&self.spotify_index.as_ref().unwrap().1);
            let input = LibraryInput::capture(
                s,
                playlist_key,
                genres,
                audio,
                &self.feedback,
                self.skipped.get(playlist_key),
            );
            let mut result = LibraryCache {
                completed: Instant::now(),
                spotify_rev: s.spotify_revision,
                local_rev: s.listening.revision(),
                playlist_key: playlist_key.into(),
                playlist_revision: s.models.playlist_content_revision,
                song_order: Arc::downgrade(&s.models.songs),
                genre_rev: genres.revision(),
                audio_rev: audio.revision(),
                feedback_rev: self.feedback_rev,
                skip_rev: self.skip_rev,
                items: Vec::new(),
            };
            let (tx, rx) = mpsc::channel();
            let ctx = self.ctx.clone();
            if thread::Builder::new()
                .name("string-library-picks".into())
                .spawn(move || {
                    result.items = input.rank(&result.playlist_key, &index);
                    let _ = tx.send(result);
                    if let Some(ctx) = ctx {
                        ctx.request_repaint();
                    }
                })
                .is_ok()
            {
                self.lib_rx = Some(rx);
            } else {
                self.lib_retry = Some(Instant::now());
                if let Some(ctx) = &self.ctx {
                    ctx.request_repaint_after(Duration::from_secs(3));
                }
            }
        }
        if self.lib_rx.is_some()
            && let Some(ctx) = &self.ctx
        {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        self.lib_cache.as_ref().map_or(&[], |c| c.items.as_slice())
    }

    pub fn library_loading(&self) -> bool {
        self.lib_rx.is_some() || self.lib_retry.is_some()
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
                artist: song.artist.to_string(),
                title: song.title.to_string(),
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
            track.artist = song.artist.to_string();
            track.title = song.title.to_string();
            track.album = song.album.to_string();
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

#[derive(Default)]
struct HistoryIndex {
    tracks: Vec<(String, f64, Option<chrono::NaiveDate>)>,
    days: Vec<Vec<usize>>,
}

#[derive(Default)]
struct Heard {
    seconds: f64,
    last: Option<chrono::NaiveDate>,
    hits: f32,
}

impl HistoryIndex {
    fn new(history: &Listening) -> Self {
        let mut tracks: Vec<_> = history.tracks().map(|t| (t.0.clone(), 0., None)).collect();
        let mut days = Vec::with_capacity(history.days().len());
        for (&day, data) in history.days() {
            let mut played = Vec::with_capacity(data.t.len());
            for (&i, &seconds) in &data.t {
                if let Some((_, total, last)) = tracks.get_mut(i) {
                    *total += seconds;
                    *last = Some(day);
                    played.push(i);
                }
            }
            days.push(played);
        }
        Self { tracks, days }
    }

    fn accumulate<'a>(&'a self, playlist: &HashSet<&str>, heard: &mut HashMap<&'a str, Heard>) {
        let members: Vec<_> = self
            .tracks
            .iter()
            .map(|(id, _, _)| playlist.contains(id.as_str()))
            .collect();
        let mut hits = vec![0f32; self.tracks.len()];
        for day in &self.days {
            let weight = day.iter().filter(|&&i| members[i]).take(3).count() as f32 * 0.25;
            if weight > 0. {
                for &i in day {
                    if !members[i] {
                        hits[i] += weight;
                    }
                }
            }
        }
        for ((id, seconds, last), hits) in self.tracks.iter().zip(hits) {
            if last.is_none() {
                continue;
            }
            let h = heard.entry(id.as_str()).or_default();
            h.seconds += seconds;
            h.last = h.last.max(*last);
            h.hits += hits;
        }
    }
}

struct LibraryInput {
    local: Listening,
    spotify: Option<Arc<Listening>>,
    pl_ids: Ids,
    others: Vec<Ids>,
    songs: VisibleSongs,
    genres: GenreStore,
    audio: AudioBrainStore,
    feedback: FeedbackStore,
    skipped: HashSet<String>,
}

impl LibraryInput {
    fn capture(
        s: &Session,
        playlist_key: &str,
        genres: &GenreStore,
        audio: &AudioBrainStore,
        feedback: &FeedbackStore,
        skipped: Option<&HashSet<String>>,
    ) -> Self {
        // These are the same present tracks, including duplicate and hidden
        // playlist members. Missing IDs can't overlap or become candidates.
        let pl_ids = s
            .models
            .playlists
            .iter()
            .find(|p| p.id == playlist_key)
            .map(|p| p.ids.clone())
            .unwrap_or_default();
        let others = s
            .models
            .playlists
            .iter()
            .filter(|other| other.id != playlist_key)
            .map(|other| other.ids.clone())
            .collect();
        Self {
            local: s.listening.clone(),
            spotify: s.spotify_shared(),
            pl_ids,
            others,
            songs: s.models.visible_songs(&s.state),
            genres: genres.clone(),
            audio: audio.clone(),
            feedback: feedback.clone(),
            skipped: skipped.cloned().unwrap_or_default(),
        }
    }

    fn rank(self, playlist_key: &str, index: &OnceLock<HistoryIndex>) -> Vec<LibrarySuggestion> {
        let Self {
            local,
            spotify,
            pl_ids,
            others,
            songs,
            genres,
            audio,
            feedback,
            skipped,
        } = self;
        if pl_ids.is_empty() {
            return Vec::new();
        }
        let pl_set: HashSet<&str> = pl_ids.iter().map(|id| id.as_str()).collect();
        let today = Local::now().date_naive();
        let local = HistoryIndex::new(&local);
        let mut heard = HashMap::new();
        local.accumulate(&pl_set, &mut heard);
        if let Some(history) = spotify {
            index
                .get_or_init(|| HistoryIndex::new(&history))
                .accumulate(&pl_set, &mut heard);
        }
        let mut pl_hits: HashMap<&str, f32> = HashMap::new();
        for other_ids in &others {
            let overlap = other_ids
                .iter()
                .filter(|id| pl_set.contains(id.as_str()))
                .count();
            if overlap > 0 {
                let weight = (overlap as f32 * 0.35).min(1.0);
                for id in other_ids.iter() {
                    if !pl_set.contains(id.as_str()) {
                        *pl_hits.entry(id.as_str()).or_default() += weight;
                    }
                }
            }
        }
        let tags = TagCache::sample(songs.iter());
        let describe = |song| {
            let song: &Song = song;
            let h = heard.get(song.id.as_str());
            LibrarySong {
                genres: tags.resolved(song, &genres, Some(&audio)),
                heard_secs: h.map_or(0., |x| x.seconds),
                days_since_played: h.and_then(|x| x.last).map(|d| (today - d).num_days()),
                session_affinity: h.map_or(0., |x| x.hits.min(1.)),
                playlist_affinity: pl_hits.get(song.id.as_str()).copied().unwrap_or(0.).min(1.),
                id: song.id.as_str(),
                title: song.title.as_ref(),
                artist: song.artist.as_ref(),
            }
        };
        rank_library_from(
            playlist_key,
            &pl_set,
            LibrarySource {
                rows: songs.iter().map(describe),
                lookup: |id: &str| songs.get(id).map(describe),
            },
            &audio,
            &feedback,
            LIB_BATCH,
            &skipped,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_day_overlap_separate_for_each_source_and_playlist() {
        let mut history = Listening::default();
        let now = Local::now().naive_local();
        for id in ["a", "b", "c", "d", "e"] {
            assert!(history.add(
                &string_core::stats::Track(id.into(), id.into(), "artist".into()),
                15.,
                now
            ));
        }
        let index = HistoryIndex::new(&history);
        let mut heard = HashMap::new();
        index.accumulate(&HashSet::from(["a", "b", "c", "d"]), &mut heard);
        assert_eq!(heard["a"].hits, 0.);
        assert_eq!(heard["e"].hits, 0.75);
        index.accumulate(&HashSet::from(["a"]), &mut heard);
        assert_eq!(heard["e"].hits, 1.);
        assert_eq!(heard["e"].seconds, 30.);
        assert_eq!(heard["e"].last, Some(now.date()));
        assert_eq!(heard["b"].hits, 0.25);
    }

    #[test]
    fn library_input_keeps_order_and_hidden_members_across_edits() {
        use serde_json::json;
        let library = serde_json::from_value(json!({"v":1,"tracks":[
            {"path":"a.flac","title":"A","artist":"Trio","genre":"Jazz"},
            {"path":"b.flac","title":"B","artist":"Trio","genre":"Jazz"},
            {"path":"c.flac","title":"C","artist":"Trio","genre":"Jazz"},
            {"path":"d.flac","title":"D","artist":"Trio","genre":"Jazz"}
        ]}))
        .unwrap();
        let mut s = Session::new(Default::default(), Default::default(), library);
        let p = s.new_playlist("Test", &s.models.songs[..2].to_vec());
        s.set_field("hidden", json!({"b.flac":true,"c.flac":1,"d.flac":0}));
        let audio = AudioBrainStore::default();
        let genres = GenreStore::default();
        let input = LibraryInput::capture(&s, &p, &genres, &audio, &FeedbackStore::default(), None);
        assert!(Arc::ptr_eq(&input.pl_ids, &s.models.playlists[0].ids));
        s.playlist_move(&p, &[1], 0);
        s.rebuild();
        assert_eq!(s.models.playlists[0].ids.as_ref(), ["b.flac", "a.flac"]);
        assert_eq!(input.pl_ids.as_ref(), ["a.flac", "b.flac"]);
        assert_eq!(input.songs.get("a.flac").unwrap().title.as_ref(), "A");
        assert!(input.songs.get("b.flac").is_none());
        assert!(input.songs.get("c.flac").is_none());
        assert!(input.songs.get("unknown.flac").is_none());
        let rebuilt = s.models.visible_songs(&s.state);
        assert!(rebuilt.get("b.flac").is_none());
        assert!(rebuilt.get("d.flac").is_some());
        assert_eq!(
            input
                .songs
                .iter()
                .map(|song| &*song.title)
                .collect::<Vec<_>>(),
            ["A", "D"]
        );
        let ranked = input.rank(&p, &OnceLock::new());
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].id, "d.flac");
        assert_eq!(ranked[0].reason, "Same artist");
    }

    #[test]
    fn liking_keeps_picks_but_a_playlist_edit_discards_the_old_worker_result() {
        let dir = tempfile::tempdir().unwrap();
        let mut suggestions = Suggestions::new(dir.path(), true);
        let mut s = Session::new(Default::default(), Default::default(), Default::default());
        let p = s.new_playlist("A", &[]);
        let genres = GenreStore::default();
        let audio = AudioBrainStore::default();
        let cache = LibraryCache {
            playlist_key: p.clone(),
            completed: Instant::now(),
            playlist_revision: s.models.playlist_content_revision,
            song_order: Arc::downgrade(&s.models.songs),
            genre_rev: genres.revision(),
            audio_rev: audio.revision(),
            local_rev: s.listening.revision(),
            spotify_rev: s.spotify_revision,
            feedback_rev: suggestions.feedback_rev,
            skip_rev: suggestions.skip_rev,
            items: vec![LibrarySuggestion {
                id: "a".into(),
                score: 0.25,
                reason: "Same artist".into(),
            }],
        };
        suggestions.lib_cache = Some(cache);
        s.toggle_like(&["a"]);
        assert_eq!(suggestions.library_for(&p, &s, &genres, &audio)[0].id, "a");
        assert!(!suggestions.library_loading());
        let (tx, rx) = mpsc::channel();
        suggestions.lib_rx = Some(rx);
        tx.send(suggestions.lib_cache.take().unwrap()).unwrap();
        s.playlist_add(&p, &["a"]);
        assert!(suggestions.library_for(&p, &s, &genres, &audio).is_empty());
        assert!(suggestions.lib_cache.is_none());
    }

    #[test]
    fn stale_ranking_cannot_reappear_after_navigation_or_dismissal() {
        let dir = tempfile::tempdir().unwrap();
        let mut suggestions = Suggestions::new(dir.path(), true);
        let session = Session::new(Default::default(), Default::default(), Default::default());
        let genres = GenreStore::default();
        let audio = AudioBrainStore::default();
        for key in ["old", "new"] {
            let (tx, rx) = mpsc::channel();
            suggestions.lib_rx = Some(rx);
            suggestions.feedback_rev = if key == "new" { 1 } else { 0 };
            tx.send(LibraryCache {
                playlist_key: key.into(),
                completed: Instant::now(),
                playlist_revision: session.models.playlist_content_revision,
                song_order: Arc::downgrade(&session.models.songs),
                genre_rev: 0,
                audio_rev: 0,
                spotify_rev: 0,
                local_rev: session.listening.revision(),
                feedback_rev: 0,
                skip_rev: 0,
                items: vec![LibrarySuggestion {
                    id: "stale".into(),
                    score: 1.,
                    reason: String::new(),
                }],
            })
            .unwrap();
            assert!(
                suggestions
                    .library_for("new", &session, &genres, &audio)
                    .is_empty()
            );
            assert!(suggestions.library_loading());
        }
        let start = Instant::now();
        while suggestions.library_loading() {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
            suggestions.library_for("new", &session, &genres, &audio);
        }
        assert_eq!(suggestions.lib_cache.unwrap().feedback_rev, 1);
    }
}
