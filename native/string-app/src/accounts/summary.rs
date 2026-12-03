use crate::playback::Session;
use chrono::{Datelike, Days, Local};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use string_core::stats::Listening;

pub const FIELDS: [(&str, &str); 6] = [
    ("total", "Total listening time"),
    ("songs", "Most-played songs"),
    ("artists", "Favorite artists"),
    ("albums", "Favorite albums"),
    ("periods", "Listening time by period"),
    ("library", "Library statistics"),
];

fn tag(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()
        && value.chars().count() <= 100
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\')))
    .then_some(value)
}

fn minutes(seconds: f64) -> u64 {
    (seconds / 60.).round().clamp(0., 9_999_999_999.) as u64
}

pub struct Source {
    counts: [usize; 3],
    listening: Option<Listening>,
    names: BTreeMap<String, [String; 3]>,
}

impl Source {
    pub fn capture(s: &Session, selected: &[String]) -> Self {
        let ranks = selected
            .iter()
            .any(|key| matches!(key.as_str(), "songs" | "artists" | "albums"));
        let names = if ranks {
            s.listening
                .tracks()
                .filter_map(|heard| {
                    let song = s.models.by_id.get(&heard.0)?;
                    let track = s.library.tracks.get(song.library_index)?;
                    Some((
                        heard.0.clone(),
                        [
                            tag(&track.tags.title)?.into(),
                            tag(&track.tags.artist)?.into(),
                            tag(&track.tags.album).unwrap_or_default().into(),
                        ],
                    ))
                })
                .collect()
        } else {
            BTreeMap::new()
        };
        Self {
            counts: [
                s.models.songs.len(),
                s.models.catalog.albums.len(),
                s.models.catalog.artists.len(),
            ],
            listening: selected
                .iter()
                .any(|key| key != "library")
                .then(|| s.listening.clone()),
            names,
        }
    }
}

pub fn build(source: &Source, selected: &[String]) -> Value {
    let has = |key: &str| selected.iter().any(|field| field == key);
    let mut out = Map::new();
    if has("library") {
        out.insert("library".into(), json!(source.counts));
    }
    if !FIELDS[..5].iter().any(|(key, _)| has(key)) {
        return Value::Object(out);
    }
    let Some(listening) = &source.listening else {
        return Value::Object(out);
    };
    let today = Local::now().date_naive();
    let all = listening.range(listening.first_day().unwrap_or(today), today);
    if has("total") {
        out.insert(
            "total".into(),
            minutes(all.total - all.phone - all.spotify).into(),
        );
    }
    if has("periods") {
        let starts = [
            today
                .checked_sub_days(Days::new(today.weekday().num_days_from_monday() as u64))
                .unwrap_or(today),
            today.with_day(1).unwrap_or(today),
            today.with_ordinal(1).unwrap_or(today),
        ];
        out.insert(
            "periods".into(),
            json!(starts.map(|start| {
                let period = listening.range(start, today);
                minutes(period.total - period.phone - period.spotify)
            })),
        );
    }
    // Older listening files merge phone and desktop ranks per day. The total
    // has its own phone subtotal, but those ranks cannot safely be separated.
    if all.phone == 0. && all.spotify == 0. && (has("songs") || has("artists") || has("albums")) {
        let mut songs = BTreeMap::new();
        let mut artists = BTreeMap::new();
        let mut albums = BTreeMap::new();
        for (heard, seconds) in &all.tracks {
            let Some([title, artist, album]) = source
                .names
                .get(&heard.0)
                .map(|names| names.each_ref().map(String::as_str))
            else {
                continue;
            };
            *songs.entry(vec![title, artist]).or_insert(0.) += seconds;
            *artists.entry(vec![artist]).or_insert(0.) += seconds;
            if !album.is_empty() {
                *albums.entry(vec![album, artist]).or_insert(0.) += seconds;
            }
        }
        for (key, ranks) in [("songs", songs), ("artists", artists), ("albums", albums)] {
            if has(key) {
                let mut rank: Vec<_> = ranks.into_iter().collect();
                rank.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                out.insert(
                    key.into(),
                    json!(
                        rank.into_iter()
                            .take(5)
                            .map(|(names, _)| names)
                            .collect::<Vec<_>>()
                    ),
                );
            }
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_like_and_oversized_fields_are_excluded() {
        assert_eq!(tag(" Normal title "), Some("Normal title"));
        assert_eq!(tag(r"C:\Music\secret"), None);
        assert_eq!(tag(&"x".repeat(101)), None);
        assert_eq!(tag("line\nbreak"), None);
    }
}
