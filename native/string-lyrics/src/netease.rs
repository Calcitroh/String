//! NetEase Cloud Music fallback for time-synced `.lrc` lyrics.
//! Only the song title and artist are sent when the person explicitly turns NetEase lyrics on.

use crate::{Song, lrclib::norm, parse_lrc};
use serde::Deserialize;
use serde_json::Value;
use std::{fmt::Write, io, time::Duration};

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    pub text: String,
    pub instrumental: bool,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("NetEase is busy")]
    Busy,
    #[error(transparent)]
    Http(#[from] ureq::Error),
    #[error(transparent)]
    Invalid(#[from] io::Error),
}

#[derive(Deserialize)]
struct SearchResp {
    #[serde(default)]
    result: SearchResult,
}
#[derive(Default, Deserialize)]
struct SearchResult {
    #[serde(default)]
    songs: Vec<SearchSong>,
}
#[derive(Deserialize)]
struct SearchSong {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    artists: Vec<SearchArtist>,
    #[serde(default)]
    duration: u64,
}
#[derive(Deserialize)]
struct SearchArtist {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct LyricResp {
    #[serde(default)]
    lrc: Option<LyricBody>,
    #[serde(default)]
    nolyric: bool,
}
#[derive(Deserialize)]
struct LyricBody {
    #[serde(default)]
    lyric: String,
}

fn encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

fn pick_song_id(songs: &[SearchSong], title: &str, artist: &str, duration_s: f64) -> Option<u64> {
    let want_title = norm(title);
    let want_artist = norm(artist);
    if want_title.is_empty() {
        return None;
    }
    let mut best_id = None;
    let mut best_score = -1.0_f64;
    for s in songs {
        let rt = norm(&s.name);
        if rt.is_empty() || !(rt.contains(&want_title) || want_title.contains(&rt)) {
            continue;
        }
        let dur_s = (s.duration as f64) / 1000.0;
        let dd = if duration_s > 0. && dur_s > 0. {
            Some((duration_s - dur_s).abs())
        } else {
            None
        };
        if dd.is_some_and(|d| d > 5.0) {
            continue;
        }
        let artist_ok = !want_artist.is_empty()
            && s.artists.iter().any(|a| {
                let ra = norm(&a.name);
                !ra.is_empty() && (want_artist.contains(&ra) || ra.contains(&want_artist))
            });
        if !want_artist.is_empty() && !artist_ok {
            continue;
        }
        let mut score = dd.map_or(0.0, |d| 3.0 - d * 0.5);
        if rt == want_title {
            score += 3.0;
        }
        if artist_ok {
            score += 4.0;
        }
        if score > best_score {
            best_score = score;
            best_id = Some(s.id);
        }
    }
    best_id
}

/// Remove NetEase's leading credit/header lines ("作词 : ...", "作曲 : ...", JSON credit blobs)
/// and detect pure-instrumental notices.
pub fn clean_lrc(raw: &str) -> (String, bool) {
    let mut kept = Vec::new();
    let mut saw_instrumental = false;
    let mut in_header = true;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // NetEase occasionally prepends raw JSON credit metadata lines like `{"t":0,"c":[...]}`.
        if trimmed.starts_with('{') && trimmed.ends_with('}') && trimmed.contains("\"c\"") {
            continue;
        }
        let body = strip_leading_timestamps(trimmed).trim();
        if body.contains("纯音乐") && body.contains("欣赏") {
            saw_instrumental = true;
            continue;
        }
        if in_header && is_credit_line(body) {
            continue;
        }
        if !body.is_empty() {
            in_header = false;
        }
        kept.push(trimmed);
    }
    let text = kept.join("\n");
    let instrumental = saw_instrumental && parse_lrc(&text).lines.is_empty();
    (text, instrumental)
}

fn strip_leading_timestamps(mut s: &str) -> &str {
    loop {
        let Some(rest) = s.strip_prefix('[') else {
            return s;
        };
        let Some(end) = rest.find(']') else {
            return s;
        };
        let inside = &rest[..end];
        let is_time = inside.contains(':')
            && inside
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b':' || b == b'.');
        if !is_time {
            return s;
        }
        s = &rest[end + 1..];
    }
}

