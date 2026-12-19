//! The Albums page's Shelves: rows of albums, each a different way in. Gathering dust (albums heard for a while,
//! then left), most played albums, soundtracks, what's new, and one-song releases in their own row.

use super::{
    cards::{self, Captioned},
    library::{self, Index},
};
use crate::{
    model::Models,
    route::Route,
    theme::*,
    ui::{self, area},
    view::View,
};
use chrono::NaiveDate;
use egui::{Align2, Id, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use std::{
    cmp::Reverse,
    collections::HashMap,
    sync::{Arc, OnceLock},
};
use string_core::stats::Listening;

/// Heard at least this long in all, an album that then goes unheard for `DUST_DAYS` gathers dust.
const DUST_SECONDS: f64 = 1800.;
const DUST_DAYS: i64 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    Dust,
    Played,
    Soundtracks,
    Added,
    Singles,
}
impl Row {
    pub const ALL: [Row; 5] = [
        Row::Dust,
        Row::Played,
        Row::Soundtracks,
        Row::Added,
        Row::Singles,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Row::Dust => "dust",
            Row::Played => "played",
            Row::Soundtracks => "soundtracks",
            Row::Added => "added",
            Row::Singles => "singles",
        }
    }
    pub fn from_key(key: &str) -> Option<Row> {
        Row::ALL.into_iter().find(|r| r.key() == key)
    }
    pub fn title(self) -> &'static str {
        match self {
            Row::Dust => "Gathering dust",
            Row::Played => "Most played albums",
            Row::Soundtracks => "Soundtracks",
            Row::Added => "Just added",
            Row::Singles => "Singles",
        }
    }
    /// The line under the row's title.
    pub fn about(self) -> &'static str {
        match self {
            Row::Dust => "You played these for a while, then not for months",
            Row::Played => "Albums with more than one song",
            Row::Soundtracks => "Games, anime and film",
            Row::Added => "Newest in your library",
            Row::Singles => "One-song releases, most played first",
        }
    }
}

