//! Genres from Last.fm, looked up gently in the background: one request every 1.1 s, an artist asked once per pass,
//! only songs without a real genre tag, and only while Settings → Genres is on with a key. What it finds goes into
//! `genres.json` (`GenreStore`), saved at most every 30 s and when a pass ends; a lookup that failed is tried again on
//! a later pass (10 minutes on), never stored.

use crate::{
    genres::{AudioBrainStore, GenreIndex, GenreStore, lead_artist, own_genres},
    playback::Session,
};
use std::{
    cell::Cell,
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use string_extras::genres::{
    clean::{from_curated, from_lastfm},
    discogs::{Discogs, DiscogsLookup},
    lastfm::{LastFm, Lookup, without_brackets},
    musicbrainz::{MbLookup, MusicBrainz},
    store::{CatalogIds, Entry, due},
};

/// The least time between two requests to Last.fm.
pub const PACE: Duration = Duration::from_millis(1100);
const SAVE_EVERY: Duration = Duration::from_secs(30);
const RETRY_AFTER: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone)]
pub enum Found {
    Song(String, String, Entry),
    Artist(String, Entry),
    Ids(String, String, CatalogIds),
    Progress { done: usize, total: usize },
    BadKey,
    BadDiscogsToken,
    Finished { failed: usize },
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
fn entry(genres: Vec<String>) -> Entry {
    Entry {
        none: genres.is_empty(),
        genres,
        at: now_ms(),
    }
}

/// The songs to ask Last.fm about: shown, with an artist, without a real genre tag of their own, and not asked (or
/// asked, found nothing, and due again). Each artist and title once.
pub fn todo(s: &Session, store: &GenreStore, now_ms: i64) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in s.models.songs.iter() {
        if s.state.hidden(id) {
            continue;
        }
        let Some(song) = s.models.by_id.get(id) else {
            continue;
        };
        if song.artist.trim().is_empty()
            || !own_genres(song).is_empty()
            || !due(store.song(&song.artist, &song.title), now_ms)
        {
            continue;
        }
        let key = (
            song.artist.trim().to_lowercase(),
            song.title.trim().to_lowercase(),
        );
        if seen.insert(key) {
            out.push((song.artist.clone(), song.title.clone()));
        }
    }
    out
}

/// Lead artists to ask about on their own: their songs were asked and Last.fm had nothing, but the artist was never
/// answered (that ask failed, or String closed first) or is due again. Each once.
pub fn artists_todo(s: &Session, store: &GenreStore, now_ms: i64) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in s.models.songs.iter() {
        if s.state.hidden(id) {
            continue;
        }
        let Some(song) = s.models.by_id.get(id) else {
            continue;
        };
        let asked_nothing = store
            .song(&song.artist, &song.title)
            .is_some_and(|e| e.genres.is_empty() && !due(Some(e), now_ms));
        if !asked_nothing || !own_genres(song).is_empty() {
            continue;
        }
        let lead = lead_artist(&song.artist);
        if !lead.is_empty() && due(store.artist(lead), now_ms) && seen.insert(lead.to_lowercase()) {
            out.push(lead.to_string());
        }
    }
    out
}

/// One pass on a thread of its own; stops when dropped. `todo`: songs to ask about (and, when Last.fm has nothing for
/// one, its lead artist); `artists`: lead artists to ask about whose songs were asked before.
pub struct GenreLookup {
    rx: Receiver<Found>,
    stop: Arc<AtomicBool>,
}

/// Online sources enabled by explicit user consent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineSources {
    pub curated: bool, // Keyless MusicBrainz
    pub discogs_token: String,
    pub lfm_on: bool,
    pub lfm_key: String,
}
impl OnlineSources {
    pub fn any(&self) -> bool {
        self.curated || !self.discogs_token.is_empty() || (self.lfm_on && !self.lfm_key.is_empty())
    }
}

impl GenreLookup {
    /// Legacy Last.fm-only entry point (kept for existing tests).
    pub fn start(
        base: String,
        key: String,
        todo: Vec<(String, String)>,
        artists: Vec<String>,
        known_artists: HashSet<String>,
        pace: Duration,
        ctx: Option<egui::Context>,
    ) -> Self {
        Self::start_multi(
            base,
            OnlineSources {
                curated: false,
                discogs_token: String::new(),
                lfm_on: true,
                lfm_key: key,
            },
            todo,
            artists,
            known_artists,
            pace,
            ctx,
        )
    }

