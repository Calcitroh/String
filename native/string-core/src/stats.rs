//! Listening seconds indexed by local date, clock hour, artist and song.

mod period;
pub use period::{Period, PeriodKind, Unit};
mod recap;
pub use recap::{MIN_SECONDS, Recap, last_full_week};
mod seconds;
pub use seconds::Seconds;

use crate::{
    Fields, Shared,
    data::{array, object, take},
    slots::Slots,
};
use chrono::{NaiveDate, NaiveDateTime, Timelike};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error, ser::SerializeSeq};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Track(pub String, pub String, pub String);

#[derive(Debug, Clone)]
struct SavedTrack {
    names: Track,
    extra: Cells,
}
/// A row's cells after its names. An imported song has just its album, kept without a JSON value around it.
#[derive(Debug, Clone)]
enum Cells {
    Album(Box<str>),
    Other(Box<[Value]>),
}
impl Cells {
    fn new(mut cells: Vec<Value>) -> Self {
        if let [Value::String(album)] = cells.as_mut_slice() {
            return Self::Album(std::mem::take(album).into());
        }
        Self::Other(cells.into())
    }
    fn album(&self) -> Option<&str> {
        match self {
            Self::Album(album) => Some(album),
            Self::Other(cells) => cells.first()?.as_str(),
        }
    }
    /// Replace the first cell and keep the rest.
    fn set_album(&mut self, album: &str) {
        match self {
            Self::Other(cells) if cells.len() > 1 => cells[0] = album.into(),
            _ => *self = Self::Album(album.into()),
        }
    }
}
impl Serialize for SavedTrack {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let cells = match &self.extra {
            Cells::Album(_) => 1,
            Cells::Other(cells) => cells.len(),
        };
        let mut seq = serializer.serialize_seq(Some(3 + cells))?;
        for name in [&self.names.0, &self.names.1, &self.names.2] {
            seq.serialize_element(name)?;
        }
        match &self.extra {
            Cells::Album(album) => seq.serialize_element(album)?,
            Cells::Other(cells) => {
                for cell in cells.iter() {
                    seq.serialize_element(cell)?;
                }
            }
        }
        seq.end()
    }
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Day {
    pub s: f64,
    pub h: [f64; 24],
    pub a: Seconds,
    pub t: Seconds,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub p: Option<f64>,
    /// Seconds that came from the Spotify layer in a merged day; never saved.
    #[serde(skip)]
    pub sp: f64,
    #[serde(flatten)]
    pub extra: Fields,
}
/// Import cursors travel with the seconds they describe in listening.json.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PhoneImport {
    pub legacy_after: i64,
    pub after: BTreeMap<String, i64>,
    pub plays: u64,
    #[serde(flatten)]
    pub extra: Fields,
}

#[derive(Debug, Default, Clone, Serialize)]
struct Days {
    #[serde(flatten)]
    dated: BTreeMap<NaiveDate, Arc<Day>>,
    // Keep keys an older importer could write (including invalid phone timestamps) for round trips.
    #[serde(flatten)]
    other: Fields,
}

#[derive(Debug, Clone, Serialize)]
struct Document {
    v: u32,
    // The raw import, resolved layer and merged stats usually refer to the same songs.
    tracks: Vec<Arc<SavedTrack>>,
    artists: Vec<Arc<str>>,
    days: Days,
    #[serde(
        rename = "phoneImport",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    phone_import: Option<Value>,
    #[serde(flatten)]
    extra: Fields,
}

