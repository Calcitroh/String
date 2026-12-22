use super::cards::{Art, Card};
use crate::{
    model::{CoverSource, Ids, norm},
    playback::Session,
    route::Route,
    theme::*,
    ui,
    view::View,
};
use egui::{Align2, Color32, Id, Rect, Ui, vec2};
use serde_json::{Value, json};
use string_core::queue::SongId;
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// "1,196", with a thousands comma as toLocaleString writes it in English.
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    grouped
}
/// "1,196 songs", as the web version's `plural`.
pub fn count(n: usize, unit: &str) -> String {
    format!("{} {unit}{}", thousands(n), if n == 1 { "" } else { "s" })
}
pub fn duration(s: f64) -> String {
    let s = s.round().max(0.) as u64;
    if s >= 3600 {
        format!("{} hr {} min", s / 3600, s % 3600 / 60)
    } else if s >= 60 {
        format!("{} min {} sec", s / 60, s % 60)
    } else {
        format!("{s} sec")
    }
}
/// The row a page's title shares with its buttons.
pub const TITLE_ROW: f32 = 30.;
/// A page title in letter-spaced HUD capitals with the web version's soft halo, and its detail beside it. The room above
/// puts it level with the buttons of a `TITLE_ROW`, on every page, with buttons or without.
pub fn heading(ui: &mut Ui, title: &str, detail: &str) {
    let above = egui::Margin {
        top: 5,
        ..Default::default()
    };
    egui::Frame::new().inner_margin(above).show(ui, |ui| title_line(ui, title, detail));
}
fn title_line(ui: &mut Ui, title: &str, detail: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.;
        let (at, galley, _) = egui::Label::new(
            hud(&title.to_uppercase(), 22.)
                .extra_letter_spacing(6.6)
                .color(pal().text),
        )
        .layout_in_ui(ui);
        let ink = galley.mesh_bounds.translate(at.to_vec2());
        // The title sits at the very top of the scrolling page, whose edge would cut the haze into a flat-topped
        // band that reads as a highlight; like the web version's, it spreads past it (not into the sidebar, which
        // is 29 px to the left; the player bar and queue are drawn over it).
        let clip = ui.clip_rect();
        let room = egui::Rect::from_min_max(clip.min - vec2(29., 44.), clip.max + vec2(44., 44.));
        let mut halo = ui.painter().clone();
        halo.set_clip_rect(room);
        halo.add(ui::text_glow(ink, 22., 0.35, ui::tint(ui.ctx())));
        ui.painter().galley(at, galley, pal().text);
        ui.label(
            mono(&detail.to_uppercase(), 11.)
                .extra_letter_spacing(0.88)
                .color(pal().muted),
        );
    });
}
pub fn section(ui: &mut Ui, title: &str, link: Option<Route>, v: &mut View<'_>) {
    ui.add_space(24.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.;
        ui.label(hud(&title.to_uppercase(), 12.5).extra_letter_spacing(3.));
        if let Some(route) = link
            && ui
                .link(
                    mono("Show all", 10.5)
                        .extra_letter_spacing(0.63)
                        .color(pal().muted),
                )
                .clicked()
        {
            v.go(route);
        }
        // a hairline fading out to the right
        let r = ui.available_rect_before_wrap();
        let y = r.center().y;
        ui::gradient(
            ui.painter(),
            egui::Rect::from_min_max(egui::pos2(r.left(), y), egui::pos2(r.right(), y + 1.)),
            pal().hair2,
            Color32::TRANSPARENT,
            true,
        );
    });
    ui.add_space(4.);
}
pub fn note(ui: &mut Ui, text: &str) {
    ui.add_space(10.);
    ui.label(mono(text, 12.).color(pal().muted));
}

// Keep a single derived result per widget, including while a search changes.
pub fn cached<T: Send + Sync + 'static>(
    ui: &Ui,
    slot: &'static str,
    revision: Id,
    build: impl FnOnce() -> T,
) -> Arc<T> {
    let slot = Id::unique(slot);
    if let Some((old, data)) = ui.data(|d| d.get_temp::<(Id, Arc<T>)>(slot))
        && old == revision
    {
        return data;
    }
    let data = Arc::new(build());
    ui.data_mut(|d| d.insert_temp(slot, (revision, data.clone())));
    data
}

