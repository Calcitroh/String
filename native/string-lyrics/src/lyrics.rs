use crate::{
    Line, cache,
    lrclib::{Error as LrclibError, Lrclib},
    lyrics_ovh::{Error as OvhError, LyricsOvh},
    netease::{Error as NeteaseError, Netease},
    parse_lrc, trim,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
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

/// Which online lyric services the person has explicitly consented to ask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Providers {
    #[serde(default)]
    pub lrclib: bool,
    #[serde(default)]
    pub netease: bool,
    #[serde(default)]
    pub lyrics_ovh: bool,
}
impl Providers {
    pub const fn none() -> Self {
        Self {
            lrclib: false,
            netease: false,
            lyrics_ovh: false,
        }
    }
    pub const fn lrclib_only() -> Self {
        Self {
            lrclib: true,
            netease: false,
            lyrics_ovh: false,
        }
    }
    pub const fn any(self) -> bool {
        self.lrclib || self.netease || self.lyrics_ovh
    }
    const fn merge(self, other: Self) -> Self {
        Self {
            lrclib: self.lrclib || other.lrclib,
            netease: self.netease || other.netease,
            lyrics_ovh: self.lyrics_ovh || other.lyrics_ovh,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Lrc,
    File,
    Lrclib,
    Netease,
    LyricsOvh,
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
        let synced = parsed.synced && source != Source::LyricsOvh;
        Self {
            source,
            text,
            synced,
            lines: parsed.lines,
            instrumental,
            online,
            busy: false,
            retry: false,
        }
    }
    fn needs_online(&self, asked: Providers, allowed: Providers) -> bool {
        if self.synced || self.instrumental || !allowed.any() {
            return false;
        }
        let need_lrclib = allowed.lrclib && !asked.lrclib;
        let need_netease = allowed.netease && !asked.netease;
        let has_plain = !self.lines.is_empty();
        let need_ovh = !has_plain && allowed.lyrics_ovh && !asked.lyrics_ovh;
        need_lrclib || need_netease || need_ovh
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
    #[serde(default, skip_serializing_if = "is_default_providers")]
    asked_providers: Providers,
    at: Option<i64>,
}
fn is_default_providers(p: &Providers) -> bool {
    !p.any()
}
impl Record {
    fn effective_asked(&self) -> Providers {
        let mut p = self.asked_providers;
        if self.asked {
            p.lrclib = true;
        }
        p
    }
}

struct Memo {
    result: LyricsResult,
    sidecar_hash: Option<[u8; 32]>,
    expires: Option<Instant>,
    asked: Providers,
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
/// Whether this lookup is offline, awaiting the view delay, or allowed to ask online providers.
#[derive(Clone, Copy, PartialEq)]
pub enum Lookup {
    Offline,
    BeforeOnlineDelay,
    Online,
}

pub struct Lyrics {
    dir: PathBuf,
    lrclib: Lrclib,
    netease: Netease,
    lyrics_ovh: LyricsOvh,
    session: Mutex<Session>,
}

impl Lyrics {
    pub fn new(data: impl AsRef<Path>) -> Self {
        Self::with_endpoints(
            data,
            "https://lrclib.net",
            "https://music.163.com",
            "https://api.lyrics.ovh",
        )
    }
    pub fn with_base_url(data: impl AsRef<Path>, base: &str) -> Self {
        Self::with_endpoints(data, base, "http://127.0.0.1:0", "http://127.0.0.1:0")
    }
    pub fn with_endpoints(
        data: impl AsRef<Path>,
        lrclib_base: &str,
        netease_base: &str,
        ovh_base: &str,
    ) -> Self {
        Self {
            dir: data.as_ref().join("lyrics"),
            lrclib: Lrclib::new(lrclib_base),
            netease: Netease::new(netease_base),
            lyrics_ovh: LyricsOvh::new(ovh_base),
            session: Mutex::new(Session {
                songs: HashMap::new(),
                last_sweep: Instant::now(),
            }),
        }
    }
    /// `force` bypasses both caches, as for an explicit retry. On ordinary calls, concurrent
    /// requests for a song share one lookup. Transient failures can be retried after a minute.
    pub fn get(&self, song: &Song<'_>, allow_online: bool, force: bool) -> LyricsResult {
        self.lookup_with(
            song,
            if allow_online {
                Lookup::Online
            } else {
                Lookup::Offline
            },
            if allow_online {
                Providers::lrclib_only()
            } else {
                Providers::none()
            },
            force,
        )
    }
    /// Before the online delay elapses, unfinished local results leave both caches intact.
    pub fn lookup(&self, song: &Song<'_>, mode: Lookup, force: bool) -> LyricsResult {
        let providers = if mode == Lookup::Offline {
            Providers::none()
        } else {
            Providers::lrclib_only()
        };
        self.lookup_with(song, mode, providers, force)
    }
    /// Multi-provider lookup honoring explicit per-service consent.
    pub fn lookup_with(
        &self,
        song: &Song<'_>,
        mode: Lookup,
        providers: Providers,
        force: bool,
    ) -> LyricsResult {
        self.lookup_providers_with_pending(song, mode, providers, force)
            .0
    }
    pub fn lookup_providers_with_pending(
        &self,
        song: &Song<'_>,
        mode: Lookup,
        providers: Providers,
        force: bool,
    ) -> (LyricsResult, bool) {
        let allowed = if mode == Lookup::Online {
            providers
        } else {
            Providers::none()
        };
        let check_pending = if providers.any() {
            providers
        } else {
            Providers::lrclib_only()
        };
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
            && !m.result.needs_online(m.asked, allowed)
        {
            return (
                m.result.clone(),
                m.result.needs_online(m.asked, check_pending),
            );
        }
        let (mut result, asked) = self.find(song, mode, providers, force, sidecar, sidecar_hash);
        let pending = result.needs_online(asked, check_pending);
        if unreadable || (mode == Lookup::BeforeOnlineDelay && pending) {
            result.retry |= unreadable && pending && result.source == Source::None;
            return (result, pending);
        }
        let temporary = result.retry || result.busy || result.source == Source::None;
        *current = Some(Memo {
            result: result.clone(),
            sidecar_hash,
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
        providers: Providers,
        force: bool,
        sidecar: std::io::Result<Option<String>>,
        sidecar_hash: Option<[u8; 32]>,
    ) -> (LyricsResult, Providers) {
        let allowed = if mode == Lookup::Online {
            providers
        } else {
            Providers::none()
        };
        const MONTH_MS: i64 = 30 * 86_400_000;
        let path = self.dir.join(format!(
            "{:x}-{}.json",
            cache::hash(song.id),
            song.duration.round() as i64
        ));
        let mut prior_asked = Providers::none();
        let mut prior_found: Option<LyricsResult> = None;
        if !force
            && let Some(c) = cache::read::<Record>(&path)
            && (c.v == 1 || c.v == 2)
            && (sidecar.is_err() || c.sidecar_hash == sidecar_hash)
        {
            let cached = LyricsResult::new(c.source, c.text.clone(), c.online, c.instrumental);
            let asked = c.effective_asked();
            let stale = c.source == Source::None
                && c.at
                    .is_some_and(|at| Utc::now().timestamp_millis().saturating_sub(at) > MONTH_MS);
            if !stale && !cached.needs_online(asked, allowed) {
                return (cached, asked);
            }
            if !stale {
                prior_asked = asked;
                if cached.source != Source::None {
                    prior_found = Some(cached);
                }
            }
        }
        let unreadable = sidecar.is_err();
        let mut found = if let Some(prev) = prior_found {
            prev
        } else {
            match sidecar.unwrap_or_default() {
                Some(text) => LyricsResult::new(Source::Lrc, text, false, false),
                None => embedded(song.path),
            }
        };
        if mode == Lookup::BeforeOnlineDelay && !found.synced {
            return (found, prior_asked);
        }

        let mut asked = prior_asked;
        let mut any_failed = false;
        let mut any_busy = false;

        // 1. LRCLIB (primary synced + plain + instrumental)
        if allowed.lrclib && (!asked.lrclib || force) && !found.synced && !found.instrumental {
            match self.lrclib.lookup(song) {
                Ok(hit) => {
                    asked.lrclib = true;
                    if let Some(hit) = hit
                        && (hit.text().is_some() || hit.instrumental == Some(true))
                    {
                        let text = hit.text().unwrap_or("");
                        let candidate =
                            LyricsResult::new(Source::Lrclib, text.into(), true, text.is_empty());
                        if candidate.synced || candidate.instrumental || found.lines.is_empty() {
                            found = candidate;
                        }
                    } else if found.source == Source::None {
                        found.online = true;
                    }
                }
                Err(e) => {
                    any_failed = true;
                    if matches!(e, LrclibError::Busy) {
                        any_busy = true;
                    }
                }
            }
        }

        // 2. NetEase Cloud Music (synced fallback — also upgrades plain local/LRCLIB lyrics)
        if allowed.netease && (!asked.netease || force) && !found.synced && !found.instrumental {
            match self.netease.lookup(song) {
                Ok(hit) => {
                    asked.netease = true;
                    if let Some(hit) = hit {
                        let candidate =
                            LyricsResult::new(Source::Netease, hit.text, true, hit.instrumental);
                        if candidate.synced || candidate.instrumental || found.lines.is_empty() {
                            found = candidate;
                        }
                    } else if found.source == Source::None {
                        found.online = true;
                    }
                }
                Err(e) => {
                    any_failed = true;
                    if matches!(e, NeteaseError::Busy) {
                        any_busy = true;
                    }
                }
            }
        }

        // 3. lyrics.ovh (plain unsynced last resort — only if we still have zero words)
        if allowed.lyrics_ovh
            && (!asked.lyrics_ovh || force)
            && found.lines.is_empty()
            && !found.instrumental
        {
            match self.lyrics_ovh.lookup(song) {
                Ok(hit) => {
                    asked.lyrics_ovh = true;
                    if let Some(text) = hit {
                        found = LyricsResult::new(Source::LyricsOvh, text, true, false);
                    } else if found.source == Source::None {
                        found.online = true;
                    }
                }
                Err(e) => {
                    any_failed = true;
                    if matches!(e, OvhError::Busy) {
                        any_busy = true;
                    }
                }
            }
        }

        // If every attempted provider failed without answering, do not cache the failure.
        let made_progress = asked != prior_asked;
        if any_failed && !made_progress {
            found.retry = found.source != Source::None;
            found.busy = !found.retry && any_busy;
            return (found, prior_asked);
        }

        let record = Record {
            v: 1,
            sidecar_hash,
            source: found.source,
            text: found.text.clone(),
            online: found.online,
            instrumental: found.instrumental,
            asked: asked.lrclib,
            asked_providers: asked.merge(prior_asked),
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
