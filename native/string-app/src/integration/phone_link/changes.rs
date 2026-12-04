//! Changes made on a phone (likes, playlists, listening), applied in the order they were made, each once.
//!
//! Each phone install numbers its changes. String keeps, per install, the last number it applied, in the same file
//! as what the change wrote: `phoneApplied` in state.json for likes, playlists and plays, `phoneHeard` in
//! listening.json for listening time. A batch sent again, or a crash between the two files' saves, counts nothing
//! twice. Likes and playlist songs follow the newest change, wherever it was made (`unliked`, a playlist's
//! `removed`).
use crate::playback::Session;
use chrono::NaiveDateTime;
use serde::Deserialize;

/// One phone install's changes, as `POST /v1/changes` sends them.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Batch {
    pub device: String,
    pub changes: Vec<Change>,
}

/// One change: its number on the phone, the phone's time in ms (for a play, when it started), and what it was.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Change {
    pub seq: u64,
    pub at: i64,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Kind {
    Like {
        song: String,
    },
    Unlike {
        song: String,
    },
    /// The phone makes the playlist's id, so later changes can name it.
    NewPlaylist {
        playlist: String,
        name: String,
    },
    Add {
        playlist: String,
        song: String,
    },
    Remove {
        playlist: String,
        song: String,
    },
    /// One play: the seconds heard and whether it counts as a play. The names are used when String doesn't know
    /// the song.
    Heard {
        song: String,
        title: String,
        artist: String,
        seconds: f64,
        counted: bool,
    },
}

/// What a batch came to: the last number now dealt with (the phone drops its changes up to it), and the changes
/// passed over, with why.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub applied: u64,
    pub skipped: Vec<(u64, String)>,
}

/// Applies `batch` to the session, each change once.
pub fn apply(_s: &mut Session, _batch: &Batch) -> Outcome {
    Outcome::default()
}