#[derive(Debug, Clone, Serialize)]
#[serde(transparent)]
pub struct Listening {
    #[serde(skip)]
    revision: u64,
    doc: Shared<Document>,
    #[serde(skip)]
    phone: Option<PhoneImport>,
    // Rows of `doc.tracks` by id and of `doc.artists` by name.
    #[serde(skip)]
    tracks: Shared<Slots>,
    #[serde(skip)]
    artists: Shared<Slots>,
}
fn track_id<'a>(rows: &'a [Arc<SavedTrack>]) -> impl Fn(usize) -> &'a str {
    move |i| rows[i].names.0.as_str()
}
fn artist_name<'a>(rows: &'a [Arc<str>]) -> impl Fn(usize) -> &'a str {
    move |i| &*rows[i]
}
// In-memory cache identity. Independent loads and diverging clones must never collide.
fn next_revision() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
impl Default for Listening {
    fn default() -> Self {
        Self {
            revision: next_revision(),
            doc: Document {
                v: 1,
                tracks: vec![],
                artists: vec![],
                days: Days::default(),
                phone_import: None,
                extra: Fields::new(),
            }
            .into(),
            tracks: Shared::default(),
            artists: Shared::default(),
            phone: None,
        }
    }
}
impl<'de> Deserialize<'de> for Listening {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut fields = object(Value::deserialize(d)?);
        if take(&mut fields, "v").as_f64().is_some_and(|v| v != 1.) {
            return Err(D::Error::custom("unsupported listening version"));
        }
        // A history read as empty would be saved over the real one, so a part in another shape is an error.
        let mut part = |key: &str, shaped: fn(&Value) -> bool| {
            let value = take(&mut fields, key);
            if value.is_null() || shaped(&value) {
                Ok(value)
            } else {
                Err(D::Error::custom(format!(
                    "the listening history's '{key}' is damaged"
                )))
            }
        };
        let artists = part("artists", Value::is_array)?;
        let tracks = part("tracks", Value::is_array)?;
        let saved_days = part("days", Value::is_object)?;
        // Keep dictionary slots stable: dropping one would credit every following song to its neighbor.
        let saved_artists: Vec<Arc<str>> = array(artists)
            .into_iter()
            .map(|name| string(name).into())
            .collect();
        let saved_tracks = array(tracks)
            .into_iter()
            .map(|row| Arc::new(song(row)))
            .collect::<Vec<_>>();
        let mut days = Days::default();
        for (date, value) in object(saved_days) {
            insert(
                &mut days,
                date,
                value,
                saved_artists.len(),
                saved_tracks.len(),
            );
        }
        Ok(finish(saved_tracks, saved_artists, days, fields))
    }
}

mod fast;
impl Listening {
    pub(crate) fn read_history(bytes: &[u8]) -> Option<Self> {
        fast::read(bytes)
    }
}

fn song(row: Value) -> SavedTrack {
    let mut cells = array(row).into_iter();
    let mut name = || cells.next().map(string).unwrap_or_default();
    SavedTrack {
        names: Track(name(), name(), name()),
        extra: Cells::new(cells.collect()),
    }
}
fn saved_date(text: &str) -> Option<NaiveDate> {
    let date: NaiveDate = text.parse().ok()?;
    // Chrono accepts unpadded dates. Only its exact saved spelling belongs
    // in the map, so e.g. "2025-2-3" never replaces "2025-02-03".
    let ordinary = text.len() == 10
        && text.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    (ordinary || date.to_string() == text).then_some(date)
}
fn insert(days: &mut Days, date: String, value: Value, artists: usize, tracks: usize) {
    let Some(date) = saved_date(&date) else {
        days.other.insert(date, value);
        return;
    };
    let mut row = object(value);
    let mut day = Day::default();
    day.s = take(&mut row, "s").as_f64().unwrap_or_default();
    for (hour, value) in day.h.iter_mut().zip(array(take(&mut row, "h"))) {
        *hour = value.as_f64().unwrap_or_default();
    }
    day.p = take(&mut row, "p").as_f64();
    day.a = seconds(take(&mut row, "a"), artists);
    day.t = seconds(take(&mut row, "t"), tracks);
    day.extra = row;
    days.dated.insert(date, Arc::new(day));
}
fn finish(
    mut saved_tracks: Vec<Arc<SavedTrack>>,
    mut saved_artists: Vec<Arc<str>>,
    days: Days,
    mut fields: Fields,
) -> Listening {
    let phone_import = fields.remove("phoneImport");
    let phone = phone_import
        .as_ref()
        .filter(|v| !v.is_null())
        .map(import_history);
    saved_tracks.shrink_to_fit();
    saved_artists.shrink_to_fit();
    let doc = Document {
        v: 1,
        tracks: saved_tracks,
        artists: saved_artists,
        days,
        phone_import,
        extra: fields,
    };
    // The last row of a repeated name is the one it finds.
    let mut tracks = Slots::with_capacity(doc.tracks.len());
    for (i, t) in doc.tracks.iter().enumerate() {
        tracks.insert(&t.names.0, i, track_id(&doc.tracks));
    }
    let mut artists = Slots::with_capacity(doc.artists.len());
    for (i, name) in doc.artists.iter().enumerate() {
        artists.insert(name, i, artist_name(&doc.artists));
    }
    Listening {
        revision: next_revision(),
        doc: doc.into(),
        phone,
        tracks: tracks.into(),
        artists: artists.into(),
    }
}

