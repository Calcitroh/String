//! Genres from Last.fm, looked up gently in the background: one request every 1.1 s, an artist asked once per pass,
//! only songs without a real genre tag, and only while Settings → Genres is on with a key. What it finds goes into
//! `genres.json` (`GenreStore`), saved at most every 30 s and when a pass ends; a lookup that failed is tried again on
//! a later pass (10 minutes on), never stored.

use crate::{
    genres::{AudioBrainStore, GenreIndex, GenreSource, GenreStore, TagCache, lead_artist},
    playback::{Session, SongRevision},
};
use std::{
    borrow::Cow,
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
/// This many songs in a row without an answer from MusicBrainz end the pass until `RETRY_AFTER`.
const GIVE_UP_AFTER: usize = 3;

#[derive(Debug, Clone)]
pub enum Found {
    Song(String, String, Entry),
    Artist(String, Entry),
    Ids(String, String, CatalogIds),
    Progress { done: usize, total: usize },
    BadKey,
    LastFmPro,
    BadDiscogsToken,
    Finished { failed: usize },
}

fn lastfm_issue(answer: Lookup) -> GenreStatus {
    match answer {
        Lookup::BadKey => GenreStatus::BadKey,
        Lookup::ProRequired => GenreStatus::LastFmPro,
        _ => GenreStatus::Offline,
    }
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

type SongRequest = (Arc<str>, Arc<str>);

/// The library already has lowercase search text. Borrow it only if
/// ignoring ASCII case is the *only* difference. The lookup cache keeps
/// accents, punctuation and interior whitespace exactly as written.
fn lookup_key<'a>(raw: &str, search: Cow<'a, str>) -> Cow<'a, str> {
    let raw = raw.trim();
    if raw.is_ascii() && raw.eq_ignore_ascii_case(&search) {
        search
    } else {
        Cow::Owned(raw.to_lowercase())
    }
}

/// Collect the song and artist requests and the displayed count in one
/// pass. Keep the earliest expiry when the whole library is up to date.
#[derive(Default)]
struct LookupPlan {
    todo: Vec<SongRequest>,
    artists: Vec<String>,
    with_genres: usize,
    valid_through: Option<i64>,
}

impl LookupPlan {
    fn needs(&mut self, entry: Option<&Entry>, now: i64) -> bool {
        if due(entry, now) {
            return true;
        }
        if let Some(after) = entry.and_then(Entry::retry_after) {
            self.valid_through = Some(self.valid_through.map_or(after, |t| t.min(after)));
        }
        false
    }

    fn collect(s: &Session, store: &GenreStore, now: i64, ask_artists: bool) -> Self {
        let mut plan = Self::default();
        let mut seen = HashSet::new();
        let mut leads = HashSet::new();
        let songs = s.models.visible_songs(&s.state);
        let mut tags = TagCache::default();
        for song in songs.iter() {
            if !tags.own(song).is_empty() {
                plan.with_genres += 1;
                continue;
            }
            let cached = store.song(&song.artist, &song.title);
            let needs_song = plan.needs(cached, now);
            if needs_song && !song.artist.trim().is_empty() {
                let key = (
                    lookup_key(&song.artist, Cow::Borrowed(&song.artist_key)),
                    lookup_key(&song.title, song.normalized_title()),
                );
                if seen.insert(key) {
                    plan.todo.push((song.artist.clone(), song.title.clone()));
                }
            }
            if cached.is_some_and(|entry| !entry.genres.is_empty()) {
                plan.with_genres += 1;
                continue;
            }
            // An artist is requested separately only after an unanswered
            // song lookup. An existing artist result can always supply tags.
            let ask_lead = ask_artists && !needs_song;
            if ask_lead || store.has_artists() {
                let lead = lead_artist(&song.artist);
                let artist = store.artist(lead);
                if artist.is_some_and(|entry| !entry.genres.is_empty()) {
                    plan.with_genres += 1;
                }
                if ask_lead
                    && !lead.is_empty()
                    && plan.needs(artist, now)
                    && leads.insert(lookup_key(
                        lead,
                        Cow::Borrowed(song.artist_key.get(..lead.len()).unwrap_or("")),
                    ))
                {
                    plan.artists.push(lead.to_owned());
                }
            }
        }
        plan
    }
}

struct CheckedLibrary {
    songs: SongRevision,
    store: u64,
    valid_through: Option<i64>,
}

impl CheckedLibrary {
    fn current(&self, s: &Session, store: &GenreStore, now: i64) -> bool {
        self.store == store.revision()
            && self.valid_through.is_none_or(|limit| now <= limit)
            && self.songs == s.song_revision()
    }
}

// Independent reference passes for the combined lookup tests.
/// The songs to ask Last.fm about: shown, with an artist, without a real genre tag of their own, and not asked (or
/// asked, found nothing, and due again). Each artist and title once.
#[cfg(test)]
fn todo(s: &Session, store: &GenreStore, now_ms: i64) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let songs = s.models.visible_songs(&s.state);
    let mut tags = TagCache::default();
    for song in songs.iter() {
        if song.artist.trim().is_empty()
            || !tags.own(song).is_empty()
            || !due(store.song(&song.artist, &song.title), now_ms)
        {
            continue;
        }
        let key = (
            song.artist.trim().to_lowercase(),
            song.title.trim().to_lowercase(),
        );
        if seen.insert(key) {
            out.push((song.artist.to_string(), song.title.to_string()));
        }
    }
    out
}

