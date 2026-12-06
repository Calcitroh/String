use crate::{
    Line, cache,
    lrclib::{Error, Lrclib},
    parse_lrc, trim,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};

/// The library ID and path, plus the effective metadata shown by the screen.
#[derive(Clone, Copy, Debug)]
pub struct Song<'a> {
    pub id: &'a str,
    pub path: &'a Path,
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub duration: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Lrc,
    File,
    Lrclib,
    None,
}

#[derive(Clone, Debug)]
pub struct LyricsResult {
    pub source: Source,
    pub text: String,
    pub synced: bool,
    pub lines: Vec<Line>,
    pub instrumental: bool,
    pub online: bool,
    pub busy: bool,
    pub retry: bool,
}
impl LyricsResult {
    fn new(source: Source, text: String, online: bool, instrumental: bool) -> Self {
        let parsed = parse_lrc(&text);
        Self {
            source,
            text,
            synced: parsed.synced,
            lines: parsed.lines,
            instrumental,
            online,
            busy: false,
            retry: false,
        }
    }
    fn needs_online(&self, asked: bool) -> bool {
        !self.online
            && !asked
            && !self.synced
            && matches!(self.source, Source::None | Source::Lrc | Source::File)
    }
}

#[derive(Deserialize, Serialize)]
struct Record {
    v: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sidecar_hash: Option<[u8; 32]>,
    source: Source,
    #[serde(default)]
    text: String,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    online: bool,
    #[serde(default)]
    asked: bool,
    at: Option<i64>,
}
struct Memo {
    result: LyricsResult,
    sidecar_hash: Option<[u8; 32]>,
    expires: Option<Instant>,
    online_allowed: bool,
    asked: bool,
}
type Slot = Arc<Mutex<Option<Memo>>>;
struct Session {
    songs: HashMap<String, Slot>,
    last_sweep: Instant,
}
const RETRY_DELAY: Duration = Duration::from_secs(60);
impl Session {
    fn slot(&mut self, id: &str) -> Slot {
        let now = Instant::now();
        if now.duration_since(self.last_sweep) >= RETRY_DELAY {
            self.songs.retain(|_, slot| {
                // Workers hold a clone while looking up a song. An unshared slot is idle.
                Arc::strong_count(slot) > 1
                    || slot
                        .lock()
                        .unwrap()
                        .as_ref()
                        .is_some_and(|memo| memo.expires.is_none_or(|end| now < end))
            });
            self.last_sweep = now;
        }
        self.songs.entry(id.into()).or_default().clone()
    }
}
/// Whether this lookup is offline, awaiting the view delay, or allowed to ask LRCLIB.
#[derive(Clone, Copy, PartialEq)]
pub enum Lookup {
    Offline,
    BeforeOnlineDelay,
    Online,
}

pub struct Lyrics {
    dir: PathBuf,
    service: Lrclib,
    session: Arc<Mutex<Session>>,
}

// The PC view and phone link open the same data folder independently. Share their per-song
// slots so that opening both during a slow online lookup still asks LRCLIB only once.
fn shared_session(dir: &Path, base: &str) -> Arc<Mutex<Session>> {
    type Sessions = HashMap<(PathBuf, String), Weak<Mutex<Session>>>;
    static SESSIONS: OnceLock<Mutex<Sessions>> = OnceLock::new();
    let mut sessions = SESSIONS.get_or_init(Mutex::default).lock().unwrap();
    sessions.retain(|_, session| session.strong_count() > 0);
    let slot = sessions
        .entry((dir.to_owned(), base.to_owned()))
        .or_default();
    if let Some(session) = slot.upgrade() {
        return session;
    }
    let session = Arc::new(Mutex::new(Session {
        songs: HashMap::new(),
        last_sweep: Instant::now(),
    }));
    *slot = Arc::downgrade(&session);
    session
}

