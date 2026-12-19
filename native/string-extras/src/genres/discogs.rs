//! Discogs API lookup for human-curated styles & genres (requires the person's free personal access token).

use crate::genres::lastfm::without_brackets;
use serde_json::Value;
use std::time::Duration;
use url::Url;

const BASE: &str = "https://api.discogs.com/";
const AGENT: &str = concat!(
    "String/",
    env!("CARGO_PKG_VERSION"),
    " +https://github.com/Calcitroh/String"
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscogsLookup {
    /// Granular Discogs styles first, followed by broad genres.
    Styles(Vec<String>),
    NotFound,
    BadToken,
    Busy,
    Failed(String),
}

pub struct Discogs {
    base: String,
    token: String,
}

impl Discogs {
    pub fn new(token: &str) -> Self {
        Self::with_base(BASE, token)
    }
    pub fn with_base(base: &str, token: &str) -> Self {
        let mut b = base.trim_end_matches('/').to_string();
        b.push('/');
        Self {
            base: b,
            token: token.trim().into(),
        }
    }

    pub fn track_styles(&self, artist: &str, title: &str) -> DiscogsLookup {
        if self.token.is_empty() || artist.trim().is_empty() {
            return DiscogsLookup::NotFound;
        }
        let clean_title = without_brackets(title);
        let track = if clean_title.is_empty() {
            title.trim()
        } else {
            clean_title.as_str()
        };
        let Ok(mut url) = Url::parse(&format!("{}database/search", self.base)) else {
            return DiscogsLookup::Failed("invalid Discogs URL".into());
        };
        url.query_pairs_mut()
            .append_pair("artist", artist.trim())
            .append_pair("track", track)
            .append_pair("type", "release")
            .append_pair("per_page", "5");

        let auth = format!("Discogs token={}", self.token);
        let resp = string_http::HTTP.get(url.as_str(), Duration::from_secs(12), 0, |r| {
            r.header("User-Agent", AGENT)
                .header("Authorization", &auth)
                .config()
                .http_status_as_error(false)
                .build()
        });
        let mut response = match resp {
            Ok(r) => r,
            Err(e) => return DiscogsLookup::Failed(e.to_string()),
        };
        let status = response.status().as_u16();
        if status == 401 || status == 403 {
            return DiscogsLookup::BadToken;
        }
        if status == 429 {
            return DiscogsLookup::Busy;
        }
        if !(200..300).contains(&status) {
            return DiscogsLookup::Failed(format!("Discogs answered {status}"));
        }
        let Ok(json) = response.body_mut().read_json::<Value>() else {
            return DiscogsLookup::Failed("invalid Discogs JSON".into());
        };
        let Some(results) = json["results"].as_array() else {
            return DiscogsLookup::Failed("Discogs response missing results".into());
        };
        // Tally styles across top matching releases so single oddball compilations don't skew results.
        let mut style_counts: Vec<(String, u32)> = Vec::new();
        let mut genre_counts: Vec<(String, u32)> = Vec::new();
        for r in results {
            for s in r["style"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                let s = s.trim().to_string();
                if s.is_empty() {
                    continue;
                }
                match style_counts.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&s)) {
                    Some(e) => e.1 += 1,
                    None => style_counts.push((s, 1)),
                }
            }
            for g in r["genre"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                let g = g.trim().to_string();
                if g.is_empty() {
                    continue;
                }
                match genre_counts.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&g)) {
                    Some(e) => e.1 += 1,
                    None => genre_counts.push((g, 1)),
                }
            }
        }
        style_counts.sort_by(|a, b| b.1.cmp(&a.1));
        genre_counts.sort_by(|a, b| b.1.cmp(&a.1));
        let mut combined: Vec<String> = style_counts.into_iter().map(|(s, _)| s).collect();
        for (g, _) in genre_counts {
            if !combined.iter().any(|x| x.eq_ignore_ascii_case(&g)) {
                combined.push(g);
            }
        }
        if combined.is_empty() {
            DiscogsLookup::NotFound
        } else {
            DiscogsLookup::Styles(combined)
        }
    }
}
