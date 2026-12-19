//! The queue drawer (Q): what plays next and what played lately, and the queue button that opens it.
use crate::{
    model::Ids,
    playback::Session,
    route::Route,
    screens::library::cached,
    theme::*,
    ui::{
        self, area, glyph,
        menus::{self, Origin, caps},
    },
    view::View,
};
use egui::{Align2, Area, Color32, Id, Order, Pos2, Rect, Sense, StrokeKind, Ui, Vec2, pos2, vec2};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Slide {
    open: bool,
    from: f32,
    started: f64,
}

impl Slide {
    fn position(&mut self, now: f64) -> f32 {
        let to = f32::from(self.open);
        let duration = 0.45 * f64::from((to - self.from).abs());
        if now - self.started >= duration {
            self.from = to;
            return to;
        }
        let elapsed = ((now - self.started) / duration) as f32;
        egui::lerp(self.from..=to, glide(elapsed))
    }

    fn update(&mut self, open: bool, now: f64) -> f32 {
        let position = self.position(now);
        if open != self.open {
            self.from = position;
            self.open = open;
            self.started = now;
        }
        position
    }

    fn moving(&self) -> bool {
        self.from != f32::from(self.open)
    }
}

// CSS cubic-bezier(.22, .9, .25, 1). Solve its x coordinate for elapsed time.
fn glide(x: f32) -> f32 {
    let mut t = x;
    for _ in 0..5 {
        let value = ((0.91 * t - 0.57) * t + 0.66) * t;
        let slope = (2.73 * t - 1.14) * t + 0.66;
        t -= (value - x) / slope;
    }
    ((0.7 * t - 2.4) * t + 2.7) * t
}

struct State {
    recent: bool,
    /// The queue place being dragged.
    drag: Option<usize>,
    slide: Slide,
}
static STATE: Mutex<State> = Mutex::new(State {
    recent: false,
    drag: None,
    slide: Slide {
        open: false,
        from: 0.,
        started: 0.,
    },
});

pub fn fully_open() -> bool {
    let state = STATE.lock().unwrap();
    state.slide.open && !state.slide.moving()
}
/// Show the Recent tab (true) or the Queue tab.
pub fn set_tab(recent: bool) {
    STATE.lock().unwrap().recent = recent;
}

/// The player bar's queue button. Songs dragged onto it join the queue.
pub fn button(ui: &mut Ui, v: &mut View<'_>, r: Rect) {
    let res = ui::round_btn(ui, r, "queue", "Queue", v.views.queue, false, v.tint);
    if res.clicked() {
        v.views.queue = !v.views.queue;
    }
    if res.dnd_hover_payload::<Ids>().is_some() {
        let p = ui.painter();
        for i in 1..=5 {
            p.rect_stroke(
                r.expand(i as f32 * 1.6),
                3,
                (1.6, v.tint.ink(0.07 * (1. - i as f32 / 6.))),
                StrokeKind::Middle,
            );
        }
        p.rect(
            r,
            3,
            v.tint.ink(0.18),
            (1., v.tint.ink(0.7)),
            StrokeKind::Inside,
        );
        glyph::draw(
            p,
            Rect::from_center_size(r.center(), Vec2::splat(17.)),
            "queue",
            v.tint.ink(1.),
        );
    }
    if let Some(ids) = res.dnd_release_payload::<Ids>() {
        menus::queue_tracks(v, &ids[..]);
    }
    // The shell draws the open drawer. The bar also runs after Q, Escape or a route change closes it.
    if !v.views.queue {
        let exiting = {
            let state = STATE.lock().unwrap();
            state.slide.open || state.slide.moving()
        };
        if exiting {
            let main = ui.ctx().content_rect().with_max_y(ui.max_rect().top());
            show(ui, v, main);
        }
    }
}

/// This run's songs that really started, then the songs played most lately; hidden ones left out.
fn recent_ids(ui: &Ui, s: &Session) -> Arc<Vec<String>> {
    // Hiding and restoring songs both rebuild the library.
    let revision = Id::unique((
        s.models.catalog_revision,
        s.plays_revision,
        s.state.queue.history_revision(),
    ));
    cached(ui, "queue recent songs", revision, || build_recent(s))
}

