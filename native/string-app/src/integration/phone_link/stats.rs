//! The phone's Stats page: what String's own Stats page reads (the listening, with the Spotify history where there is
//! one) as a small document the phone draws. Made on String's main loop when a phone asks, and kept a short while, so
//! nothing is worked out while no phone is looking.
use super::serve::{Reply, Req, Shared};
use crate::{model::norm, playback::Session};
use chrono::{NaiveDateTime, Weekday};
use serde::Serialize;
use std::{
    sync::{Arc, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};
use string_core::stats::{
    PeriodKind::{self, *},
    Track,
};

/// Rows in Top artists and Top songs.
const TOP: usize = 25;
/// How long a copy answers phones before a new one is made.
const FRESH: Duration = Duration::from_secs(30);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsOut {
    v: u32,
    /// The first day with listening, "2025-03-01"; none before any.
    since: Option<String>,
    /// Days in a row with a minute or more, today counted once it has one.
    streak: usize,
    /// The first day of the week where this PC is: "mon" or "sun".
    week_start: &'static str,
    periods: Vec<PeriodOut>,
    /// The last full Monday-to-Sunday week, as String's "Your week" recap shows it; none under ten minutes.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_week: Option<WeekOut>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WeekOut {
    /// Monday and Sunday.
    from: String,
    to: String,
    total: f64,
    /// The week before's total, when it had any listening.
    previous: Option<f64>,
    /// The top five artists and songs.
    artists: Vec<ArtistOut>,
    songs: Vec<SongOut>,
    /// Seconds per day, Monday first.
    days: Vec<f64>,
    busiest_day: usize,
    busiest_hour: usize,
    /// The most-listened song of the week never heard before it.
    new_song: Option<SongOut>,
    /// Opened or put off on the PC (`set.recapSeen`).
    seen: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PeriodOut {
    /// "day", "week", "month", "year" or "all".
    kind: &'static str,
    from: String,
    to: String,
    total: f64,
    /// The period before, for "last week 3 hr"; none for all time.
    previous: Option<f64>,
    phone: f64,
    spotify: f64,
    /// The chart: an hour of today, a day, or a month each.
    units: Vec<UnitOut>,
    /// The unit that is now.
    current: Option<usize>,
    /// When the listening happened, by hour of the day.
    hours: Vec<f64>,
    artists: Vec<ArtistOut>,
    songs: Vec<SongOut>,
}

#[derive(Serialize)]
struct UnitOut {
    from: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    hour: Option<u32>,
    seconds: f64,
}

#[derive(Serialize)]
struct ArtistOut {
    name: String,
    /// The library's artist, when there is one to open.
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    seconds: f64,
}

#[derive(Serialize)]
struct SongOut {
    /// The library's song, when it is still there to play.
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    title: String,
    artist: String,
    seconds: f64,
}

fn round1(s: f64) -> f64 {
    (s * 10.).round() / 10.
}

const KINDS: [(PeriodKind, &str); 5] = [
    (Day, "day"),
    (Week, "week"),
    (Month, "month"),
    (Year, "year"),
    (All, "all"),
];

/// The document, as String's Stats page would show it at `now`.
pub fn build(s: &Session, now: NaiveDateTime, week: Weekday) -> StatsOut {
    let merged = s.spotify_view().map(|layer| s.listening.merged(layer));
    let model = merged.as_ref().unwrap_or(&s.listening);
    let periods = KINDS
        .into_iter()
        .filter_map(|(kind, name)| {
            let p = model.period(kind, now, week)?;
            let range = model.range(p.from, p.to);
            let days = model.days();
            let previous = p
                .previous
                .map(|(f, t)| round1(days.range(f..=t).map(|(_, d)| d.s).sum()));
            let mut hours = vec![0.; 24];
            for (_, d) in days.range(p.from..=p.to) {
                for (h, s) in d.h.iter().enumerate() {
                    hours[h] += s;
                }
            }
            let units = p
                .units
                .iter()
                .zip(model.series(&p))
                .map(|(u, seconds)| UnitOut {
                    from: u.from.to_string(),
                    hour: u.hour,
                    seconds,
                })
                .collect();
            let artists = range
                .artists
                .into_iter()
                .take(TOP)
                .map(|(name, seconds)| artist_out(s, name, seconds))
                .collect();
            let songs = range
                .tracks
                .into_iter()
                .take(TOP)
                .map(|(t, seconds)| song_out(s, &t, seconds))
                .collect();
            Some(PeriodOut {
                kind: name,
                from: p.from.to_string(),
                to: p.to.to_string(),
                total: range.total,
                previous,
                phone: range.phone,
                spotify: range.spotify,
                units,
                current: p.current,
                hours: hours.into_iter().map(round1).collect(),
                artists,
                songs,
            })
        })
        .collect();
    let monday = string_core::stats::last_full_week(now.date());
    let last_week = model.recap(monday).map(|r| WeekOut {
        from: r.from.to_string(),
        to: r.to.to_string(),
        total: round1(r.total),
        previous: r.previous.map(round1),
        artists: r.artists.into_iter().map(|(name, seconds)| artist_out(s, name, seconds)).collect(),
        songs: r.songs.iter().map(|(t, seconds)| song_out(s, t, *seconds)).collect(),
        days: r.days.to_vec(),
        busiest_day: r.busiest_day,
        busiest_hour: r.busiest_hour,
        new_song: r.new_song.as_ref().map(|(t, seconds)| song_out(s, t, *seconds)),
        seen: s.setting("recapSeen").as_str() == Some(monday.to_string().as_str()),
    });
    StatsOut {
        v: 1,
        since: model.first_day().map(|d| d.to_string()),
        streak: model.streak(now.date()),
        week_start: if week == Weekday::Sun { "sun" } else { "mon" },
        periods,
        last_week,
    }
}

/// An artist as Stats lists it, with the library's key when there is a page to open.
fn artist_out(s: &Session, name: String, seconds: f64) -> ArtistOut {
    let key = norm(&name);
    let known = !name.is_empty() && s.models.catalog.artists.iter().any(|g| g.key == key);
    ArtistOut {
        name,
        key: known.then_some(key),
        seconds,
    }
}

/// A song as Stats lists it: under the library's names and with its id while it's there to play.
fn song_out(s: &Session, t: &Track, seconds: f64) -> SongOut {
    let song = s.models.by_id.get(&t.0);
    let (title, artist) = song.map_or((t.1.clone(), t.2.clone()), |x| (x.title.clone(), x.artist.clone()));
    SongOut {
        id: song.map(|x| x.id.clone()),
        title,
        artist,
        seconds,
    }
}

/// Makes a new copy when a phone has asked for one (`PhoneLink::tick`, on String's main loop).
pub fn refresh(shared: &Shared, s: &Session) {
    if !shared.stats_wanted.swap(false, Ordering::Relaxed) {
        return;
    }
    let out = build(
        s,
        chrono::Local::now().naive_local(),
        crate::screens::stats::week_start(),
    );
    match serde_json::to_vec(&out) {
        Ok(body) => *shared.stats.lock().unwrap() = Some((Instant::now(), Arc::new(body))),
        Err(e) => shared.log_once(
            "stats",
            format!("Stats for the phone could not be made: {e}"),
        ),
    }
}

fn reply(body: &Arc<Vec<u8>>) -> Reply {
    Reply {
        status: 200,
        headers: vec![("Content-Type", "application/json".into())],
        body: body.to_vec(),
    }
}

/// `GET /v1/stats`: the last copy while it's fresh; else String is asked for a new one, and the phone gets it once
/// made (or the last one, if String is too busy to make it in time).
pub(super) fn answer(req: &Req, shared: &Shared, now: i64) -> Reply {
    let known = req
        .token
        .as_deref()
        .and_then(|t| shared.phones.lock().unwrap().authorize(t, now));
    if known.is_none() {
        return Reply::error(401, "This phone isn't paired with String.");
    }
    if let Some((at, body)) = shared.stats.lock().unwrap().as_ref()
        && at.elapsed() < FRESH
    {
        return reply(body);
    }
    let asked = Instant::now();
    shared.stats_wanted.store(true, Ordering::Relaxed);
    if let Some(ctx) = shared.ctx.lock().unwrap().as_ref() {
        ctx.request_repaint();
    }
    while asked.elapsed() < shared.wait {
        thread::sleep(Duration::from_millis(25));
        if let Some((at, body)) = shared.stats.lock().unwrap().as_ref()
            && *at >= asked
        {
            return reply(body);
        }
    }
    match shared.stats.lock().unwrap().as_ref() {
        Some((_, body)) => reply(body),
        None => Reply::error(503, "String is busy. The phone will try again."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integration::phone_link::fixture;
    use chrono::{Duration as Days, NaiveDate};
    use serde_json::{Value, json};
    use string_core::stats::Track;

    fn at(y: i32, mo: u32, d: u32, h: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, mo, d)
            .unwrap()
            .and_hms_opt(h, 0, 0)
            .unwrap()
    }

    #[test]
    fn the_week_counts_its_days_hours_artists_and_songs() {
        let mut s = fixture::session(json!({}));
        let one = s.models.songs[0].clone();
        let two = s.models.songs[1].clone();
        let now = at(2026, 12, 3, 20); // a Thursday
        s.listening.add_imported(
            &Track(one.clone(), "One".into(), "Artist".into()),
            600.,
            at(2026, 12, 1, 9),
            "",
        );
        s.listening.add_imported(
            &Track(two.clone(), "Two".into(), "Artist".into()),
            300.,
            at(2026, 12, 3, 21),
            "",
        );
        s.listening.add_imported(
            &Track("gone".into(), "Old".into(), "Someone".into()),
            120.,
            at(2026, 11, 25, 10),
            "",
        );
        let out: Value = serde_json::to_value(build(&s, now, Weekday::Mon)).unwrap();
        assert_eq!(out["v"], 1);
        assert_eq!(out["weekStart"], "mon");
        assert_eq!(out["since"], "2026-11-25");
        let week = &out["periods"][1];
        assert_eq!(week["kind"], "week");
        assert_eq!(week["from"], "2026-11-30");
        assert_eq!(week["to"], "2026-12-06");
        assert_eq!(week["total"], 900.);
        assert_eq!(week["previous"], 120.);
        assert_eq!(week["current"], 3);
        assert_eq!(week["units"].as_array().unwrap().len(), 7);
        assert_eq!(week["units"][1]["seconds"], 600.);
        assert_eq!(week["hours"][9], 600.);
        assert_eq!(week["hours"][21], 300.);
        assert_eq!(week["artists"][0]["name"], "Artist");
        assert_eq!(week["artists"][0]["key"], norm("Artist"));
        assert_eq!(week["songs"][0]["id"], one);
        assert_eq!(week["songs"][0]["title"], "One");
        let all = &out["periods"][4];
        assert_eq!(all["kind"], "all");
        assert!(all["previous"].is_null());
        let old = all["songs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["title"] == "Old")
            .unwrap();
        assert!(
            old.get("id").is_none(),
            "a song no longer in the library has nothing to play"
        );
        let someone = all["artists"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == "Someone")
            .unwrap();
        assert!(
            someone.get("key").is_none(),
            "an artist not in the library has no page"
        );
    }

    #[test]
    fn last_week_comes_as_a_recap_with_its_new_find() {
        let mut s = fixture::session(json!({}));
        let one = s.models.songs[0].clone();
        let two = s.models.songs[1].clone();
        let track = |id: &str, title: &str| Track(id.into(), title.into(), "Artist".into());
        // Heard before last week, so not a new find.
        s.listening.add_imported(&track(&one, "One"), 60., at(2026, 11, 20, 9), "");
        // Last week (Monday 23 to Sunday 29 November): One most, Two new.
        s.listening.add_imported(&track(&one, "One"), 900., at(2026, 11, 24, 21), "");
        s.listening.add_imported(&track(&two, "Two"), 400., at(2026, 11, 28, 10), "");
        let now = at(2026, 12, 3, 20);
        let out: Value = serde_json::to_value(build(&s, now, Weekday::Mon)).unwrap();
        let week = &out["lastWeek"];
        assert_eq!(week["from"], "2026-11-23");
        assert_eq!(week["to"], "2026-11-29");
        assert_eq!(week["total"], 1300.);
        assert_eq!(week["previous"], 60.);
        assert_eq!(week["days"], json!([0., 900., 0., 0., 0., 400., 0.]));
        assert_eq!(week["busiestDay"], 1);
        assert_eq!(week["busiestHour"], 21);
        assert_eq!(week["artists"][0]["name"], "Artist");
        assert_eq!(week["songs"][0]["id"], one);
        assert_eq!(week["songs"][1]["id"], two);
        assert_eq!(week["newSong"]["id"], two);
        assert_eq!(week["newSong"]["seconds"], 400.);
        assert_eq!(week["seen"], false);

        let mut seen = fixture::session(json!({"set": {"recapSeen": "2026-11-23"}}));
        seen.listening = s.listening.clone();
        let out: Value = serde_json::to_value(build(&seen, now, Weekday::Mon)).unwrap();
        assert_eq!(out["lastWeek"]["seen"], true);

        // Under ten minutes: no recap.
        let quiet = fixture::session(json!({}));
        let out: Value = serde_json::to_value(build(&quiet, now, Weekday::Mon)).unwrap();
        assert!(out.get("lastWeek").is_none());
    }

    #[test]
    fn today_is_charted_by_hour_and_the_streak_counts_days_in_a_row() {
        let mut s = fixture::session(json!({}));
        let one = s.models.songs[0].clone();
        let now = at(2026, 12, 3, 20);
        for back in 0..3 {
            s.listening.add_imported(
                &Track(one.clone(), "One".into(), "Artist".into()),
                90.,
                now - Days::days(back),
                "",
            );
        }
        let out: Value = serde_json::to_value(build(&s, now, Weekday::Sun)).unwrap();
        assert_eq!(out["weekStart"], "sun");
        assert_eq!(out["streak"], 3);
        let day = &out["periods"][0];
        assert_eq!(day["units"].as_array().unwrap().len(), 24);
        assert_eq!(day["units"][20]["hour"], 20);
        assert_eq!(day["units"][20]["seconds"], 90.);
        assert_eq!(day["current"], 20);
    }

    #[test]
    fn a_fresh_copy_answers_at_once_and_an_unpaired_phone_gets_nothing() {
        use super::super::{phones::Phones, serve::route};
        use string_platform::errors_log::ErrorLog;
        const NOW: i64 = 1_764_806_400_000;
        let dir = tempfile::tempdir().unwrap();
        let (phones, _) = Phones::load(dir.path());
        let lyrics = string_lyrics::Lyrics::with_base_url(dir.path(), "http://127.0.0.1:0");
        let sh = Shared::new(
            phones,
            dir.path().join("navidrome.db"),
            Arc::new(ErrorLog::new(dir.path())),
            lyrics,
        );
        let req = |method: &str, path: &str, token: Option<&str>, body: Vec<u8>| Req {
            peer: "100.64.0.9".parse().unwrap(),
            method: method.into(),
            path: path.into(),
            token: token.map(str::to_string),
            if_none_match: None,
            gzip: false,
            body,
        };
        let code = sh.phones.lock().unwrap().new_code(NOW);
        let pair = serde_json::to_vec(&json!({"code": code, "name": "iPhone"})).unwrap();
        let paired: Value =
            serde_json::from_slice(&route(&req("POST", "/v1/pair", None, pair), &sh, NOW).body)
                .unwrap();
        let token = paired["token"].as_str().unwrap().to_string();
        *sh.stats.lock().unwrap() = Some((Instant::now(), Arc::new(b"{\"v\":1}".to_vec())));
        let reply = route(&req("GET", "/v1/stats", Some(&token), vec![]), &sh, NOW);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body, b"{\"v\":1}");
        assert!(
            !sh.stats_wanted.load(Ordering::Relaxed),
            "a fresh copy asks String for nothing"
        );
        assert_eq!(
            route(&req("GET", "/v1/stats", None, vec![]), &sh, NOW).status,
            401
        );
        assert_eq!(
            route(&req("POST", "/v1/stats", Some(&token), vec![]), &sh, NOW).status,
            405
        );
    }

    #[test]
    fn a_phone_asking_gets_the_copy_string_makes_for_it() {
        use super::super::{phones::Phones, serve::route};
        use string_platform::errors_log::ErrorLog;
        const NOW: i64 = 1_764_806_400_000;
        let dir = tempfile::tempdir().unwrap();
        let (phones, _) = Phones::load(dir.path());
        let lyrics = string_lyrics::Lyrics::with_base_url(dir.path(), "http://127.0.0.1:0");
        let sh = Arc::new(Shared::new(
            phones,
            dir.path().join("navidrome.db"),
            Arc::new(ErrorLog::new(dir.path())),
            lyrics,
        ));
        let code = sh.phones.lock().unwrap().new_code(NOW);
        let pair = Req {
            peer: "100.64.0.9".parse().unwrap(),
            method: "POST".into(),
            path: "/v1/pair".into(),
            token: None,
            if_none_match: None,
            gzip: false,
            body: serde_json::to_vec(&json!({"code": code, "name": "iPhone"})).unwrap(),
        };
        let paired: Value = serde_json::from_slice(&route(&pair, &sh, NOW).body).unwrap();
        let token = paired["token"].as_str().unwrap().to_string();
        let asking = {
            let sh = sh.clone();
            thread::spawn(move || {
                let ask = Req {
                    peer: "100.64.0.9".parse().unwrap(),
                    method: "GET".into(),
                    path: "/v1/stats".into(),
                    token: Some(token),
                    if_none_match: None,
                    gzip: false,
                    body: vec![],
                };
                route(&ask, &sh, NOW)
            })
        };
        let s = fixture::session(json!({}));
        let started = Instant::now();
        while !sh.stats_wanted.load(Ordering::Relaxed) && started.elapsed() < Duration::from_secs(5)
        {
            thread::sleep(Duration::from_millis(5));
        }
        refresh(&sh, &s);
        let reply = asking.join().unwrap();
        assert_eq!(reply.status, 200);
        let v: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(v["periods"].as_array().unwrap().len(), 5);
    }
}
