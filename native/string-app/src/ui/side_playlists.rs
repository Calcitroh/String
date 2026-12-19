//! The sidebar's playlists: the new category and + buttons, the helpers' buttons left of them, the categories with
//! their playlists (each with its cover), songs dropped onto a playlist, and playlists and categories dragged to a
//! new place.
use crate::{
    integration::helpers::Started,
    model::{CoverSource, Ids, Models, Playlist},
    playlist_tree::{self, Cat, Line, Spot},
    route::Route,
    theme::*,
    ui::{
        self, area,
        covers::{CoverCache, Size},
        menus::{self, caps},
    },
    view::View,
};
use egui::{Align2, Color32, Painter, Rangef, Rect, Sense, StrokeKind, Ui, Vec2, pos2, vec2};
use serde_json::json;
use std::sync::{Arc, Mutex, OnceLock};
use string_core::queue::SongId;

/// Smoke runs only: draw this playlist as if these songs were held over it.
static DEMO: Mutex<Option<(String, Ids)>> = Mutex::new(None);
pub fn demo_drop(target: Option<(String, Ids)>) {
    *DEMO.lock().unwrap() = target;
}

/// Up to four different covers among these songs; songs without a picture don't count.
pub fn cover_picks(m: &Models, ids: &[SongId]) -> Vec<Arc<CoverSource>> {
    let mut seen = [""; 4];
    let mut out = vec![];
    for song in ids.iter().filter_map(|id| m.by_id.get(id)) {
        let c = &song.cover;
        if !c.has_image() {
            continue;
        }
        let key: &str = if song.album_key.is_empty() {
            &song.id
        } else {
            &song.album_key
        };
        if !seen[..out.len()].contains(&key) {
            seen[out.len()] = key;
            out.push(c.clone());
            if out.len() == 4 {
                break;
            }
        }
    }
    out
}
/// A playlist's cover: its own picture when it has one, else four covers in a square, one when it has fewer, a
/// drawn one when it has none.
pub enum Mosaic {
    Picture(Arc<CoverSource>),
    Drawn(Arc<CoverSource>),
    Four([Arc<CoverSource>; 4]),
}
impl Mosaic {
    /// Store just the source choices. The cover cache still handles loading,
    /// scale changes, tint, replacement and texture eviction every frame.
    pub fn new(m: &Models, ids: &[SongId], pic: Option<Arc<CoverSource>>, key: &str) -> Self {
        if let Some(pic) = pic {
            return Self::Picture(pic);
        }
        let picks = cover_picks(m, ids);
        match picks.try_into() {
            Ok(four) => Self::Four(four),
            Err(fewer) => match fewer.into_iter().next() {
                Some(first) => Self::Picture(first),
                None => Self::Drawn(Arc::new(CoverSource {
                    seed: format!("pl:{key}").into(),
                    ..Default::default()
                })),
            },
        }
    }
    pub fn lead(&self) -> Option<&Arc<CoverSource>> {
        match self {
            Self::Picture(pic) => Some(pic),
            Self::Drawn(_) => None,
            Self::Four(picks) => Some(&picks[0]),
        }
    }
    pub fn paint(
        &self,
        p: &Painter,
        r: Rect,
        covers: &mut CoverCache,
        size: Size,
        tint: Option<Tint>,
    ) {
        let picks = match self {
            Self::Four(picks) => picks,
            Self::Picture(source) | Self::Drawn(source) => {
                ui::sleeve(p, r, covers.get(source, size, tint));
                return;
            }
        };
        p.rect_filled(r, 1, pal().panel2);
        let half = r.size() / 2.;
        let tile_size = if half.x <= 48. {
            covers.row_size(half.x)
        } else {
            Size::Small
        };
        for (i, source) in picks.iter().enumerate() {
            let cell = Rect::from_min_size(
                r.min + vec2((i % 2) as f32 * half.x, (i / 2) as f32 * half.y),
                half,
            );
            if let Some(art) = covers.get(source, tile_size, tint) {
                ui::image(p, cell, &art.cover);
            }
        }
        p.rect_stroke(r, 1, (1., pal().hair), StrokeKind::Inside);
    }
}
fn fade_right(p: &Painter, r: Rect, color: Color32) {
    ui::gradient(p, r, color, Color32::TRANSPARENT, true);
}
/// The helper programs' small round buttons, left of the new category and `+` buttons: as many as fit before the
/// heading, the rest in a menu under "more". A helper String started that still runs shows lit.
fn helper_buttons(ui: &mut Ui, v: &mut View<'_>, r: Rect, cy: f32, hi: Tint) {
    v.platform.helpers_focus(ui.input(|i| i.focused));
    let h = &mut v.platform.helpers;
    if let Some(ids) = &mut h.drawn {
        ids.clear();
    }
    if h.list().is_empty() {
        return;
    }
    // Only a self-test records the button order. Borrow live names, icons
    // and tooltips and defer any launch until after drawing the menu.
    let mut drawn = h.drawn.take();
    let helpers = h.list();
    const STEP: f32 = 28.;
    let plus = r.right() - 76.;
    let slots = (((plus - (r.left() + 100.)) / STEP).floor() as usize).max(1);
    let (shown, more) = if helpers.len() > slots {
        (slots - 1, true)
    } else {
        (helpers.len(), false)
    };
    let count = shown + usize::from(more);
    let mut clicked = None;
    for (i, helper) in helpers.iter().take(shown).enumerate() {
        let id = &helper.id;
        let at = area(plus - STEP * (count - i) as f32, cy - 13., 26., 26.);
        // a faint ring at rest, so it reads as a button of its own and not as the heading's
        ui.painter()
            .circle_stroke(at.center(), at.width() / 2. - 0.5, (1., pal().hair2));
        let res = ui
            .push_id(("helper", id), |ui| {
                ui::round_btn(
                    ui,
                    at,
                    &helper.glyph,
                    &helper.title,
                    h.is_open(id),
                    false,
                    hi,
                )
            })
            .inner;
        if let Some(ids) = &mut drawn {
            ids.push(id.clone());
        }
        if res.clicked() {
            clicked = Some(id.clone());
        }
    }
    if more {
        let at = area(plus - STEP, cy - 13., 26., 26.);
        ui.painter()
            .circle_stroke(at.center(), at.width() / 2. - 0.5, (1., pal().hair2));
        let res = ui::round_btn(ui, at, "more", "More helpers", false, false, hi);
        egui::Popup::menu(&res).show(|ui| {
            for helper in &helpers[shown..] {
                let label = if h.is_open(&helper.id) {
                    format!("{} (open)", helper.name)
                } else {
                    helper.name.clone()
                };
                if ui.button(label).on_hover_text(&helper.title).clicked() {
                    clicked = Some(helper.id.clone());
                }
            }
        });
        if let Some(ids) = &mut drawn {
            ids.extend(helpers[shown..].iter().map(|x| x.id.clone()));
        }
    }
    h.drawn = drawn;
    if let Some(id) = clicked {
        start_helper(v, &id);
    }
}
fn start_helper(v: &mut View<'_>, id: &str) {
    let name = v
        .platform
        .helpers
        .list()
        .iter()
        .find(|h| h.id == id)
        .map_or_else(|| id.to_owned(), |h| h.name.clone());
    match v.platform.helpers.start(id) {
        Ok(Started::Started) => v.views.toast.set(format!("Starting {name}…")),
        Ok(Started::AlreadyOpen(true)) => {}
        Ok(Started::AlreadyOpen(false)) => v.views.toast.set(format!("{name} is already open.")),
        Ok(Started::SelfTest) => v.views.toast.set("Helpers don’t start in a self-test."),
        Err(e) => {
            v.platform.log.write("add-ons", format!("{id}: {e}"));
            v.views.toast.set(format!("{name} couldn’t start: {e}"));
        }
    }
}
/// What's held while a playlist or a category is dragged to a new place in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    Playlist(String),
    Cat(String),
}
/// Where the held one would go.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Landing {
    Playlist(Spot),
    /// Before this category (`None`: last).
    Cat(Option<String>),
}
/// How the sidebar shows where it would go: a line at this height, or this line of the list lit.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    At(f32),
    Lit(usize),
}
/// Where a held playlist or category lands with the pointer at height `y`, given where each line of the list is.
fn land(
    lines: &[(Rangef, Line)],
    playlists: &[Playlist],
    cats: &[Cat],
    held: &Held,
    y: f32,
) -> Option<(Landing, Mark)> {
    let (last_span, _) = lines.last()?;
    let past = y >= last_span.max;
    let cat_id = |c: Option<usize>| c.and_then(|c| cats.get(c)).map(|c| c.id.clone());
    match held {
        Held::Playlist(_) => {
            if past {
                // Below everything: last in the last group.
                let spot = Spot {
                    cat: cat_id(cats.len().checked_sub(1)),
                    before: None,
                };
                return Some((Landing::Playlist(spot), Mark::At(last_span.max)));
            }
            let k = lines.iter().position(|(span, _)| y < span.max)?;
            let (span, line) = &lines[k];
            match *line {
                Line::Playlist(i) => {
                    let p = playlists.get(i)?;
                    let cat = cat_id(p.cat);
                    if y < span.center() {
                        let before = Some(p.id.clone());
                        Some((Landing::Playlist(Spot { cat, before }), Mark::At(span.min)))
                    } else {
                        let before = playlists
                            .get(i + 1)
                            .filter(|q| q.cat == p.cat)
                            .map(|q| q.id.clone());
                        Some((Landing::Playlist(Spot { cat, before }), Mark::At(span.max)))
                    }
                }
                Line::Cat(c) if y < span.min + span.span() * 0.3 => {
                    // On the heading's top edge: last in the group above it.
                    let spot = Spot {
                        cat: cat_id(c.checked_sub(1)),
                        before: None,
                    };
                    Some((Landing::Playlist(spot), Mark::At(span.min)))
                }
                Line::Cat(c) => {
                    let first = playlists
                        .iter()
                        .find(|q| q.cat == Some(c))
                        .map(|q| q.id.clone());
                    let spot = Spot {
                        cat: cat_id(Some(c)),
                        before: first,
                    };
                    Some((Landing::Playlist(spot), Mark::Lit(k)))
                }
                Line::Empty(c) => {
                    let spot = Spot {
                        cat: cat_id(Some(c)),
                        before: None,
                    };
                    Some((Landing::Playlist(spot), Mark::Lit(k)))
                }
            }
        }
        Held::Cat(_) => {
            // Each category's part of the list: its heading down to the next heading.
            let heads: Vec<(f32, usize)> = lines
                .iter()
                .filter_map(|(span, l)| match l {
                    Line::Cat(c) => Some((span.min, *c)),
                    _ => None,
                })
                .collect();
            let &(first_top, first) = heads.first()?;
            if y < first_top {
                return Some((Landing::Cat(cat_id(Some(first))), Mark::At(first_top)));
            }
            for (j, &(top, c)) in heads.iter().enumerate() {
                let next = heads.get(j + 1);
                let bottom = next.map_or(last_span.max, |h| h.0);
                if y < bottom || next.is_none() {
                    return Some(if y < (top + bottom) / 2. {
                        (Landing::Cat(cat_id(Some(c))), Mark::At(top))
                    } else {
                        (
                            Landing::Cat(next.and_then(|h| cat_id(Some(h.1)))),
                            Mark::At(bottom),
                        )
                    });
                }
            }
            None
        }
    }
}
pub(crate) const PLAYLIST_H: f32 = 46.;
pub(crate) const CAT_H: f32 = 30.;