fn build_recent(s: &Session) -> Vec<String> {
    use std::{
        cmp::Reverse,
        collections::{BinaryHeap, HashSet},
    };
    let history = s.state.queue.history();
    let mut out = Vec::with_capacity(history.len());
    let mut seen = HashSet::with_capacity(history.len());
    let ok = |id: &str| s.models.by_id.contains_key(id) && !s.state.hidden(id);
    for id in history {
        if seen.insert(id.as_str()) && ok(id) {
            out.push(id.clone());
        }
    }
    // All of this session's entries stay, including a history longer than 60.
    let Some(plays) = s.field("plays").as_object().filter(|_| out.len() < 60) else {
        return out;
    };
    // Keep just enough earlier plays to fill the list. The original map order
    // breaks ties exactly as a stable newest-first sort did. Keys are unique.
    let room = (60 - out.len()).min(plays.len());
    let mut newest = BinaryHeap::with_capacity(room);
    for (index, (id, p)) in plays.iter().enumerate() {
        let key = (Reverse(p[1].as_f64().unwrap_or(0.) as i64), index, id);
        if newest.len() == room && newest.peek().is_some_and(|worst| key >= *worst) {
            continue;
        }
        if !seen.contains(id.as_str()) && ok(id) {
            if newest.len() < room {
                newest.push(key);
            } else {
                *newest.peek_mut().unwrap() = key;
            }
        }
    }
    out.extend(
        newest
            .into_sorted_vec()
            .into_iter()
            .map(|(_, _, id)| id.clone()),
    );
    out
}

/// Manual entries may be anywhere, even thousands of places past the
/// displayed list. Inspect them once per edit, never once per animation frame.
#[derive(Default)]
struct Upcoming {
    has_manual: bool,
    manual: Vec<usize>,
    following: Vec<usize>,
    source: Option<Source>,
}
type Source = (Route, String, String);

fn upcoming(ui: &Ui, s: &Session) -> Arc<Upcoming> {
    let q = &s.state.queue;
    let revision = Id::unique((q.revision(), s.generation));
    cached(ui, "queue upcoming positions", revision, || {
        let mut list = Upcoming::default();
        let first = q.at().map_or(0, |i| i + 1);
        for (offset, item) in q.upcoming().iter().enumerate() {
            let positions = if item.manual {
                list.has_manual = true;
                &mut list.manual
            } else if list.following.len() < 120 {
                &mut list.following
            } else {
                continue;
            };
            if s.models
                .catalog
                .tracks
                .get(&item.id)
                .is_some_and(|song| !song.hidden)
            {
                positions.push(first + offset);
            }
        }
        if let Some(&i) = list.following.first() {
            let from = q.context(Some(i));
            let name = menus::ctx_name(&s.models, from);
            let route = menus::ctx_route(from);
            let focus = if route.is_some() {
                q.items()[i].id.to_string()
            } else {
                String::new()
            };
            list.source = Some((
                route.unwrap_or_default(),
                if name.is_empty() {
                    "the queue".into()
                } else {
                    name
                },
                focus,
            ));
        }
        list
    })
}

