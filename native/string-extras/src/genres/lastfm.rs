//! Last.fm's tags for a song or an artist (its `track.getTopTags` and `artist.getTopTags`). Only the artist and title
//! are sent, with the person's own API key.

use serde_json::Value;
use std::time::Duration;
use url::Url;

const BASE: &str = "https://ws.audioscrobbler.com/2.0/";
const AGENT: &str = concat!("String/", env!("CARGO_PKG_VERSION"));

pub struct LastFm {
    base: String,
    key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// Tag names with Last.fm's strength (0–100), strongest first as Last.fm gives them.
    Tags(Vec<(String, u32)>),
    /// Last.fm doesn't know it, or has no tags for it.
    NotFound,
    /// The key is wrong or suspended: no point asking again with it.
    BadKey,
    /// The server requires a subscription for this request.
    ProRequired,
    /// Couldn't ask (offline, busy, rate-limited): ask again another time.
    Failed(String),
}

impl LastFm {
    pub fn new(key: &str) -> Self {
        Self::with_base(BASE, key)
    }
    /// Another address in place of Last.fm's (tests: a fake on this PC).
    pub fn with_base(base: &str, key: &str) -> Self {
        Self {
            base: base.into(),
            key: key.trim().into(),
        }
    }
    pub fn base(&self) -> &str {
        &self.base
    }

    /// A song's tags; a title with brackets ("Song (Official Video)") is asked again without them before giving up.
    pub fn track_tags(&self, artist: &str, title: &str) -> Lookup {
        let first = self.ask(&[
            ("method", "track.gettoptags"),
            ("artist", artist),
            ("track", title),
            ("autocorrect", "1"),
        ]);
        let bare = without_brackets(title);
        if first != Lookup::NotFound || bare.is_empty() || bare == title.trim() {
            return first;
        }
        self.ask(&[
            ("method", "track.gettoptags"),
            ("artist", artist),
            ("track", &bare),
            ("autocorrect", "1"),
        ])
    }

    /// A song's tags, asked once with the title as it is (a caller that paces its asks does the bracket retry itself).
    pub fn track_tags_exact(&self, artist: &str, title: &str) -> Lookup {
        self.ask(&[
            ("method", "track.gettoptags"),
            ("artist", artist),
            ("track", title),
            ("autocorrect", "1"),
        ])
    }

    pub fn artist_tags(&self, artist: &str) -> Lookup {
        self.ask(&[
            ("method", "artist.gettoptags"),
            ("artist", artist),
            ("autocorrect", "1"),
        ])
    }

    /// Similar tracks from Last.fm (`track.getSimilar`), returning `(artist, title, match 0.0..=1.0)`.
    pub fn track_similar(&self, artist: &str, title: &str, limit: usize) -> Result<Vec<(String, String, f64)>, String> {
        if self.key.is_empty() || artist.trim().is_empty() || title.trim().is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 50).to_string();
        let mut url = Url::parse(&self.base).map_err(|e| e.to_string())?;
        url.query_pairs_mut()
            .append_pair("method", "track.getsimilar")
            .append_pair("artist", artist.trim())
            .append_pair("track", title.trim())
            .append_pair("autocorrect", "1")
            .append_pair("limit", &lim)
            .append_pair("api_key", &self.key)
            .append_pair("format", "json");
        let mut res = string_http::HTTP
            .get(url.as_str(), Duration::from_secs(10), 0, |r| {
                r.header("User-Agent", AGENT)
                    .config()
                    .http_status_as_error(false)
                    .build()
            })
            .map_err(|e| e.to_string())?;
        let text = res.body_mut().read_to_string().unwrap_or_default();
        let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if json.get("error").is_some() {
            return Ok(Vec::new());
        }
        let tracks = json["similartracks"]["track"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let name = t["name"].as_str()?.trim().to_string();
                let artist = t["artist"]["name"].as_str()?.trim().to_string();
                let m = t["match"]
                    .as_f64()
                    .or_else(|| t["match"].as_str()?.parse().ok())
                    .unwrap_or(0.0);
                (!name.is_empty() && !artist.is_empty()).then_some((artist, name, m))
            })
            .collect();
        Ok(tracks)
    }

    fn ask(&self, query: &[(&str, &str)]) -> Lookup {
        let Ok(mut url) = Url::parse(&self.base) else {
            return Lookup::Failed("not an address".into());
        };
        url.query_pairs_mut()
            .extend_pairs(query)
            .append_pair("api_key", &self.key)
            .append_pair("format", "json");
        let answer = string_http::HTTP.get(url.as_str(), Duration::from_secs(10), 2, |r| {
            r.header("User-Agent", AGENT)
                .config()
                .http_status_as_error(false)
                .build()
        });
        let mut response = match answer {
            Ok(r) => r,
            Err(e) => return Lookup::Failed(e.to_string()),
        };
        let status = response.status().as_u16();
        let text = response.body_mut().read_to_string().unwrap_or_default();
        let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if let Some(code) = json["error"]
            .as_u64()
            .or_else(|| json["error"].as_str()?.parse().ok())
        {
            return match code {
                6 | 7 => Lookup::NotFound,
                10 | 26 => Lookup::BadKey,
                33 => Lookup::ProRequired,
                _ => Lookup::Failed(format!("Last.fm said error {code}")),
            };
        }
        if !(200..300).contains(&status) {
            return Lookup::Failed(format!("Last.fm answered {status}"));
        }
        let tag = &json["toptags"]["tag"];
        let list: Vec<&Value> = match tag {
            Value::Array(all) => all.iter().collect(),
            Value::Object(_) => vec![tag],
            _ => return Lookup::Failed("an answer String doesn't understand".into()),
        };
        let tags: Vec<(String, u32)> = list
            .iter()
            .filter_map(|t| {
                let name = t["name"].as_str()?.trim();
                let count = t["count"]
                    .as_u64()
                    .or_else(|| t["count"].as_str()?.trim().parse().ok())?;
                (!name.is_empty()).then(|| (name.to_string(), count.min(u32::MAX as u64) as u32))
            })
            .collect();
        if tags.is_empty() && !list.is_empty() {
            Lookup::Failed("unreadable Last.fm tags".into())
        } else if tags.is_empty() {
            Lookup::NotFound
        } else {
            Lookup::Tags(tags)
        }
    }
}

/// "Song (Official Video) [full ver.]" → "Song".
pub fn without_brackets(title: &str) -> String {
    let mut depth = 0usize;
    let mut out = String::new();
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