    pub fn start_multi(
        lfm_base: String,
        sources: OnlineSources,
        todo: Vec<(String, String)>,
        artists: Vec<String>,
        known_artists: HashSet<String>,
        pace: Duration,
        ctx: Option<egui::Context>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let halt = stop.clone();
        thread::Builder::new()
            .name("string-genres".into())
            .spawn(move || {
                let lastfm = (sources.lfm_on && !sources.lfm_key.is_empty())
                    .then(|| LastFm::with_base(&lfm_base, &sources.lfm_key));
                let discogs = (!sources.discogs_token.is_empty())
                    .then(|| Discogs::new(&sources.discogs_token));
                let mb = sources.curated.then(MusicBrainz::new);
                let send = |f: Found| {
                    let ok = tx.send(f).is_ok();
                    if let Some(c) = &ctx {
                        c.request_repaint();
                    }
                    ok
                };
                // Pace asks cleanly across external APIs so we stay gentle with MusicBrainz/Discogs/Last.fm.
                let last: Cell<Option<Instant>> = Cell::new(None);
                let wait_pace = || -> bool {
                    if let Some(t) = last.get() {
                        loop {
                            let left = pace.saturating_sub(t.elapsed());
                            if left.is_zero() {
                                break;
                            }
                            if halt.load(Ordering::Relaxed) {
                                return false;
                            }
                            thread::sleep(left.min(Duration::from_millis(50)));
                        }
                    }
                    !halt.load(Ordering::Relaxed)
                };
                let ask_lfm = |what: &dyn Fn() -> Lookup| -> Option<Lookup> {
                    if !wait_pace() {
                        return None;
                    }
                    let answer = what();
                    last.set(Some(Instant::now()));
                    Some(answer)
                };
                let mut asked = known_artists;
                let total = todo.len() + artists.len();
                let artist_lfm = |lead: &str, asked: &mut HashSet<String>| -> bool {
                    let Some(lfm) = &lastfm else { return true };
                    let known = lead.to_lowercase();
                    if lead.is_empty() || !asked.insert(known) {
                        return true;
                    }
                    match ask_lfm(&|| lfm.artist_tags(lead)) {
                        None => false,
                        Some(Lookup::Tags(tags)) => {
                            send(Found::Artist(lead.into(), entry(from_lastfm(&tags, lead))))
                        }
                        Some(Lookup::NotFound) => {
                            send(Found::Artist(lead.into(), entry(Vec::new())))
                        }
                        Some(Lookup::BadKey) => {
                            send(Found::BadKey);
                            false
                        }
                        Some(Lookup::Failed(_)) => {
                            send(Found::Finished { failed: 1 });
                            false
                        }
                    }
                };
                for (i, (name, title)) in todo.iter().enumerate() {
                    if halt.load(Ordering::Relaxed) {
                        return;
                    }
                    let mut resolved: Vec<String> = Vec::new();
                    let mut ids = CatalogIds::default();

                    // 1. Discogs (optional free token — richest human sub-style accuracy).
                    if let Some(dc) = &discogs
                        && resolved.is_empty()
                    {
                        if !wait_pace() {
                            return;
                        }
                        let ans = dc.track_styles(name, title);
                        last.set(Some(Instant::now()));
                        match ans {
                            DiscogsLookup::Styles(styles) => {
                                resolved = from_curated(&styles, name);
                            }
                            DiscogsLookup::BadToken => {
                                send(Found::BadDiscogsToken);
                                return;
                            }
                            DiscogsLookup::Busy | DiscogsLookup::Failed(_) => {
                                send(Found::Finished { failed: 1 });
                                return;
                            }
                            DiscogsLookup::NotFound => {}
                        }
                    }

                    // 2. MusicBrainz genres and recording IDs for Discover New.
                    if let Some(mb_api) = &mb
                        && resolved.is_empty()
                    {
                        if !wait_pace() {
                            return;
                        }
                        let mb_ans = mb_api.find_recording(name, title);
                        last.set(Some(Instant::now()));
                        match mb_ans {
                            MbLookup::Found(rec) => {
                                ids.mb_recording = Some(rec.recording_mbid);
                                ids.mb_artist = rec.artist_mbid.clone();
                                resolved = from_curated(&rec.genres, name);
                                if resolved.is_empty()
                                    && let Some(aid) = &rec.artist_mbid
                                    && wait_pace()
                                {
                                    let art_ans = mb_api.artist_genres(aid);
                                    last.set(Some(Instant::now()));
                                    if let MbLookup::Found(g) = art_ans {
                                        resolved = from_curated(&g, name);
                                    }
                                }
                            }
                            MbLookup::Busy | MbLookup::NotFound | MbLookup::Failed(_) => {}
                        }
                    }

                    if ids.mb_recording.is_some()
                        || ids.mb_artist.is_some()
                    {
                        let _ = send(Found::Ids(name.clone(), title.clone(), ids));
                    }

                    // 3. Last.fm (if enabled and earlier sources didn't resolve a song genre).
                    if !resolved.is_empty() {
                        send(Found::Song(name.clone(), title.clone(), entry(resolved)));
                    } else if let Some(lfm) = &lastfm {
                        let mut answer = ask_lfm(&|| lfm.track_tags_exact(name, title));
                        let bare = without_brackets(title);
                        if answer == Some(Lookup::NotFound)
                            && !bare.is_empty()
                            && bare != title.trim()
                        {
                            answer = ask_lfm(&|| lfm.track_tags_exact(name, &bare));
                        }
                        let ask_artist = match answer {
                            None => return,
                            Some(Lookup::Tags(tags)) => {
                                let genres = from_lastfm(&tags, name);
                                let none = genres.is_empty();
                                send(Found::Song(name.clone(), title.clone(), entry(genres)));
                                none
                            }
                            Some(Lookup::NotFound) => {
                                send(Found::Song(name.clone(), title.clone(), entry(Vec::new())));
                                true
                            }
                            Some(Lookup::BadKey) => {
                                send(Found::BadKey);
                                return;
                            }
                            Some(Lookup::Failed(_)) => {
                                send(Found::Finished { failed: 1 });
                                return;
                            }
                        };
                        if ask_artist && !artist_lfm(lead_artist(name), &mut asked) {
                            return;
                        }
                    } else {
                        send(Found::Song(name.clone(), title.clone(), entry(Vec::new())));
                    }

                    if !send(Found::Progress { done: i + 1, total }) {
                        return;
                    }
                }
                for (i, lead) in artists.iter().enumerate() {
                    if !artist_lfm(lead, &mut asked) {
                        return;
                    }
                    if !send(Found::Progress {
                        done: todo.len() + i + 1,
                        total,
                    }) {
                        return;
                    }
                }
                send(Found::Finished { failed: 0 });
            })
            .expect("a thread for genre lookups");
        Self { rx, stop }
    }

