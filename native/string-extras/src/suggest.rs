//! Playlist suggestions ("In Your Library" and "Discover New") with local taste memory.
//!
//! Core rules:
//! 1. Audio similarity (Discogs-EffNet fingerprints) outweighs genre disagreement.
//! 2. Suggestions remember Dismiss (`x`) and Accept (`+ Add`) locally; 3 dismissals suppress an artist.
//! 3. Discover New refuses mediocre matches rather than padding with charts or random genres.

use crate::{
    audio_brain::{AudioBrainStore, store::Fingerprint},
    genres::{
        clean::canonical, lastfm::LastFm, listenbrainz::ListenBrainz, musicbrainz::MusicBrainz,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
};

const FEEDBACK_FILE: &str = "suggestions-feedback.json";
/// After this many dismissals, an artist is suppressed from future suggestions.
pub const ARTIST_DISMISS_LIMIT: u32 = 3;
/// Minimum score for an in-library suggestion to be shown (prevents random filler).
pub const MIN_LIBRARY_SCORE: f32 = 0.28;
/// Minimum confidence for an external Discover New pick (strict anti-slop floor).
pub const MIN_DISCOVER_SCORE: f32 = 0.45;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaylistFeedback {
    #[serde(default)]
    pub dismissed_tracks: HashSet<String>,
    #[serde(default)]
    pub accepted_tracks: Vec<String>,
    #[serde(default)]
    pub dismissed_artists: HashMap<String, u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FeedbackStore {
    pub v: u32,
    #[serde(default)]
    pub playlists: HashMap<String, PlaylistFeedback>,
    #[serde(default)]
    pub global_dismissed_tracks: HashMap<String, u32>,
    #[serde(default)]
    pub global_dismissed_artists: HashMap<String, u32>,
}

fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}

pub fn discover_track_key(artist: &str, title: &str) -> String {
    format!("{}\n{}", norm(artist), norm(title))
}

impl FeedbackStore {
    pub fn load(data: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(data.join(FEEDBACK_FILE)) else {
            return Self {
                v: 1,
                ..Default::default()
            };
        };
        serde_json::from_str::<Self>(&raw).unwrap_or(Self {
            v: 1,
            ..Default::default()
        })
    }

    pub fn save(&self, data: &Path) -> io::Result<()> {
        let mut copy = self.clone();
        copy.v = 1;
        let text = serde_json::to_string(&copy).map_err(io::Error::other)?;
        let tmp = data.join(format!("{FEEDBACK_FILE}.tmp"));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, data.join(FEEDBACK_FILE))
    }

    /// Record that the user dismissed a suggestion (track + its artist).
    pub fn dismiss(&mut self, playlist_id: &str, track_key: &str, artist: &str) {
        let pl = self.playlists.entry(playlist_id.to_string()).or_default();
        pl.dismissed_tracks.insert(track_key.to_string());
        let a = norm(artist);
        if !a.is_empty() {
            *pl.dismissed_artists.entry(a.clone()).or_default() += 1;
            *self.global_dismissed_artists.entry(a).or_default() += 1;
        }
        *self
            .global_dismissed_tracks
            .entry(track_key.to_string())
            .or_default() += 1;
    }

    /// Record that the user accepted (`+ Add`) a suggested library track into this playlist.
    pub fn accept(&mut self, playlist_id: &str, track_id: &str) {
        let pl = self.playlists.entry(playlist_id.to_string()).or_default();
        pl.dismissed_tracks.remove(track_id);
        if !pl.accepted_tracks.iter().any(|x| x == track_id) {
            pl.accepted_tracks.push(track_id.to_string());
        }
    }

    pub fn is_track_blocked(&self, playlist_id: &str, track_key: &str) -> bool {
        if self
            .playlists
            .get(playlist_id)
            .is_some_and(|p| p.dismissed_tracks.contains(track_key))
        {
            return true;
        }
        self.global_dismissed_tracks
            .get(track_key)
            .copied()
            .unwrap_or(0)
            >= 2
    }

    pub fn artist_dismissals(&self, playlist_id: &str, artist: &str) -> u32 {
        self.dismissals_for_key(playlist_id, &norm(artist))
    }

    fn dismissals_for_key(&self, playlist_id: &str, artist_key: &str) -> u32 {
        let pl_n = self
            .playlists
            .get(playlist_id)
            .and_then(|p| p.dismissed_artists.get(artist_key))
            .copied()
            .unwrap_or(0);
        let gl_n = self
            .global_dismissed_artists
            .get(artist_key)
            .copied()
            .unwrap_or(0);
        pl_n.max(gl_n)
    }

    pub fn is_artist_blocked(&self, playlist_id: &str, artist: &str) -> bool {
        self.artist_dismissals(playlist_id, artist) >= ARTIST_DISMISS_LIMIT
    }

    pub fn accepted_for(&self, playlist_id: &str) -> &[String] {
        self.playlists
            .get(playlist_id)
            .map(|p| p.accepted_tracks.as_slice())
            .unwrap_or(&[])
    }

    pub fn dismissed_ids_for(&self, playlist_id: &str) -> Vec<String> {
        self.playlists
            .get(playlist_id)
            .map(|p| p.dismissed_tracks.iter().cloned().collect())
            .unwrap_or_default()
    }
}