/// A play's seconds from `start`, split where the hour turns, so each hour of Stats gets its own part.
fn split_hours(_start: NaiveDateTime, _seconds: f64) -> Vec<(NaiveDateTime, f64)> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integration::phone_link::fixture;
    use chrono::{Local, NaiveDate, TimeZone};
    use serde_json::{Value, json};
    use string_core::stats::Track;

    const ONE: &str = r"d:\music\a\b\01 one.flac";
    const TWO: &str = r"d:\music\a\b\02 two.flac";
    const LIST: &str = "00000000000000a1";

    fn batch(changes: Value) -> Batch {
        serde_json::from_value(json!({"device": "phone-a", "changes": changes})).unwrap()
    }

    /// Ten in the morning on a made-up day, in ms, on this PC's clock.
    fn morning(minute: u32, second: u32) -> i64 {
        Local.with_ymd_and_hms(2026, 12, 4, 10, minute, second).unwrap().timestamp_millis()
    }

    fn day(s: &Session) -> (f64, Option<f64>) {
        let d = &s.listening.days()[&NaiveDate::from_ymd_opt(2026, 12, 4).unwrap()];
        (d.s, d.p)
    }

    fn items(s: &Session, list: &str) -> Vec<String> {
        s.playlist_entries(list).into_iter().map(|(_, id, _)| id).collect()
    }

    #[test]
    fn like_and_unlike_apply() {
        let mut s = fixture::session(json!({}));
        let out = apply(
            &mut s,
            &batch(json!([
                {"seq": 1, "at": 100, "kind": "like", "song": ONE},
                {"seq": 2, "at": 200, "kind": "like", "song": TWO},
                {"seq": 3, "at": 300, "kind": "unlike", "song": ONE},
            ])),
        );
        assert_eq!(out, Outcome { applied: 3, skipped: vec![] });
        assert!(s.field("liked").get(ONE).is_none());
        assert_eq!(s.field("liked")[TWO], 200);
        assert_eq!(s.field("unliked")[ONE], 300);
        assert_eq!(s.field("phoneApplied")["phone-a"], 3);
    }

    #[test]
    fn an_old_like_leaves_a_newer_unlike() {
        let mut s = fixture::session(json!({"unliked": {ONE: 500}}));
        let out = apply(&mut s, &batch(json!([{"seq": 1, "at": 400, "kind": "like", "song": ONE}])));
        assert_eq!(out, Outcome { applied: 1, skipped: vec![] });
        assert!(s.field("liked").get(ONE).is_none());
    }

    #[test]
    fn an_old_unlike_leaves_a_newer_like() {
        let mut s = fixture::session(json!({"liked": {ONE: 500}}));
        apply(&mut s, &batch(json!([{"seq": 1, "at": 400, "kind": "unlike", "song": ONE}])));
        assert_eq!(s.field("liked")[ONE], 500);
    }

    #[test]
    fn a_new_playlist_keeps_the_phones_id_and_order() {
        let mut s = fixture::session(json!({}));
        apply(
            &mut s,
            &batch(json!([
                {"seq": 1, "at": 100, "kind": "newPlaylist", "playlist": LIST, "name": "Road trip"},
                {"seq": 2, "at": 101, "kind": "add", "playlist": LIST, "song": ONE},
                {"seq": 3, "at": 102, "kind": "add", "playlist": LIST, "song": TWO},
            ])),
        );
        let list = &s.field("playlists")[0];
        assert_eq!(list["id"], LIST);
        assert_eq!(list["name"], "Road trip");
        assert_eq!(list["created"], 100);
        assert_eq!(items(&s, LIST), [ONE, TWO]);
    }

    #[test]
    fn an_old_remove_leaves_a_song_added_again() {
        let mut s = fixture::session(json!({"playlists": [
            {"id": "p", "name": "Bay", "created": 1, "updated": 1, "items": [{"id": ONE, "at": 500}]},
        ]}));
        apply(&mut s, &batch(json!([{"seq": 1, "at": 400, "kind": "remove", "playlist": "p", "song": ONE}])));
        assert_eq!(items(&s, "p"), [ONE]);
        apply(&mut s, &batch(json!([{"seq": 2, "at": 600, "kind": "remove", "playlist": "p", "song": ONE}])));
        assert!(items(&s, "p").is_empty());
        assert_eq!(s.field("playlists")[0]["removed"][ONE], 600);
    }

    #[test]
    fn an_old_add_leaves_a_song_removed_later() {
        let mut s = fixture::session(json!({"playlists": [
            {"id": "p", "name": "Bay", "created": 1, "updated": 1, "items": [], "removed": {ONE: 500}},
        ]}));
        apply(&mut s, &batch(json!([{"seq": 1, "at": 400, "kind": "add", "playlist": "p", "song": ONE}])));
        assert!(items(&s, "p").is_empty());
        apply(&mut s, &batch(json!([{"seq": 2, "at": 600, "kind": "add", "playlist": "p", "song": ONE}])));
        assert_eq!(items(&s, "p"), [ONE]);
        assert!(s.field("playlists")[0]["removed"].get(ONE).is_none());
    }

    #[test]
    fn a_missing_playlist_is_skipped_and_said() {
        let mut s = fixture::session(json!({}));
        let out = apply(
            &mut s,
            &batch(json!([
                {"seq": 1, "at": 100, "kind": "add", "playlist": "gone", "song": ONE},
                {"seq": 2, "at": 101, "kind": "remove", "playlist": "gone", "song": ONE},
                {"seq": 3, "at": 102, "kind": "like", "song": ONE},
            ])),
        );
        let why = "That playlist is gone from String.".to_string();
        assert_eq!(out, Outcome { applied: 3, skipped: vec![(1, why.clone()), (2, why)] });
        assert_eq!(s.field("liked")[ONE], 102);
    }

    #[test]
    fn heard_counts_phone_seconds_and_a_play() {
        let mut s = fixture::session(json!({}));
        apply(
            &mut s,
            &batch(json!([{"seq": 1, "at": morning(0, 0), "kind": "heard", "song": ONE, "title": "One",
                "artist": "Artist", "seconds": 61.5, "counted": true}])),
        );
        assert_eq!(day(&s), (61.5, Some(61.5)));
        assert_eq!(s.field("plays")[ONE][0], 1);
        assert!(s.listening_dirty);
        assert_eq!(s.listening.top_field("phoneHeard"), Some(&json!({"phone-a": 1})));
    }

    #[test]
    fn a_short_listen_is_no_play() {
        let mut s = fixture::session(json!({}));
        apply(
            &mut s,
            &batch(json!([{"seq": 1, "at": morning(0, 0), "kind": "heard", "song": ONE, "title": "One",
                "artist": "Artist", "seconds": 12.0, "counted": false}])),
        );
        assert_eq!(day(&s), (12., Some(12.)));
        assert!(s.field("plays").get(ONE).is_none());
    }

    #[test]
    fn split_hours_at_the_boundary() {
        let at = |h, m, sec| NaiveDate::from_ymd_opt(2026, 12, 4).unwrap().and_hms_opt(h, m, sec).unwrap();
        assert_eq!(split_hours(at(10, 59, 30), 90.), [(at(10, 59, 30), 30.), (at(11, 0, 0), 60.)]);
        assert_eq!(split_hours(at(10, 0, 0), 12.5), [(at(10, 0, 0), 12.5)]);
        assert!(split_hours(at(10, 0, 0), 0.).is_empty());
    }

    #[test]
    fn a_resent_batch_changes_nothing() {
        let mut s = fixture::session(json!({}));
        let sent = batch(json!([
            {"seq": 1, "at": 100, "kind": "newPlaylist", "playlist": LIST, "name": "Road trip"},
            {"seq": 2, "at": 101, "kind": "add", "playlist": LIST, "song": ONE},
            {"seq": 3, "at": morning(0, 0), "kind": "heard", "song": ONE, "title": "One", "artist": "Artist",
                "seconds": 40.0, "counted": true},
        ]));
        assert_eq!(apply(&mut s, &sent).applied, 3);
        assert_eq!(apply(&mut s, &sent), Outcome { applied: 3, skipped: vec![] });
        assert_eq!(s.field("playlists").as_array().unwrap().len(), 1);
        assert_eq!(items(&s, LIST), [ONE]);
        assert_eq!(s.field("plays")[ONE][0], 1);
        assert_eq!(day(&s).0, 40.);
        assert_eq!(apply(&mut s, &batch(json!([]))).applied, 3, "an empty batch says the mark");
    }

    /// String saved state.json (mark 5) but not listening.json (mark 3) before it stopped: the phone sends 1 to 5
    /// again, and only the listening of 4 and 5 is still to count.
    #[test]
    fn after_a_crash_between_saves_nothing_counts_twice() {
        let mut s = fixture::session(json!({"phoneApplied": {"phone-a": 5}}));
        s.listening.set_top_field("phoneHeard", json!({"phone-a": 3}));
        let heard = |seq: u64, seconds: f64| {
            json!({"seq": seq, "at": morning(seq as u32, 0), "kind": "heard", "song": ONE, "title": "One",
                "artist": "Artist", "seconds": seconds, "counted": true})
        };
        let out = apply(
            &mut s,
            &batch(json!([
                {"seq": 1, "at": 100, "kind": "like", "song": ONE},
                {"seq": 2, "at": 200, "kind": "like", "song": TWO},
                {"seq": 3, "at": 300, "kind": "unlike", "song": TWO},
                heard(4, 10.),
                heard(5, 20.),
            ])),
        );
        assert_eq!(out.applied, 5);
        assert_eq!(day(&s).0, 30.);
        assert!(s.field("plays").get(ONE).is_none(), "their plays were counted before");
        assert!(s.field("liked").get(ONE).is_none(), "likes were applied before");
        assert_eq!(s.listening.top_field("phoneHeard"), Some(&json!({"phone-a": 5})));
    }

    #[test]
    fn an_unknown_song_keeps_the_phones_names() {
        let mut s = fixture::session(json!({}));
        let gone = r"d:\music\elsewhere\gone.flac";
        apply(
            &mut s,
            &batch(json!([{"seq": 1, "at": morning(0, 0), "kind": "heard", "song": gone, "title": "Gone",
                "artist": "Elsewhere", "seconds": 30.0, "counted": false}])),
        );
        let wanted = Track(gone.into(), "Gone".into(), "Elsewhere".into());
        assert!(s.listening.tracks().any(|t| *t == wanted));
    }

    #[test]
    fn a_known_song_takes_strings_names() {
        let mut s = fixture::session(json!({}));
        apply(
            &mut s,
            &batch(json!([{"seq": 1, "at": morning(0, 0), "kind": "heard", "song": ONE, "title": "One (phone)",
                "artist": "Someone", "seconds": 30.0, "counted": false}])),
        );
        let wanted = Track(ONE.into(), "One".into(), "Artist".into());
        assert!(s.listening.tracks().any(|t| *t == wanted));
    }

    #[test]
    fn an_unknown_kind_is_unreadable() {
        let sent = json!({"device": "d", "changes": [{"seq": 1, "at": 1, "kind": "rename", "playlist": "p"}]});
        assert!(serde_json::from_value::<Batch>(sent).is_err());
    }
}