/// An album named as a soundtrack: "Original Soundtrack", "OST", "O.S.T.", "Music Collection", サウンドトラック.
#[cfg(test)]
pub fn is_soundtrack(name: &str) -> bool {
    soundtrack(name, &mut String::new())
}
fn soundtrack(name: &str, lower: &mut String) -> bool {
    if name.is_ascii() {
        lower.clear();
        lower.push_str(name);
        lower.make_ascii_lowercase();
    } else {
        // Whole-string lowercasing preserves contextual Unicode rules.
        *lower = name.to_lowercase();
    }
    if [
        "soundtrack",
        "original sound",
        "music collection",
        "サウンドトラック",
        "サントラ",
    ]
    .iter()
    .any(|mark| lower.contains(mark))
    {
        return true;
    }
    lower.retain(|c| c != '.');
    lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word == "ost")
}
/// How long ago, the way a person says it: "today", "5 days ago", "4 months ago", "2 years ago".
pub fn ago(days: i64) -> String {
    let (n, unit) = match days {
        ..=0 => return "today".into(),
        1 => return "yesterday".into(),
        2..45 => (days, "day"),
        45..365 => (((days as f64) / 30.4).round().max(1.) as i64, "month"),
        _ => (((days as f64) / 365.).round().max(1.) as i64, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// Time heard: "30 min", "1.5 h", "30 h".
pub fn heard(secs: f64) -> String {
    let hours = secs / 3600.;
    if hours < 1. {
        format!("{} min", (secs / 60.).round().max(1.))
    } else if hours < 10. {
        let tenths = (hours * 10.).round() / 10.;
        if tenths.fract() == 0. {
            format!("{tenths:.0} h")
        } else {
            format!("{tenths:.1} h")
        }
    } else {
        format!("{} h", hours.round())
    }
}

/// Each song's time heard and the last day it was heard, from String's own listening and the Spotify history.
#[derive(Default)]
pub struct Heard<'a> {
    plays: HashMap<&'a str, (f64, NaiveDate)>,
}
impl<'a> Heard<'a> {
    pub fn of(own: &'a Listening, spotify: Option<&'a Listening>) -> Self {
        let mut heard = Heard::default();
        for listening in std::iter::once(own).chain(spotify) {
            let ids: Vec<&str> = listening.tracks().map(|t| t.0.as_str()).collect();
            for (&day, d) in listening.days() {
                for (&i, &secs) in &d.t {
                    let Some(&id) = ids.get(i) else {
                        continue;
                    };
                    let (total, last) = heard.plays.entry(id).or_insert((0., day));
                    *total += secs;
                    *last = (*last).max(day);
                }
            }
        }
        heard
    }
}

/// One row: its albums' keys in order, and each card's caption.
pub struct Shelf {
    pub row: Row,
    pub keys: Vec<String>,
    pub captions: Vec<String>,
}
pub struct Shelves {
    pub rows: Vec<Shelf>,
}
struct Facts {
    position: usize,
    first: usize,
    songs: usize,
    secs: f64,
    last: Option<NaiveDate>,
    added: i64,
    soundtrack: bool,
}

impl Facts {
    fn caption(&self, row: Row, today: NaiveDate) -> String {
        match row {
            Row::Dust => format!(
                "{} · {}",
                heard(self.secs),
                ago(self.last.map_or(0, |d| (today - d).num_days()))
            ),
            Row::Played if self.secs > 0. => format!(
                "{} · {}",
                library::count(self.songs, "song"),
                heard(self.secs)
            ),
            Row::Played => library::count(self.songs, "song"),
            _ => unreachable!("the album already owns its artist credit"),
        }
    }
}

fn gather<T>(
    m: &Models,
    listened: &Heard<'_>,
    today: NaiveDate,
    mut build: impl FnMut(Row, &[&Facts]) -> T,
) -> Vec<T> {
    let mut lower = String::new();
    let albums: Vec<_> = m
        .catalog
        .albums
        .iter()
        .enumerate()
        .map(|(position, g)| {
            let info = &m.album_info[&g.key];
            let mut secs = 0.;
            let mut last = None;
            for id in &g.ids {
                if let Some(&(n, date)) = listened.plays.get(id.as_str()) {
                    secs += n;
                    last = last.max(Some(date));
                }
            }
            Facts {
                position,
                first: info.first,
                songs: g.ids.len(),
                secs,
                last,
                added: info.added,
                soundtrack: soundtrack(&g.name, &mut lower),
            }
        })
        .collect();
    let mut rows = Vec::with_capacity(Row::ALL.len());
    let mut picked: Vec<&Facts> = Vec::new();
    for row in Row::ALL {
        picked.clear();
        picked.extend(albums.iter().filter(|a| match row {
            Row::Dust => {
                a.secs >= DUST_SECONDS
                    && a.last.is_some_and(|d| (today - d).num_days() >= DUST_DAYS)
            }
            Row::Played => a.songs >= 2,
            Row::Soundtracks => a.soundtrack,
            Row::Added => true,
            Row::Singles => a.songs == 1,
        }));
        if picked.is_empty() {
            continue;
        }
        // Include input order as the last key to match the stable sorts.
        if row == Row::Added {
            picked.sort_unstable_by_key(|a| (Reverse(a.added), a.first, a.position));
        } else {
            picked.sort_unstable_by(|a, b| {
                b.secs
                    .total_cmp(&a.secs)
                    .then(a.first.cmp(&b.first))
                    .then(a.position.cmp(&b.position))
            });
        }
        rows.push(build(row, &picked));
    }
    rows
}

impl Shelves {
    /// The UI smoke test also queries shelves before the card index is available.
    pub fn build(m: &Models, listened: &Heard<'_>, today: NaiveDate) -> Self {
        let rows = gather(m, listened, today, |row, picked| {
            let keys = picked
                .iter()
                .map(|a| m.catalog.albums[a.position].key.to_string())
                .collect();
            let captions = picked
                .iter()
                .map(|a| match row {
                    Row::Dust | Row::Played => a.caption(row, today),
                    _ => m.album_info[&m.catalog.albums[a.position].key]
                        .artist
                        .to_string(),
                })
                .collect();
            Shelf {
                row,
                keys,
                captions,
            }
        });
        Self { rows }
    }
    pub fn row(&self, row: Row) -> Option<&Shelf> {
        self.rows.iter().find(|s| s.row == row)
    }
}

/// Album indices follow the catalog's original insertion order. Only Dust
/// and Played supply custom captions. Other rows use the artist on the card.
struct Members {
    albums: Vec<usize>,
    captions: Option<Vec<Box<str>>>,
}

pub struct RowCards {
    pub row: Row,
    cards: Arc<Members>,
    sorted: OnceLock<Box<[usize]>>,
}

impl RowCards {
    fn caption<'a>(&'a self, index: &'a Index, i: usize) -> Captioned<'a> {
        let album = &index.albums[self.cards.albums[i]];
        Captioned {
            card: &album.card,
            subtitle: self
                .cards
                .captions
                .as_ref()
                .map_or(album.artist.as_ref(), |c| c[i].as_ref()),
        }
    }

    /// Only full shelves need a second ordering.
    pub fn ordered<'a>(&'a self, index: &'a Index) -> impl ExactSizeIterator<Item = Captioned<'a>> {
        let order = self.sorted.get_or_init(|| {
            let mut positions = vec![usize::MAX; index.albums.len()];
            for (i, &album) in self.cards.albums.iter().enumerate() {
                positions[album] = i;
            }
            index
                .album_order
                .iter()
                .map(|&i| positions[i])
                .filter(|&i| i != usize::MAX)
                .collect()
        });
        order.iter().map(|&i| self.caption(index, i))
    }
}

pub fn rows(ui: &Ui, v: &View<'_>, index: &Index) -> Arc<Vec<RowCards>> {
    rows_for(ui, v.s, index, chrono::Local::now().date_naive())
}

fn rows_for(
    ui: &Ui,
    s: &crate::playback::Session,
    index: &Index,
    today: NaiveDate,
) -> Arc<Vec<RowCards>> {
    // Refresh at the same points as before. Listening time advances during
    // playback, so only check it on an edit, history change or new day.
    let revision = Id::unique((
        s.models.album_revision,
        s.generation,
        s.spotify_revision,
        today,
    ));
    library::cached(ui, "album shelves", revision, || {
        let inputs = Id::unique((
            s.models.catalog_revision,
            s.listening.revision(),
            s.spotify_revision,
            today,
        ));
        let members = library::cached(ui, "shelf membership", inputs, || {
            let heard = Heard::of(&s.listening, s.spotify_view());
            gather(&s.models, &heard, today, |row, picked| {
                let albums = picked
                    .iter()
                    .map(|a| index.album_order[a.position])
                    .collect();
                let captions = matches!(row, Row::Dust | Row::Played).then(|| {
                    picked
                        .iter()
                        .map(|a| a.caption(row, today).into_boxed_str())
                        .collect()
                });
                (row, Arc::new(Members { albums, captions }))
            })
        });
        members
            .iter()
            .map(|(row, cards)| RowCards {
                row: *row,
                cards: cards.clone(),
                sorted: OnceLock::new(),
            })
            .collect()
    })
}
/// The narrowest a card gets; cards widen to fill the row, as in the grid.
const CARD: f32 = 168.;
const SINGLE: f32 = 128.;
const GAP: f32 = 18.;

/// 0..n in a shuffled order that `seed` repeats (0: in order).
fn shuffled(n: usize, seed: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    if seed != 0 {
        let mut x = seed;
        for i in (1..n).rev() {
            // xorshift64
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            order.swap(i, (x % (i as u64 + 1)) as usize);
        }
    }
    order
}

enum Act {
    Dig,
    Back,
    Next,
    All,
}

/// A small boxed button in the sort bar's look; dimmed and inert when `on` is false (nowhere to go).
fn chip(ui: &mut Ui, r: Rect, salt: (&str, &str), label: &str, on: bool) -> bool {
    let resp = ui::hit(ui, r, salt, label);
    let hover = on && resp.hovered();
    let p = ui.painter();
    if hover {
        p.rect(
            r,
            0,
            pal().raised,
            (1., edge_or(pal().hair3)),
            StrokeKind::Inside,
        );
    } else {
        p.rect_stroke(r, 0, (1., pal().hair2), StrokeKind::Inside);
    }
    let color = match (on, hover) {
        (false, _) => pal().faint,
        (true, true) => pal().text,
        (true, false) => pal().muted,
    };
    match label {
        "Back" | "Next" => {
            let c = r.center();
            let d = if label == "Back" { -1. } else { 1. };
            let s = Stroke::new(1.4, color);
            p.line_segment([pos2(c.x - 2. * d, c.y - 5.), pos2(c.x + 3. * d, c.y)], s);
            p.line_segment([pos2(c.x + 3. * d, c.y), pos2(c.x - 2. * d, c.y + 5.)], s);
        }
        _ => {
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                label,
                font("HUD", 10.5),
                color,
            );
        }
    }
    on && resp.clicked()
}

/// A row's title and what it holds, with its buttons on the right: Dig again (Gathering dust only), ‹ ›, See all.
fn heading(ui: &mut Ui, row: Row, total: usize, back: bool, next: bool) -> Option<Act> {
    ui.add_space(26.);
    let r = ui.allocate_space(vec2(ui.available_width(), 34.)).1;
    let mut left = ui::child(
        ui,
        r.with_max_x(r.right() - 320.),
        ("shelf title", row.key()),
    );
    left.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.;
        ui.label(hud(&row.title().to_uppercase(), 12.5).extra_letter_spacing(3.));
        ui.label(
            mono(row.about(), 10.5)
                .extra_letter_spacing(0.3)
                .color(pal().faint),
        );
    });
    let mut act = None;
    let all = format!("SEE ALL {}", library::thousands(total));
    let w = crate::ui::labels::unwrapped(ui.painter(), &all, font("HUD", 10.5), pal().text)
        .size()
        .x
        + 22.;
    let mut x = r.right() - w;
    let y = r.top() + 4.;
    if chip(ui, area(x, y, w, 26.), (row.key(), "all"), &all, true) {
        act = Some(Act::All);
    }
    x -= 8. + 26.;
    if chip(ui, area(x, y, 26., 26.), (row.key(), "next"), "Next", next) {
        act = Some(Act::Next);
    }
    x -= 26. - 1.;
    if chip(ui, area(x, y, 26., 26.), (row.key(), "back"), "Back", back) {
        act = Some(Act::Back);
    }
    if row == Row::Dust {
        let w = 92.;
        x -= 8. + w;
        if chip(
            ui,
            area(x, y, w, 26.),
            (row.key(), "dig"),
            "DIG AGAIN",
            true,
        ) {
            act = Some(Act::Dig);
        }
    }
    act
}