/// Lightweight snapshot of a library track used for offline suggestion scoring.
#[derive(Debug, Clone)]
pub struct LibrarySong<S = String, G = Vec<String>> {
    pub id: S,
    pub title: S,
    pub artist: S,
    pub genres: G,
    /// Seconds heard in total (String + imported Spotify history).
    pub heard_secs: f64,
    /// Days since last play (`None` if never played).
    pub days_since_played: Option<i64>,
    /// Co-occurrence strength with the playlist's songs in listening sessions (`0.0..=1.0`).
    pub session_affinity: f32,
    /// Co-occurrence strength with the playlist's songs in other playlists (`0.0..=1.0`).
    pub playlist_affinity: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LibrarySuggestion {
    pub id: String,
    pub score: f32,
    pub reason: String,
}

/// Rank songs already in the user's library for a playlist.
/// Audio similarity (`Discogs-EffNet` embeddings) leads when available — genre tags never veto
/// a strong sonic match.
pub fn rank_library(
    playlist_id: &str,
    playlist_song_ids: &[String],
    all_songs: &[LibrarySong],
    audio: &AudioBrainStore,
    feedback: &FeedbackStore,
    limit: usize,
    skip_ids: &HashSet<String>,
) -> Vec<LibrarySuggestion> {
    let in_playlist: HashSet<&str> = playlist_song_ids.iter().map(String::as_str).collect();
    rank_library_rows(
        playlist_id,
        &in_playlist,
        all_songs,
        audio,
        feedback,
        limit,
        skip_ids,
    )
}

/// Adapter for callers with an ordinary slice. Repeated IDs use the last record.
pub fn rank_library_rows<S: AsRef<str>>(
    playlist_id: &str,
    in_playlist: &HashSet<&str>,
    all_songs: &[LibrarySong<S>],
    audio: &AudioBrainStore,
    feedback: &FeedbackStore,
    limit: usize,
    skip_ids: &HashSet<String>,
) -> Vec<LibrarySuggestion> {
    if in_playlist.is_empty() {
        return Vec::new();
    }

    let by_id: HashMap<&str, &LibrarySong<S>> =
        all_songs.iter().map(|s| (s.id.as_ref(), s)).collect();

    rank_library_from(
        playlist_id,
        in_playlist,
        LibrarySource {
            rows: all_songs.iter().map(LibrarySong::borrowed),
            lookup: |id: &str| by_id.get(id).map(|s| s.borrowed()),
        },
        audio,
        feedback,
        limit,
        skip_ids,
    )
}

impl<S: AsRef<str>> LibrarySong<S> {
    fn borrowed(&self) -> LibrarySong<&str, &[String]> {
        LibrarySong {
            id: self.id.as_ref(),
            artist: self.artist.as_ref(),
            title: self.title.as_ref(),
            genres: &self.genres,
            heard_secs: self.heard_secs,
            days_since_played: self.days_since_played,
            session_affinity: self.session_affinity,
            playlist_affinity: self.playlist_affinity,
        }
    }
}

/// Rows in display order and a lookup into the same visible snapshot.
/// This lets the player reuse its catalog index and describe one track at a time.
pub struct LibrarySource<Rows, Lookup> {
    pub rows: Rows,
    pub lookup: Lookup,
}

pub fn rank_library_from<'a, G: AsRef<[String]>>(
    playlist_id: &str,
    in_playlist: &HashSet<&str>,
    source: LibrarySource<
        impl Iterator<Item = LibrarySong<&'a str, G>>,
        impl Fn(&str) -> Option<LibrarySong<&'a str, G>>,
    >,
    audio: &AudioBrainStore,
    feedback: &FeedbackStore,
    limit: usize,
    skip_ids: &HashSet<String>,
) -> Vec<LibrarySuggestion> {
    if in_playlist.is_empty() {
        return Vec::new();
    }
    let LibrarySource {
        rows: all_songs,
        lookup,
    } = source;

    // Seed songs: current playlist songs + previously accepted suggestions (taste reinforcement).
    let mut seed_embs = Vec::new();
    let mut seed_genres: HashMap<String, f32> = HashMap::new();
    let mut seed_artists: HashSet<String> = HashSet::new();

    for &id in in_playlist {
        if let Some(song) = lookup(id) {
            seed_artists.insert(norm(song.artist));
            for g in song.genres.as_ref() {
                *seed_genres.entry(canonical(g)).or_default() += 1.0;
            }
            if let Some(prof) = audio.get(id)
                && !prof.embedding.is_empty()
            {
                seed_embs.push((song.title, Fingerprint::new(&prof.embedding)));
            }
        }
    }
    for acc in feedback.accepted_for(playlist_id) {
        if let Some(prof) = audio.get(acc)
            && !prof.embedding.is_empty()
            && !in_playlist.contains(acc.as_str())
            && let Some(song) = lookup(acc.as_str())
        {
            seed_embs.push((song.title, Fingerprint::new(&prof.embedding)));
        }
    }

    // Dismissed sonic directions: push away from tracks the user rejected on this playlist.
    let dismissed_embs: Vec<_> = feedback
        .dismissed_ids_for(playlist_id)
        .iter()
        .filter_map(|id| audio.get(id))
        .filter(|p| !p.embedding.is_empty())
        .map(|p| Fingerprint::new(&p.embedding))
        .take(24)
        .collect();

    let total_genre_weight: f32 = seed_genres.values().sum::<f32>().max(1.0);
    let has_audio_seeds = !seed_embs.is_empty();

    // An entry outside the best batch can never be promoted by appending
    // candidates: either two better songs by that artist or a whole better
    // batch already precede it. Keep ties in the original display order.
    let limit = limit.max(1);
    let trim_at = limit.saturating_mul(2).max(64);
    let trim = |scored: &mut Vec<LibrarySuggestion>| {
        scored.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut per_artist: HashMap<String, usize> = HashMap::new();
        let mut room = limit;
        scored.retain(|item| {
            if room == 0 {
                return false;
            }
            let key = lookup(item.id.as_str())
                .map(|s| norm(s.artist))
                .unwrap_or_default();
            let count = per_artist.entry(key).or_default();
            if *count >= 2 {
                return false;
            }
            *count += 1;
            room -= 1;
            true
        });
    };

    let mut scored = Vec::new();
    let mut cutoff: Option<f32> = None;
    let mut artists = HashMap::new();
    let mut weights = HashMap::new();
    for song in all_songs {
        if in_playlist.contains(song.id)
            || skip_ids.contains(song.id)
            || feedback.is_track_blocked(playlist_id, song.id)
        {
            continue;
        }
        let artist = song.artist;
        let (artist_d, same_artist) = if let Some(&cached) = artists.get(artist) {
            cached
        } else {
            let key = norm(artist);
            let info = (
                feedback.dismissals_for_key(playlist_id, &key),
                !key.is_empty() && seed_artists.contains(&key),
            );
            if artists.len() < 512 {
                artists.insert(artist, info);
            }
            info
        };
        if artist_d >= ARTIST_DISMISS_LIMIT {
            continue;
        }
        // 1. Audio similarity (top-2 nearest seeds so multi-vibe playlists stay sharp).
        let mut best_audio = 0.0_f32;
        let mut closest_seed_title = "";
        let mut has_audio_score = false;
        if has_audio_seeds
            && let Some(prof) = audio.get(song.id)
            && !prof.embedding.is_empty()
        {
            let fingerprint = Fingerprint::new(&prof.embedding);
            // Retain the two highest scores in seed order, including equal scores.
            let mut sims = seed_embs
                .iter()
                .map(|&(title, emb)| (fingerprint.similarity(emb), title));
            if let Some((mut top1, mut t1)) = sims.next() {
                let mut second: Option<f32> = None;
                for (score, title) in sims {
                    if score.total_cmp(&top1).is_gt() {
                        second = Some(top1);
                        (top1, t1) = (score, title);
                    } else if second.is_none_or(|v| score.total_cmp(&v).is_gt()) {
                        second = Some(score);
                    }
                }
                let top2 = second.unwrap_or(top1);
                best_audio = (top1 * 0.65 + top2 * 0.35).clamp(0.0, 1.0);
                closest_seed_title = t1;
                has_audio_score = true;
            }
            // Push away from repeatedly dismissed sonic neighborhoods.
            if !dismissed_embs.is_empty() {
                let max_bad = dismissed_embs
                    .iter()
                    .map(|&e| fingerprint.similarity(e))
                    .fold(0.0_f32, f32::max);
                if max_bad > 0.80 {
                    best_audio = (best_audio - (max_bad - 0.80) * 1.2).max(0.0);
                }
            }
        }

        // 2. Soft genre overlap (never vetoes a strong audio match).
        let mut genre_score = 0.0_f32;
        for g in song.genres.as_ref() {
            if let Some(&weight) = weights.get(g.as_str()) {
                genre_score += weight;
            } else {
                let weight = seed_genres.get(&canonical(g)).copied().unwrap_or_default()
                    / total_genre_weight;
                if weights.len() < 256 {
                    weights.insert(g.clone(), weight);
                }
                genre_score += weight;
            }
        }
        genre_score = (genre_score * 1.6).min(1.0);
        // 3. Listening & playlist co-occurrence + Gathering dust rediscovery boost.
        let session = song.session_affinity.clamp(0.0, 1.0);
        let pl_co = song.playlist_affinity.clamp(0.0, 1.0);
        let dusty = song.heard_secs >= 600.0 && song.days_since_played.is_some_and(|d| d >= 90);

        let mut score = if has_audio_score {
            // Audio leads (68%), listening/playlists (22%), genre/artist soft tie-break (10%).
            best_audio * 0.68
                + session * 0.15
                + pl_co * 0.07
                + (genre_score * 0.07 + if same_artist { 0.03 } else { 0.0 })
        } else {
            // Fallback before local audio scan finishes: history + genres + artist.
            session * 0.35
                + pl_co * 0.20
                + genre_score * 0.35
                + if same_artist { 0.25 } else { 0.0 }
        };

        if dusty && score >= MIN_LIBRARY_SCORE * 0.85 {
            score += 0.05;
        }

        // Apply artist dismissal penalty (1 or 2 dismissals before hard block at 3).
        if artist_d == 1 {
            score -= 0.08;
        } else if artist_d == 2 {
            score -= 0.20;
        }

        if score < MIN_LIBRARY_SCORE || cutoff.is_some_and(|min| !score.total_cmp(&min).is_gt()) {
            continue;
        }

        let reason = if has_audio_score && best_audio >= 0.55 && !closest_seed_title.is_empty() {
            if dusty {
                format!("Forgotten gem · sounds close to {closest_seed_title}")
            } else {
                format!("Sounds close to {closest_seed_title}")
            }
        } else if session >= 0.35 {
            "Often played in the same sessions".into()
        } else if pl_co >= 0.35 {
            "Grouped together in your playlists".into()
        } else if same_artist {
            "Same artist".into()
        } else if dusty {
            "Rediscover · matches the style".into()
        } else {
            "Matches the playlist style".into()
        };

        scored.push(LibrarySuggestion {
            id: song.id.to_owned(),
            score,
            reason,
        });
        if scored.len() == trim_at {
            trim(&mut scored);
            if scored.len() == limit {
                cutoff = scored.last().map(|song| song.score);
            }
        }
    }

    trim(&mut scored);
    scored.shrink_to_fit();
    scored
}

