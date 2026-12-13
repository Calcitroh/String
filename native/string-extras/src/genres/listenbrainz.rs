//! ListenBrainz Labs keyless similarity queries (similar artists & similar recordings).
//! Used for multi-source consensus in Discover New so weak/random suggestions are rejected.

use serde_json::Value;
use std::time::Duration;
use url::Url;

const BASE: &str = "https://labs.api.listenbrainz.org/";
const AGENT: &str = concat!(
    "String/",
    env!("CARGO_PKG_VERSION"),
    " ( https://github.com/Calcitroh/String )"
);

pub const SIMILAR_ARTISTS_ALGO: &str =
    "session_based_days_7500_session_300_contribution_5_threshold_10_limit_100_filter_True_skip_30";
pub const SIMILAR_RECORDINGS_ALGO: &str = "session_based_days_7500_session_300_contribution_5_threshold_15_limit_50_skip_30_top_n_listeners_1000";

#[derive(Debug, Clone, PartialEq)]
pub struct SimilarArtist {
    pub mbid: String,
    pub name: String,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SimilarRecording {
    pub album: String,
    pub mbid: String,
    pub title: String,
    pub artist: String,
    pub score: f64,
}

pub struct ListenBrainz {
    base: String,
}

impl ListenBrainz {
    pub fn new() -> Self {
        Self::with_base(BASE)
    }
    pub fn with_base(base: &str) -> Self {
        let mut b = base.trim_end_matches('/').to_string();
        b.push('/');
        Self { base: b }
    }

    fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        let mut url = Url::parse(&format!("{}{}", self.base, path.trim_start_matches('/')))
            .map_err(|e| e.to_string())?;
        url.query_pairs_mut().extend_pairs(query);
        let mut res = string_http::HTTP
            .get(url.as_str(), Duration::from_secs(12), 0, |r| {
                r.header("User-Agent", AGENT)
                    .header("Accept", "application/json")
                    .config()
                    .http_status_as_error(false)
                    .build()
            })
            .map_err(|e| e.to_string())?;
        let status = res.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(format!("ListenBrainz answered {status}"));
        }
        res.body_mut().read_json().map_err(|e| e.to_string())
    }

    pub fn similar_artists(&self, artist_mbids: &[String]) -> Result<Vec<SimilarArtist>, String> {
        if artist_mbids.is_empty() {
            return Ok(Vec::new());
        }
        let joined = artist_mbids.join(",");
        let json = self.get(
            "similar-artists/json",
            &[
                ("artist_mbids", &joined),
                ("algorithm", SIMILAR_ARTISTS_ALGO),
            ],
        )?;
        Ok(json
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                let mbid = v["artist_mbid"].as_str()?.to_string();
                let name = v["name"].as_str()?.to_string();
                let score = v["score"].as_f64().unwrap_or(0.0);
                Some(SimilarArtist { mbid, name, score })
            })
            .collect())
    }

    pub fn similar_recordings(
        &self,
        recording_mbids: &[String],
    ) -> Result<Vec<SimilarRecording>, String> {
        if recording_mbids.is_empty() {
            return Ok(Vec::new());
        }
        let joined = recording_mbids.join(",");
        let json = self.get(
            "similar-recordings/json",
            &[
                ("recording_mbids", &joined),
                ("algorithm", SIMILAR_RECORDINGS_ALGO),
            ],
        )?;
        Ok(json
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                let mbid = v["recording_mbid"].as_str()?.to_string();
                let title = v["recording_name"].as_str()?.to_string();
                let artist = v["artist_credit_name"].as_str()?.to_string();
                let score = v["score"].as_f64().unwrap_or(0.0);
                Some(SimilarRecording {
                    album: v["release_name"].as_str().unwrap_or_default().to_owned(),
                    mbid,
                    title,
                    artist,
                    score,
                })
            })
            .collect())
    }
}

impl Default for ListenBrainz {
    fn default() -> Self {
        Self::new()
    }
}