    pub fn poll(&mut self) -> Vec<Found> {
        self.rx.try_iter().collect()
    }
}

impl Drop for GenreLookup {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GenreStatus {
    /// Settings → Genres is off, or has no key.
    #[default]
    Off,
    Looking {
        done: usize,
        total: usize,
    },
    /// The last pass is over: this many songs have genres.
    Done {
        total: usize,
    },
    BadKey,
    BadDiscogsToken,
    /// Some lookups couldn't reach online genre services; tried again later.
    Offline,
}

/// The genres String knows, and the lookups that add to them.
pub struct Genres {
    root: PathBuf,
    base: String,
    pub store: GenreStore,
    worker: Option<GenreLookup>,
    config: Option<OnlineSources>,
    built_for: Option<u64>,
    retry_at: Option<Instant>,
    status: GenreStatus,
    dirty: bool,
    saved_at: Instant,
    index: Option<((u64, u64, u64), Arc<GenreIndex>)>,
    pub(crate) pace: Duration,
    pub(crate) ctx: Option<egui::Context>,
}

impl Genres {
    /// `base`: another address in place of Last.fm's (self-tests: a fake on this PC).
    pub fn new(root: &Path, base: Option<String>) -> Self {
        Self {
            root: root.to_path_buf(),
            base: base.unwrap_or_else(|| LastFm::new("").base().to_string()),
            store: GenreStore::load(root),
            worker: None,
            config: None,
            built_for: None,
            retry_at: None,
            status: GenreStatus::Off,
            dirty: false,
            saved_at: Instant::now(),
            index: None,
            pace: PACE,
            ctx: None,
        }
    }

