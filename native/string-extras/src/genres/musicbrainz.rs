//! MusicBrainz keyless lookup for curated genres and MusicBrainz IDs (recording + artist MBIDs).
//! Strictly paced by callers (>= 1.1 s between asks) with a descriptive User-Agent.

use crate::genres::lastfm::without_brackets;
use serde_json::Value;
use std::time::Duration;
use url::Url;

const BASE: &str = "https://musicbrainz.org/ws/2/";
const AGENT: &str = concat!(
    "String/",
    env!("CARGO_PKG_VERSION"),
    " ( https://github.com/Calcitroh/String )"
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MbRecording {
    pub recording_mbid: String,
    pub artist_mbid: Option<String>,
    pub genres: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MbLookup<T> {
    Found(T),
    NotFound,
    Busy,
    Failed(String),
}

/// A recording ID is a UUID, never an arbitrary URL or query fragment.
pub fn recording_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

pub struct MusicBrainz {
    base: String,
}

impl MusicBrainz {
    pub fn new() -> Self {
        Self::with_base(BASE)
    }
    pub fn with_base(base: &str) -> Self {
        let mut b = base.trim_end_matches('/').to_string();
        b.push('/');
        Self { base: b }
    }

    fn get(&self, path: &str, query: &[(&str, &str)]) -> MbLookup<Value> {
        let Ok(mut url) = Url::parse(&format!("{}{}", self.base, path.trim_start_matches('/')))
        else {
            return MbLookup::Failed("invalid MusicBrainz URL".into());
        };
        {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in query {
                pairs.append_pair(k, v);
            }
            pairs.append_pair("fmt", "json");
        }
        // Genre scans and playlist lookups share a process-wide request budget.
        if self.base == BASE {
            use std::{sync::Mutex, time::Instant};
            static LAST: Mutex<Option<Instant>> = Mutex::new(None);
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(start) = *last {
                std::thread::sleep(Duration::from_millis(1100).saturating_sub(start.elapsed()));
            }
            *last = Some(Instant::now());
        }
        let resp = string_http::HTTP.get(url.as_str(), Duration::from_secs(12), 0, |r| {
            r.header("User-Agent", AGENT)
                .header("Accept", "application/json")
                .config()
                .http_status_as_error(false)
                .build()
        });
        let mut response = match resp {
            Ok(r) => r,
            Err(e) => return MbLookup::Failed(e.to_string()),
        };
        let status = response.status().as_u16();
        if status == 404 {
            return MbLookup::NotFound;
        }
        if status == 503 || status == 429 {
            return MbLookup::Busy;
        }
        if !(200..300).contains(&status) {
            return MbLookup::Failed(format!("MusicBrainz answered {status}"));
        }
        match response.body_mut().read_json::<Value>() {
            Ok(v) => MbLookup::Found(v),
            Err(e) => MbLookup::Failed(e.to_string()),
        }
    }

    /// Find the best matching recording + artist MBID and any inline tags/genres.
    pub fn find_recording(&self, artist: &str, title: &str) -> MbLookup<MbRecording> {
        let clean_title = without_brackets(title);
        let title_q = if clean_title.is_empty() {
            title.trim()
        } else {
            clean_title.as_str()
        };
        if artist.trim().is_empty() || title_q.is_empty() {
            return MbLookup::NotFound;
        }
        let esc = |s: &str| s.replace('"', " ");
        let lucene = format!(
            "recording:\"{}\" AND artist:\"{}\"",
            esc(title_q),
            esc(artist.trim())
        );
        let json = match self.get("recording/", &[("query", &lucene), ("limit", "3")]) {
            MbLookup::Found(v) => v,
            MbLookup::NotFound => return MbLookup::NotFound,
            MbLookup::Busy => return MbLookup::Busy,
            MbLookup::Failed(e) => return MbLookup::Failed(e),
        };
        let Some(recs) = json["recordings"].as_array() else {
            return MbLookup::NotFound;
        };
        let Some(best) = recs.iter().find(|r| r["score"].as_u64().unwrap_or(0) >= 80) else {
            return MbLookup::NotFound;
        };
        let Some(recording_mbid) = best["id"].as_str().map(str::to_string) else {
            return MbLookup::NotFound;
        };
        let artist_mbid = best["artist-credit"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|c| c["artist"]["id"].as_str())
            .map(str::to_string);
        let genres = extract_genres_and_tags(best);
        MbLookup::Found(MbRecording {
            recording_mbid,
            artist_mbid,
            genres,
        })
    }

    pub fn recording_info(&self, id: &str) -> MbLookup<(u32, Vec<String>)> {
        if !recording_id(id) {
            return MbLookup::NotFound;
        }
        let record = match self.get(&format!("recording/{id}"), &[("inc", "genres tags")]) {
            MbLookup::Found(record) => record,
            MbLookup::NotFound => return MbLookup::NotFound,
            MbLookup::Failed(e) => return MbLookup::Failed(e),
            MbLookup::Busy => return MbLookup::Busy,
        };
        let length = record["length"].as_u64().unwrap_or(0).saturating_add(500) / 1000;
        MbLookup::Found((
            u32::try_from(length).unwrap_or_default(),
            extract_genres_and_tags(&record),
        ))
    }

    /// Fetch official curated genres (and fallback tags) for an artist MBID.
    pub fn artist_genres(&self, artist_mbid: &str) -> MbLookup<Vec<String>> {
        if artist_mbid.trim().is_empty() {
            return MbLookup::NotFound;
        }
        match self.get(
            &format!("artist/{}", artist_mbid.trim()),
            &[("inc", "genres tags")],
        ) {
            MbLookup::Found(v) => {
                let genres = extract_genres_and_tags(&v);
                if genres.is_empty() {
                    MbLookup::NotFound
                } else {
                    MbLookup::Found(genres)
                }
            }
            MbLookup::NotFound => MbLookup::NotFound,
            MbLookup::Busy => MbLookup::Busy,
            MbLookup::Failed(e) => MbLookup::Failed(e),
        }
    }
}

impl Default for MusicBrainz {
    fn default() -> Self {
        Self::new()
    }
}

fn extract_genres_and_tags(v: &Value) -> Vec<String> {
    let collect = |key: &str| -> Vec<(String, i64)> {
        let mut list: Vec<(String, i64)> = v[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let name = item["name"].as_str()?.trim();
                let count = item["count"].as_i64().unwrap_or(0);
                (!name.is_empty() && count > 0).then(|| (name.to_string(), count))
            })
            .collect();
        list.sort_by(|a, b| b.1.cmp(&a.1));
        list
    };
    let mut out: Vec<String> = collect("genres").into_iter().map(|(n, _)| n).collect();
    if out.is_empty() {
        out = collect("tags").into_iter().map(|(n, _)| n).collect();
    }
    out
}