// The importer selects SQLite row IDs strictly greater than the cursor. An unresolved
// cursor therefore has no eligible rows. Keep that bound in memory and its raw value on disk.
fn cursor(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n| *n >= 0)
        .unwrap_or(i64::MAX)
}
fn import_history(value: &Value) -> PhoneImport {
    let mut row = object(value.clone());
    let legacy = row.remove("legacyAfter");
    let after = row.remove("after");
    let legacy_after = if !value.is_object() || after.as_ref().is_some_and(|v| !v.is_object()) {
        i64::MAX
    } else {
        legacy.as_ref().map(cursor).unwrap_or(0)
    };
    PhoneImport {
        legacy_after,
        plays: take(&mut row, "plays").as_u64().unwrap_or_default(),
        after: object(after.unwrap_or(Value::Null))
            .into_iter()
            .map(|(user, value)| (user, cursor(&value)))
            .collect(),
        extra: row,
    }
}

fn string(value: Value) -> String {
    match value {
        Value::String(s) => s,
        _ => String::new(),
    }
}
fn seconds(value: Value, dictionary_len: usize) -> Seconds {
    object(value)
        .into_iter()
        .filter_map(|(key, v)| {
            let index = key.parse::<usize>().ok()?;
            let secs = v.as_f64()?;
            (index < dictionary_len).then_some((index, secs))
        })
        .collect()
}

#[derive(Debug)]
pub struct Range {
    pub total: f64,
    pub phone: f64,
    pub spotify: f64,
    pub artists: Vec<(String, f64)>,
    pub tracks: Vec<(Track, f64)>,
}
pub(super) fn round1(s: f64) -> f64 {
    (s * 10.).round() / 10.
}

impl Listening {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn total_seconds(&self, from: NaiveDate, to: NaiveDate) -> f64 {
        if from > to {
            return 0.;
        }
        round1(self.days().range(from..=to).map(|(_, day)| day.s).sum())
    }