fn line_size(line: &Line) -> (f32, f32) {
    match line {
        Line::Playlist(_) => (PLAYLIST_H, 1.),
        Line::Cat(_) | Line::Empty(_) => (CAT_H, 0.),
    }
}

// After a clipped row, advance over adjacent clipped rows as one. Categories,
// empty groups and playlist gaps still take exactly their usual space.
fn skip_clipped(ui: &mut Ui, row: Rect, next: &[Line]) -> usize {
    let clip = ui.clip_rect().expand(1.);
    let below = row.top() > clip.bottom();
    if !below && row.bottom() >= clip.top() {
        return 0;
    }
    let mut last = row;
    let mut y = ui.cursor().top();
    let mut gap = 0.;
    let mut count = 0;
    for line in next {
        let (h, after) = line_size(line);
        // In this range each integer step preserves the UI's 1/32 point grid.
        if y.abs() + h + after >= 524_288. || (!below && y + h >= clip.top()) {
            break;
        }
        last.min.y = y;
        last.max.y = y + h;
        y = last.max.y + after;
        gap = after;
        count += 1;
    }
    if count != 0 {
        ui.advance_cursor_after_rect(last);
        ui.skip_ahead_auto_ids(count - 1);
        if gap > 0. {
            ui.add_space(gap);
        }
    }
    count
}
/// A category's fold mark: pointing down while open, right while folded.
fn chevron(p: &Painter, c: egui::Pos2, open: bool, color: Color32) {
    let (a, b, d) = if open {
        (vec2(-3.5, -1.8), vec2(3.5, -1.8), vec2(0., 2.2))
    } else {
        (vec2(-1.8, -3.5), vec2(-1.8, 3.5), vec2(2.2, 0.))
    };
    let stroke = (1.4, color);
    p.line_segment([c + a, c + d], stroke);
    p.line_segment([c + d, c + b], stroke);
}
struct Tile {
    label: String,
    mosaic: Mosaic,
}
struct Sidebar {
    lines: Vec<Line>,
    counts: Vec<usize>,
    tiles: Vec<OnceLock<Box<Tile>>>,
}
impl Sidebar {
    // A folded group still displays its open and playing lists. Refresh
    // these choices on a route or queue change, and all tiles on edits.
    fn cached(ui: &Ui, models: &Models, open: Option<&str>, playing: Option<&str>) -> Arc<Self> {
        crate::screens::library::cached(
            ui,
            "sidebar playlists",
            egui::Id::unique((models.playlist_revision, open, playing)),
            || Self::new(models, open, playing),
        )
    }
    fn new(models: &Models, open: Option<&str>, playing: Option<&str>) -> Self {
        let keep: Vec<_> = [open, playing].into_iter().flatten().collect();
        let mut counts = vec![0; models.playlist_cats.len()];
        for pl in &models.playlists {
            if let Some(c) = pl.cat {
                counts[c] += 1;
            }
        }
        Self {
            lines: playlist_tree::lines(&models.playlists, &models.playlist_cats, &keep),
            counts,
            tiles: (0..models.playlists.len())
                .map(|_| OnceLock::new())
                .collect(),
        }
    }
    fn tile(&self, i: usize, models: &Models) -> &Tile {
        self.tiles[i].get_or_init(|| {
            let pl = &models.playlists[i];
            Box::new(Tile {
                label: menus::plural(pl.entries, "song"),
                mosaic: Mosaic::new(models, &pl.ids, pl.pic.clone(), &pl.id),
            })
        })
    }
}
/// `r` runs from the "Playlists" heading down to the sidebar's foot.
pub fn show(ui: &mut Ui, v: &mut View<'_>, r: Rect) {
    // The sidebar paints before the source list. Let the release frame rebind its
    // rows (including playlist occurrences) before committing the drop.
    let slot = egui::Id::unique("released playlist drop");
    type Released = (String, Ids, u64, u64, Route, String, String);
    if let Some((playlist, ids, generation, plays, route, filter, query)) =
        ui.data_mut(|d| d.remove_temp::<Released>(slot))
    {
        if generation == v.s.generation
            && plays == v.s.plays_revision
            && route == v.views.history.current
            && filter == v.views.filter
            && query == v.views.query
        {
            drop_songs(v, &playlist, &ids);
        } else {
            v.views
                .toast
                .set("The song list changed. Drag the songs again.");
        }
    }
    let hi = v.tint;
    let p = ui.painter().clone();
    let cy = r.top() + 14.;
    caps(
        &p,
        pos2(r.left() + 22., cy + 1.5),
        Align2::LEFT_CENTER,
        "Playlists",
        "HUD",
        10.5,
        0.2,
        pal().faint,
    );
    helper_buttons(ui, v, r, cy, hi);
    if ui::icon_btn(
        ui,
        area(r.right() - 76., cy - 13., 26., 26.),
        "folder",
        "New category",
        false,
        hi,
    )
    .clicked()
    {
        menus::new_category(v, None);
    }
    if ui::icon_btn(
        ui,
        area(r.right() - 48., cy - 13., 26., 26.),
        "plus",
        "New playlist",
        false,
        hi,
    )
    .clicked()
    {
        menus::new_playlist(v, Ids::default(), true);
    }
    let body = Rect::from_min_max(
        pos2(r.left() + 10., r.top() + 34.),
        pos2(r.right() - 10., r.bottom()),
    );
    let mut list = ui::child(ui, body, "playlists");
    list.spacing_mut().item_spacing = Vec2::ZERO;
    if v.s.models.playlists.is_empty() && v.s.models.playlist_cats.is_empty() {
        let mut note = ui::child(&mut list, body.shrink2(vec2(12., 6.)), "note");
        note.add(
            egui::Label::new(
                mono("Make one with +, then drag songs onto it.", 10.5).color(pal().faint),
            )
            .wrap(),
        );
        return;
    }
    let from = v.s.state.queue.context(None);
    let playing = (v.s.current().is_some() && from["kind"] == "pl")
        .then(|| from["key"].as_str().unwrap_or(""));
    let open = match &v.views.history.current {
        Route::Playlist(k) => Some(k.as_str()),
        _ => None,
    };
    let sidebar = Sidebar::cached(ui, &v.s.models, open, playing);
    let demo = DEMO.lock().unwrap().clone();
    let ctx = ui.ctx().clone();
    let held = egui::DragAndDrop::payload::<Held>(&ctx).map(|h| (*h).clone());
    let pointer = ctx.pointer_latest_pos();
    let time = ui.input(|i| i.time);
    let mut go = None;
    let mut menu = None;
    let mut dropped = None;
    let mut fold = None;
    let mut add_in = None;
    let mut landing = None;
    egui::ScrollArea::vertical()
        .id_salt("side playlists")
        .auto_shrink([false, false])
        .show(&mut list, |ui| {
            let w = ui.available_width();
            let needed = if held.is_some() {
                sidebar.lines.len()
            } else {
                0
            };
            let mut placed: Vec<(Rangef, Line)> = Vec::with_capacity(needed);
            let mut rows: Vec<Rect> = Vec::with_capacity(needed);
            let can_skip = sidebar.lines.len() >= 24 && held.is_none() && super::can_skip_rows(ui);
            let mut index = 0;
            while let Some(line) = sidebar.lines.get(index) {
                index += 1;
                let (h, gap) = line_size(line);
                let sense = match line {
                    Line::Empty(_) => Sense::hover(),
                    _ => Sense::click_and_drag(),
                };
                let (row, res) = ui.allocate_exact_size(vec2(w, h), sense);
                if gap > 0. {
                    ui.add_space(gap);
                }
                if held.is_some() {
                    placed.push((row.y_range(), line.clone()));
                    rows.push(row);
                }
                if !ui.is_rect_visible(row) {
                    if can_skip {
                        index += skip_clipped(ui, res.rect, &sidebar.lines[index..]);
                    }
                    continue;
                }
                let p = ui.painter().clone();
                match *line {
                    Line::Playlist(i) => {
                        let pl = &v.s.models.playlists[i];
                        let (id, name) = (&pl.id, &pl.name);
                        res.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, name.as_str())
                        });
                        let on = open == Some(id.as_str());
                        let lifted = matches!(&held, Some(Held::Playlist(k)) if k == id);
                        let held_songs = demo.as_ref().filter(|d| d.0 == *id).map(|d| d.1.clone());
                        let drop = res.dnd_hover_payload::<Ids>().is_some() || held_songs.is_some();
                        let hover = res.hovered() && held.is_none();
                        let light = ui::feedback(&res, hover);
                        if drop {
                            p.rect(row, 0, hi.ink(0.14), (1., hi.ink(0.6)), StrokeKind::Inside);
                        } else if on {
                            fade_right(&p, row, hi.ink(0.12));
                            p.vline(row.left() + 1., row.y_range().shrink(9.), (2., hi.ink(1.)));
                        } else if light > 0. {
                            p.rect_filled(row, 0, crate::theme::white(0.045 * light));
                        }
                        let mut p = p;
                        if lifted {
                            p.multiply_opacity(0.35);
                        }
                        let tile = sidebar.tile(i, &v.s.models);
                        let cover = area(row.left() + 12., row.center().y - 16., 32., 32.);
                        let size = v.covers.row_size(cover.width());
                        tile.mosaic
                            .paint(&p, cover, v.covers, size, v.mono.then_some(v.tint));
                        let x = row.left() + 54.;
                        let live = playing == Some(id.as_str());
                        let end = row.right() - if live { 34. } else { 8. };
                        ui::label(
                            &p,
                            area(x, row.top() + 7., end - x, 18.),
                            name,
                            "UI",
                            13.,
                            if drop {
                                pal().text
                            } else if on {
                                hi.ink(1.)
                            } else {
                                pal().muted.lerp_to_gamma(pal().text, light)
                            },
                        );
                        ui::label(
                            &p,
                            area(x, row.top() + 25., end - x, 14.),
                            &tile.label,
                            "Mono",
                            10.5,
                            pal().faint,
                        );
                        if live {
                            menus::eq_bars(
                                &p,
                                area(row.right() - 32., row.center().y - 10., 22., 20.),
                                v.st.playing,
                                time,
                                hi,
                            );
                        }
                        if let Some(ids) = held_songs {
                            menus::ghost(
                                ui.ctx(),
                                pos2(row.right() - 60., row.center().y - 6.),
                                menus::drag_text(&v.s.models, &ids),
                                hi,
                            );
                        }
                        if res.drag_started() {
                            res.dnd_set_drag_payload(Held::Playlist(id.clone()));
                        }
                        if res.clicked() {
                            go = Some(id.clone());
                        }
                        if res.secondary_clicked() {
                            menu = Some((
                                json!({"kind":"pl","key":id}),
                                res.interact_pointer_pos().unwrap_or(row.center()),
                            ));
                        }
                        if let Some(ids) = res.dnd_release_payload::<Ids>() {
                            dropped = Some((id.clone(), (*ids).clone()));
                        }
                    }
                    Line::Cat(c) => {
                        let cat = &v.s.models.playlist_cats[c];
                        let (id, name, closed) =
                            (cat.id.clone(), menus::shown_cat_name(&cat.name), cat.closed);
                        res.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, name.as_str())
                        });
                        let lifted = held.as_ref() == Some(&Held::Cat(id.clone()));
                        let hover = ui.rect_contains_pointer(row) && held.is_none();
                        let mut p = p;
                        if lifted {
                            p.multiply_opacity(0.35);
                        }
                        let ink = if hover { pal().text } else { pal().faint };
                        chevron(
                            &p,
                            pos2(row.left() + 17., row.center().y + 1.),
                            !closed,
                            ink,
                        );
                        let mine = sidebar.counts[c];
                        let right = row.right() - if hover { 36. } else { 10. };
                        let label = caps(
                            &p.with_clip_rect(Rect::from_min_max(
                                pos2(row.left(), row.top()),
                                pos2(right - if closed { 24. } else { 0. }, row.bottom()),
                            )),
                            pos2(row.left() + 28., row.center().y + 1.),
                            Align2::LEFT_CENTER,
                            &name,
                            "HUD",
                            10.,
                            0.16,
                            ink,
                        );
                        let _ = label;
                        if closed && mine > 0 {
                            p.text(
                                pos2(right, row.center().y + 1.),
                                Align2::RIGHT_CENTER,
                                mine.to_string(),
                                font("Mono", 10.),
                                pal().faint,
                            );
                        }
                        let mut on_plus = false;
                        if hover {
                            let at = area(row.right() - 30., row.center().y - 12., 24., 24.);
                            let plus = ui.push_id(("cat plus", &id), |ui| {
                                ui::icon_btn(ui, at, "plus", "New playlist here", false, hi)
                            });
                            on_plus = plus.inner.hovered();
                            if plus.inner.clicked() {
                                add_in = Some(id.clone());
                            }
                        }
                        if res.drag_started() {
                            res.dnd_set_drag_payload(Held::Cat(id.clone()));
                        }
                        if res.clicked() && !on_plus {
                            fold = Some(id.clone());
                        }
                        if res.secondary_clicked() {
                            menu = Some((
                                json!({"cat": id}),
                                res.interact_pointer_pos().unwrap_or(row.center()),
                            ));
                        }
                    }
                    Line::Empty(_) => {
                        let inner = row.shrink2(vec2(12., 4.));
                        let c = [
                            inner.left_top(),
                            inner.right_top(),
                            inner.right_bottom(),
                            inner.left_bottom(),
                            inner.left_top(),
                        ];
                        p.extend(egui::Shape::dashed_line(&c, (1., pal().hair2), 3., 3.));
                        ui::label(
                            &p,
                            inner.shrink2(vec2(10., 0.)),
                            "Drag playlists here",
                            "Mono",
                            10.,
                            pal().faint,
                        );
                    }
                }
            }
            ui.add_space(14.);
            // A playlist or a category held over the list: where it would go, and the list scrolls at its edges.
            if let (Some(h), Some(at)) = (&held, pointer)
                && ui.clip_rect().expand2(vec2(10., 0.)).contains(at)
            {
                let clip = ui.clip_rect();
                let edge = 28.;
                let speed = if at.y < clip.top() + edge {
                    (clip.top() + edge - at.y) / edge * 9.
                } else if at.y > clip.bottom() - edge {
                    -(at.y - (clip.bottom() - edge)) / edge * 9.
                } else {
                    0.
                };
                if speed != 0. {
                    ui.scroll_with_delta(vec2(0., speed));
                }
                let models = &v.s.models;
                if let Some((l, mark)) =
                    land(&placed, &models.playlists, &models.playlist_cats, h, at.y)
                {
                    let p = ui.painter();
                    match mark {
                        Mark::At(y) => {
                            let x = rows.first().map_or(clip.x_range(), |r| r.x_range());
                            p.hline(x.shrink(6.), y, (2., hi.ink(1.)));
                            p.circle_stroke(pos2(x.min + 6., y), 3., (1.5, hi.ink(1.)));
                        }
                        Mark::Lit(k) => {
                            p.rect(
                                rows[k],
                                0,
                                hi.ink(0.14),
                                (1., hi.ink(0.6)),
                                StrokeKind::Inside,
                            );
                        }
                    }
                    landing = Some(l);
                }
                ui::next_frame(ui.ctx());
            }
        });
    if let Some(h) = &held {
        if let Some(at) = pointer {
            let name = match h {
                Held::Playlist(id) => {
                    v.s.models
                        .playlists
                        .iter()
                        .find(|p| &p.id == id)
                        .map(|p| p.name.clone())
                }
                Held::Cat(id) => {
                    v.s.models
                        .playlist_cats
                        .iter()
                        .find(|c| &c.id == id)
                        .map(|c| menus::shown_cat_name(&c.name))
                }
            };
            if let Some(name) = name {
                menus::ghost(&ctx, at, name, hi);
            }
        }
        if ctx.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(&ctx);
            match (h, landing) {
                (Held::Playlist(id), Some(Landing::Playlist(to))) => {
                    v.s.playlist_place(id, &to);
                }
                (Held::Cat(id), Some(Landing::Cat(before))) => {
                    v.s.category_move(id, before.as_deref());
                }
                _ => {}
            }
        }
    }
    if let Some(id) = go {
        v.go(Route::Playlist(id));
    }
    if let Some(id) = fold {
        v.s.category_toggle(&id);
    }
    if let Some(id) = add_in {
        menus::new_playlist_in(v, &id);
    }
    if let Some((what, at)) = menu {
        match what["cat"].as_str() {
            Some(id) => menus::cat_menu(id, at),
            None => menus::ctx_menu(what, at, None),
        }
    }
    if let Some((id, ids)) = dropped {
        ui.data_mut(|d| {
            d.insert_temp(
                slot,
                (
                    id,
                    ids,
                    v.s.generation,
                    v.s.plays_revision,
                    v.views.history.current.clone(),
                    v.views.filter.clone(),
                    v.views.query.clone(),
                ),
            )
        });
        ui.ctx().request_repaint();
    }
}