fn is_credit_line(body: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "作词",
        "作詞",
        "作曲",
        "编曲",
        "編曲",
        "制作人",
        "製作人",
        "混音",
        "录音",
        "母带",
        "出品",
        "统筹",
        "词：",
        "曲：",
        "词:",
        "曲:",
        "lyricist:",
        "composer:",
        "arranger:",
        "producer:",
        "songs title",
        "song title",
    ];
    let lower = body.to_lowercase();
    PREFIXES.iter().any(|p| lower.starts_with(p))
}

pub(crate) struct Netease {
    base: String,
}

impl Netease {
    pub(crate) fn new(base: &str) -> Self {
        Self {
            base: base.trim_end_matches('/').into(),
        }
    }

    fn get_json(&self, path: &str) -> Result<Option<Value>, Error> {
        if !path.starts_with("/api/") || path.contains("..") || path.contains("://") {
            return Err(io::Error::other("Not a NetEase API address").into());
        }
        let mut res = string_http::HTTP.get(
            &format!("{}{path}", self.base),
            Duration::from_secs(10),
            0,
            |r| {
                r.header("User-Agent", USER_AGENT)
                    .header("Referer", "https://music.163.com/")
                    .config()
                    .http_status_as_error(false)
                    .build()
            },
        )?;
        match res.status().as_u16() {
            200 => Ok(Some(res.body_mut().read_json()?)),
            404 => Ok(None),
            429 => Err(Error::Busy),
            n => Err(io::Error::other(format!("NetEase answered {n}")).into()),
        }
    }

    pub(crate) fn lookup(&self, song: &Song<'_>) -> Result<Option<Hit>, Error> {
        let query = if song.artist.trim().is_empty() {
            song.title.trim().to_string()
        } else {
            format!("{} {}", song.title.trim(), song.artist.trim())
        };
        if query.is_empty() {
            return Ok(None);
        }
        let Some(raw) =
            self.get_json(&format!("/api/search/get?s={}&type=1&limit=8", encode(&query)))?
        else {
            return Ok(None);
        };
        let parsed: SearchResp = serde_json::from_value(raw).map_err(io::Error::other)?;
        let Some(id) = pick_song_id(&parsed.result.songs, song.title, song.artist, song.duration)
        else {
            return Ok(None);
        };
        let Some(lrc_raw) =
            self.get_json(&format!("/api/song/lyric?id={id}&lv=1&tv=-1&kv=-1"))?
        else {
            return Ok(None);
        };
        let body: LyricResp = serde_json::from_value(lrc_raw).map_err(io::Error::other)?;
        if body.nolyric {
            return Ok(Some(Hit {
                text: String::new(),
                instrumental: true,
            }));
        }
        let lyric = body.lrc.map(|l| l.lyric).unwrap_or_default();
        let (cleaned, instrumental) = clean_lrc(&lyric);
        if instrumental {
            return Ok(Some(Hit {
                text: String::new(),
                instrumental: true,
            }));
        }
        if parse_lrc(&cleaned).lines.is_empty() {
            return Ok(None);
        }
        Ok(Some(Hit {
            text: cleaned,
            instrumental: false,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_netease_credits_and_json_headers() {
        let raw = r#"{"t":0,"c":[{"tx":"作词: "},{"tx":"Writer"}]}
[00:00.00] 作词 : Someone
[00:00.40] 作曲 : Someone Else
[00:01.20] Songs Title：Example
[00:12.34] First real lyric line
[00:16.00] Second real lyric line"#;
        let (cleaned, inst) = clean_lrc(raw);
        assert!(!inst);
        assert_eq!(
            cleaned,
            "[00:12.34] First real lyric line\n[00:16.00] Second real lyric line"
        );
    }

    #[test]
    fn detects_instrumental_notice() {
        let raw = "[00:00.00] 纯音乐，请欣赏";
        let (cleaned, inst) = clean_lrc(raw);
        assert!(inst);
        assert!(cleaned.is_empty());
    }
}