    pub fn status(&self) -> GenreStatus {
        self.status
    }

    /// The genre buttons, built again when the songs, online genres, or local audio analysis change.
    pub fn index(&mut self, s: &Session) -> Arc<GenreIndex> {
        self.index_with_audio(s, None)
    }

    pub fn index_with_audio(
        &mut self,
        s: &Session,
        audio: Option<&AudioBrainStore>,
    ) -> Arc<GenreIndex> {
        let audio_rev = audio.map_or(0, AudioBrainStore::revision);
        let key = (s.generation, self.store.revision(), audio_rev);
        if let Some((k, index)) = &self.index
            && *k == key
        {
            return index.clone();
        }
        let index = Arc::new(GenreIndex::build_with_audio(s, &self.store, audio));
        self.index = Some((key, index.clone()));
        index
    }

    /// Once a frame: follow Settings, take in what the lookups found, start a pass when there is something to ask.
    pub fn tick(&mut self, s: &Session) {
        let sources = OnlineSources {
            curated: s.setting("onlineGenres").as_bool().unwrap_or(false),
            discogs_token: s
                .setting("discogsToken")
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string(),
            lfm_on: s.setting("lfmGenres").as_bool().unwrap_or(false),
            lfm_key: s
                .setting("lfmKey")
                .as_str()
                .unwrap_or("")
                .trim()
                .to_string(),
        };
        if self.config.as_ref() != Some(&sources) {
            self.config = Some(sources.clone());
            self.worker = None;
            self.built_for = None;
            self.retry_at = None;
            self.status = GenreStatus::Off;
        }
        if !sources.any() {
            self.worker = None;
            self.status = GenreStatus::Off;
            self.save(true);
            return;
        }
        let mut ended = false;
        if let Some(w) = &mut self.worker {
            for found in w.poll() {
                match found {
                    Found::Song(artist, title, e) => {
                        self.store.set_song(&artist, &title, e);
                        self.dirty = true;
                    }
                    Found::Artist(artist, e) => {
                        self.store.set_artist(&artist, e);
                        self.dirty = true;
                    }
                    Found::Ids(artist, title, ids) => {
                        self.store.set_catalog_ids(&artist, &title, ids);
                        self.dirty = true;
                    }
                    Found::Progress { done, total } => {
                        self.status = GenreStatus::Looking { done, total };
                    }
                    Found::BadKey => {
                        self.status = GenreStatus::BadKey;
                        ended = true;
                    }
                    Found::BadDiscogsToken => {
                        self.status = GenreStatus::BadDiscogsToken;
                        ended = true;
                    }
                    Found::Finished { failed } => {
                        self.status = if failed > 0 {
                            self.retry_at = Some(Instant::now() + RETRY_AFTER);
                            GenreStatus::Offline
                        } else {
                            GenreStatus::Done {
                                total: self.with_genres(s),
                            }
                        };
                        ended = true;
                    }
                }
            }
        }
        if ended {
            self.worker = None;
            self.save(true);
        }
        let due_again = self.retry_at.is_some_and(|t| Instant::now() >= t);
        if self.worker.is_none()
            && !matches!(self.status, GenreStatus::BadKey | GenreStatus::BadDiscogsToken)
            && (self.built_for != Some(s.generation) || due_again)
        {
            self.built_for = Some(s.generation);
            self.retry_at = None;
            let todo = todo(s, &self.store, now_ms());
            let artists = if sources.lfm_on && !sources.lfm_key.is_empty() {
                artists_todo(s, &self.store, now_ms())
            } else {
                Vec::new()
            };
            if todo.is_empty() && artists.is_empty() {
                if self.status != GenreStatus::Offline {
                    self.status = GenreStatus::Done {
                        total: self.with_genres(s),
                    };
                }
            } else {
                let now = now_ms();
                let known = todo
                    .iter()
                    .map(|(artist, _)| lead_artist(artist))
                    .filter(|lead| {
                        self.store.artist(lead).is_some() && !due(self.store.artist(lead), now)
                    })
                    .map(str::to_lowercase)
                    .collect();
                self.status = GenreStatus::Looking {
                    done: 0,
                    total: todo.len() + artists.len(),
                };
                self.worker = Some(GenreLookup::start_multi(
                    self.base.clone(),
                    sources,
                    todo,
                    artists,
                    known,
                    self.pace,
                    self.ctx.clone(),
                ));
            }
        }
        self.save(false);
    }

