//! A week's recap: the last full Monday-to-Sunday week's time, top artists and songs, days, hours and new find, from
//! the same listening Stats reads.

use super::{Listening, Track, round1};
use chrono::{Datelike, Days, NaiveDate};
use std::collections::HashSet;

/// A week with less listening than this gets no recap.
pub const MIN_SECONDS: f64 = 600.;

#[derive(Debug, Clone)]
pub struct Recap {
    /// Monday.
    pub from: NaiveDate,
    /// Sunday.
    pub to: NaiveDate,
    pub total: f64,
    /// The week before's total, when it had any listening.
    pub previous: Option<f64>,
    /// The top five artists, most first.
    pub artists: Vec<(String, f64)>,
    /// The top five songs, most first.
    pub songs: Vec<(Track, f64)>,
    /// Seconds per day, Monday first.
    pub days: [f64; 7],
    /// Seconds per hour of the day over the week.
    pub hours: [f64; 24],
    pub busiest_day: usize,
    pub busiest_hour: usize,
    /// The most-listened song of the week with no listening on any earlier day.
    pub new_song: Option<(Track, f64)>,
}

/// The Monday of the last full week before `today`'s.
pub fn last_full_week(today: NaiveDate) -> NaiveDate {
    let monday = today - Days::new(today.weekday().num_days_from_monday() as u64);
    monday - Days::new(7)
}

/// The first index of the largest value.
fn busiest(values: &[f64]) -> usize {
    let mut best = 0;
    for (i, v) in values.iter().enumerate() {
        if *v > values[best] {
            best = i;
        }
    }
    best
}

impl Listening {
    /// The recap of the week starting `monday`, if it had at least ten minutes of listening.
    pub fn recap(&self, monday: NaiveDate) -> Option<Recap> {
        let to = monday + Days::new(6);
        let week = self.range(monday, to);
        if week.total < MIN_SECONDS {
            return None;
        }
        let mut days = [0.; 7];
        let mut hours = [0.; 24];
        let mut heard: Vec<(usize, f64)> = Vec::new();
        for (date, day) in self.doc.days.dated.range(monday..=to) {
            days[(*date - monday).num_days() as usize] += day.s;
            for (h, s) in day.h.iter().enumerate() {
                hours[h] += s;
            }
            for (&i, &s) in &day.t {
                match heard.iter_mut().find(|(k, _)| *k == i) {
                    Some(row) => row.1 += s,
                    None => heard.push((i, s)),
                }
            }
        }
        let before: HashSet<usize> = self
            .doc
            .days
            .dated
            .range(..monday)
            .flat_map(|(_, d)| d.t.iter().filter(|(_, s)| **s > 0.).map(|(i, _)| *i))
            .collect();
        heard.sort_by(|a, b| b.1.total_cmp(&a.1));
        let new_song = heard
            .into_iter()
            .find(|(i, _)| !before.contains(i))
            .map(|(i, s)| (self.doc.tracks[i].names.clone(), round1(s)));
        let previous = self
            .range(monday - Days::new(7), monday - Days::new(1))
            .total;
        Some(Recap {
            from: monday,
            to,
            total: week.total,
            previous: (previous > 0.).then_some(previous),
            artists: week.artists.into_iter().take(5).collect(),
            songs: week.tracks.into_iter().take(5).collect(),
            busiest_day: busiest(&days),
            busiest_hour: busiest(&hours),
            days: days.map(round1),
            hours: hours.map(round1),
            new_song,
        })
    }
}