/// Seed song info passed into Discover New.
#[derive(Debug, Clone)]
pub struct DiscoverSeed {
    pub artist: String,
    pub title: String,
    pub genres: Vec<String>,
    pub mb_recording: Option<String>,
}

/// A metadata-only suggestion. The source link opens in the browser.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscoverSuggestion {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub duration: u32,
    pub link: String,
    pub confidence: f32,
    pub reason: String,
}

/// Endpoints for Discover New (injectable for loopback tests; defaults to real public APIs).
pub struct DiscoverClients {
    pub listenbrainz: ListenBrainz,
    pub musicbrainz: MusicBrainz,
    pub lastfm: Option<LastFm>,
}
impl DiscoverClients {
    pub fn live(lfm_key: Option<&str>) -> Self {
        Self {
            listenbrainz: ListenBrainz::new(),
            musicbrainz: MusicBrainz::new(),
            lastfm: lfm_key.filter(|k| !k.trim().is_empty()).map(LastFm::new),
        }
    }
}

/// Rank similar recordings from distinct seed artists. Do not pad the result with unrelated tracks.
pub fn discover_new(
    playlist_id: &str,
    seeds: &[DiscoverSeed],
    owned_keys: &HashSet<String>,
    feedback: &FeedbackStore,
    clients: &DiscoverClients,
    limit: usize,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<DiscoverSuggestion>, String> {
    if seeds.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }

    // Pick up to 4 distinct-artist seeds so requests stay fast and balanced.
    let mut picked: Vec<&DiscoverSeed> = Vec::new();
    let mut seed_artists: HashSet<String> = HashSet::new();
    let mut playlist_worlds: HashSet<&'static str> = HashSet::new();
    for s in seeds {
        for g in &s.genres {
            if let Some(w) = genre_world(g) {
                playlist_worlds.insert(w);
            }
        }
        let a = norm(&s.artist);
        if !a.is_empty() && seed_artists.insert(a) && picked.len() < 4 {
            picked.push(s);
        }
    }
    if picked.is_empty() {
        return Ok(Vec::new());
    }

    use crate::genres::musicbrainz::{MbLookup, recording_id};
    struct Candidate {
        artist: String,
        title: String,
        album: String,
        id: Option<String>,
        weight: f32,
        seed: String,
    }
    // Prefer corroborated tracks. The same recording may be returned for multiple seeds.
    let mut tracks = HashMap::<String, Candidate>::new();
    let mut vote = |candidate: Candidate| {
        let artist = &candidate.artist;
        let key = discover_track_key(artist, &candidate.title);
        if artist.trim().is_empty()
            || candidate.title.trim().is_empty()
            || owned_keys.contains(&key)
            || feedback.is_track_blocked(playlist_id, &key)
            || feedback.is_artist_blocked(playlist_id, artist)
        {
            return;
        }
        tracks
            .entry(key)
            .and_modify(|old| {
                old.weight = (old.weight.max(candidate.weight) + 0.12).min(1.);
                if old.id.is_none() && candidate.id.is_some() {
                    old.id.clone_from(&candidate.id);
                    old.album.clone_from(&candidate.album);
                }
            })
            .or_insert(candidate);
    };
    let mut failed = false;
    for seed in picked {
        if cancelled() {
            return Ok(Vec::new());
        }
        let id = seed.mb_recording.clone().or_else(|| {
            match clients
                .musicbrainz
                .find_recording(&seed.artist, &seed.title)
            {
                MbLookup::Found(r) => Some(r.recording_mbid),
                MbLookup::NotFound => None,
                _ => {
                    failed = true;
                    None
                }
            }
        });
        if cancelled() {
            return Ok(Vec::new());
        }
        if let Some(id) = id.filter(|id| recording_id(id)) {
            let similar = clients
                .listenbrainz
                .similar_recordings(std::slice::from_ref(&id))
                .unwrap_or_else(|_| {
                    failed = true;
                    Vec::new()
                });
            let peak = similar.iter().map(|s| s.score).fold(1.0, f64::max);
            for track in similar.into_iter().take(12) {
                let weight = (track.score / peak) as f32;
                if weight < 0.35 || track.mbid == id || !recording_id(&track.mbid) {
                    continue;
                }
                vote(Candidate {
                    artist: track.artist,
                    title: track.title,
                    album: track.album,
                    id: Some(track.mbid),
                    weight,
                    seed: seed.title.clone(),
                });
            }
        }
        if cancelled() {
            return Ok(Vec::new());
        }
        if let Some(last) = &clients.lastfm {
            let similar = last
                .track_similar(&seed.artist, &seed.title, 12)
                .unwrap_or_else(|_| {
                    failed = true;
                    Vec::new()
                });
            for (artist, title, score) in similar {
                if score >= 0.28 {
                    vote(Candidate {
                        artist,
                        title,
                        album: String::new(),
                        id: None,
                        weight: score as f32,
                        seed: seed.title.clone(),
                    });
                }
            }
        }
    }
    let mut ranked: Vec<_> = tracks.into_values().collect();
    ranked.sort_by(|a, b| {
        b.weight
            .total_cmp(&a.weight)
            .then_with(|| a.artist.cmp(&b.artist))
            .then_with(|| a.title.cmp(&b.title))
    });
    let mut seen_artists = HashSet::new();
    let mut result = Vec::new();
    // Bound detail requests even for a large list of similar tracks.
    for item in ranked.into_iter().take(limit.saturating_mul(2)) {
        if result.len() >= limit || cancelled() {
            break;
        }
        let artist_key = norm(&item.artist);
        if seen_artists.contains(&artist_key) {
            continue;
        }
        let id = match item.id {
            Some(id) => id,
            None => match clients
                .musicbrainz
                .find_recording(&item.artist, &item.title)
            {
                MbLookup::Found(r) => r.recording_mbid,
                MbLookup::NotFound => continue,
                _ => {
                    failed = true;
                    continue;
                }
            },
        };
        if cancelled() {
            break;
        }
        let (duration, genres) = match clients.musicbrainz.recording_info(&id) {
            MbLookup::Found(info) => info,
            MbLookup::NotFound => continue,
            _ => {
                failed = true;
                continue;
            }
        };
        if duration == 0 || clashes_with_playlist(&genres, &playlist_worlds) {
            continue;
        }
        seen_artists.insert(artist_key);
        result.push(DiscoverSuggestion {
            artist: item.artist,
            title: item.title,
            album: item.album,
            duration,
            link: format!("https://musicbrainz.org/recording/{id}"),
            confidence: item.weight,
            reason: format!("Close to {}", item.seed),
        });
    }
    if result.is_empty() && failed {
        Err("Discovery unavailable. Check your connection or try Refresh later.".into())
    } else {
        Ok(result)
    }
}