pub struct Album {
    pub card: Card,
    pub artist: Arc<str>,
    pub artist_key: Arc<str>,
    pub year: u32,
    pub duration: f64,
    pub added: i64,
}
pub struct Artist {
    pub card: Card,
    pub albums: Vec<usize>,
    pub songs: usize,
}
pub struct Index {
    pub albums: Arc<Vec<Album>>,
    pub album_order: Arc<Vec<usize>>,
    pub singles: usize,
    pub artists: Arc<Vec<Artist>>,
    pub playlists: Arc<Vec<Card>>,
    pub recent_albums: Vec<usize>,
    pub most_artists: Vec<usize>,
}

pub(crate) fn has_image(c: &CoverSource) -> bool {
    c.has_image()
}
fn cover(s: &Session, ids: &[impl AsRef<str>]) -> Arc<CoverSource> {
    let mut it = ids.iter().map(|id| &s.models.by_id[id].cover);
    it.clone()
        .find(|c| has_image(c))
        .or_else(|| it.next())
        .cloned()
        .unwrap_or_default()
}
impl Index {
    pub fn get(ui: &Ui, v: &View<'_>) -> Arc<Self> {
        Self::for_session(ui, v.s)
    }

    pub(super) fn for_session(ui: &Ui, s: &Session) -> Arc<Self> {
        let slot = Id::unique("library catalog cards");
        let revision = (s.models.album_revision, s.models.playlist_content_revision);
        let current = ui.data(|d| d.get_temp::<((u64, u64), Arc<Self>)>(slot));
        let next = match current {
            Some((old, cards)) if old == revision => return cards,
            // Building a new library always changes both revisions. A
            // change to just one leaves all album and artist cards valid.
            Some((old, cards)) if old.0 == revision.0 || old.1 == revision.1 => Self {
                albums: cards.albums.clone(),
                album_order: if old.0 == revision.0 {
                    cards.album_order.clone()
                } else {
                    Arc::new(Self::album_order(s))
                },
                singles: cards.singles,
                artists: cards.artists.clone(),
                playlists: if old.1 == revision.1 {
                    cards.playlists.clone()
                } else {
                    Arc::new(Self::playlist_cards(s))
                },
                recent_albums: cards.recent_albums.clone(),
                most_artists: cards.most_artists.clone(),
            },
            _ => Self::build(s),
        };
        let cards = Arc::new(next);
        ui.data_mut(|d| d.insert_temp(slot, (revision, cards.clone())));
        cards
    }

    fn playlist_cards(s: &Session) -> Vec<Card> {
        let m = &s.models;
        m.playlists
            .iter()
            .map(|p| {
                let mut seen = HashSet::new();
                let picks: Vec<_> = p
                    .ids
                    .iter()
                    .map(|id| &m.by_id[id])
                    .filter(|t| has_image(&t.cover) && seen.insert(&t.cover.seed))
                    .take(4)
                    .map(|t| t.cover.clone())
                    .collect();
                let art = if let Some(pic) = &p.pic {
                    Art::Cover(pic.clone())
                } else if picks.len() == 4 {
                    Art::Mosaic(picks)
                } else {
                    Art::Cover(picks.into_iter().next().unwrap_or_else(|| {
                        Arc::new(CoverSource {
                            seed: format!("pl:{}", p.id).into(),
                            ..Default::default()
                        })
                    }))
                };
                Card::page(
                    Route::Playlist(p.id.clone()),
                    p.name.as_str(),
                    count(p.ids.len(), "song"),
                    art,
                )
            })
            .collect()
    }

    /// Cards stay in library order. The queue's sorted list supplies
    /// their display positions, including after a change of sort.
    fn album_order(s: &Session) -> Vec<usize> {
        let m = &s.models;
        let mut positions: Vec<_> = m
            .catalog
            .albums
            .iter()
            .enumerate()
            .map(|(pos, g)| (m.album_info[&g.key].first, pos))
            .collect();
        positions.sort_unstable_by_key(|&(first, _)| first);
        let mut order = vec![0; positions.len()];
        for (i, (_, pos)) in positions.into_iter().enumerate() {
            order[pos] = i;
        }
        order
    }