pub(crate) fn drop_songs(v: &mut View<'_>, playlist: &str, ids: &Ids) {
    let mut live = [&v.views.selection, &v.views.artist_popular_selection]
        .into_iter()
        .find_map(|source| source.dragged_ids(ids))
        .unwrap_or_default();
    live.retain(|id| v.s.models.catalog.tracks.contains_key(id));
    if live.is_empty() {
        v.views
            .toast
            .set("The dragged songs are no longer selected in the source list.");
    } else {
        menus::add_to_playlist(v, playlist, &live);
        if live.len() < ids.len()
            && let Some((message, _)) = &mut v.views.toast.current
        {
            let missing = ids.len() - live.len();
            if missing == 1 {
                message.push_str(". One song left the selection.");
            } else {
                message.push_str(&format!(". {missing} songs left the selection."));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipping_mixed_groups_keeps_hit_boxes_widget_ids_and_scroll_range() {
        let ctx = egui::Context::default();
        let output = ctx.run_ui(Default::default(), |root| {
            for count in [24, 400, 12_500] {
                let lines: Vec<_> = (0..count)
                    .map(|i| match i % 13 {
                        0 | 2 => Line::Cat(i),
                        1 => Line::Empty(i),
                        _ => Line::Playlist(i),
                    })
                    .collect();
                let total: f32 = lines.iter().map(line_size).map(|(h, gap)| h + gap).sum();
                for fraction in [0., 0.023, 0.49, 0.99, 1.] {
                    for edge in [-0.03125, 0., 0.03125] {
                        let top = 95.125 - total * fraction + edge;
                        let run = |skip| {
                            let mut ui = Ui::new(
                                root.ctx().clone(),
                                egui::Id::unique("sidebar row test"),
                                egui::UiBuilder::new()
                                    .max_rect(area(21.1, top, 237.7, 5000.))
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            ui.set_clip_rect(area(21., 95.125, 350., 480.));
                            assert!(ui::can_skip_rows(&ui));
                            let mut drawn = vec![];
                            let mut n = 0;
                            let mut skipped = 0;
                            while let Some(line) = lines.get(n) {
                                let (h, gap) = line_size(line);
                                let (row, res) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), h),
                                    Sense::click_and_drag(),
                                );
                                if gap > 0. {
                                    ui.add_space(gap);
                                }
                                n += 1;
                                if ui.is_rect_visible(row) {
                                    drawn.push((n, row, res.rect, res.id));
                                } else if skip {
                                    let off = skip_clipped(&mut ui, res.rect, &lines[n..]);
                                    n += off;
                                    skipped += off;
                                }
                            }
                            if skip && count == 400 {
                                assert!(skipped > 375);
                            }
                            ui.add_space(14.);
                            (drawn, ui.min_rect(), ui.cursor(), ui.next_auto_id())
                        };
                        assert_eq!(run(true), run(false), "count={count} top={top}");
                    }
                }
            }
        });
        output.drop_without_applying_deltas();
    }

    fn pl(id: &str, cat: Option<usize>) -> Playlist {
        Playlist {
            id: id.into(),
            name: id.to_uppercase(),
            ids: Ids::default(),
            entries: 0,
            cat,
            pic: None,
        }
    }
    fn cat(id: &str) -> Cat {
        Cat {
            id: id.into(),
            name: id.into(),
            closed: false,
        }
    }
    /// a, b outside; Moods with m; Gym empty. Lines 0-40, 40-80, Moods 80-100, m 100-140, Gym 140-160, empty 160-180.
    fn layout() -> (Vec<(Rangef, Line)>, Vec<Playlist>, Vec<Cat>) {
        let playlists = vec![pl("a", None), pl("b", None), pl("m", Some(0))];
        let cats = vec![cat("moods"), cat("gym")];
        let lines = playlist_tree::lines(&playlists, &cats, &[]);
        assert_eq!(
            lines,
            [
                Line::Playlist(0),
                Line::Playlist(1),
                Line::Cat(0),
                Line::Playlist(2),
                Line::Cat(1),
                Line::Empty(1)
            ]
        );
        let mut y = 0.;
        let placed = lines
            .into_iter()
            .map(|l| {
                let h = if matches!(l, Line::Playlist(_)) {
                    40.
                } else {
                    20.
                };
                y += h;
                (Rangef::new(y - h, y), l)
            })
            .collect();
        (placed, playlists, cats)
    }
    fn spot(cat: Option<&str>, before: Option<&str>) -> Landing {
        Landing::Playlist(Spot {
            cat: cat.map(Into::into),
            before: before.map(Into::into),
        })
    }

    #[test]
    fn sidebar_reuses_visible_tiles_and_tracks_missing_entries_edits_folds_and_playing() {
        use string_core::library::{Library, Track};
        let mut lib = Library::default();
        for i in 0..6 {
            let mut t = Track {
                path: format!("{i}.wav").into(),
                cover: if i == 5 {
                    Arc::default()
                } else {
                    format!("cover{i}").into()
                },
                ..Default::default()
            };
            t.tags.album = format!("Record {}", i.max(1)).into();
            t.tags.artist = "Band".into();
            lib.tracks.push(t);
        }
        let mut s = crate::playback::Session::new(Default::default(), Default::default(), lib);
        s.set_field(
            "playlistCats",
            json!([{"id":"g","name":"Mixes","closed":false}]),
        );
        s.set_field("playlists", json!([
            {"id":"a","cat":"g","name":"A","items":["0.wav","missing","1.wav",{"id":"2.wav"},"3.wav","4.wav"]},
            {"id":"b","cat":"g","name":"B","items":["5.wav"]},
            {"id":"c","cat":"g","name":"C","items":["0.wav","1.wav","2.wav"]}
        ]));
        s.rebuild();
        egui::__run_test_ui(|ui| {
            let first = Sidebar::cached(ui, &s.models, None, None);
            assert!(first.tiles.iter().all(|t| t.get().is_none()));
            assert_eq!(first.counts, [3]);
            let a = first.tile(0, &s.models);
            assert_eq!(a.label, "6 songs");
            assert_eq!(s.models.playlists[0].ids.len(), 5);
            let Mosaic::Four(ref pictures) = a.mosaic else {
                panic!("distinct albums")
            };
            assert_eq!(
                pictures.each_ref().map(|c| c.fallback.as_ref()),
                ["cover0", "cover2", "cover3", "cover4"]
            );
            assert!(first.tiles[1].get().is_none());
            let current = Sidebar::cached(ui, &s.models, None, None);
            assert!(std::ptr::eq(a, current.tile(0, &s.models)));
            let b = first.tile(1, &s.models);
            assert_eq!(b.label, "1 song");
            let Mosaic::Drawn(ref empty) = b.mosaic else {
                panic!("expected generated cover")
            };
            assert_eq!(&*empty.seed, "pl:b");
            assert!(b.mosaic.lead().is_none());
            let c = first.tile(2, &s.models);
            assert!(matches!(&c.mosaic, Mosaic::Picture(pic) if &*pic.fallback == "cover0"));
            let generation = s.generation;
            s.category_toggle("g");
            assert_eq!(generation, s.generation);
            let closed = Sidebar::cached(ui, &s.models, None, None);
            assert_eq!(closed.lines, [Line::Cat(0)]);
            let active = Sidebar::cached(ui, &s.models, Some("c"), Some("a"));
            assert_eq!(
                active.lines,
                [Line::Cat(0), Line::Playlist(0), Line::Playlist(2)]
            );
            s.playlist_remove("a", &[5]);
            let changed = Sidebar::cached(ui, &s.models, Some("c"), Some("a"));
            let edited = changed.tile(0, &s.models);
            assert_eq!(edited.label, "5 songs");
            assert!(matches!(edited.mosaic, Mosaic::Picture(_)));
            assert_eq!(a.label, "6 songs");
            s.category_toggle("g");
            assert_eq!(
                Sidebar::cached(ui, &s.models, None, None).lines,
                first.lines
            );
        });
    }

    #[test]
    fn a_held_playlist_lands_above_or_below_a_row_and_into_a_category() {
        let (lines, pls, cats) = layout();
        let held = Held::Playlist("b".into());
        let at = |y| land(&lines, &pls, &cats, &held, y).unwrap();
        assert_eq!(at(5.), (spot(None, Some("a")), Mark::At(0.)));
        assert_eq!(at(30.), (spot(None, Some("b")), Mark::At(40.)));
        // Below b: last outside any category.
        assert_eq!(at(70.), (spot(None, None), Mark::At(80.)));
        // The top edge of Moods' heading: still outside; the rest of it: first in Moods.
        assert_eq!(at(82.), (spot(None, None), Mark::At(80.)));
        assert_eq!(at(95.), (spot(Some("moods"), Some("m")), Mark::Lit(2)));
        assert_eq!(at(130.), (spot(Some("moods"), None), Mark::At(140.)));
        // An empty category takes it; below everything is last in the last category.
        assert_eq!(at(170.), (spot(Some("gym"), None), Mark::Lit(5)));
        assert_eq!(at(400.), (spot(Some("gym"), None), Mark::At(180.)));
    }

    #[test]
    fn a_held_category_lands_between_categories() {
        let (lines, pls, cats) = layout();
        let held = Held::Cat("gym".into());
        let at = |y| land(&lines, &pls, &cats, &held, y).unwrap();
        assert_eq!(at(10.), (Landing::Cat(Some("moods".into())), Mark::At(80.)));
        // Moods' part runs 80-140: its upper half is before it, its lower half before Gym.
        assert_eq!(
            at(100.),
            (Landing::Cat(Some("moods".into())), Mark::At(80.))
        );
        assert_eq!(at(120.), (Landing::Cat(Some("gym".into())), Mark::At(140.)));
        assert_eq!(at(175.), (Landing::Cat(None), Mark::At(180.)));
        assert_eq!(at(900.), (Landing::Cat(None), Mark::At(180.)));
    }

    #[test]
    fn nothing_to_land_on_without_lines_or_categories() {
        assert!(land(&[], &[], &[], &Held::Playlist("a".into()), 3.).is_none());
        let lines = [(Rangef::new(0., 40.), Line::Playlist(0))];
        assert!(land(&lines, &[pl("a", None)], &[], &Held::Cat("x".into()), 3.).is_none());
    }

    #[test]
    fn a_folded_category_keeps_only_the_playlist_open_or_playing() {
        let pls = vec![pl("m1", Some(0)), pl("m2", Some(0)), pl("e", Some(1))];
        let mut cats = vec![cat("moods"), cat("empty")];
        cats[0].closed = true;
        cats[1].closed = true;
        assert_eq!(
            playlist_tree::lines(&pls, &cats, &["m2"]),
            [Line::Cat(0), Line::Playlist(1), Line::Cat(1)]
        );
        assert_eq!(playlist_tree::cat_songs(&pls, 0).len(), 0);
    }
}