/// Lead artists to ask about on their own: their songs were asked and Last.fm had nothing, but the artist was never
/// answered (that ask failed, or String closed first) or is due again. Each once.
#[cfg(test)]
fn artists_todo(s: &Session, store: &GenreStore, now_ms: i64) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let songs = s.models.visible_songs(&s.state);
    let mut tags = TagCache::default();
    for song in songs.iter() {
        let asked_nothing = store
            .song(&song.artist, &song.title)
            .is_some_and(|e| e.genres.is_empty() && !due(Some(e), now_ms));
        if !asked_nothing || !tags.own(song).is_empty() {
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
            todo.into_iter()
                .map(|(a, t)| (a.into(), t.into()))
                .collect(),
            artists,
            known_artists,
            pace,
            ctx,
        )
    }

    pub fn start_multi(
        lfm_base: String,
        sources: OnlineSources,
        todo: Vec<SongRequest>,
        artists: Vec<String>,
        known_artists: HashSet<String>,
        pace: Duration,
        ctx: Option<egui::Context>,
    ) -> Self {
        Self::start_at(
            lfm_base,
            None,
            None,
            sources,
            todo,
            artists,
            known_artists,
            pace,
            ctx,
        )
    }

    /// `curated_base`: other addresses in place of MusicBrainz's (tests).
    #[allow(clippy::too_many_arguments)]
    fn start_at(
        lfm_base: String,
        curated_base: Option<String>,
        discogs_base: Option<String>,
        sources: OnlineSources,
        todo: Vec<SongRequest>,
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
                let discogs = (!sources.discogs_token.is_empty()).then(|| match discogs_base {
                    Some(base) => Discogs::with_base(&base, &sources.discogs_token),
                    None => Discogs::new(&sources.discogs_token),
                });
                let mb = sources.curated.then(|| match &curated_base {
                    Some(b) => MusicBrainz::with_base(b),
                    None => MusicBrainz::new(),
                });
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
                // Stop asking a blocked service for this pass. A healthy
                // provider can still find tags, but a partial answer must
                // never become a 30-day miss.
                let lfm_issue = Cell::new(None);
                let mut discogs_issue = None;
                let total = todo.len() + artists.len();
                let artist_lfm = |lead: &str, asked: &mut HashSet<String>| -> bool {
                    if lfm_issue.get().is_some() {
                        return true;
                    }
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
                        Some(issue) => {
                            lfm_issue.set(Some(lastfm_issue(issue)));
                            true
                        }
                    }
                };
                // Songs MusicBrainz couldn't be asked about, in all and in a row.
                let (mut unanswered, mut in_a_row) = (0, 0);
                for (i, (name, title)) in todo.iter().enumerate() {
                    if halt.load(Ordering::Relaxed) {
                        return;
                    }
                    let mut resolved: Vec<String> = Vec::new();
                    let mut ids = CatalogIds::default();
                    // Set when MusicBrainz couldn't be reached, so "nothing found" can't be trusted.
                    let mut curated_failed = false;

                    // 1. Discogs (optional free token — richest human sub-style accuracy).
                    if let Some(dc) = &discogs
                        && discogs_issue.is_none()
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
                                discogs_issue = Some(GenreStatus::BadDiscogsToken);
                            }
                            DiscogsLookup::Busy | DiscogsLookup::Failed(_) => {
                                discogs_issue = Some(GenreStatus::Offline);
                            }
                            DiscogsLookup::NotFound => {}
                        }
                    }

                    // 2. MusicBrainz (keyless curated genres + recording IDs for Discover New).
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
                                    match art_ans {
                                        MbLookup::Found(g) => resolved = from_curated(&g, name),
                                        MbLookup::Busy | MbLookup::Failed(_) => curated_failed = true,
                                        MbLookup::NotFound => {}
                                    }
                                }
                            }
                            MbLookup::Busy | MbLookup::Failed(_) => curated_failed = true,
                            MbLookup::NotFound => {}
                        }
                    }

                    if ids.mb_recording.is_some()
                        || ids.mb_artist.is_some()
                    {
                        let _ = send(Found::Ids(name.to_string(), title.to_string(), ids));
                    }

                    // 3. Last.fm (if enabled and earlier sources didn't resolve a song genre). "Nothing found" is
                    // only kept when every source could be asked.
                    let mut answered = true;
                    if !resolved.is_empty() {
                        send(Found::Song(
                            name.to_string(),
                            title.to_string(),
                            entry(resolved),
                        ));
                    } else if let Some(lfm) = lastfm.as_ref().filter(|_| lfm_issue.get().is_none())
                    {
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
                                answered = !(none && curated_failed);
                                if !none || (answered && discogs_issue.is_none()) {
                                    send(Found::Song(
                                        name.to_string(),
                                        title.to_string(),
                                        entry(genres),
                                    ));
                                }
                                none
                            }
                            Some(Lookup::NotFound) => {
                                answered = !curated_failed;
                                if answered && discogs_issue.is_none() {
                                    send(Found::Song(
                                        name.to_string(),
                                        title.to_string(),
                                        entry(Vec::new()),
                                    ));
                                }
                                true
                            }
                            Some(issue) => {
                                lfm_issue.set(Some(lastfm_issue(issue)));
                                answered = !curated_failed;
                                false
                            }
                        };
                        if ask_artist && !artist_lfm(lead_artist(name), &mut asked) {
                            return;
                        }
                    } else if curated_failed {
                        answered = false;
                    } else if lfm_issue.get().is_none() && discogs_issue.is_none() {
                        send(Found::Song(
                            name.to_string(),
                            title.to_string(),
                            entry(Vec::new()),
                        ));
                    }

                    if mb.is_none()
                        && (discogs.is_none() || discogs_issue.is_some())
                        && (lastfm.is_none() || lfm_issue.get().is_some())
                    {
                        break;
                    }
                    // One song a service can't answer is left for the next pass; several in a row mean it can't be
                    // reached, so the rest wait too.
                    if answered {
                        in_a_row = 0;
                    } else {
                        unanswered += 1;
                        in_a_row += 1;
                        if in_a_row == GIVE_UP_AFTER {
                            send(Found::Finished { failed: unanswered });
                            return;
                        }
                    }

                    if !send(Found::Progress { done: i + 1, total }) {
                        return;
                    }
                }
                for (i, lead) in artists.iter().enumerate() {
                    if lfm_issue.get().is_some() {
                        break;
                    }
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
                let issues = [lfm_issue.get(), discogs_issue];
                send(
                    if unanswered > 0 || issues.contains(&Some(GenreStatus::Offline)) {
                        Found::Finished {
                            failed: unanswered.max(1),
                        }
                    } else if discogs_issue.is_some() {
                        Found::BadDiscogsToken
                    } else {
                        match lfm_issue.get() {
                            Some(GenreStatus::LastFmPro) => Found::LastFmPro,
                            Some(GenreStatus::BadKey) => Found::BadKey,
                            _ => Found::Finished { failed: 0 },
                        }
                    },
                );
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
    LastFmPro,
    BadDiscogsToken,
    /// Some lookups couldn't reach online genre services; tried again later.
    Offline,
}

