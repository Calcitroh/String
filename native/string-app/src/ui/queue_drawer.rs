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
    // Hiding and restoring songs both rebuild the library. History is capped at 80 entries.
    let revision = Id::unique((s.generation, s.plays_revision, s.state.queue.history()));
    cached(ui, "queue recent songs", revision, || build_recent(s))
}

fn build_recent(s: &Session) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let ok = |id: &str| s.models.by_id.contains_key(id) && !s.state.hidden(id);
    for id in s.state.queue.history() {
        if ok(id) && !out.contains(id) {
            out.push(id.clone());
        }
    }
    let mut played: Vec<(i64, &String)> = s
        .field("plays")
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, _)| ok(id))
        .map(|(id, p)| (p[1].as_f64().unwrap_or(0.) as i64, id))
        .collect();
    played.sort_by_key(|p| std::cmp::Reverse(p.0));
    for (_, id) in played {
        if out.len() >= 60 {
            break;
        }
        if !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

enum Row<'a> {
    Section(&'static str, Option<(Route, String, String)>),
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
fn rows<'a>(s: &'a Session, recent: Option<&'a [String]>) -> Vec<Row<'a>> {
    let mut out = vec![];
    let now = s.state.queue.current();
    if let Some(ids) = recent {
        if ids.is_empty() {
            out.push(Row::Empty("Songs you play show up here"));
        } else {
            out.push(Row::Section("Recently played", None));
        }
        for id in ids {
            let cur = now == Some(id.as_str());
            out.push(Row::Song(None, id, cur));
        }
        return out;
    }
    let q = &s.state.queue;
    let known = |id: &str| s.models.catalog.tracks.get(id).is_some_and(|s| !s.hidden);
    let at = q.at();
    if let (Some(i), Some(id)) = (at, now)
        && s.models.by_id.contains_key(id)
    {
        out.push(Row::Section("Now playing", None));
        out.push(Row::Song(Some(i), id, true));
    }
    let first = at.map_or(0, |i| i + 1);
    let upcoming = || {
        q.upcoming()
            .iter()
            .enumerate()
            .filter(|(_, x)| known(&x.id))
            .map(move |(k, x)| (first + k, x))
    };
    let mut any = false;
    for (i, x) in upcoming().filter(|(_, x)| x.manual) {
        if !any {
            out.push(Row::Section("Next in queue", None));
            any = true;
        }
        out.push(Row::Song(Some(i), &x.id, false));
    }
    let mut rest = upcoming().filter(|(_, x)| !x.manual).take(120).peekable();
    if let Some((i, x)) = rest.peek() {
        let from = q.context(Some(*i));
        let name = menus::ctx_name(&s.models, from);
        out.push(Row::Section(
            "Next from",
            Some((
                menus::ctx_route(from).unwrap_or_default(),
                if name.is_empty() {
                    "the queue".into()
                } else {
                    name
                },
                if menus::ctx_route(from).is_some() {
                    x.id.clone()
                } else {
                    String::new()
                },
            )),
        ));
        any = true;
    }
    for (i, x) in rest {
        out.push(Row::Song(Some(i), &x.id, false));
    }
    if out.is_empty() && !any {
        out.push(Row::Empty(
            "The queue is empty. Use “Add to queue” on any song.",
        ));
    }
    out
}
fn seg(ui: &mut Ui, at: Pos2, recent: bool, hi: Tint) -> Option<bool> {
    let mut picked = None;
    let p = ui.painter().clone();
    let mut x = at.x + 2.;
    let mut cells = vec![];
    for (name, value) in [("Queue", false), ("Recent", true)] {
        let w = p
            .layout_no_wrap(name.to_uppercase(), font("HUD", 10.5), pal().text)
            .size()
            .x
            + name.len() as f32 * 1.26
            + 20.;
        cells.push((name, value, area(x, at.y + 2., w, 24.)));
        x += w;
    }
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
            if !recent && v.s.state.queue.upcoming().iter().any(|x| x.manual) {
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
                    let list = rows(v.s, ids.as_ref().map(|ids| ids.as_slice()));
                    for (n, row) in list.iter().enumerate() {
                        match row {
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
                                    vec2(w, 50.),
                                    if movable {
                                        Sense::click_and_drag()
                                    } else {
                                        Sense::click()
                                    },
                                );
                                if !ui.is_rect_visible(r) {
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
            menus::ghost(&ctx, pos, song.title.clone(), hi);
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
        Some(Act::Menu(id, at)) => menus::track_menu(vec![id], at, Origin::none()),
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
        let ids: Ids = ["a".to_owned()].into();
        egui::DragAndDrop::set_payload(&ctx, ids.clone());
        let dropped = draw(vec![button(false)]).unwrap();
        assert!(Arc::ptr_eq(&ids, &dropped));
    }
}