    fn with_genres(&self, s: &Session) -> usize {
        s.models
            .songs
            .iter()
            .filter(|id| !s.state.hidden(id))
            .filter_map(|id| s.models.by_id.get(id))
            .filter(|song| !crate::genres::song_genres(song, &self.store).is_empty())
            .count()
    }

    fn save(&mut self, now: bool) {
        if self.dirty && (now || self.saved_at.elapsed() >= SAVE_EVERY) {
            // a save that failed (a locked file) is tried again at the next checkpoint
            match self.store.save(&self.root) {
                Ok(()) => self.dirty = false,
                Err(e) => eprintln!("genres: {e}"),
            }
            self.saved_at = Instant::now();
        }
    }
}

impl Drop for Genres {
    fn drop(&mut self) {
        self.save(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::Mutex,
        thread,
    };
    use string_core::library::Library;

    type Seen = Arc<Mutex<Vec<(Instant, String)>>>;
    /// A Last.fm on loopback: `answer(request line)` gives each body; every request line is kept with its time.
    fn fake(answer: fn(&str) -> &'static str) -> (String, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/2.0/", listener.local_addr().unwrap());
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let mut reader = BufReader::new(stream);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    if reader.read_line(&mut head).unwrap_or(0) == 0 {
                        break;
                    }
                }
                let line = head.lines().next().unwrap_or("").to_string();
                let body = answer(&line);
                log.lock().unwrap().push((Instant::now(), line));
                let _ = reader.get_mut().write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            }
        });
        (base, seen)
    }
    const NOT_FOUND: &str = r#"{"error":6,"message":"not found"}"#;
    const ROCK: &str = r#"{"toptags":{"tag":[{"name":"Rock","count":100}]}}"#;

    fn session(tracks: &[(&str, &str, &str)]) -> Session {
        let mut library = Library::default();
        for (path, artist, genre) in tracks {
            library.tracks.push(
                serde_json::from_value(
                    json!({"path": path, "title": path, "artist": artist, "genre": genre}),
                )
                .unwrap(),
            );
        }
        Session::new(Default::default(), Default::default(), library)
    }
    fn drain(lookup: &mut GenreLookup) -> Vec<Found> {
        let end = Instant::now() + Duration::from_secs(10);
        let mut all = Vec::new();
        loop {
            let got = lookup.poll();
            let finished = got
                .iter()
                .any(|f| matches!(f, Found::Finished { .. } | Found::BadKey));
            all.extend(got);
            if finished {
                return all;
            }
            assert!(Instant::now() < end, "the lookup never finished: {all:?}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn progress_survives_restart() {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        let now = 100 * DAY;
        let mut s = session(&[
            ("tagged.mp3", "Band", "Rock"),
            ("known.mp3", "Band", ""),
            ("lately.mp3", "Band", ""),
            ("long-ago.mp3", "Band", ""),
            ("nobody.mp3", "", ""),
            ("hidden.mp3", "Band", ""),
            ("new.mp3", "Band", "Music"),
        ]);
        s.state
            .fields
            .insert("hidden".into(), json!({"hidden.mp3": true}));
        let mut store = GenreStore::default();
        let entry = |genres: &[&str], at| Entry {
            genres: genres.iter().map(|g| g.to_string()).collect(),
            at,
            none: genres.is_empty(),
        };
        store.set_song("Band", "known.mp3", entry(&["rock"], 1));
        store.set_song("Band", "lately.mp3", entry(&[], now - DAY));
        store.set_song("Band", "long-ago.mp3", entry(&[], now - 40 * DAY));
        let mut got = todo(&s, &store, now);
        got.sort();
        assert_eq!(
            got,
            [
                ("Band".to_string(), "long-ago.mp3".to_string()),
                ("Band".to_string(), "new.mp3".to_string()),
            ]
        );
    }

    #[test]
    fn artist_tags_are_asked_once() {
        let (base, seen) = fake(|line| {
            if line.contains("method=artist.gettoptags") {
                ROCK
            } else {
                NOT_FOUND
            }
        });
        let todo = vec![
            ("Band".to_string(), "one".to_string()),
            ("Band feat. Guest".to_string(), "two".to_string()),
            ("band".to_string(), "three".to_string()),
        ];
        let mut lookup = GenreLookup::start(
            base,
            "k".into(),
            todo,
            Vec::new(),
            Default::default(),
            Duration::ZERO,
            None,
        );
        let found = drain(&mut lookup);
        let lines: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .map(|(_, l)| l.clone())
            .collect();
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.contains("artist.gettoptags"))
                .count(),
            1,
            "{lines:?}"
        );
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.contains("track.gettoptags"))
                .count(),
            3,
            "{lines:?}"
        );
        let artists: Vec<_> = found
            .iter()
            .filter_map(|f| match f {
                Found::Artist(a, e) => Some((a.clone(), e.genres.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(artists, [("Band".to_string(), vec!["rock".to_string()])]);
        let songs = found
            .iter()
            .filter(|f| matches!(f, Found::Song(..)))
            .count();
        assert_eq!(songs, 3, "each song's 'nothing' is remembered");
        assert!(
            found
                .iter()
                .any(|f| matches!(f, Found::Progress { done: 3, total: 3 }))
        );
        assert!(
            found
                .iter()
                .any(|f| matches!(f, Found::Finished { failed: 0 }))
        );
    }

    #[test]
    fn known_artists_are_not_asked() {
        let (base, seen) = fake(|_| NOT_FOUND);
        let known = std::collections::HashSet::from(["band".to_string()]);
        let todo = vec![("Band".to_string(), "one".to_string())];
        let mut lookup = GenreLookup::start(
            base,
            "k".into(),
            todo,
            Vec::new(),
            known,
            Duration::ZERO,
            None,
        );
        drain(&mut lookup);
        assert_eq!(seen.lock().unwrap().len(), 1, "only the song");
    }

    #[test]
    fn bad_key_stops_the_worker() {
        let (base, seen) = fake(|_| r#"{"error":10,"message":"Invalid API key"}"#);
        let todo = vec![
            ("A".to_string(), "one".to_string()),
            ("B".to_string(), "two".to_string()),
        ];
        let mut lookup = GenreLookup::start(
            base,
            "k".into(),
            todo,
            Vec::new(),
            Default::default(),
            Duration::ZERO,
            None,
        );
        let found = drain(&mut lookup);
        assert!(matches!(found.last(), Some(Found::BadKey)), "{found:?}");
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn pace_is_at_least_1_1_s() {
        let (base, seen) = fake(|_| ROCK);
        let todo = vec![
            ("A".to_string(), "one".to_string()),
            ("B".to_string(), "two".to_string()),
        ];
        let mut lookup = GenreLookup::start(
            base,
            "k".into(),
            todo,
            Vec::new(),
            Default::default(),
            PACE,
            None,
        );
        drain(&mut lookup);
        let times: Vec<Instant> = seen.lock().unwrap().iter().map(|(t, _)| *t).collect();
        assert_eq!(times.len(), 2);
        assert!(
            times[1] - times[0] >= Duration::from_millis(1100),
            "{:?}",
            times[1] - times[0]
        );
        assert_eq!(PACE, Duration::from_millis(1100));
    }

    #[test]
    fn bracket_retry_is_paced() {
        let (base, seen) = fake(|line| {
            if line.contains("track=Song+%28Live%29") {
                NOT_FOUND
            } else {
                ROCK
            }
        });
        let todo = vec![("A".to_string(), "Song (Live)".to_string())];
        let mut lookup = GenreLookup::start(
            base,
            "k".into(),
            todo,
            Vec::new(),
            Default::default(),
            PACE,
            None,
        );
        drain(&mut lookup);
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen[1].1.contains("track=Song&"), "{seen:?}");
        assert!(seen[1].0 - seen[0].0 >= Duration::from_millis(1100));
    }

    #[test]
    fn a_failed_ask_ends_the_pass() {
        let (base, seen) = fake(|_| r#"{"error":29,"message":"Rate limit exceeded"}"#);
        let todo = vec![
            ("A".to_string(), "one".to_string()),
            ("B".to_string(), "two".to_string()),
            ("C".to_string(), "three".to_string()),
        ];
        let mut lookup = GenreLookup::start(
            base,
            "k".into(),
            todo,
            Vec::new(),
            Default::default(),
            Duration::ZERO,
            None,
        );
        let found = drain(&mut lookup);
        assert_eq!(
            seen.lock().unwrap().len(),
            1,
            "no more asks once Last.fm says no"
        );
        assert!(
            found
                .iter()
                .any(|f| matches!(f, Found::Finished { failed: 1 })),
            "{found:?}"
        );
    }

    #[test]
    fn artist_is_retried_after_it_failed() {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        let now = 100 * DAY;
        let s = session(&[
            ("one.mp3", "Band feat. Guest", ""),
            ("two.mp3", "Known", ""),
            ("three.mp3", "Tagged", "Rock"),
        ]);
        let mut store = GenreStore::default();
        let none = Entry {
            genres: Vec::new(),
            at: now - DAY,
            none: true,
        };
        store.set_song("Band feat. Guest", "one.mp3", none.clone());
        store.set_song("Known", "two.mp3", none.clone());
        store.set_artist("Known", none);
        assert_eq!(artists_todo(&s, &store, now), ["Band"]);
        // and the worker asks it even with no song left to ask
        let (base, seen) = fake(|_| ROCK);
        let mut lookup = GenreLookup::start(
            base,
            "k".into(),
            Vec::new(),
            vec!["Band".into()],
            Default::default(),
            Duration::ZERO,
            None,
        );
        let found = drain(&mut lookup);
        assert!(
            seen.lock().unwrap()[0]
                .1
                .contains("method=artist.gettoptags")
        );
        assert!(
            found
                .iter()
                .any(|f| matches!(f, Found::Artist(a, e) if a == "Band" && e.genres == ["rock"]))
        );
    }

    #[test]
    fn a_failed_save_keeps_the_results() {
        let dir = tempfile::tempdir().unwrap();
        let mut g = Genres::new(&dir.path().join("not there"), None);
        g.store.set_song(
            "A",
            "B",
            Entry {
                genres: vec!["rock".into()],
                at: 1,
                none: false,
            },
        );
        g.dirty = true;
        g.save(true);
        assert!(g.dirty, "still to be saved");
    }

    #[test]
    fn failed_lookups_are_not_stored() {
        // nothing listens on port 9: every ask fails
        let todo = vec![("A".to_string(), "one".to_string())];
        let mut lookup = GenreLookup::start(
            "http://127.0.0.1:9/2.0/".into(),
            "k".into(),
            todo,
            Vec::new(),
            Default::default(),
            Duration::ZERO,
            None,
        );
        let found = drain(&mut lookup);
        assert!(
            !found
                .iter()
                .any(|f| matches!(f, Found::Song(..) | Found::Artist(..))),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|f| matches!(f, Found::Finished { failed: 1 }))
        );
    }

    #[test]
    fn genres_follow_the_settings_and_save() {
        let (base, _) = fake(|_| ROCK);
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(&[("one.mp3", "Band", ""), ("two.mp3", "Band", "")]);
        let mut g = Genres::new(dir.path(), Some(base));
        g.pace = Duration::ZERO;
        g.tick(&s);
        assert_eq!(g.status(), GenreStatus::Off);
        s.set_setting("lfmGenres", true.into());
        g.tick(&s);
        assert_eq!(g.status(), GenreStatus::Off, "no key yet");
        s.set_setting("lfmKey", " k ".into());
        let end = Instant::now() + Duration::from_secs(10);
        while g.status() != (GenreStatus::Done { total: 2 }) {
            g.tick(&s);
            assert!(Instant::now() < end, "{:?}", g.status());
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(g.store.song("Band", "one.mp3").unwrap().genres, ["rock"]);
        assert_eq!(
            GenreStore::load(dir.path())
                .song("Band", "two.mp3")
                .unwrap()
                .genres,
            ["rock"],
            "saved when the pass ends"
        );
        assert_eq!(g.index(&s).genres.len(), 0, "two songs are fewer than five");
        s.set_setting("lfmGenres", false.into());
        g.tick(&s);
        assert_eq!(g.status(), GenreStatus::Off);
    }
}