fn clashes_with_playlist(genres: &[String], playlist_worlds: &HashSet<&'static str>) -> bool {
    if playlist_worlds.is_empty() {
        return false;
    }
    let cand_worlds: Vec<&'static str> = genres.iter().filter_map(|g| genre_world(g)).collect();
    if cand_worlds.is_empty() {
        return false;
    }
    // Only reject if the candidate belongs EXCLUSIVELY to an extreme non-overlapping world
    // (like country, kids, classical, jazz, reggae) that isn't present in the playlist at all.
    const STRICT_WORLDS: &[&str] = &["country", "classical", "kids", "reggae", "jazz"];
    let is_strict_foreign = cand_worlds
        .iter()
        .all(|w| STRICT_WORLDS.contains(w) && !playlist_worlds.contains(w));
    is_strict_foreign
}

fn genre_world(g: &str) -> Option<&'static str> {
    let g = canonical(g);
    if g.contains("country") || g.contains("bluegrass") || g.contains("americana") {
        Some("country")
    } else if g.contains("classical") || g.contains("opera") || g.contains("baroque") {
        Some("classical")
    } else if g.contains("children") || g.contains("kids") || g.contains("lullaby") {
        Some("kids")
    } else if g.contains("reggae") || g.contains("dub") || g.contains("dancehall") {
        Some("reggae")
    } else if g.contains("jazz") || g.contains("bossa") || g.contains("swing") {
        Some("jazz")
    } else if g.contains("metal")
        || g.contains("rock")
        || g.contains("punk")
        || g.contains("grunge")
        || g.contains("shoegaze")
    {
        Some("rock")
    } else if g.contains("electronic")
        || g.contains("synth")
        || g.contains("ebm")
        || g.contains("industrial")
        || g.contains("techno")
        || g.contains("house")
        || g.contains("trance")
        || g.contains("darkwave")
        || g.contains("drum and bass")
        || g.contains("idm")
    {
        Some("electronic")
    } else if g.contains("hip-hop") || g.contains("rap") || g.contains("trap") {
        Some("hip-hop")
    } else if g.contains("pop") || g.contains("r&b") || g.contains("soul") {
        Some("pop")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_matches_displace_earlier_batches_preserving_ties_and_artist_limits() {
        let songs: Vec<_> = (0..400)
            .map(|i| LibrarySong {
                id: i.to_string(),
                title: String::new(),
                artist: match i {
                    0 => "Seed".into(),
                    300 => " Final ".into(),
                    301..=308 => "FINAL".into(),
                    _ => format!("Band {}", i % 11),
                },
                genres: vec!["pop".into()],
                heard_secs: 0.0,
                days_since_played: None,
                session_affinity: (i / 100) as f32 / 3.0,
                playlist_affinity: 0.0,
            })
            .collect();
        let matches = rank_library(
            "P",
            &["0".into()],
            &songs,
            &AudioBrainStore::default(),
            &FeedbackStore::default(),
            6,
            &HashSet::from(["310".into()]),
        );
        let ids: Vec<_> = matches.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["300", "301", "309", "311", "312", "313"]);
    }
}