    pub(crate) fn recover_legacy_cursor(&mut self, status: &Value) {
        // Older profiles kept the only cursor in state.json. A malformed one needs the
        // same protection as a per-account cursor before the importer first migrates it.
        if self.phone.is_none()
            && let Some(after) = status.get("after")
            && !after.as_i64().is_some_and(|n| n >= 0)
        {
            let raw = serde_json::json!({"legacyAfter":after,"after":{},"plays":status["plays"].as_u64().unwrap_or(0)});
            self.phone = Some(import_history(&raw));
            self.doc.phone_import = Some(raw);
        }
    }
    pub fn phone_import(&self) -> Option<&PhoneImport> {
        self.phone.as_ref()
    }
    pub fn set_phone_import(&mut self, history: PhoneImport) {
        let mut saved = serde_json::to_value(&history).expect("phone history is JSON");
        if let (Some(original), Some(previous)) = (&self.doc.phone_import, &self.phone) {
            if original.is_object() {
                if history.legacy_after == previous.legacy_after
                    && let Some(raw) = original.get("legacyAfter")
                {
                    saved["legacyAfter"] = raw.clone();
                }
                if let Some(after) = original.get("after") {
                    if history.after == previous.after {
                        saved["after"] = after.clone();
                    } else if let Some(raw) = after.as_object() {
                        for (user, value) in raw {
                            if history.after.get(user) == previous.after.get(user) {
                                saved["after"][user] = value.clone();
                            }
                        }
                    }
                }
            } else {
                saved = original.clone();
            }
        }
        self.doc.phone_import = Some(saved);
        self.phone = Some(history);
    }
    pub fn days(&self) -> &BTreeMap<NaiveDate, Arc<Day>> {
        &self.doc.days.dated
    }
    pub fn track_count(&self) -> usize {
        self.doc.tracks.len()
    }
    pub fn artist_count(&self) -> usize {
        self.doc.artists.len()
    }
    pub fn add(&mut self, t: &Track, secs: f64, when: NaiveDateTime) -> bool {
        self.record(t, secs, when, 30., false, None)
    }
    pub fn add_phone(&mut self, t: &Track, secs: f64, when: NaiveDateTime) -> bool {
        self.record(t, secs, when, 14400., true, None)
    }
    /// A play from an imported history: as long as a phone play, but not counted as phone time.
    pub fn add_imported(&mut self, t: &Track, secs: f64, when: NaiveDateTime, album: &str) -> bool {
        self.record(t, secs, when, 14400., false, Some(album))
    }
    pub(crate) fn version(&self) -> u32 {
        self.doc.v
    }
    pub fn album(&self, id: &str) -> Option<&str> {
        self.doc.tracks[self.track_row(id)?].extra.album()
    }
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.doc.tracks.iter().map(|t| &t.names)
    }
    /// A top-level key this version doesn't know, kept for round trips.
    pub fn top_field(&self, key: &str) -> Option<&Value> {
        self.doc.extra.get(key)
    }
    /// Keys the document itself uses are ignored, so a caller can't damage its shape.
    pub fn set_top_field(&mut self, key: &str, v: Value) {
        if !["v", "tracks", "artists", "days", "phoneImport"].contains(&key) {
            self.doc.extra.insert(key.into(), v);
        }
    }
    fn track_row(&self, id: &str) -> Option<usize> {
        self.tracks.get(id, track_id(&self.doc.tracks))
    }
    /// The row of the track `id`, or that of the one `new` makes.
    fn track_slot(&mut self, id: &str, new: impl FnOnce() -> Arc<SavedTrack>) -> usize {
        self.track_row(id).unwrap_or_else(|| {
            let i = self.doc.tracks.len();
            self.tracks.insert(id, i, track_id(&self.doc.tracks));
            self.doc.tracks.push(new());
            i
        })
    }
    fn artist_row(&self, name: &str) -> Option<usize> {
        self.artists.get(name, artist_name(&self.doc.artists))
    }
    fn artist_slot(&mut self, name: &str, new: impl FnOnce() -> Arc<str>) -> usize {
        self.artist_row(name).unwrap_or_else(|| {
            let i = self.doc.artists.len();
            self.artists.insert(name, i, artist_name(&self.doc.artists));
            self.doc.artists.push(new());
            i
        })
    }
    /// This layer plus `other`, which is cloned (it is the big one). Neither input changes. Every second that
    /// came from `other` is also counted in the day's `sp`; the phone import state stays this layer's.
    pub fn merged(&self, other: &Listening) -> Listening {
        let mut out = other.clone();
        out.revision = next_revision();
        for day in out.doc.days.dated.values_mut() {
            Arc::make_mut(day).sp = day.s;
        }
        let tracks: Vec<usize> = self
            .doc
            .tracks
            .iter()
            .map(|saved| out.track_slot(&saved.names.0, || Arc::clone(saved)))
            .collect();
        let artists: Vec<usize> = self
            .doc
            .artists
            .iter()
            .map(|name| out.artist_slot(name, || Arc::clone(name)))
            .collect();
        for (date, mine) in &self.doc.days.dated {
            let day = Arc::make_mut(out.doc.days.dated.entry(*date).or_default());
            day.s += mine.s;
            for (to, from) in day.h.iter_mut().zip(mine.h) {
                *to += from;
            }
            day.a.add_all(mine.a.iter().map(|(&i, &s)| (artists[i], s)));
            day.t.add_all(mine.t.iter().map(|(&i, &s)| (tracks[i], s)));
            if let Some(p) = mine.p {
                *day.p.get_or_insert(0.) += p;
            }
            for (key, value) in &mine.extra {
                day.extra
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
            }
        }
        out.doc.phone_import = self.doc.phone_import.clone();
        out.phone = self.phone.clone();
        out.doc.extra = self.doc.extra.clone();
        out
    }
    /// This layer with every track replaced by `f(track)`. Tracks that map to the same id are one track (the
    /// first one's names and extra cells win; their seconds add up). Artists are the mapped tracks' artists, and
    /// each day's `a` is rebuilt from its `t`, which is exact for an imported layer (a play's artist is its
    /// track's).
    /// Seconds, hours, phone time and unknown fields are kept; `self` doesn't change.
    pub fn remap(&self, mut f: impl FnMut(&Track) -> Track) -> Listening {
        self.remap_names(|old| {
            let Track(id, title, artist) = f(old);
            (id, title, artist)
        })
    }

    /// As for remap, but the names can be borrowed from the history or the
    /// matching library. Only changed, distinct rows need to own a new copy.
    pub fn remap_names<'a, S: AsRef<str>>(
        &'a self,
        mut f: impl FnMut(&'a Track) -> (S, S, S),
    ) -> Listening {
        let mut out = Listening::default();
        out.doc.v = self.doc.v;
        out.doc.extra = self.doc.extra.clone();
        out.doc.phone_import = self.doc.phone_import.clone();
        out.phone = self.phone.clone();
        // Most songs keep their own id, so size the rows and their index once.
        out.tracks = Slots::with_capacity(self.doc.tracks.len()).into();
        out.doc.tracks.reserve_exact(self.doc.tracks.len());
        let mut to_track = Vec::with_capacity(self.doc.tracks.len());
        let mut to_artist = Vec::with_capacity(self.doc.tracks.len());
        for saved in &self.doc.tracks {
            let (id, title, artist) = f(&saved.names);
            let (id, title, artist) = (id.as_ref(), title.as_ref(), artist.as_ref());
            let ai = out.artist_slot(artist, || match self.artist_row(artist) {
                Some(i) => Arc::clone(&self.doc.artists[i]),
                None => artist.into(),
            });
            let ti = out.track_slot(id, || {
                let Track(old_id, old_title, old_artist) = &saved.names;
                if id == old_id && title == old_title && artist == old_artist {
                    Arc::clone(saved)
                } else {
                    Arc::new(SavedTrack {
                        names: Track(id.into(), title.into(), artist.into()),
                        extra: saved.extra.clone(),
                    })
                }
            });
            to_track.push(ti);
            to_artist.push(ai);
        }
        out.doc.tracks.shrink_to_fit();
        out.doc.artists.shrink_to_fit();
        let mut scratch = Vec::new();
        for (date, day) in &self.doc.days.dated {
            // Both tables come from the tracks. Saved artist seconds may be stale.
            let t = day.t.remapped(&to_track, &day.t, &mut scratch);
            let a = day.t.remapped(&to_artist, &day.a, &mut scratch);
            let saved = if t.same(&day.t) && a.same(&day.a) {
                Arc::clone(day)
            } else {
                Arc::new(Day {
                    s: day.s,
                    h: day.h,
                    a,
                    t,
                    p: day.p,
                    sp: day.sp,
                    extra: day.extra.clone(),
                })
            };
            out.doc.days.dated.insert(*date, saved);
        }
        out.doc.days.other = self.doc.days.other.clone();
        out
    }
    fn record(
        &mut self,
        t: &Track,
        secs: f64,
        when: NaiveDateTime,
        limit: f64,
        phone: bool,
        album: Option<&str>,
    ) -> bool {
        if !(secs > 0. && secs <= limit) {
            return false;
        }
        self.revision = next_revision();
        let ti = self.track_slot(&t.0, || {
            Arc::new(SavedTrack {
                names: t.clone(),
                extra: album.map_or_else(|| Cells::new(vec![]), |a| Cells::Album(a.into())),
            })
        });
        let saved = Arc::make_mut(&mut self.doc.tracks[ti]);
        let row = &mut saved.names;
        if !t.1.is_empty() && t.1 != row.1 {
            row.1.clone_from(&t.1);
        }
        if !t.2.is_empty() && t.2 != row.2 {
            row.2.clone_from(&t.2);
        }
        // An imported play's album is the newest, like its names (imports go in the order songs were played), so a
        // renamed song never pairs its new title with the album it was first heard on. A play with no album keeps
        // the one already known, and other saved cells stay.
        if let Some(album) = album.filter(|a| !a.trim().is_empty()) {
            saved.extra.set_album(album);
        }
        let ai = self.artist_slot(&t.2, || t.2.as_str().into());
        let day = Arc::make_mut(self.doc.days.dated.entry(when.date()).or_default());
        day.s += secs;
        day.h[when.hour() as usize] += secs;
        day.a.add(ai, secs);
        day.t.add(ti, secs);
        if phone {
            *day.p.get_or_insert(0.) += secs;
        }
        true
    }
    pub fn merge(&mut self, from: &str, to: &str) -> bool {
        let Some(fi) = self.track_row(from) else {
            return false;
        };
        if from == to {
            return false;
        }
        self.revision = next_revision();
        if let Some(ti) = self.track_row(to) {
            for d in self.doc.days.dated.values_mut() {
                if d.t.get(&fi).is_some() {
                    let d = Arc::make_mut(d);
                    let s = d.t.remove(fi).unwrap();
                    d.t.add(ti, s);
                }
            }
        } else {
            // The index reads names from the rows: take the old one out before the row changes.
            self.tracks.remove(from, track_id(&self.doc.tracks));
            self.tracks.insert(to, fi, track_id(&self.doc.tracks));
            Arc::make_mut(&mut self.doc.tracks[fi]).names.0 = to.into();
        }
        true
    }
    pub fn first_day(&self) -> Option<NaiveDate> {
        self.doc
            .days
            .dated
            .iter()
            .find(|(_, d)| d.s > 0.)
            .map(|(k, _)| *k)
    }
    pub fn streak(&self, today: NaiveDate) -> usize {
        let heard = |d: &NaiveDate| self.doc.days.dated.get(d).is_some_and(|day| day.s >= 60.);
        let start = if heard(&today) {
            Some(today)
        } else {
            today.pred_opt()
        };
        start
            .into_iter()
            .flat_map(|d| std::iter::successors(Some(d), |d| d.pred_opt()))
            .take_while(heard)
            .count()
    }
    pub fn range(&self, from: NaiveDate, to: NaiveDate) -> Range {
        let mut total = 0.;
        let mut phone = 0.;
        let mut spotify = 0.;
        let mut artists = Ranking::default();
        let mut tracks = Ranking::default();
        if from <= to {
            for day in self.doc.days.dated.range(from..=to).map(|(_, d)| d) {
                total += day.s;
                phone += day.p.unwrap_or(0.);
                spotify += day.sp;
                artists.add(&day.a);
                tracks.add(&day.t);
            }
        }
        Range {
            total: round1(total),
            phone: round1(phone),
            spotify: round1(spotify),
            artists: artists.sorted(|i| self.doc.artists[i].to_string()),
            tracks: tracks.sorted(|i| self.doc.tracks[i].names.clone()),
        }
    }
}
#[derive(Default)]
struct Ranking {
    indices: HashMap<usize, usize>,
    rows: Vec<(usize, f64)>,
}
impl Ranking {
    fn add(&mut self, values: &Seconds) {
        for (&i, &s) in values {
            let k = *self.indices.entry(i).or_insert_with(|| {
                self.rows.push((i, 0.));
                self.rows.len() - 1
            });
            self.rows[k].1 += s;
        }
    }
    fn sorted<T>(mut self, name: impl Fn(usize) -> T) -> Vec<(T, f64)> {
        self.rows.sort_by(|x, y| y.1.total_cmp(&x.1));
        self.rows
            .into_iter()
            .map(|(i, s)| (name(i), round1(s)))
            .collect()
    }
}

