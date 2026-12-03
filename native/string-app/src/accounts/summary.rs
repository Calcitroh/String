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
    total: u64,
    periods: [u64; 3],
    listening: Option<Listening>,
    names: BTreeMap<String, [String; 3]>,
}

impl Source {
    pub fn capture(s: &Session, selected: &[String]) -> Self {
        let ranks = selected
            .iter()
            .any(|key| matches!(key.as_str(), "songs" | "artists" | "albums"));
        let today = Local::now().date_naive();
        let starts = [
            today
                .checked_sub_days(Days::new(today.weekday().num_days_from_monday() as u64))
                .unwrap_or(today),
            today.with_day(1).unwrap_or(today),
            today.with_ordinal(1).unwrap_or(today),
        ];
        let mut total = 0.;
        let mut periods = [0.; 3];
        let mut rankable = ranks;
        if selected.iter().any(|field| field != "library") {
            for (date, day) in s.listening.days().range(..=today) {
                let phone = day.p.unwrap_or(0.);
                let desktop = day.s - phone - day.sp;
                total += desktop;
                for (period, start) in periods.iter_mut().zip(starts) {
                    if *date >= start {
                        *period += desktop;
                    }
                }
                if phone > 0. || day.sp > 0. {
                    rankable = false;
                }
            }
        }
        let names = if rankable {
            s.listening
                .tracks()
                .filter_map(|heard| {
                    let song = s.models.by_id.get(&heard.0)?;
                    let track = s.library.tracks.get(song.library_index)?;
                    Some((
                        heard.0.clone(),
                        [
                            tag(&track.tags.title).unwrap_or_default().into(),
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
            total: minutes(total),
            periods: periods.map(minutes),
            listening: rankable.then(|| s.listening.clone()),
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
    if has("total") {
        out.insert("total".into(), source.total.into());
    }
    if has("periods") {
        out.insert("periods".into(), json!(source.periods));
    }
    let Some(listening) = &source.listening else {
        return Value::Object(out);
    };
    let today = Local::now().date_naive();
    let all = listening.range(listening.first_day().unwrap_or(today), today);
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
            if !title.is_empty() {
                *songs.entry(vec![title, artist]).or_insert(0.) += seconds;
            }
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

    #[test]
    fn time_only_sharing_needs_no_copy_of_track_history() {
        let mut session = Session::new(Default::default(), Default::default(), Default::default());
        let track = string_core::stats::Track("id".into(), "Song".into(), "Artist".into());
        let now = Local::now().naive_local();
        for _ in 0..6 {
            session.listening.add(&track, 20., now);
            session.listening.add_phone(&track, 20., now);
        }
        let fields = vec!["total".into(), "periods".into()];
        let source = Source::capture(&session, &fields);
        assert!(source.listening.is_none() && source.names.is_empty());
        assert_eq!(
            build(&source, &fields),
            json!({"total":2,"periods":[2,2,2]})
        );
    }
}