/// The Shelves view of the Albums page: each row a page of cards that fits the width, paged with ‹ ›.
pub fn show(ui: &mut Ui, v: &mut View<'_>, index: &Index) {
    let rows = rows(ui, v, index);
    if rows.is_empty() {
        library::note(ui, "No albums: songs with an album tag show up here");
        return;
    }
    for r in rows.iter() {
        let id = Id::unique(("album shelf", r.row.key()));
        let min = if r.row == Row::Singles { SINGLE } else { CARD };
        let width = ui.available_width();
        let fit = (((width + GAP) / (min + GAP)).floor() as usize).max(1);
        let card_w = (width - GAP * (fit - 1) as f32) / fit as f32;
        let last_start = r.cards.albums.len().saturating_sub(fit);
        let mut seed: u64 = ui.data(|d| d.get_temp(id.with("seed"))).unwrap_or(0);
        let mut start = ui
            .data(|d| d.get_temp::<usize>(id))
            .unwrap_or(0)
            .min(last_start);
        match heading(
            ui,
            r.row,
            r.cards.albums.len(),
            start > 0,
            start < last_start,
        ) {
            Some(Act::Back) => start = start.saturating_sub(fit),
            Some(Act::Next) => start = (start + fit).min(last_start),
            Some(Act::Dig) => {
                seed = rand::random::<u64>() | 1;
                start = 0;
            }
            Some(Act::All) => v.go(Route::Shelf(r.row.key().into())),
            None => {}
        }
        ui.data_mut(|d| {
            d.insert_temp(id, start);
            d.insert_temp(id.with("seed"), seed);
        });
        ui.add_space(10.);
        let order = (seed != 0).then(|| {
            let slot = id.with("shuffle order");
            let n = r.cards.albums.len();
            if let Some((saved, ids)) = ui.data(|d| d.get_temp::<(u64, Arc<Vec<usize>>)>(slot))
                && saved == seed
                && ids.len() == n
            {
                return ids;
            }
            let ids = Arc::new(shuffled(n, seed));
            ui.data_mut(|d| d.insert_temp(slot, (seed, ids.clone())));
            ids
        });
        let page = (start..(start + fit).min(r.cards.albums.len()))
            .map(|i| r.caption(index, order.as_ref().map_or(i, |order| order[i])));
        cards::strip(ui, v, id, page, card_w, GAP);
    }
    ui.add_space(24.);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Models;
    use chrono::NaiveDateTime;
    use string_core::{
        library::{Library, Track},
        state::State,
        stats::Track as Played,
    };

    #[test]
    fn full_shelf_borrows_the_same_cards_and_keeps_its_captions_in_album_sort() {
        let albums = ["A", "B", "C", "D"]
            .into_iter()
            .map(|title| library::Album {
                card: cards::Card::page(
                    Route::Album(title.into()),
                    title,
                    "original".into(),
                    cards::Art::Heart,
                ),
                artist: Default::default(),
                artist_key: Default::default(),
                year: 0,
                duration: 0.,
                added: 0,
            })
            .collect();
        let index = Index {
            albums: Arc::new(albums),
            album_order: Arc::new(vec![3, 0, 2, 1]),
            singles: 0,
            artists: Arc::default(),
            playlists: Arc::default(),
            recent_albums: vec![],
            most_artists: vec![],
        };
        let shelf = RowCards {
            row: Row::Played,
            sorted: OnceLock::new(),
            cards: Arc::new(Members {
                albums: vec![1, 3, 0],
                captions: Some(vec!["one".into(), "two".into(), "three".into()]),
            }),
        };
        assert!(shelf.sorted.get().is_none());
        for _ in 0..2 {
            let items: Vec<_> = shelf.ordered(&index).collect();
            for (shown, (i, caption)) in items.iter().zip([(3, "two"), (0, "three"), (1, "one")]) {
                assert!(std::ptr::eq(shown.card, &index.albums[i].card));
                assert_eq!(shown.subtitle, caption);
            }
            assert_eq!(items.len(), 3);
        }
        assert_eq!(shelf.caption(&index, 0).card.title.as_ref(), "B");
        assert_eq!(index.albums[1].card.subtitle, "original");
    }

    #[test]
    fn soundtracks_by_name() {
        for name in [
            "Night Road Original Soundtrack",
            "Mask OST",
            "Night Road O.S.T.",
            "Night Road (Original Sound Track)",
            "Sea Music Collection",
            "海の国 オリジナルサウンドトラック",
        ] {
            assert!(is_soundtrack(name), "{name}");
        }
        for name in ["Deep Water Score", "Ghost Town", "Hostage", "Most of All"] {
            assert!(!is_soundtrack(name), "{name}");
        }
    }

    #[test]
    fn ago_reads_like_a_person() {
        for (days, said) in [
            (0, "today"),
            (1, "yesterday"),
            (5, "5 days ago"),
            (50, "2 months ago"),
            (130, "4 months ago"),
            (400, "1 year ago"),
            (711, "2 years ago"),
        ] {
            assert_eq!(ago(days), said, "{days}");
        }
    }

    #[test]
    fn heard_reads_like_a_person() {
        for (secs, said) in [
            (20., "1 min"),
            (1800., "30 min"),
            (3600., "1 h"),
            (5400., "1.5 h"),
            (108000., "30 h"),
        ] {
            assert_eq!(heard(secs), said, "{secs}");
        }
    }

    fn song(path: &str, artist: &str, album: &str, added: i64) -> Track {
        let mut t = Track {
            path: path.into(),
            added: Some(added),
            ..Default::default()
        };
        t.tags.title = path.rsplit('\\').next().unwrap().into();
        t.tags.artist = artist.into();
        t.tags.album = album.into();
        t
    }

    #[test]
    fn edits_reuse_shelf_membership_and_keep_current_sort_and_history() {
        let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let mut lib = Library::default();
        lib.tracks = vec![
            song(r"D:\A\x.mp3", "Blue", "Soundtrack A", 3),
            song(r"D:\A\y.mp3", "Blue", "Soundtrack A", 3),
            song(r"D:\B\1.mp3", "Red", "B", 9),
            song(r"D:\C\2.mp3", "Green", "C", 5),
        ];
        let mut s = crate::playback::Session::new(Default::default(), Default::default(), lib);
        let id = s.library.tracks[0].id();
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let check = |s: &crate::playback::Session| {
                let index = Index::for_session(ui, s);
                let rows = rows_for(ui, s, &index, today);
                let added = rows.iter().find(|r| r.row == Row::Added).unwrap();
                assert!(added.cards.captions.is_none());
                for (card, group) in added.ordered(&index).zip(&s.models.catalog.albums) {
                    assert!(card.card.is(&Route::Album(group.key.clone())));
                    assert_eq!(
                        card.subtitle,
                        s.models.album_info[&group.key].artist.as_ref()
                    );
                }
                added.cards.clone()
            };
            let first = check(&s);
            s.toggle_like(std::slice::from_ref(&id));
            assert!(Arc::ptr_eq(&first, &check(&s)));
            s.set_field("albumSort", "recent".into());
            s.models.sort_albums(&s.state);
            s.generation += 1;
            assert!(Arc::ptr_eq(&first, &check(&s)));
            let play = Played(id.clone(), "x.mp3".into(), "Blue".into());
            let then = NaiveDateTime::new(today - chrono::Days::new(300), Default::default());
            assert!(s.listening.add_imported(&play, 3600., then, ""));
            assert!(
                Arc::ptr_eq(&first, &check(&s)),
                "no refresh on playback ticks"
            );
            s.toggle_like(std::slice::from_ref(&id));
            assert!(!Arc::ptr_eq(&first, &check(&s)));
            let index = Index::for_session(ui, &s);
            let rows = rows_for(ui, &s, &index, today);
            let dust = rows.iter().find(|r| r.row == Row::Dust).unwrap();
            assert_eq!(dust.caption(&index, 0).subtitle, "1 h · 10 months ago");
            s.library.tracks[2].tags.artist = "Second artist".into();
            s.rebuild();
            assert!(!Arc::ptr_eq(&first, &check(&s)));
        });
    }

    #[test]
    fn rows_pick_their_albums() {
        let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let tracks = vec![
            // Two songs, heard 2 h, last 200 days ago: gathering dust.
            song(r"C:\M\Lantern\1.mp3", "Mara", "Lantern", 1),
            song(r"C:\M\Lantern\2.mp3", "Mara", "Lantern", 1),
            // Two songs, heard 3 h yesterday: played, no dust.
            song(r"C:\M\Harbor\1.mp3", "Tide", "Harbor", 2),
            song(r"C:\M\Harbor\2.mp3", "Tide", "Harbor", 2),
            // A soundtrack of three songs, never heard.
            song(
                r"C:\M\Score\1.mp3",
                "Oren",
                "Night Road Original Soundtrack",
                3,
            ),
            song(
                r"C:\M\Score\2.mp3",
                "Oren",
                "Night Road Original Soundtrack",
                3,
            ),
            song(
                r"C:\M\Score\3.mp3",
                "Oren",
                "Night Road Original Soundtrack",
                3,
            ),
            // Singles: one heard 10 minutes 300 days ago (too little for dust), one newest.
            song(r"C:\M\Singles\a.mp3", "Vela", "Ember", 4),
            song(r"C:\M\Singles\b.mp3", "Corin", "Quilt", 9),
        ];
        let mut lib = Library::default();
        lib.tracks = tracks.clone();
        let m = Models::build(&lib, &State::default());
        let at = |days_ago: u64| {
            NaiveDateTime::new(today - chrono::Days::new(days_ago), Default::default())
        };
        let mut own = Listening::default();
        let play = |l: &mut Listening, t: &Track, secs: f64, days_ago: u64| {
            let p = Played(t.id(), t.tags.title.to_string(), t.tags.artist.to_string());
            assert!(l.add_imported(&p, secs, at(days_ago), ""));
        };
        play(&mut own, &tracks[0], 3600., 300);
        play(&mut own, &tracks[1], 3600., 200);
        play(&mut own, &tracks[2], 5400., 1);
        play(&mut own, &tracks[3], 5400., 1);
        play(&mut own, &tracks[7], 600., 300);
        let titles = |s: &Shelves, row: Row| -> Vec<String> {
            s.row(row).map_or_else(Vec::new, |shelf| {
                shelf
                    .keys
                    .iter()
                    .map(|k| {
                        let g = m
                            .catalog
                            .albums
                            .iter()
                            .find(|g| g.key.as_ref() == k)
                            .unwrap();
                        g.name.to_string()
                    })
                    .collect()
            })
        };
        let s = Shelves::build(&m, &Heard::of(&own, None), today);
        assert_eq!(titles(&s, Row::Dust), ["Lantern"]);
        assert_eq!(s.row(Row::Dust).unwrap().captions, ["2 h · 7 months ago"]);
        assert_eq!(
            titles(&s, Row::Played),
            ["Harbor", "Lantern", "Night Road Original Soundtrack"]
        );
        assert_eq!(s.row(Row::Played).unwrap().captions[0], "2 songs · 3 h");
        assert_eq!(s.row(Row::Played).unwrap().captions[2], "3 songs");
        assert_eq!(
            titles(&s, Row::Soundtracks),
            ["Night Road Original Soundtrack"]
        );
        assert_eq!(titles(&s, Row::Added)[0], "Quilt");
        assert_eq!(titles(&s, Row::Singles), ["Ember", "Quilt"]);
        assert_eq!(s.row(Row::Singles).unwrap().captions, ["Vela", "Corin"]);

        // Spotify's history counts too: an old Spotify play of the soundtrack gathers it dust.
        let mut spotify = Listening::default();
        for t in &tracks[4..7] {
            play(&mut spotify, t, 1200., 500);
        }
        let s = Shelves::build(&m, &Heard::of(&own, Some(&spotify)), today);
        assert_eq!(
            titles(&s, Row::Dust),
            ["Lantern", "Night Road Original Soundtrack"]
        );

        // No listening at all: no Dust row, and Played keeps library order.
        let s = Shelves::build(&m, &Heard::default(), today);
        assert!(s.row(Row::Dust).is_none());
        assert_eq!(
            titles(&s, Row::Played),
            ["Lantern", "Harbor", "Night Road Original Soundtrack"]
        );
        assert_eq!(s.rows.len(), 4);
    }
}