#[cfg(test)]
mod sharing_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn history_snapshot_survives_new_and_existing_tracks_and_phone_progress() {
        use std::ptr;
        let mut active: Listening = serde_json::from_value(json!({
            "v":1,"tracks":[["a","One","Artist","Album"]],"artists":["Artist"],
            "days":{"2025-01-01":{"s":3,"t":{"0":3},"a":{"0":3},"future":1}},
            "phoneImport":{"after":{"phone":99},"future":true},"extension":[1,2]
        }))
        .unwrap();
        let day = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let when = day.and_hms_opt(3, 0, 0).unwrap();
        let first = Track("a".into(), "One".into(), "Artist".into());
        let before = serde_json::to_vec(&active).unwrap();
        let mut saved = active.clone();
        assert!(ptr::eq(&*saved.doc, &*active.doc));
        assert!(active.add(&first, 4., when));
        assert_eq!(active.days()[&day].s, 7.);
        assert!(ptr::eq(&*saved.tracks, &*active.tracks));
        assert!(ptr::eq(&*saved.artists, &*active.artists));
        let next = Track("b".into(), "Two".into(), "Band".into());
        assert!(active.add_phone(&next, 6., when));
        let mut cursor = active.phone_import().unwrap().clone();
        cursor.after.insert("phone".into(), 120);
        active.set_phone_import(cursor);
        assert!(saved.track_row("b").is_none());
        assert!(saved.artist_row("Band").is_none());
        assert_eq!(serde_json::to_vec(&saved).unwrap(), before);
        assert!(saved.add(&Track("c".into(), "Three".into(), "Other".into()), 5., when));
        assert!(active.track_row("c").is_none());
        assert_eq!(active.track_row("b"), Some(1));
        assert_eq!(active.days()[&day].s, 13.);
        let after = serde_json::to_value(&active).unwrap();
        assert_eq!(after["phoneImport"]["after"]["phone"], 120);
        assert_eq!(after["phoneImport"]["future"], true);
        assert_eq!(after["days"]["2025-01-01"]["future"], 1);
    }

    #[test]
    fn history_edits_are_private_and_remaps_share_only_equal_rows() {
        let mut raw: Listening = serde_json::from_value(json!({
            "v":1,
            "tracks":[["id","Track","A","Album",{"future":5}],["id2","Other","B"]],
            "artists":["A","B"],
            "days":{
                "2025-01-01":{"s":5,"t":{"0":5},"a":{"0":5},"future":"keep"},
                "2025-01-02":{"s":3,"t":{"1":3},"a":{"0":3}}
            }
        }))
        .unwrap();
        let before = serde_json::to_value(&raw).unwrap();
        let mut same = raw.remap(Clone::clone);
        let date = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let next = date.succ_opt().unwrap();
        assert!(Arc::ptr_eq(&raw.doc.tracks[0], &same.doc.tracks[0]));
        assert!(Arc::ptr_eq(&raw.days()[&date], &same.days()[&date]));
        assert!(!Arc::ptr_eq(&raw.days()[&next], &same.days()[&next]));
        assert_eq!(same.days()[&next].a[&1], 3.);
        // Only the stale artist table was rebuilt.
        assert!(raw.days()[&next].t.shares(&same.days()[&next].t));
        assert!(!raw.days()[&next].a.shares(&same.days()[&next].a));
        let view = Listening::default().merged(&raw);
        assert_eq!(view.days()[&date].sp, 5.);
        assert!(view.days()[&date].t.shares(&raw.days()[&date].t));
        assert!(Arc::ptr_eq(&view.doc.artists[0], &raw.doc.artists[0]));
        assert!(same.add_imported(
            &Track("id".into(), "Edited".into(), "A".into()),
            3.,
            date.and_hms_opt(2, 0, 0).unwrap(),
            "New album"
        ));
        assert_eq!(same.album("id"), Some("New album"));
        assert_eq!(raw.album("id"), Some("Album"));
        assert!(same.merge("id2", "id"));
        assert_eq!(same.days()[&next].t[&0], 3.);
        assert_eq!(serde_json::to_value(&raw).unwrap(), before);
        let combined = raw.merged(&same);
        assert_eq!(combined.days()[&date].sp, 8.);
        assert_eq!(same.days()[&date].sp, 0.);
        assert!(raw.merge("id", "renamed"));
        assert_eq!(combined.album("id"), Some("New album"));
        assert_eq!(combined.days()[&date].extra["future"], "keep");
    }

    #[test]
    fn repeated_ids_odd_rows_and_renames_find_the_rows_a_map_found() {
        let saved = json!({
            "v":1,
            "tracks":[["a","First","X"],["a","Second","Y","Album"],["b"],["c","C","X",7,"more"],[],["d","D","Z",""]],
            "artists":["X","Y","X",""],
            "days":{"2025-01-01":{"s":9.5,"h":[0,9.5],"a":{"0":1.5,"2":8},"t":{"10":4,"1":1.5,"2":3,"3":5,"01":2.5}}}
        });
        let read = |v: &Value| Listening::read_history(&serde_json::to_vec(v).unwrap()).unwrap();
        for mut l in [read(&saved), serde_json::from_value(saved.clone()).unwrap()] {
            let text = serde_json::to_value(&l).unwrap();
            assert_eq!(
                text["tracks"],
                saved["tracks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| {
                        let mut row = row.as_array().unwrap().clone();
                        while row.len() < 3 {
                            row.push("".into());
                        }
                        Value::from(row)
                    })
                    .collect::<Value>()
            );
            assert_eq!(text["artists"], saved["artists"]);
            // "01" and "1" are one index; the later key wins and the row without a song goes.
            assert_eq!(
                text["days"]["2025-01-01"]["t"],
                json!({"1":1.5,"2":3.,"3":5.})
            );
            assert_eq!(serde_json::to_value(read(&text)).unwrap(), text);
            assert_eq!(
                (l.album("a"), l.album("b"), l.album("c")),
                (Some("Album"), None, None)
            );
            assert_eq!((l.album("d"), l.album("")), (Some(""), None));
            assert_eq!(
                (l.track_row("a"), l.artist_row("X"), l.artist_row("")),
                (Some(1), Some(2), Some(3))
            );

            let when = NaiveDate::from_ymd_opt(2025, 1, 2)
                .unwrap()
                .and_hms_opt(5, 0, 0)
                .unwrap();
            let play = |id: &str| Track(id.into(), "C".into(), "X".into());
            assert!(l.add_imported(&play("c"), 10., when, "Named"));
            assert_eq!(
                serde_json::to_value(&l).unwrap()["tracks"][3],
                json!(["c", "C", "X", "Named", "more"])
            );
            assert!(l.merge("a", "renamed"));
            // The earlier row called "a" never answers for it again: the next play makes a new song.
            assert_eq!((l.track_row("a"), l.track_row("renamed")), (None, Some(1)));
            assert!(!l.merge("a", "b"));
            assert!(l.add(&play("a"), 10., when));
            assert_eq!(l.track_row("a"), Some(6));
            assert!(l.merge("c", "b"));
            let first = &l.days()[&NaiveDate::from_ymd_opt(2025, 1, 1).unwrap()].t;
            assert_eq!((first.get(&2), first.get(&3)), (Some(&8.), None));
        }
    }
}