enum Row<'a> {
    Section(&'static str, Option<&'a Source>),
    /// A queue place (or none on the Recent tab), the song and whether it is the one playing.
    Song(Option<usize>, &'a str, bool),
    Empty(&'static str),
}
enum Act {
    Jump(usize),
    Remove(usize),
    Move(usize, usize),
    PlayRecent(Arc<Vec<String>>, usize),
    Menu(String, Pos2),
    Go(Route, String),
}
/// Each section is a header followed by a run of songs. Borrow only the
/// row we need, and give the layout the number of songs left in this run.
fn rows<'a>(
    s: &'a Session,
    recent: Option<&'a [String]>,
    next: Option<&'a Upcoming>,
) -> impl Fn(usize) -> Option<(Row<'a>, usize)> + 'a {
    let q = &s.state.queue;
    let now = q.current();
    let current = q
        .at()
        .zip(now)
        .filter(|(_, id)| s.models.by_id.contains_key(*id));
    move |index| {
        if let Some(ids) = recent {
            if index == 0 {
                return Some((
                    if ids.is_empty() {
                        Row::Empty("Songs you play show up here")
                    } else {
                        Row::Section("Recently played", None)
                    },
                    0,
                ));
            }
            let id = ids.get(index - 1)?;
            return Some((
                Row::Song(None, id, now == Some(id.as_str())),
                ids.len() - index,
            ));
        }
        let next = next.expect("upcoming positions on the queue tab");
        let mut i = index;
        if let Some((at, id)) = current {
            match i {
                0 => return Some((Row::Section("Now playing", None), 0)),
                1 => return Some((Row::Song(Some(at), id, true), 0)),
                _ => i -= 2,
            }
        }
        for (label, link, positions) in [
            ("Next in queue", None, &next.manual),
            ("Next from", next.source.as_ref(), &next.following),
        ] {
            if positions.is_empty() {
                continue;
            }
            if i == 0 {
                return Some((Row::Section(label, link), 0));
            }
            if let Some(&place) = positions.get(i - 1) {
                return Some((
                    Row::Song(Some(place), &q.items()[place].id, false),
                    positions.len() - i,
                ));
            }
            i -= positions.len() + 1;
        }
        (index == 0).then_some((
            Row::Empty("The queue is empty. Use “Add to queue” on any song."),
            0,
        ))
    }
}

const ROW_H: f32 = 50.;

/// The row just laid out is wholly outside the clip. Advance through
/// further invisible songs without missing a header, changing scroll
/// extent, or consuming the wrong number of automatic widget IDs.
fn skip_hidden(ui: &mut Ui, r: Rect, remaining: usize) -> usize {
    if remaining == 0 {
        return 0;
    }
    let clip = ui.clip_rect().expand(1.);
    let count = if r.top() > clip.bottom() {
        remaining
    } else if r.bottom() < clip.top() {
        (((clip.top() - r.bottom()) / ROW_H).floor() as usize).min(remaining)
    } else {
        0
    };
    if count == 0 {
        return 0;
    }
    // The ordinary UI grid has 1/32 point precision. Beyond that range
    // the fractional part can change mid-run. Preserve each rounded step.
    let mut last = r;
    if r.bottom().abs() + count as f32 * ROW_H < 524_288. {
        last = r.translate(vec2(0., count as f32 * ROW_H));
    } else {
        use egui::emath::GuiRounding;
        for _ in 0..count {
            last.min.y = last.max.y;
            last.max.y = (last.min.y + ROW_H).round_ui();
        }
    }
    ui.advance_cursor_after_rect(last);
    ui.skip_ahead_auto_ids(count - 1);
    count
}
fn seg(ui: &mut Ui, at: Pos2, recent: bool, hi: Tint) -> Option<bool> {
    let mut picked = None;
    let p = ui.painter().clone();
    let mut x = at.x + 2.;
    let cells =
        [("Queue", "QUEUE", false), ("Recent", "RECENT", true)].map(|(name, caps, value)| {
            let w = super::labels::unwrapped(&p, caps, font("HUD", 10.5), pal().text)
                .size()
                .x
                + name.len() as f32 * 1.26
                + 20.;
            let cell = (name, value, area(x, at.y + 2., w, 24.));
            x += w;
            cell
        });
    p.rect(
        Rect::from_min_max(at, pos2(x + 2., at.y + 28.)),
        0,
        Color32::from_black_alpha(90),
        (1., pal().hair2),
        StrokeKind::Inside,
    );
    for (name, value, r) in cells {
        let res = ui::hit(ui, r, ("queue tab", name), name);
        let on = value == recent;
        if on {
            p.rect(r, 0, hi.ink(0.14), (1., hi.ink(0.35)), StrokeKind::Inside);
        }
        caps(
            &p,
            r.center(),
            Align2::CENTER_CENTER,
            name,
            "HUD",
            10.5,
            0.12,
            if on {
                hi.ink(1.)
            } else if res.hovered() {
                pal().text
            } else {
                pal().muted
            },
        );
        if res.clicked() && !on {
            picked = Some(value);
        }
    }
    picked
}
pub fn show(ui: &mut Ui, v: &mut View<'_>, main: Rect) {
    let ctx = ui.ctx().clone();
    let time = ctx.time();
    let (mut recent, mut drag, position) = {
        let mut s = STATE.lock().unwrap();
        if !ui::library_motion::Motion::current(&ctx).enabled() {
            s.slide.open = v.views.queue;
            s.slide.from = f32::from(v.views.queue);
        }
        let position = s.slide.update(v.views.queue, time);
        if s.slide.moving() {
            ui::next_frame(&ctx);
        } else if !v.views.queue {
            s.drag = None;
            return;
        }
        (s.recent, s.drag, position)
    };
    let w = 380_f32.min(main.width() * 0.92);
    let offset = (1. - position) * 1.05 * w;
    let rect = area(main.right() - w + offset, main.top(), w, main.height());
    let hi = v.tint;
    let at = v.s.state.queue.at();
    let mut act = None;
    let mut clear = false;
    let mut close = false;
    let mut target = None;
    let drawer = Area::new(Id::unique("queue drawer"))
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .constrain(false)
        .fade_in(false)
        .show(&ctx, |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(main));
            let (r, _) = ui.allocate_exact_size(rect.size(), Sense::click());
            let p = ui.painter().clone();
            p.add(
                egui::epaint::Shadow {
                    offset: [-30, 0],
                    blur: 60,
                    spread: 0,
                    color: Color32::from_black_alpha(153),
                }
                .as_shape(r, 0),
            );
            p.rect_filled(r, 0, tone(Color32::from_rgba_unmultiplied(5, 5, 7, 250)));
            p.vline(r.left(), r.y_range(), (1., pal().hair2));
            if let Some(tab) = seg(ui, r.min + vec2(20., 18.), recent, hi) {
                recent = tab;
                drag = None;
            }
            let cy = r.top() + 32.;
            let x = area(r.right() - 48., cy - 16., 32., 32.);
            if ui::icon_btn(ui, x, "x", "Close", false, hi).clicked() {
                close = true;
            }
            let next = (!recent).then(|| upcoming(ui, v.s));
            if next.as_ref().is_some_and(|n| n.has_manual) {
                let b = area(x.left() - 72., cy - 14., 62., 28.);
                let res = ui::hit(ui, b, "clear queue", "Clear");
                if res.hovered() {
                    p.rect(
                        b,
                        0,
                        Color32::from_white_alpha(10),
                        (1., pal().hair2),
                        StrokeKind::Inside,
                    );
                }
                caps(
                    &p,
                    b.center(),
                    Align2::CENTER_CENTER,
                    "Clear",
                    "HUD",
                    10.5,
                    0.12,
                    if res.hovered() {
                        pal().text
                    } else {
                        pal().muted
                    },
                );
                clear = res.clicked();
            }
            let body = Rect::from_min_max(
                pos2(r.left() + 10., r.top() + 58.),
                pos2(r.right() - 10., r.bottom()),
            );
            let mut inner = ui::child(ui, body, "queue body");
            inner.spacing_mut().item_spacing = Vec2::ZERO;
            egui::ScrollArea::vertical()
                .id_salt(recent)
                .auto_shrink([false, false])
                .show(&mut inner, |ui| {
                    let w = ui.available_width();
                    let ids = recent.then(|| recent_ids(ui, v.s));
                    let list = rows(v.s, ids.as_ref().map(|ids| ids.as_slice()), next.as_deref());
                    let can_skip = drag.is_none() && super::can_skip_rows(ui);
                    let mut index = 0;
                    while let Some((row, remaining)) = list(index) {
                        let n = index;
                        index += 1;
                        match &row {
                            Row::Empty(text) => {
                                ui.add_space(20.);
                                let (space, _) =
                                    ui.allocate_exact_size(vec2(w, 0.), Sense::hover());
                                let mut note = ui::child(
                                    ui,
                                    area(space.left() + 10., space.top(), w - 20., 400.),
                                    "empty",
                                );
                                let h = menus::empty_note(&mut note, text);
                                ui.add_space(h);
                            }
                            Row::Section(label, link) => {
                                let (r, _) = ui.allocate_exact_size(vec2(w, 35.), Sense::hover());
                                let at = pos2(r.left() + 10., r.top() + 21.);
                                let p = ui.painter().clone();
                                let done = caps(
                                    &p,
                                    at,
                                    Align2::LEFT_CENTER,
                                    label,
                                    "HUD",
                                    10.5,
                                    0.2,
                                    pal().faint,
                                );
                                let Some((route, name, focus)) = link else {
                                    continue;
                                };
                                let at = pos2(done.right() + 7., at.y);
                                let clip = p.with_clip_rect(r.intersect(p.clip_rect()));
                                let nr = caps(
                                    &clip,
                                    at,
                                    Align2::LEFT_CENTER,
                                    name,
                                    "HUD",
                                    10.5,
                                    0.2,
                                    pal().muted,
                                )
                                .intersect(r);
                                if focus.is_empty() {
                                    continue;
                                }
                                let res = ui::hit(ui, nr, "queue source", name);
                                if res.hovered() {
                                    caps(
                                        &clip,
                                        at,
                                        Align2::LEFT_CENTER,
                                        name,
                                        "HUD",
                                        10.5,
                                        0.2,
                                        pal().text,
                                    );
                                    clip.hline(nr.x_range(), nr.bottom() + 2., (1., hi.ink(0.5)));
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if res.clicked() {
                                    act = Some(Act::Go(route.clone(), focus.clone()));
                                }
                            }
                            Row::Song(place, id, cur) => {
                                let Some(song) = v.s.models.by_id.get(*id) else {
                                    continue;
                                };
                                let movable = place.is_some() && !cur;
                                let (r, res) = ui.allocate_exact_size(
                                    vec2(w, ROW_H),
                                    if movable {
                                        Sense::click_and_drag()
                                    } else {
                                        Sense::click()
                                    },
                                );
                                if !ui.is_rect_visible(r) {
                                    if can_skip {
                                        index += skip_hidden(ui, res.rect, remaining);
                                    }
                                    continue;
                                }
                                let over = ui.rect_contains_pointer(r);
                                let dragged = drag.is_some() && drag == *place;
                                let mut p = ui.painter().clone();
                                if dragged {
                                    p.set_opacity(0.35);
                                } else if over && drag.is_none() {
                                    p.rect_filled(r, 0, Color32::from_white_alpha(11));
                                }
                                let cover = area(r.left() + 10., r.center().y - 18., 36., 36.);
                                ui::sleeve(
                                    &p,
                                    cover,
                                    v.covers.get_row(
                                        &song.cover,
                                        cover.width(),
                                        v.mono.then_some(hi),
                                    ),
                                );
                                let x = r.left() + 57.;
                                let end = r.right() - 46.;
                                ui::label(
                                    &p,
                                    area(x, r.top() + 8., end - x, 18.),
                                    &song.title,
                                    "Strong",
                                    13.5,
                                    if *cur { hi.ink(1.) } else { pal().text },
                                );
                                ui::label(
                                    &p,
                                    area(x, r.top() + 26., end - x, 16.),
                                    song.artist_name(),
                                    "UI",
                                    12.,
                                    pal().faint,
                                );
                                let side = area(r.right() - 38., r.center().y - 14., 28., 28.);
                                if *cur {
                                    if v.st.playing {
                                        menus::eq_bars(&p, side, true, time, hi);
                                    }
                                } else if let Some(i) = *place
                                    && over
                                    && drag.is_none()
                                {
                                    let x = ui::hit(ui, side, ("remove", n), "Remove");
                                    if x.hovered() {
                                        p.rect(
                                            side,
                                            0,
                                            Color32::from_white_alpha(13),
                                            (1., pal().hair),
                                            StrokeKind::Inside,
                                        );
                                    }
                                    glyph::draw(
                                        &p,
                                        Rect::from_center_size(side.center(), Vec2::splat(15.)),
                                        "x",
                                        if x.hovered() { pal().text } else { pal().muted },
                                    );
                                    if x.on_hover_text("Remove").clicked() {
                                        act = Some(Act::Remove(i));
                                    }
                                }
                                if let Some(i) = *place {
                                    if res.drag_started() && movable {
                                        drag = Some(i);
                                    }
                                    if drag.is_some() && over && at.is_some_and(|a| i > a) {
                                        p.hline(r.x_range(), r.top() + 1., (2., hi.ink(1.)));
                                        target = Some(i);
                                    }
                                    if res.double_clicked() {
                                        act = Some(Act::Jump(i));
                                    }
                                } else if res.double_clicked()
                                    && let Some(ids) = &ids
                                {
                                    act = Some(Act::PlayRecent(Arc::clone(ids), n - 1));
                                }
                                if res.secondary_clicked() {
                                    act = Some(Act::Menu(
                                        (*id).to_owned(),
                                        res.interact_pointer_pos().unwrap_or(r.center()),
                                    ));
                                }
                            }
                        }
                    }
                    ui.add_space(20.);
                });
        });
    if v.views.queue
        && let Some(ids) = dropped_songs(&drawer.response)
    {
        menus::queue_tracks(v, &ids);
    }
    if let Some(from) = drag {
        let (released, down, pos) = ctx.input(|i| {
            (
                i.pointer.any_released(),
                i.pointer.any_down(),
                i.pointer.latest_pos(),
            )
        });
        if let (Some(pos), Some(song)) = (
            pos,
            v.s.state
                .queue
                .items()
                .get(from)
                .and_then(|x| v.s.models.by_id.get(&x.id)),
        ) {
            menus::ghost(&ctx, pos, song.title.to_string(), hi);
        }
        if released {
            if let Some(to) = target
                && to != from
            {
                act = Some(Act::Move(from, to));
            }
            drag = None;
        } else if !down {
            drag = None;
        }
        ctx.request_repaint();
    }
    {
        let mut s = STATE.lock().unwrap();
        s.recent = recent;
        s.drag = drag;
    }
    if close {
        v.views.queue = false;
        ctx.request_repaint();
    }
    if clear {
        v.s.state.queue.clear_manual();
        v.s.queue_changed(v.player);
    }
    match act {
        Some(Act::Jump(i)) => v.jump(i),
        Some(Act::Remove(i)) => {
            v.s.state.queue.remove(i);
            v.s.queue_changed(v.player);
        }
        Some(Act::Move(from, to)) => {
            v.s.state.queue.move_before(from, to);
            v.s.queue_changed(v.player);
        }
        Some(Act::PlayRecent(ids, i)) => {
            v.s.play_ids(
                v.player,
                &ids,
                i as isize,
                json!({"kind":"recent","key":"lately","name":"Recently played"}),
            );
        }
        Some(Act::Menu(id, at)) => menus::track_menu(
            vec![string_core::queue::SongId::from(id)],
            at,
            Origin::none(),
        ),
        Some(Act::Go(route, id)) => {
            v.go(route);
            v.views.reveal_id = Some(id);
        }
        None => {}
    }
}