struct GenreInputs {
    songs: SongRevision,
    order: u64,
    last: GenreSource,
    online_songs: u64,
    artists: u64,
    audio: Option<u64>,
}

impl GenreInputs {
    fn matches(
        &self,
        session: &Session,
        store: &GenreStore,
        audio: Option<&AudioBrainStore>,
    ) -> bool {
        self.order == session.models.song_order_revision
            && self.songs == session.song_revision()
            && (self.last < GenreSource::Song || self.online_songs == store.song_genres_revision())
            && (self.last < GenreSource::Audio
                || self.audio == audio.map(AudioBrainStore::genres_revision))
            && (self.last < GenreSource::Artist || self.artists == store.artist_genres_revision())
    }
}

/// The genres String knows, and the lookups that add to them.
pub struct Genres {
    root: PathBuf,
    base: String,
    pub store: GenreStore,
    worker: Option<GenreLookup>,
    config: Option<OnlineSources>,
    built_for: Option<u64>,
    checked: Option<CheckedLibrary>,
    retry_at: Option<Instant>,
    status: GenreStatus,
    dirty: bool,
    saved_at: Instant,
    saving: Option<thread::JoinHandle<std::io::Result<()>>>,
    save_soon: bool,
    index: Option<(GenreInputs, Arc<GenreIndex>)>,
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
            checked: None,
            retry_at: None,
            status: GenreStatus::Off,
            dirty: false,
            saved_at: Instant::now(),
            saving: None,
            save_soon: false,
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
        if let Some((k, index)) = &self.index
            && k.matches(s, &self.store, audio)
        {
            return index.clone();
        }
        let (index, last) = GenreIndex::with_sources(s, &self.store, audio);
        let key = GenreInputs {
            songs: s.song_revision(),
            order: s.models.song_order_revision,
            last,
            online_songs: self.store.song_genres_revision(),
            artists: self.store.artist_genres_revision(),
            audio: audio.map(AudioBrainStore::genres_revision),
        };
        let index = Arc::new(index);
        self.index = Some((key, index.clone()));
        index
    }

    /// Once a frame: follow Settings, take in what the lookups found, start a pass when there is something to ask.
    pub fn tick(&mut self, s: &Session) {
        let settings = s.field("set");
        let curated = settings["onlineGenres"].as_bool().unwrap_or(false);
        let discogs_token = settings["discogsToken"].as_str().unwrap_or("").trim();
        let lfm_on = settings["lfmGenres"].as_bool().unwrap_or(false);
        let lfm_key = settings["lfmKey"].as_str().unwrap_or("").trim();
        let changed = self.config.as_ref().is_none_or(|c| {
            c.curated != curated
                || c.discogs_token != discogs_token
                || c.lfm_on != lfm_on
                || c.lfm_key != lfm_key
        });
        if changed {
            self.dirty |= self.store.configure_sources(
                curated,
                !discogs_token.is_empty(),
                lfm_on && !lfm_key.is_empty(),
            );
            self.config = Some(OnlineSources {
                curated,
                discogs_token: discogs_token.to_owned(),
                lfm_on,
                lfm_key: lfm_key.to_owned(),
            });
            self.worker = None;
            self.built_for = None;
            self.checked = None;
            self.retry_at = None;
            self.status = GenreStatus::Off;
        }
        if !self.config.as_ref().is_some_and(OnlineSources::any) {
            self.worker = None;
            self.status = GenreStatus::Off;
            self.save(changed);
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
                    Found::LastFmPro => {
                        self.status = GenreStatus::LastFmPro;
                        ended = true;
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
                        if failed > 0 {
                            self.retry_at = Some(Instant::now() + RETRY_AFTER);
                            self.status = GenreStatus::Offline;
                        } else {
                            // Recount and remember the first retry deadline, even
                            // when the library didn't change during the scan.
                            self.built_for = None;
                            self.checked = None;
                        }
                        ended = true;
                    }
                }
            }
        }
        if ended {
            self.worker = None;
            if let Some(checked) = &mut self.checked {
                checked.store = self.store.revision();
            }
            self.save(true);
        }
        let due_again = self.retry_at.is_some_and(|t| Instant::now() >= t);
        if self.worker.is_none()
            && (self.built_for != Some(s.generation)
                || due_again
                || self
                    .checked
                    .as_ref()
                    .and_then(|c| c.valid_through)
                    .is_some_and(|until| now_ms() > until))
        {
            self.built_for = Some(s.generation);
            let now = now_ms();
            if due_again
                || !self
                    .checked
                    .as_ref()
                    .is_some_and(|c| c.current(s, &self.store, now))
            {
                self.retry_at = None;
                self.check_library(s, now);
            }
        }
        self.save(false);
    }

    fn check_library(&mut self, s: &Session, now: i64) {
        let Some(sources) = self.config.as_ref() else {
            return;
        };
        let plan = LookupPlan::collect(
            s,
            &self.store,
            now,
            sources.lfm_on && !sources.lfm_key.is_empty(),
        );
        // Remember the library at the start of the pass as well. After a
        // refusal, only retry on a real catalog, source or deadline change.
        self.checked = Some(CheckedLibrary {
            songs: s.song_revision(),
            store: self.store.revision(),
            valid_through: plan.valid_through,
        });
        if plan.todo.is_empty() && plan.artists.is_empty() {
            self.status = GenreStatus::Done {
                total: plan.with_genres,
            };
            return;
        }
        let known = plan
            .todo
            .iter()
            .map(|(artist, _)| lead_artist(artist))
            .filter(|lead| !due(self.store.artist(lead), now))
            .map(str::to_lowercase)
            .collect();
        self.status = GenreStatus::Looking {
            done: 0,
            total: plan.todo.len() + plan.artists.len(),
        };
        self.worker = Some(GenreLookup::start_multi(
            self.base.clone(),
            sources.clone(),
            plan.todo,
            plan.artists,
            known,
            self.pace,
            self.ctx.clone(),
        ));
    }
    #[cfg(test)]
    fn with_genres(&self, s: &Session) -> usize {
        let songs = s.models.visible_songs(&s.state);
        let mut tags = TagCache::default();
        songs
            .iter()
            .filter(|song| {
                !tags.own(song).is_empty()
                    || !crate::genres::fallback_genres(song, &self.store, None).is_empty()
            })
            .count()
    }

    /// Only one background save may write the genre file at a time.
    /// The foreground owns all mutable state, including edits arriving after a save has started.
    fn save(&mut self, now: bool) {
        self.save_soon |= now && self.dirty;
        if self.saving.as_ref().is_some_and(|save| !save.is_finished()) {
            if self.save_soon
                && let Some(ctx) = &self.ctx
            {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
            return;
        }
        self.finish_save();
        if !self.dirty || !(self.save_soon || self.saved_at.elapsed() >= SAVE_EVERY) {
            return;
        }
        self.save_soon = false;
        self.saved_at = Instant::now();
        let (store, root) = (self.store.clone(), self.root.clone());
        match thread::Builder::new()
            .name("string-genre-save".into())
            .spawn(move || store.save(&root))
        {
            Ok(save) => {
                self.saving = Some(save);
                self.dirty = false;
            }
            Err(e) => eprintln!("genres: couldn't start saving: {e}"),
        }
    }

    /// Only wait on close. While running, a failed write stays dirty for
    /// the next checkpoint, even if no more results arrive.
    fn finish_save(&mut self) {
        let Some(save) = self.saving.take() else {
            return;
        };
        if let Err(e) = save
            .join()
            .unwrap_or_else(|_| Err(std::io::Error::other("save stopped unexpectedly")))
        {
            eprintln!("genres: {e}");
            self.dirty = true;
        }
    }
}