impl Lyrics {
    pub fn new(data: impl AsRef<Path>) -> Self {
        Self::with_base_url(data, "https://lrclib.net")
    }
    pub fn with_base_url(data: impl AsRef<Path>, base: &str) -> Self {
        Self {
            dir: data.as_ref().join("lyrics"),
            service: Lrclib::new(base),
            session: shared_session(data.as_ref(), base),
        }
    }
    /// A translation String already made of `lines` into `lang` (Translate in Lyrics), from the translations folder
    /// alone: Ollama is never asked or started. With `model` set, that model's; otherwise the newest.
    pub fn translated<S: AsRef<str>>(
        &self,
        lines: &[S],
        lang: &str,
        model: &str,
    ) -> Option<Vec<Option<String>>> {
        crate::ollama::cached(&self.dir.with_file_name("translations"), lines, lang, model)
    }
    /// `force` bypasses both caches, as for an explicit retry. On ordinary calls, concurrent
    /// requests for a song share one lookup. Transient failures can be retried after a minute.
    pub fn get(&self, song: &Song<'_>, allow_online: bool, force: bool) -> LyricsResult {
        self.lookup(
            song,
            if allow_online {
                Lookup::Online
            } else {
                Lookup::Offline
            },
            force,
        )
    }
    /// Before the online delay elapses, unfinished local results leave both caches intact.
    pub fn lookup(&self, song: &Song<'_>, mode: Lookup, force: bool) -> LyricsResult {
        self.lookup_with_pending(song, mode, force).0
    }
    /// Also reports whether an allowed online lookup could still improve these local words.
    /// A phone filling its offline cache must leave such a song eligible when Lyrics opens.
    pub fn lookup_with_pending(
        &self,
        song: &Song<'_>,
        mode: Lookup,
        force: bool,
    ) -> (LyricsResult, bool) {
        let allow_online = mode == Lookup::Online;
        let slot = self.session.lock().unwrap().slot(song.id);
        let mut current = slot.lock().unwrap();
        // Lookups run off the UI thread when the view opens. Read the actual
        // words so a same-size edit on a coarse-clock filesystem is visible.
        let sidecar = read_sidecar(song.path);
        let sidecar_hash = sidecar
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .map(|s| Sha256::digest(s.as_bytes()).into());
        let unreadable = sidecar.is_err();
        if !force
            && let Some(m) = current.as_ref()
            && (unreadable || m.sidecar_hash == sidecar_hash)
            && m.expires.is_none_or(|d| Instant::now() < d)
            && !(allow_online && !m.online_allowed && m.result.needs_online(m.asked))
        {
            return (m.result.clone(), m.result.needs_online(m.asked));
        }
        let (mut result, asked) = self.find(song, mode, force, sidecar, sidecar_hash);
        let pending = result.needs_online(asked);
        if unreadable || (mode == Lookup::BeforeOnlineDelay && pending) {
            result.retry |= unreadable && pending && result.source == Source::None;
            return (result, pending);
        }
        let temporary = result.retry || result.busy || result.source == Source::None;
        *current = Some(Memo {
            result: result.clone(),
            sidecar_hash,
            online_allowed: allow_online,
            asked,
            expires: temporary.then(|| Instant::now() + RETRY_DELAY),
        });
        (result, pending)
    }
    /// Clear this session's memo for the song. Its shared disk cache stays available.
    pub fn forget(&self, id: &str) {
        let slot = self.session.lock().unwrap().songs.get(id).cloned();
        if let Some(slot) = slot {
            *slot.lock().unwrap() = None;
        }
    }

    fn find(
        &self,
        song: &Song<'_>,
        mode: Lookup,
        force: bool,
        sidecar: std::io::Result<Option<String>>,
        sidecar_hash: Option<[u8; 32]>,
    ) -> (LyricsResult, bool) {
        let allow_online = mode == Lookup::Online;
        const MONTH_MS: i64 = 30 * 86_400_000;
        let path = self.dir.join(format!(
            "{:x}-{}.json",
            cache::hash(song.id),
            song.duration.round() as i64
        ));
        if !force
            && let Some(c) = cache::read::<Record>(&path)
            && c.v == 1
            && (sidecar.is_err() || c.sidecar_hash == sidecar_hash)
        {
            let cached = LyricsResult::new(c.source, c.text, c.online, c.instrumental);
            let stale = c.source == Source::None
                && c.at
                    .is_some_and(|at| Utc::now().timestamp_millis().saturating_sub(at) > MONTH_MS);
            if !(stale || allow_online && cached.needs_online(c.asked)) {
                return (cached, c.asked);
            }
        }
        let unreadable = sidecar.is_err();
        let mut found = match sidecar.unwrap_or_default() {
            Some(text) => LyricsResult::new(Source::Lrc, text, false, false),
            None => embedded(song.path),
        };
        if mode == Lookup::BeforeOnlineDelay && !found.synced {
            return (found, false);
        }
        let mut asked = false;
        if allow_online && !found.synced {
            match self.service.lookup(song) {
                Ok(hit) => {
                    asked = true;
                    if let Some(hit) = hit
                        && (hit.text().is_some() || hit.instrumental == Some(true))
                    {
                        let text = hit.text().unwrap_or("");
                        found =
                            LyricsResult::new(Source::Lrclib, text.into(), true, text.is_empty());
                    } else if found.source == Source::None {
                        found.online = true;
                    }
                }
                Err(e) => {
                    found.retry = found.source != Source::None;
                    found.busy = !found.retry && matches!(e, Error::Busy);
                    return (found, false);
                }
            }
        }
        let record = Record {
            v: 1,
            sidecar_hash,
            source: found.source,
            text: found.text.clone(),
            online: found.online,
            instrumental: found.instrumental,
            asked,
            at: Some(Utc::now().timestamp_millis()),
        };
        if !unreadable {
            let _ = cache::write(&path, &record);
        }
        (found, asked)
    }
}

fn read_sidecar(path: &Path) -> std::io::Result<Option<String>> {
    let Some(parent) = path.parent() else {
        return Ok(None);
    };
    let text = match cache::try_read_text(&path.with_extension("lrc")) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && parent.is_dir() => return Ok(None),
        Err(e) => return Err(e),
    };
    let text = trim(&text);
    Ok((!text.is_empty()).then(|| text.to_owned()))
}

fn embedded(path: &Path) -> LyricsResult {
    if let Ok(tags) = string_core::tags::read(path)
        && let Some(text) = tags.lyrics
    {
        return LyricsResult::new(Source::File, text, false, false);
    }
    LyricsResult::new(Source::None, String::new(), false, false)
}