    fn build(s: &Session) -> Self {
        let m = &s.models;
        // Other views use library insertion order even when the Albums page changes sort.
        let mut groups: Vec<_> = m
            .catalog
            .albums
            .iter()
            .enumerate()
            .map(|(pos, g)| (pos, g, &m.album_info[&g.key]))
            .collect();
        groups.sort_unstable_by_key(|(_, _, info)| info.first);
        let mut album_order = vec![0; groups.len()];
        let mut album_idx = HashMap::with_capacity(groups.len());
        let albums: Vec<_> = groups
            .into_iter()
            .enumerate()
            .map(|(i, (pos, g, info))| {
                album_order[pos] = i;
                album_idx.insert(g.key.as_ref(), i);
                let artist = &info.artist;
                let year = info.year;
                let caption = if year == 0 {
                    artist.to_string()
                } else {
                    format!("{artist} · {year}")
                };
                Album {
                    card: Card::page(
                        Route::Album(g.key.clone()),
                        g.name.clone(),
                        caption,
                        Art::Cover(cover(s, &g.ids)),
                    ),
                    artist: artist.clone(),
                    artist_key: info.artist_key.clone(),
                    year,
                    added: info.added,
                    duration: info.duration,
                }
            })
            .collect();
        // Artist cards refer to the same stable album numbers.
        let artists: Vec<_> = m
            .catalog
            .artists
            .iter()
            .map(|g| {
                let mut records: Vec<_> = g
                    .ids
                    .iter()
                    .filter_map(|id| album_idx.get(m.by_id[id].album_key.as_ref()).copied())
                    .collect();
                records.sort_unstable();
                records.dedup();
                let art = records.first().map_or_else(
                    || Art::Cover(cover(s, &g.ids)),
                    |&i| albums[i].card.art.clone(),
                );
                records.sort_by_key(|&i| Reverse(albums[i].year));
                Artist {
                    card: Card::page(
                        Route::Artist(g.key.clone()),
                        g.name.clone(),
                        count(g.ids.len(), "song"),
                        art,
                    ),
                    albums: records,
                    songs: g.ids.len(),
                }
            })
            .collect();
        let playlists = Self::playlist_cards(s);
        // Newest first; albums added at the same moment keep the order their first song has in the library, as in
        // the web version.
        let recent_albums = first_fourteen(albums.len(), |i| Reverse(albums[i].added));
        let most_artists = first_fourteen(m.named_artists(), |i| Reverse(artists[i].songs));
        Self {
            singles: m.catalog.albums.iter().filter(|g| g.ids.len() == 1).count(),
            albums: Arc::new(albums),
            album_order: Arc::new(album_order),
            artists: Arc::new(artists),
            playlists: Arc::new(playlists),
            recent_albums,
            most_artists,
        }
    }
    pub fn page(&self, route: &Route) -> Option<&Card> {
        match route {
            Route::Album(_) => self.albums.iter().map(|a| &a.card).find(|c| c.is(route)),
            Route::Artist(_) => self.artists.iter().map(|a| &a.card).find(|c| c.is(route)),
            Route::Playlist(_) => self.playlists.iter().find(|c| c.is(route)),
            _ => None,
        }
    }
}

/// A small, stable prefix of a sorted list. Later ties go after earlier
/// entries, so once full we can skip anything equal to the last key.
pub(super) struct First<K, V> {
    limit: usize,
    entries: Vec<(K, V)>,
}

impl<K: Ord, V> First<K, V> {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            limit,
            entries: Vec::with_capacity(limit),
        }
    }

    pub(super) fn accepts(&self, key: &K) -> bool {
        self.entries.len() < self.limit || self.entries.last().is_some_and(|(k, _)| key < k)
    }

    pub(super) fn offer(&mut self, key: K, value: V) {
        if !self.accepts(&key) {
            return;
        }
        let i = self.entries.partition_point(|(k, _)| k <= &key);
        if self.entries.len() == self.limit {
            self.entries.pop();
        }
        self.entries.insert(i, (key, value));
    }

    pub(super) fn values(self) -> impl ExactSizeIterator<Item = V> {
        self.entries.into_iter().map(|(_, value)| value)
    }
}