impl Drop for Genres {
    fn drop(&mut self) {
        // An older save must not overwrite a new one or share its temp file.
        self.finish_save();
        if self.dirty
            && let Err(e) = self.store.save(&self.root)
        {
            eprintln!("genres: {e}");
        }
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
                let status = if body == PRO {
                    "403 Forbidden"
                } else {
                    "200 OK"
                };
                let _ = reader.get_mut().write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            }
        });
        (base, seen)
    }
    const PRO: &str = r#"{"error":33,"message":"Pro Required"}"#;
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
    #[test]
    fn genre_rows_follow_catalog_order_and_visibility_but_ignore_playlist_and_like_edits() {
        let dir = tempfile::tempdir().unwrap();
        let mut g = Genres::new(dir.path(), None);
        let mut s = session(&[
            ("a", "Band", "Jazz"),
            ("b", "Band", "Jazz"),
            ("c", "Band", "Jazz"),
            ("d", "Band", "Jazz"),
            ("e", "Band", "Jazz"),
            ("f", "Band", "Jazz"),
        ]);
        let initial = g.index(&s);
        assert_eq!(initial.genres[0].1.len(), 6);
        s.toggle_like(&["a"]);
        assert!(Arc::ptr_eq(&initial, &g.index(&s)));
        s.set_field("playlists", json!([{"id":"new","name":"Old","items":[]}]));
        s.models.refresh_playlists(&s.state);
        s.playlist_rename("new", "New");
        s.models.sort_albums(&s.state);
        assert!(Arc::ptr_eq(&initial, &g.index(&s)));
        s.set_field("sort", json!({"key":"title","dir":-1}));
        s.models.sort_songs(&s.state);
        let descending = g.index(&s);
        assert!(
            descending.genres[0]
                .1
                .iter()
                .eq(initial.genres[0].1.iter().rev())
        );
        s.state
            .fields
            .object("hidden")
            .insert("b".into(), true.into());
        let reduced = g.index(&s);
        assert_eq!(reduced.genres[0].1.len(), 5);
        assert!(reduced.genres[0].1.iter().all(|x| x.as_str() != "b"));
        s.state.fields["hidden"]["a"] = true.into();
        assert!(g.index(&s).genres.is_empty());
        s.state.fields.remove("hidden");
        s.rebuild();
        let all = g.index(&s);
        assert_eq!(all.genres[0].1.len(), 6);
        let mut audio = AudioBrainStore::default();
        let local = g.index_with_audio(&s, Some(&audio));
        // Every visible song has a genre of its own. Neither the online
        // lookup nor an audio profile can override it.
        assert!(Arc::ptr_eq(&all, &local));
        audio.insert(
            "a".into(),
            string_extras::audio_brain::AudioProfile {
                size: 7,
                mtime: 1,
                genres: vec![],
                styles: vec![],
                embedding: vec![2],
            },
        );
        let scanned = g.index_with_audio(&s, Some(&audio));
        assert!(Arc::ptr_eq(&local, &scanned));
        g.store.set_song("Band", "a", entry(vec!["Rock".into()]));
        assert!(Arc::ptr_eq(&scanned, &g.index_with_audio(&s, Some(&audio))));
        assert_eq!(
            scanned.genres,
            GenreIndex::build_with_audio(&s, &g.store, Some(&audio)).genres
        );
    }

    #[test]
    fn genre_buttons_follow_every_effective_source_in_both_directions() {
        let dir = tempfile::tempdir().unwrap();
        let mut g = Genres::new(dir.path(), None);
        let mut audio = AudioBrainStore::default();
        let titles = ["a", "b", "c", "d", "e", "f"];
        let s = session(&titles.map(|name| (name, "Band", "")));
        let profile = |genre: &str, sample| string_extras::audio_brain::AudioProfile {
            size: 7,
            mtime: 1,
            genres: if genre.is_empty() {
                vec![]
            } else {
                vec![genre.into()]
            },
            styles: vec![],
            embedding: vec![sample],
        };
        let check = |g: &mut Genres, audio: &AudioBrainStore| {
            let current = g.index_with_audio(&s, Some(audio));
            let expected = GenreIndex::build_with_audio(&s, &g.store, Some(audio));
            assert_eq!(current.genres, expected.genres);
            current
        };
        let empty = check(&mut g, &audio);
        assert!(empty.genres.is_empty());
        g.store.set_catalog_ids(
            "Band",
            "a",
            CatalogIds {
                mb_artist: Some("catalog-id".into()),
                ..Default::default()
            },
        );
        g.store.set_song("Band", "b", entry(vec![]));
        audio.insert("a".into(), profile("", 1));
        assert!(Arc::ptr_eq(&empty, &check(&mut g, &audio)));

        g.store.set_artist("Band", entry(vec!["Soul".into()]));
        let artist = check(&mut g, &audio);
        assert_eq!(artist.genres[0].0, "Soul");
        for title in titles {
            audio.insert(title.into(), profile("Jazz", 1));
            check(&mut g, &audio);
        }
        let local = check(&mut g, &audio);
        assert_eq!(local.genres[0].0, "Jazz");
        audio.insert("b".into(), profile("Jazz", 4));
        g.store.set_artist("Band", entry(vec!["Folk".into()]));
        assert!(Arc::ptr_eq(&local, &check(&mut g, &audio)));
        assert_eq!(g.index(&s).genres[0].0, "Folk");
        assert_eq!(check(&mut g, &audio).genres[0].0, "Jazz");

        for title in titles {
            g.store.set_song("Band", title, entry(vec!["Metal".into()]));
            check(&mut g, &audio);
        }
        let online = check(&mut g, &audio);
        assert_eq!(online.genres[0].0, "Metal");
        for title in titles {
            audio.insert(title.into(), profile("Rock", 3));
        }
        assert!(Arc::ptr_eq(&online, &check(&mut g, &audio)));
        for title in titles {
            g.store.set_song("Band", title, entry(vec![]));
            check(&mut g, &audio);
        }
        assert_eq!(check(&mut g, &audio).genres[0].0, "Rock");
        for title in titles {
            audio.insert(title.into(), profile("", 1));
        }
        assert_eq!(check(&mut g, &audio).genres[0].0, "Folk");
        g.store.set_artist("Band", entry(vec![]));
        assert!(check(&mut g, &audio).genres.is_empty());
    }

    #[test]
    fn combined_plan_matches_the_independent_song_artist_and_display_passes() {
        let dir = tempfile::tempdir().unwrap();
        let mut g = Genres::new(dir.path(), None);
        let mut library = Library::default();
        let started = 1_710_000_000_000i64;
        for i in 0..800 {
            let artist = [
                "",
                "Trio",
                "  TRiO ",
                "Ärtist, Band",
                "J&J",
                "楽団",
                "DJ feat. A",
            ][i % 7];
            let title = format!("Tune {}", i % 47);
            let genre = ["", "R&B", "Unknown", "Ambient / Techno", "", ""][i % 6];
            library.tracks.push(
                serde_json::from_value(json!({
                    "path":format!("track{i}.mp3"), "artist":artist, "title":title, "genre":genre
                }))
                .unwrap(),
            );
            if i % 5 != 0 {
                let none = i % 3 != 0;
                g.store.set_song(
                    artist,
                    &title,
                    Entry {
                        at: started + i as i64,
                        none,
                        genres: if none { vec![] } else { vec!["jazz".into()] },
                    },
                );
            }
        }
        for (i, artist) in ["Trio", "Ärtist", "楽団", "DJ"].into_iter().enumerate() {
            g.store.set_artist(
                artist,
                Entry {
                    at: started + i as i64,
                    none: i % 2 == 0,
                    genres: if i % 2 == 0 {
                        vec![]
                    } else {
                        vec!["soul".into()]
                    },
                },
            );
        }
        let mut s = Session::new(Default::default(), Default::default(), library);
        s.set_field("hidden", json!({"track4.mp3":true, "track8.mp3":1}));
        for now in [
            started,
            started + 2_592_000_000,
            started + 2_592_000_500,
            started + 2_592_000_999,
        ] {
            for ask in [false, true] {
                let plan = LookupPlan::collect(&s, &g.store, now, ask);
                assert_eq!(
                    plan.todo
                        .iter()
                        .map(|(a, t)| (a.to_string(), t.to_string()))
                        .collect::<Vec<_>>(),
                    todo(&s, &g.store, now)
                );
                let expected = if ask {
                    artists_todo(&s, &g.store, now)
                } else {
                    Vec::new()
                };
                assert_eq!(plan.artists, expected);
                assert_eq!(plan.with_genres, g.with_genres(&s));
            }
        }
    }

    #[test]
    fn no_work_is_reusable_until_the_first_retry_or_a_real_change() {
        let mut s = session(&[("one.mp3", "Band", ""), ("two.mp3", "Band", "")]);
        let mut store = GenreStore::default();
        let missed = |at| Entry {
            at,
            none: true,
            genres: vec![],
        };
        store.set_song("Band", "one.mp3", missed(42));
        store.set_song("Band", "two.mp3", missed(55));
        store.set_artist("Band", missed(27));
        let plan = LookupPlan::collect(&s, &store, 100, true);
        assert!(plan.todo.is_empty() && plan.artists.is_empty());
        let checked = CheckedLibrary {
            songs: s.song_revision(),
            store: store.revision(),
            valid_through: plan.valid_through,
        };
        s.toggle_like(&["one.mp3"]);
        let limit = 27 + 2_592_000_000i64;
        assert!(checked.current(&s, &store, limit));
        assert!(!checked.current(&s, &store, limit + 1));
        assert_eq!(
            LookupPlan::collect(&s, &store, limit + 1, true).artists,
            ["Band"]
        );
        assert!(
            LookupPlan::collect(&s, &store, limit + 1, false)
                .artists
                .is_empty()
        );
        let original = s.state.fields.clone();
        s.set_field("hidden", json!({"one.mp3":true}));
        assert!(!checked.current(&s, &store, 101));
        s.state.fields.remove("hidden");
        assert!(!checked.current(&s, &store, 101));
        s.state.fields = original;
        assert!(checked.current(&s, &store, 101));
        store.set_song("Band", "two.mp3", entry(vec!["Jazz".into()]));
        assert!(!checked.current(&s, &store, 101));
    }

    fn drain(lookup: &mut GenreLookup) -> Vec<Found> {
        let end = Instant::now() + Duration::from_secs(10);
        let mut all = Vec::new();
        loop {
            let got = lookup.poll();
            let finished = got.iter().any(|f| {
                matches!(
                    f,
                    Found::Finished { .. }
                        | Found::BadKey
                        | Found::LastFmPro
                        | Found::BadDiscogsToken
                )
            });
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
        g.finish_save();
        assert!(g.dirty, "still to be saved");
        std::fs::create_dir(&g.root).unwrap();
        g.saved_at = Instant::now() - SAVE_EVERY;
        g.save(false);
        g.finish_save();
        assert!(!g.dirty);
        assert_eq!(
            GenreStore::load(&g.root).song("A", "B").unwrap().genres,
            ["rock"]
        );
    }

    #[test]
    fn closing_during_a_checkpoint_saves_the_latest_edits() {
        let dir = tempfile::tempdir().unwrap();
        let mut g = Genres::new(dir.path(), None);
        g.store.set_song("A", "First", entry(vec!["rock".into()]));
        g.dirty = true;
        g.save(true);
        assert!(g.saving.is_some());
        g.store.set_song("A", "First", entry(vec!["funk".into()]));
        g.store
            .set_song("A", "Second", entry(vec!["ambient".into()]));
        g.dirty = true;
        drop(g);
        let disk = GenreStore::load(dir.path());
        assert_eq!(disk.song("A", "First").unwrap().genres, ["funk"]);
        assert_eq!(disk.song("A", "Second").unwrap().genres, ["ambient"]);
    }

    #[test]
    fn a_finished_pass_queues_changes_behind_the_active_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let mut g = Genres::new(dir.path(), None);
        let (resume, wait) = mpsc::channel();
        let original = g.store.clone();
        let root = g.root.clone();
        g.saving = Some(thread::spawn(move || {
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
            original.save(&root)
        }));
        g.store.set_song("A", "After", entry(vec!["pop".into()]));
        g.dirty = true;
        g.save(true);
        assert!(g.dirty && g.save_soon);
        resume.send(()).unwrap();
        g.finish_save();
        g.save(false);
        assert!(g.saving.is_some() && !g.dirty);
        g.finish_save();
        assert_eq!(
            GenreStore::load(dir.path())
                .song("A", "After")
                .unwrap()
                .genres,
            ["pop"]
        );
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
    fn unreachable_curated_sources_are_not_stored_as_no_genres() {
        // MusicBrainz fails, and Last.fm is off
        let (broken, _) = fake(|_| "not json");
        let found = curated(broken, None, &["one", "two", "three", "four", "five"]);
        assert!(!found.iter().any(|f| matches!(f, Found::Song(..))), "{found:?}");
        // It gives up after a few instead of asking about every song.
        assert!(found.iter().any(|f| matches!(f, Found::Finished { failed: GIVE_UP_AFTER })), "{found:?}");
        assert!(!found.iter().any(|f| matches!(f, Found::Progress { done: 3.., .. })), "{found:?}");
    }

    /// A pass over `titles` with MusicBrainz at this address, and Last.fm at `lfm` when given.
    fn curated(mb: String, lfm: Option<String>, titles: &[&str]) -> Vec<Found> {
        let sources = OnlineSources {
            curated: true,
            discogs_token: String::new(),
            lfm_on: lfm.is_some(),
            lfm_key: if lfm.is_some() { "key".into() } else { String::new() },
        };
        let todo = titles
            .iter()
            .map(|t| ("Band".into(), (*t).into()))
            .collect();
        let known = HashSet::from(["band".to_string()]);
        let lfm = lfm.unwrap_or_default();
        drain(&mut GenreLookup::start_at(
            lfm,
            Some(mb),
            None,
            sources,
            todo,
            Vec::new(),
            known,
            Duration::ZERO,
            None,
        ))
    }

    #[test]
    fn one_song_without_an_answer_does_not_hold_up_the_rest() {
        // MusicBrainz cannot read one response but answers the rest.
        let (mb, _) = fake(|line| if line.contains("odd") { "not json" } else { r#"{"recordings":[]}"# });
        let found = curated(mb, None, &["odd", "two", "three"]);
        let stored: Vec<&str> = found
            .iter()
            .filter_map(|f| match f {
                Found::Song(_, title, _) => Some(title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(stored, ["two", "three"], "a real \"none\" is kept, a failed ask isn't: {found:?}");
        assert!(found.iter().any(|f| matches!(f, Found::Finished { failed: 1 })), "{found:?}");
    }

    #[test]
    fn last_fm_still_answers_when_the_curated_services_cannot() {
        let (broken, _) = fake(|_| "not json");
        let titles = ["one", "two", "three", "four"];
        let (lfm, _) = fake(|_| ROCK);
        let found = curated(broken.clone(), Some(lfm), &titles);
        let stored = found.iter().filter(|f| matches!(f, Found::Song(_, _, e) if !e.none)).count();
        assert_eq!(stored, titles.len(), "{found:?}");
        assert!(found.iter().any(|f| matches!(f, Found::Finished { failed: 0 })), "{found:?}");
        // Last.fm not knowing the song says nothing about the services that couldn't be asked.
        let (lfm, _) = fake(|_| NOT_FOUND);
        let found = curated(broken, Some(lfm), &titles);
        assert!(!found.iter().any(|f| matches!(f, Found::Song(..))), "{found:?}");
    }

    #[test]
    fn restricted_fallback_does_not_block_discogs() {
        let (lfm, last) = fake(|_| PRO);
        let (discogs, seen) = fake(|line| {
            if line.contains("track=last") {
                r#"{"results":[{"style":["Rock"]}]}"#
            } else {
                r#"{"results":[]}"#
            }
        });
        let todo = ["first", "two", "three", "four", "last"]
            .map(|t| ("Band".into(), t.into()))
            .to_vec();
        let found = drain(&mut GenreLookup::start_at(
            lfm,
            None,
            Some(discogs),
            OnlineSources {
                curated: false,
                discogs_token: "local".into(),
                lfm_on: true,
                lfm_key: "local".into(),
            },
            todo,
            vec![],
            Default::default(),
            Duration::ZERO,
            None,
        ));
        assert_eq!(last.lock().unwrap().len(), 1);
        assert_eq!(seen.lock().unwrap().len(), 5, "{found:?}");
        assert!(
            found
                .iter()
                .any(|f| matches!(f, Found::Song(_, t, e) if t=="last" && !e.none))
        );
        assert!(
            !found
                .iter()
                .any(|f| matches!(f, Found::Song(_, _, e) if e.none))
        );
    }

    #[test]
    fn unavailable_discogs_never_hides_an_answer_or_caches_an_error() {
        let (dc, requests) = fake(|_| r#"{"message":"invalid response"}"#);
        let (lfm, last) = fake(|line| {
            if line.contains("track=last") {
                ROCK
            } else {
                NOT_FOUND
            }
        });
        let found = drain(&mut GenreLookup::start_at(
            lfm,
            None,
            Some(dc),
            OnlineSources {
                curated: false,
                discogs_token: "local".into(),
                lfm_on: true,
                lfm_key: "local".into(),
            },
            ["one", "two", "three", "four", "last"]
                .map(|t| ("Band".into(), t.into()))
                .to_vec(),
            vec![],
            Default::default(),
            Duration::ZERO,
            None,
        ));
        assert!(
            found
                .iter()
                .any(|f| matches!(f, Found::Song(_, t, e) if t=="last" && !e.none)),
            "{found:?}"
        );
        assert!(
            !found
                .iter()
                .any(|f| matches!(f, Found::Song(_, _, e) if e.none)),
            "{found:?}"
        );
        assert_eq!(requests.lock().unwrap().len(), 1);
        assert_eq!(last.lock().unwrap().len(), 6);
        assert!(matches!(found.last(),Some(Found::Finished { failed }) if *failed > 0));
    }

    #[test]
    fn pro_does_not_retry_on_a_like_but_recovers_on_key_change() {
        let (base, seen) = fake(|line| {
            if line.contains("api_key=working") {
                ROCK
            } else {
                PRO
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(&[("one.mp3", "Band", "")]);
        s.set_setting("lfmGenres", true.into());
        s.set_setting("lfmKey", "restricted".into());
        let mut g = Genres::new(dir.path(), Some(base));
        g.pace = Duration::ZERO;
        let wait = |g: &mut Genres, s: &Session| {
            g.tick(s);
            let start = Instant::now();
            while g.worker.is_some() {
                assert!(start.elapsed() < Duration::from_secs(5));
                thread::sleep(Duration::from_millis(5));
                g.tick(s);
            }
        };
        wait(&mut g, &s);
        assert_eq!(g.status(), GenreStatus::LastFmPro);
        s.generation += 1;
        wait(&mut g, &s);
        assert_eq!(seen.lock().unwrap().len(), 1);
        s.set_setting("lfmKey", "working".into());
        wait(&mut g, &s);
        assert_eq!(g.status(), GenreStatus::Done { total: 1 });
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn enabled_source_retries_only_prior_misses() {
        let (base, seen) = fake(|_| ROCK);
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(&[("one.mp3", "Artist", ""), ("two.mp3", "Other", "")]);
        let mut saved = GenreStore::default();
        saved.configure_sources(true, false, false);
        saved.set_song("Artist", "one.mp3", entry(vec![]));
        saved.set_song("Other", "two.mp3", entry(vec!["jazz".into()]));
        saved.save(dir.path()).unwrap();
        let mut g = Genres::new(dir.path(), Some(base));
        g.pace = Duration::ZERO;
        s.set_setting("lfmGenres", true.into());
        s.set_setting("lfmKey", "local".into());
        g.tick(&s);
        let start = Instant::now();
        while g.worker.is_some() {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(5));
            g.tick(&s);
        }
        assert_eq!(g.store.song("Artist", "one.mp3").unwrap().genres, ["rock"]);
        assert_eq!(g.store.song("Other", "two.mp3").unwrap().genres, ["jazz"]);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn completed_misses_expire_without_a_library_edit() {
        let (base, seen) = fake(|_| NOT_FOUND);
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(&[("one.mp3", "Band", "")]);
        s.set_setting("lfmGenres", true.into());
        s.set_setting("lfmKey", "local".into());
        let mut g = Genres::new(dir.path(), Some(base));
        g.pace = Duration::ZERO;
        g.tick(&s);
        let start = Instant::now();
        while g.worker.is_some() {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(5));
            g.tick(&s);
        }
        assert_eq!(seen.lock().unwrap().len(), 2);
        assert!(g.checked.as_ref().unwrap().valid_through.is_some());
        let mut expired = entry(vec![]);
        expired.at = 0;
        g.store.set_song("Band", "one.mp3", expired);
        g.checked.as_mut().unwrap().valid_through = Some(0);
        g.tick(&s);
        assert!(g.worker.is_some());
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
        g.finish_save();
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