fn dropped_songs(drawer: &egui::Response) -> Option<Arc<Ids>> {
    let ctx = &drawer.ctx;
    if ctx.input(|i| i.pointer.any_released())
        && drawer.container_contains_pointer()
        && egui::DragAndDrop::has_payload_of_type::<Ids>(ctx)
    {
        egui::DragAndDrop::take_payload(ctx)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use string_core::library::{Library, Track};

    #[test]
    fn offscreen_songs_preserve_sections_hit_rects_scroll_extent_and_ids() {
        let ctx = egui::Context::default();
        let out = ctx.run_ui(Default::default(), |root| {
            for (count, width) in [(1, 340.), (120, 337.7), (10_700, 228.875)] {
                for fraction in [0., 0.015, 0.39, 0.98, 1.] {
                    for edge in [-0.03125, 0., 0.03125] {
                        let top = 60.125 - ROW_H * count as f32 * fraction + edge;
                        let run = |skip| {
                            let mut ui = Ui::new(
                                root.ctx().clone(),
                                Id::unique("long queue"),
                                egui::UiBuilder::new()
                                    .max_rect(area(27.1, top, width, 5000.))
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            ui.set_clip_rect(area(21., 95.125, 350., 711.));
                            let skip = skip && ui::can_skip_rows(&ui);
                            let mut drawn = vec![];
                            let mut skipped = 0;
                            for length in [count, 5, 120] {
                                let header =
                                    ui.allocate_exact_size(vec2(width, 35.), Sense::hover());
                                if ui.is_rect_visible(header.0) {
                                    drawn.push((length, header.0, header.1.id));
                                }
                                let mut n = 0;
                                while n < length {
                                    let (r, res) = ui.allocate_exact_size(
                                        vec2(width, ROW_H),
                                        Sense::click_and_drag(),
                                    );
                                    n += 1;
                                    if ui.is_rect_visible(r) {
                                        drawn.push((n, r, res.id));
                                    } else if skip {
                                        let off = skip_hidden(&mut ui, res.rect, length - n);
                                        n += off;
                                        skipped += off;
                                    }
                                }
                            }
                            (
                                drawn,
                                ui.min_rect(),
                                ui.cursor(),
                                ui.next_auto_id(),
                                skipped,
                            )
                        };
                        let (shown, bounds, cursor, id, skipped) = run(true);
                        assert!(skipped > 64);
                        assert_eq!(
                            (shown, bounds, cursor, id, 0),
                            run(false),
                            "count={count} top={top}"
                        );
                    }
                }
            }
        });
        out.drop_without_applying_deltas();
    }

    #[test]
    fn empty_and_recent_rows_keep_their_play_indexes() {
        let s = Session::new(Default::default(), Default::default(), Default::default());
        let next = Upcoming::default();
        let empty = rows(&s, None, Some(&next));
        assert!(matches!(empty(0), Some((Row::Empty(_), 0))));
        assert!(empty(1).is_none());
        let ids = ["one".to_string(), "two".to_string()];
        let recent = rows(&s, Some(&ids), None);
        assert!(matches!(
            recent(0),
            Some((Row::Section("Recently played", None), 0))
        ));
        assert!(matches!(
            recent(1),
            Some((Row::Song(None, "one", false), 1))
        ));
        assert!(matches!(
            recent(2),
            Some((Row::Song(None, "two", false), 0))
        ));
        assert!(recent(3).is_none());
    }

    #[test]
    fn long_queues_reuse_positions_until_order_visibility_or_current_song_changes() {
        let mut library = Library::default();
        library.tracks = (0..300)
            .map(|i| Track {
                path: format!("song {i:03}.wav").into(),
                ..Default::default()
            })
            .collect();
        let mut s = Session::new(Default::default(), Default::default(), library);
        let all = s.models.songs.clone();
        assert!(
            s.state
                .queue
                .play_ids(&all, 0, json!({"kind":"songs"}), &s.models.catalog)
        );
        egui::__run_test_ui(|ui| {
            let first = upcoming(ui, &s);
            assert_eq!(first.following, (1..=120).collect::<Vec<_>>());
            assert!(!first.has_manual);
            s.state.queue.seek(22.);
            assert!(Arc::ptr_eq(&first, &upcoming(ui, &s)));

            s.state.queue.insert(&all[1..3], false, &s.models.catalog);
            let inserted = upcoming(ui, &s);
            assert_eq!(inserted.manual, [1, 2]);
            assert_eq!(inserted.following[0], 3);
            s.state.queue.move_before(1, 265);
            let moved = upcoming(ui, &s);
            assert_eq!(moved.manual, [1, 264]);
            assert_eq!(moved.following.len(), 120);
            {
                let visible = rows(&s, None, Some(&moved));
                assert!(
                    matches!(visible(3), Some((Row::Song(Some(1), id, false),1)) if all[2] == id)
                );
                assert!(
                    matches!(visible(4), Some((Row::Song(Some(264), id, false),0)) if all[1] == id)
                );
                assert!(
                    matches!(visible(5), Some((Row::Section("Next from",Some((Route::Songs,_,focus))),0)) if all[1].as_str() == focus)
                );
                assert!(
                    matches!(visible(6), Some((Row::Song(Some(2),id,false),119)) if all[1] == id)
                );
                assert!(visible(126).is_none());
            }

            s.set_field("hidden", json!({(all[1].as_str()):true}));
            s.rebuild();
            let hidden = upcoming(ui, &s);
            assert_eq!(hidden.manual, [1]);
            assert_eq!(hidden.following[0], 3);
            assert!(s.state.queue.jump(4, &s.models.catalog));
            let jumped = upcoming(ui, &s);
            assert!(jumped.manual.is_empty() && jumped.has_manual);
            assert_eq!(jumped.following[0], 5);
            s.state.queue.clear_manual();
            assert!(!upcoming(ui, &s).has_manual);
            assert!(s.state.queue.jump(299, &s.models.catalog));
            assert_eq!(upcoming(ui, &s).following, [300]);
            s.state.queue.remove(300);
            assert!(upcoming(ui, &s).following.is_empty());
        });
    }

    #[test]
    fn recent_matches_the_full_stable_sort_for_ties_missing_songs_and_long_sessions() {
        let ids: Vec<_> = (0..350).map(|i| format!("{i:03}.wav")).collect();
        let mut library = Library::default();
        library.tracks = ids
            .iter()
            .map(|path| Track {
                path: path.as_str().into(),
                ..Default::default()
            })
            .collect();
        let mut s = Session::new(Default::default(), Default::default(), library);
        assert!(build_recent(&s).is_empty());
        let mut plays = serde_json::Map::new();
        for (i, id) in ids.iter().enumerate() {
            plays.insert(
                id.clone(),
                match i % 11 {
                    0 => json!([1]),
                    1 => json!([2, "bad"]),
                    2 => json!(null),
                    _ => json!([3, ((i * 89) % 13) as f64 - 6.5]),
                },
            );
        }
        plays.insert("missing".into(), json!([4, 9000]));
        s.set_field("plays", plays.into());
        let q = &mut s.state.queue;
        assert!(q.play_ids(&ids, 0, json!({}), &s.models.catalog));
        for i in 0..=95 {
            if [0, 1, 35, 59, 60, 62, 80, 82, 95].contains(&i) {
                s.set_field(
                    "hidden",
                    json!({"013.wav":1, "002.wav":true, "077.wav":2, "318.wav":1}),
                );
                let valid = |id: &str| s.models.by_id.contains_key(id) && !s.state.hidden(id);
                let mut expected = Vec::new();
                for id in s.state.queue.history() {
                    if valid(id) && !expected.contains(id) {
                        expected.push(id.clone());
                    }
                }
                let mut earlier: Vec<_> = s
                    .field("plays")
                    .as_object()
                    .unwrap()
                    .iter()
                    .filter(|(id, _)| valid(id))
                    .collect();
                earlier.sort_by_key(|(_, p)| std::cmp::Reverse(p[1].as_f64().unwrap_or(0.) as i64));
                for (id, _) in earlier {
                    if expected.len() >= 60 {
                        break;
                    }
                    if !expected.contains(id) {
                        expected.push(id.clone());
                    }
                }
                assert_eq!(build_recent(&s), expected, "{i} prior songs");
                s.set_field("hidden", json!({}));
            }
            let at = if i % 9 == 8 { 4 } else { i };
            let q = &mut s.state.queue;
            if i > 0 {
                assert!(q.jump(at, &s.models.catalog));
            }
            let before = q.history_revision();
            let order = q.revision();
            q.confirm_playing("not this song");
            assert_eq!(q.history_revision(), before);
            let mut snapshot = q.clone();
            q.confirm_playing(&ids[at]);
            let now = q.history_revision();
            assert_ne!(now, before);
            assert_eq!(q.revision(), order);
            q.confirm_playing(&ids[at]);
            assert_eq!(q.history_revision(), now);
            assert_eq!(snapshot.history_revision(), before);
            snapshot.confirm_playing(&ids[at]);
            assert_ne!(snapshot.history_revision(), now);
        }
    }

    #[test]
    fn recent_refreshes_after_plays_history_and_hiding() {
        let mut library = Library::default();
        library.tracks = ["a", "b"]
            .map(|path| Track {
                path: path.into(),
                ..Default::default()
            })
            .into();
        let mut s = Session::new(Default::default(), Default::default(), library);
        s.set_field("plays", json!({"a": [1, 10]}));
        egui::__run_test_ui(|ui| {
            let first = recent_ids(ui, &s);
            assert_eq!(first.as_slice(), ["a"]);
            assert!(Arc::ptr_eq(&first, &recent_ids(ui, &s)));

            s.set_field("plays", json!({"a": [1, 10], "b": [1, 20]}));
            let displayed = recent_ids(ui, &s);
            assert_eq!(displayed.as_slice(), ["b", "a"]);
            s.toggle_like(&["b"]);
            assert!(Arc::ptr_eq(&displayed, &recent_ids(ui, &s)));
            s.new_playlist("Unrelated", &[]);
            assert!(Arc::ptr_eq(&displayed, &recent_ids(ui, &s)));
            assert!(
                s.state
                    .queue
                    .play_ids(&displayed, 1, json!({}), &s.models.catalog)
            );
            s.state.queue.confirm_playing("a");
            assert_eq!(recent_ids(ui, &s).as_slice(), ["a", "b"]);
            assert_eq!(displayed.as_slice(), ["b", "a"]);

            s.set_field("hidden", json!({"a": true}));
            s.rebuild();
            assert_eq!(recent_ids(ui, &s).as_slice(), ["b"]);
            s.set_field("hidden", json!({"b": true}));
            s.rebuild();
            assert_eq!(recent_ids(ui, &s).as_slice(), ["a"]);
        });
    }

    #[test]
    fn slide_follows_glide_in_both_directions_and_settles() {
        let mut slide = Slide::default();
        let duration = 0.45;
        let sample = 0.30125 * duration;
        assert_eq!(slide.update(true, 0.), 0.);
        assert!(slide.moving());
        assert!((slide.update(true, sample) - 0.8375).abs() < 0.00001);
        assert_eq!(slide.update(true, duration), 1.);
        assert!(!slide.moving());

        assert_eq!(slide.update(false, 2.), 1.);
        let exiting = slide.update(false, 2. + sample);
        assert!((exiting - 0.1625).abs() < 0.00001);
        assert_eq!(slide.update(true, 2. + sample), exiting);
        assert_eq!(slide.update(true, 3.), 1.);
        assert_eq!(slide.update(false, 4.), 1.);
        assert_eq!(slide.update(false, 5.), 0.);
        assert!(!slide.moving());
    }

    #[test]
    fn song_drop_over_a_drawer_child_is_taken_once() {
        let ctx = egui::Context::default();
        let pos = pos2(60., 60.);
        let draw = |events| {
            let mut dropped = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |_| {
                    let drawer = Area::new(Id::unique("test drawer"))
                        .fixed_pos(pos2(40., 40.))
                        .show(&ctx, |ui| {
                            ui.allocate_response(vec2(80., 40.), Sense::click())
                        });
                    dropped = dropped_songs(&drawer.response);
                    assert!(dropped_songs(&drawer.response).is_none());
                },
            );
            output.drop_without_applying_deltas();
            dropped
        };
        let button = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        draw(vec![egui::Event::PointerMoved(pos)]);
        draw(vec![button(true)]);
        let ids: Ids = [string_core::queue::SongId::from("a")].into();
        egui::DragAndDrop::set_payload(&ctx, ids.clone());
        let dropped = draw(vec![button(false)]).unwrap();
        assert!(Arc::ptr_eq(&ids, &dropped));
    }
}