pub(super) fn first_fourteen<K: Ord>(len: usize, key: impl Fn(usize) -> K) -> Vec<usize> {
    let mut first = First::new(len.min(14));
    for i in 0..len {
        first.offer(key(i), i);
    }
    first.values().collect()
}
fn page_keys(route: &Route) -> (&'static str, &str) {
    match route {
        Route::Album(k) => ("album", k.as_ref()),
        Route::Artist(k) => ("artist", k.as_ref()),
        Route::Playlist(k) => ("pl", k.as_str()),
        Route::Liked => ("liked", ""),
        _ => ("songs", ""),
    }
}
#[test]
fn sorting_reuses_cards_and_follows_queue_order_for_repeated_names_and_paths() {
    use super::cards::Target;
    let first =
        json!({"path":"a/one.mp3","artist":"Alpha","album":"Live","title":"One","year":2009});
    let lib = serde_json::from_value(json!({"v":1,"tracks":[
        first.clone(),
        {"path":"b/two.mp3","artist":"Beta","album":"Live","title":"Two","year":1995},
        {"path":"c/three.mp3","artist":"Gamma","album":"Other","title":"Three","year":2024},
        first,
        {"path":"d/four.mp3","artist":"Alpha","title":"Loose"}
    ]}))
    .unwrap();
    let mut s = Session::new(Default::default(), Default::default(), lib);
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let first = Index::for_session(ui, &s);
        assert!(first.albums.len() >= 2);
        for mode in ["recent", "year", "artist", "name", "recent"] {
            s.set_field("albumSort", mode.into());
            s.models.sort_albums(&s.state);
            let index = Index::for_session(ui, &s);
            assert!(Arc::ptr_eq(&first.albums, &index.albums));
            assert_eq!(index.album_order.len(), s.models.catalog.albums.len());
            for (&pos, group) in index.album_order.iter().zip(&s.models.catalog.albums) {
                let card = &index.albums[pos].card;
                assert!(Arc::ptr_eq(&card.title, &group.name));
                assert!(matches!(&card.target, Target::Page(Route::Album(k)) if Arc::ptr_eq(k, &group.key)));
            }
            for (artist, group) in index.artists.iter().zip(&s.models.catalog.artists) {
                assert!(Arc::ptr_eq(&artist.card.title, &group.name));
                assert!(matches!(&artist.card.target, Target::Page(Route::Artist(k)) if Arc::ptr_eq(k, &group.key)));
            }
        }
    });
}

#[test]
fn cards_follow_album_and_playlist_edits_without_rebuilding_for_likes() {
    let lib = serde_json::from_value(json!({"v":1,"tracks":[
        {"path":"1.mp3","title":"A","artist":"Z","album":"First"},
        {"path":"2.mp3","title":"B","artist":"A","album":"Second"}
    ]}))
    .unwrap();
    let mut s = Session::new(Default::default(), Default::default(), lib);
    let list = s.new_playlist("Before", &["1.mp3".into()]);
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let original = Index::for_session(ui, &s);
        assert_eq!(original.playlists[0].title.as_ref(), "Before");
        s.toggle_like(&["1.mp3"]);
        assert!(Arc::ptr_eq(&original, &Index::for_session(ui, &s)));
        s.playlist_rename(&list, "After");
        let renamed = Index::for_session(ui, &s);
        assert!(Arc::ptr_eq(&original.albums, &renamed.albums));
        assert!(Arc::ptr_eq(&original.artists, &renamed.artists));
        assert_eq!(renamed.playlists[0].title.as_ref(), "After");
        assert_eq!(original.playlists[0].title.as_ref(), "Before");
        s.set_field("albumSort", "name".into());
        s.models.sort_albums(&s.state);
        let sorted = Index::for_session(ui, &s);
        assert!(Arc::ptr_eq(&renamed.albums, &sorted.albums));
        assert!(Arc::ptr_eq(&renamed.artists, &sorted.artists));
        assert!(Arc::ptr_eq(&renamed.playlists, &sorted.playlists));
        assert_eq!(
            sorted.albums[sorted.album_order[0]].card.title.as_ref(),
            "First"
        );
        assert_ne!(original.album_order, sorted.album_order);
        s.set_field("edits", json!({"1.mp3":{"album":"Changed"}}));
        s.rebuild();
        let fresh = Index::for_session(ui, &s);
        assert_eq!(
            fresh.albums[fresh.album_order[0]].card.title.as_ref(),
            "Changed"
        );
    });
}

#[test]
fn short_lists_keep_the_first_fourteen_of_the_stable_sort_including_ties() {
    for n in [0, 1, 13, 14, 15, 28, 201, 12_000] {
        for distinct in [1, 5, 23, 23_869] {
            let key = |i| Reverse(i * 7919 % distinct);
            let mut expected: Vec<usize> = (0..n).collect();
            expected.sort_by_key(|&i| key(i));
            expected.truncate(14);
            assert_eq!(first_fourteen(n, key), expected);
            for limit in [0, 1, 5] {
                let mut short = First::new(limit);
                for i in 0..n {
                    short.offer(key(i), i);
                }
                assert_eq!(
                    short.values().collect::<Vec<_>>(),
                    &expected[..limit.min(n)]
                );
            }
        }
    }
}
pub fn page_context(route: &Route, name: &str) -> Value {
    let (kind, key) = page_keys(route);
    json!({"kind":kind,"key":key,"name":name})
}
/// Painting a card only needs a comparison. Build its JSON context on click.
pub fn page_is_now(v: &View<'_>, route: &Route) -> bool {
    let (kind, key) = page_keys(route);
    let current = v.s.state.queue.context(None);
    current["kind"] == kind
        && current["key"].as_str().unwrap_or("") == key
        && v.s.current().is_some()
}
pub fn is_now(v: &View<'_>, ctx: &Value) -> bool {
    let current = v.s.state.queue.context(None);
    v.s.current().is_some()
        && current["kind"] == ctx["kind"]
        && current["key"].as_str().unwrap_or("") == ctx["key"].as_str().unwrap_or("")
}
pub fn play(
    v: &mut View<'_>,
    ids: &[SongId],
    ctx: Value,
    shuffle: bool,
    filtered: bool,
) {
    if ids.is_empty() {
        v.views.toast.set("Nothing to play there yet");
        return;
    }
    if !shuffle && !filtered && is_now(v, &ctx) {
        v.s.toggle(v.player);
        return;
    }
    if shuffle && !v.s.state.queue.shuffled() {
        v.shuffle();
    }
    let start = if v.s.state.queue.shuffled() {
        rand::random_range(0..ids.len())
    } else {
        0
    };
    v.s.play_ids(v.player, ids, start as isize, ctx);
}
pub fn filtered(ui: &Ui, v: &mut View<'_>, ids: &Ids) -> Ids {
    if v.views.filter.trim().is_empty() {
        return ids.clone();
    }
    let key = Id::unique((v.s.generation, &v.views.history.current, &v.views.filter));
    cached(ui, "filtered library tracks", key, || {
        let q = norm(&v.views.filter);
        let terms: Vec<_> = q.split_whitespace().collect();
        v.s.models.filtered(ids, &terms)
    })
    .as_ref()
    .clone()
}
pub fn clip_label(ui: &Ui, r: Rect, text: &str, face: &str, size: f32, color: Color32) {
    ui::spaced(
        ui.painter(),
        r,
        text,
        face,
        size,
        0.,
        color,
        Align2::LEFT_CENTER,
    );
}
pub fn title_bar(ui: &mut Ui, title: &str, meta: &str, controls: f32) -> Rect {
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), TITLE_ROW));
    let mut left = ui::child(
        ui,
        r.with_max_x((r.right() - controls - 8.).max(r.left())),
        "page title",
    );
    heading(&mut left, title, meta);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_title_sits_at_the_same_height() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let middle = |draw: &dyn Fn(&mut Ui)| {
            let output = ctx.run_ui(Default::default(), |ui| draw(ui));
            let y = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == "TITLE" => {
                    Some(t.pos.y + t.galley.size().y / 2.)
                }
                _ => None,
            });
            output.drop_without_applying_deltas();
            y.expect("the title")
        };
        let plain = middle(&|ui| heading(ui, "Title", "Detail"));
        let with_controls = middle(&|ui| {
            title_bar(ui, "Title", "Detail", 100.);
        });
        let with_tabs = middle(&|ui| {
            ui.horizontal(|ui| {
                heading(ui, "Title", "Detail");
                ui.allocate_space(vec2(100., TITLE_ROW));
            });
        });
        let panels = middle(&|ui| crate::ui::panel::page_title(ui, "Title", "Detail", |_| {}));
        assert!((plain - with_controls).abs() <= 1., "{plain} and {with_controls}");
        assert!((plain - with_tabs).abs() <= 1., "{plain} and {with_tabs}");
        assert!((plain - panels).abs() <= 1., "{plain} and {panels}");
    }
}
