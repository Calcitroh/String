//! "Your week": the last full Monday–Sunday week, pressed into one record. Six steps over the whole window: the hours
//! (each day a band of grooves as wide as its listening, the needle on the busiest), the artist of the week, the top
//! five as records sized by their minutes, when you listened, the week's new find (when there is one), and a summary
//! card to save as a picture. Steps move on by themselves after a few seconds; click or → for the next, ← back, Esc
//! closes. Records turn at the Now Playing record's pace while the recap is open; nothing draws while String is
//! minimised. Dark and monochrome: covers are the only colour.

use crate::{
    model::CoverSource,
    theme::*,
    ui::{covers::Size, panel, record},
    view::View,
};
use chrono::{Datelike, Local, NaiveDate};
use egui::{
    Align2, Area, Color32, Context, Id, Key, Modifiers, Order, Painter, Pos2, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, text::LayoutJob, vec2,
};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use string_core::stats::{Recap, Track};

/// A step moves on by itself after this long (the summary stays).
pub const SLIDE_SECS: f64 = 6.0;
/// The stage every step is drawn on, scaled to the window.
const STAGE: Vec2 = vec2(960., 600.);
/// Degrees a second the records settle at once they've spun up.
const TURN: f32 = 90.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Hours,
    Artist,
    Five,
    When,
    Find,
    Summary,
}

pub struct RecapView {
    pub recap: Arc<Recap>,
    pub steps: Vec<Step>,
    pub slide: usize,
    pub started: Instant,
    opened: Instant,
    /// When a frame was last drawn.
    last_frame: Instant,
    /// The step before, still sliding out for a moment after a change.
    prev: Option<Prev>,
    /// The song the recap is playing now.
    sound: Option<String>,
    /// The person picked a song to play: the recap stops changing the music.
    chosen: bool,
    /// No listening before this week at all.
    first_week: bool,
    /// The summary card, in points, as last drawn (for the picture).
    pub card: Option<Rect>,
    /// Save picture was pressed: the card is saved once this frame is on screen.
    pub save: bool,
}

/// The step being left: which, its own clock, when the change came, and whether it went forward.
struct Prev {
    slide: usize,
    started: Instant,
    switched: Instant,
    forward: bool,
}

impl RecapView {
    pub fn step(&self) -> Step {
        self.steps[self.slide]
    }
}

/// The steps a recap has: the artist only with a named artist, the new find only when there is one.
pub fn steps(r: &Recap) -> Vec<Step> {
    let mut out = vec![Step::Hours];
    if r.artists.first().is_some_and(|(a, _)| !a.trim().is_empty()) {
        out.push(Step::Artist);
    }
    out.extend([Step::Five, Step::When]);
    if r.new_song.is_some() {
        out.push(Step::Find);
    }
    out.push(Step::Summary);
    out
}

/// The week starting `monday` from the listening Stats reads (with the Spotify history where it covers the week), and
/// whether it is the first week with any listening.
pub fn recap_for(v: &View<'_>, monday: NaiveDate) -> Option<(Recap, bool)> {
    let merged = v.s.spotify_view().map(|layer| v.s.listening.merged(layer));
    let model = merged.as_ref().unwrap_or(&v.s.listening);
    let recap = model.recap(monday)?;
    let first = model.first_day().is_none_or(|d| d >= monday);
    Some((recap, first))
}

/// Open the recap of the week starting `monday`; false (and a toast) when that week had too little listening.
pub fn open(v: &mut View<'_>, monday: NaiveDate) -> bool {
    let Some((recap, first_week)) = recap_for(v, monday) else {
        v.views
            .toast
            .set("Not enough listening last week for a recap");
        return false;
    };
    v.views.recap = Some(RecapView {
        steps: steps(&recap),
        recap: Arc::new(recap),
        slide: 0,
        started: Instant::now(),
        opened: Instant::now(),
        last_frame: Instant::now(),
        prev: None,
        sound: None,
        chosen: false,
        first_week,
        card: None,
        save: false,
    });
    v.s.set_setting("recapSeen", monday.to_string().into());
    true
}

pub fn is_open(v: &View<'_>) -> bool {
    v.views.recap.is_some()
}
pub fn close(v: &mut View<'_>) {
    v.s.end_preview(v.player);
    v.views.recap = None;
}
pub fn next(v: &mut View<'_>) {
    if let Some(r) = &mut v.views.recap
        && r.slide + 1 < r.steps.len()
    {
        r.prev = Some(Prev {
            slide: r.slide,
            started: r.started,
            switched: Instant::now(),
            forward: true,
        });
        r.slide += 1;
        r.started = Instant::now();
    }
}
pub fn back(v: &mut View<'_>) {
    if let Some(r) = &mut v.views.recap
        && r.slide > 0
    {
        r.prev = Some(Prev {
            slide: r.slide,
            started: r.started,
            switched: Instant::now(),
            forward: false,
        });
        r.slide -= 1;
        r.started = Instant::now();
    }
}

// ---- words ----

/// "6 h 24 min", "45 min", "under a minute".
pub fn duration(secs: f64) -> String {
    let m = (secs / 60.).round() as u64;
    match (m / 60, m % 60) {
        (0, 0) => "under a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}
/// "midnight", "noon", "9 am", "11 pm".
pub fn hour_words(h: usize) -> String {
    match h {
        0 => "midnight".into(),
        12 => "noon".into(),
        1..=11 => format!("{h} am"),
        _ => format!("{} pm", h - 12),
    }
}
const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
/// "Mon 16 – Sun 22 Nov".
pub fn week_words(r: &Recap) -> String {
    if r.from.month() == r.to.month() {
        format!("{} – {}", r.from.format("%a %-d"), r.to.format("%a %-d %b"))
    } else {
        format!(
            "{} – {}",
            r.from.format("%a %-d %b"),
            r.to.format("%a %-d %b")
        )
    }
}
/// How the week compares with the one before.
fn compared(r: &Recap, first_week: bool) -> String {
    match r.previous {
        None if first_week => "your first week in String".into(),
        None => "nothing the week before".into(),
        Some(p) => {
            let diff = (r.total - p) / 3600.;
            if diff.abs() < 0.1 {
                "about the same as the week before".into()
            } else {
                format!("{diff:+.1} h on the week before")
            }
        }
    }
}

// ---- drawing ----

/// The stage: 960 × 600 units, scaled and centred in the window.
struct Stage {
    origin: Pos2,
    k: f32,
}
impl Stage {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x, y) * self.k
    }
    /// The same stage moved `dx` units across.
    fn shifted(&self, dx: f32) -> Stage {
        Stage {
            origin: self.origin + vec2(dx * self.k, 0.),
            k: self.k,
        }
    }
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.at(x, y), vec2(w, h) * self.k)
    }
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    1. - (1. - t).powi(3)
}

fn text(p: &Painter, pos: Pos2, anchor: Align2, s: &str, face: &str, size: f32, color: Color32) {
    p.text(pos, anchor, s, font(face, size), color);
}
/// Letter-spaced caps.
fn caps(ui: &Ui, p: &Painter, pos: Pos2, anchor: Align2, s: &str, size: f32, color: Color32) {
    let g = panel::line(ui, &s.to_uppercase(), "HUD", size, 0.24);
    let r = anchor.anchor_size(pos, g.size());
    p.galley(r.min, g, color);
}
/// One line cut with "…" to `width`.
fn line_to(p: &Painter, pos: Pos2, s: &str, face: &str, size: f32, color: Color32, width: f32) {
    let mut job = LayoutJob::simple_singleline(s.into(), font(face, size), color);
    job.wrap.max_width = width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    p.galley(pos, p.layout_job(job), color);
}
/// Wrapped lines from `pos` (top left); the height they took.
fn wrapped(
    p: &Painter,
    pos: Pos2,
    s: &str,
    face: &str,
    size: f32,
    color: Color32,
    width: f32,
) -> f32 {
    let g = p.layout(s.into(), font(face, size), color, width);
    let h = g.size().y;
    p.galley(pos, g, color);
    h
}

fn cover_of(v: &View<'_>, track: &Track) -> Option<Arc<CoverSource>> {
    visible_cover(v.s, &track.0)
}
fn texture(
    v: &mut View<'_>,
    source: Option<&Arc<CoverSource>>,
    size: Size,
) -> Option<egui::TextureId> {
    let tint = v.mono.then_some(v.tint);
    source
        .and_then(|c| v.covers.get(c, size, tint))
        .map(|art| art.cover.id())
}
/// The top artist's picture: their top song of the week's cover, else any of their songs'.
fn artist_cover(v: &View<'_>, r: &Recap) -> Option<Arc<CoverSource>> {
    let name = r.artists.first()?.0.clone();
    r.songs
        .iter()
        .find(|(t, _)| t.2 == name)
        .and_then(|(t, _)| cover_of(v, t))
        .or_else(|| {
            v.s.models
                .songs
                .iter()
                .filter(|id| !v.s.state.hidden(id))
                .filter_map(|id| v.s.models.by_id.get(id))
                .find(|s| s.artist.as_ref() == name)
                .map(|s| s.cover.clone())
        })
}

/// Play the week's top songs from `index` (songs no longer in the library are left out).
fn play_from(v: &mut View<'_>, r: &Recap, index: usize) {
    let ids: Vec<String> = r
        .songs
        .iter()
        .map(|(t, _)| t.0.clone())
        .filter(|id| v.s.models.by_id.contains_key(id) && !v.s.state.hidden(id))
        .collect();
    let Some(start) = r
        .songs
        .get(index)
        .and_then(|(t, _)| ids.iter().position(|id| *id == t.0))
    else {
        return;
    };
    let ctx = json!({"kind": "recap", "key": r.from.to_string(), "name": "Your week"});
    // only a pick that plays ends the previews: songs that can't play leave the recap putting back what was playing
    if v.s.play_ids(v.player, &ids, start as isize, ctx) {
        chose(v);
    }
}
/// The person picked a song: it plays on after the recap closes, and the recap stops changing the music.
fn chose(v: &mut View<'_>) {
    v.s.forget_preview();
    if let Some(rv) = &mut v.views.recap {
        rv.chosen = true;
        rv.sound = None;
    }
}

/// The keys the recap reads; Enter and Tab are taken too, so nothing under it acts on them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    pub next: bool,
    pub back: bool,
    pub close: bool,
}
pub fn take_keys(ctx: &Context) -> Keys {
    ctx.input_mut(|i| {
        let next = i.consume_key(Modifiers::NONE, Key::ArrowRight)
            | i.consume_key(Modifiers::NONE, Key::Space);
        let back = i.consume_key(Modifiers::NONE, Key::ArrowLeft);
        let close = i.consume_key(Modifiers::NONE, Key::Escape);
        i.consume_key(Modifiers::NONE, Key::Enter);
        i.consume_key(Modifiers::NONE, Key::Tab);
        i.consume_key(Modifiers::SHIFT, Key::Tab);
        Keys { next, back, close }
    })
}
/// From the shell's shortcuts while the recap is open: its keys, and no keyboard focus left on anything under it.
pub fn keys(ctx: &Context, v: &mut View<'_>) {
    if let Some(id) = ctx.memory(|m| m.focused()) {
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
    let k = take_keys(ctx);
    if k.close {
        close(v);
    } else if k.next {
        next(v);
    } else if k.back {
        back(v);
    }
}
/// Time nobody saw doesn't count on the step's clock or the records' turn: while nothing was drawn (String
/// minimised), or while other windows hid all of String (`covered`: it then draws only every quarter second, so a
/// gap's length alone can't tell).
fn catch_up(
    started: &mut Instant,
    opened: &mut Instant,
    last_frame: Instant,
    now: Instant,
    covered: bool,
) {
    let gap = now.saturating_duration_since(last_frame);
    if covered || gap > Duration::from_millis(250) {
        *started += gap;
        *opened += gap;
    }
}
fn rv_step_due(v: &View<'_>) -> bool {
    v.views.recap.as_ref().is_some_and(|rv| {
        rv.step() != Step::Summary && rv.started.elapsed().as_secs_f64() >= SLIDE_SECS
    })
}
/// The listening in the week starting `monday`, as a key for what's built from it.
pub fn week_key(listening: &string_core::stats::Listening, monday: NaiveDate) -> u64 {
    listening
        .total_seconds(monday, monday + chrono::Days::new(6))
        .to_bits()
}
/// A song's picture, unless it is hidden or no longer in the library.
pub fn visible_cover(s: &crate::playback::Session, id: &str) -> Option<Arc<CoverSource>> {
    if s.state.hidden(id) {
        return None;
    }
    s.models.by_id.get(id).map(|song| song.cover.clone())
}

// ---- sound ----

/// The song a step plays: the top song while the hours count, the artist's own song for the artist, the second and
/// third for the top five and the days, the new find, and the top song again at the end. `None` (a song hidden or no
/// longer in the library): whatever is playing goes on.
pub fn song_for(step: Step, r: &Recap, visible: impl Fn(&str) -> bool) -> Option<String> {
    let song = |i: usize| r.songs.get(i).map(|(t, _)| t.0.clone());
    let id = match step {
        Step::Hours | Step::Summary => song(0),
        Step::Artist => r
            .artists
            .first()
            .and_then(|(name, _)| r.songs.iter().find(|(t, _)| t.2 == *name))
            .map(|(t, _)| t.0.clone())
            .or_else(|| song(0)),
        Step::Five => song(1).or_else(|| song(0)),
        Step::When => song(2).or_else(|| song(1)).or_else(|| song(0)),
        Step::Find => r.new_song.as_ref().map(|(t, _)| t.0.clone()),
    }?;
    visible(&id).then_some(id)
}
/// Where a preview starts: a third of the way in, leaving at least 25 seconds to hear.
pub fn preview_from(duration: f64) -> f64 {
    if duration <= 0. {
        return 0.;
    }
    (duration * 0.3).min(duration - 25.).max(0.)
}

/// How long one step takes to slide and fade into the next.
const SWITCH: f32 = 0.45;

/// What the step drawn this frame asked for.
#[derive(Default)]
struct Drawn {
    song: Option<usize>,
    card: Option<Rect>,
    close: bool,
}

pub fn show(ctx: &Context, v: &mut View<'_>) {
    saved(v);
    if !is_open(v) {
        return;
    }
    let now = Instant::now();
    if let Some(rv) = &mut v.views.recap {
        let last = rv.last_frame;
        let covered = crate::ui::hidden();
        catch_up(&mut rv.started, &mut rv.opened, last, now, covered);
        if let Some(prev) = &mut rv.prev {
            catch_up(&mut prev.started, &mut prev.switched, last, now, covered);
        }
        rv.last_frame = now;
    }
    if rv_step_due(v) {
        next(v);
    }
    // each step plays its song, from a third of the way in
    let want = v.views.recap.as_ref().and_then(|rv| {
        let s = &*v.s;
        (!rv.chosen)
            .then(|| song_for(rv.step(), &rv.recap, |id| visible_cover(s, id).is_some()))
            .flatten()
            .filter(|id| rv.sound.as_deref() != Some(id))
    });
    if let Some(id) = want {
        let from = preview_from(v.s.models.by_id.get(&id).map_or(0., |s| s.duration));
        let was_playing = v.st.playing;
        v.s.preview(v.player, &id, from, was_playing);
        if let Some(rv) = &mut v.views.recap {
            rv.sound = Some(id);
        }
    }
    let Some(rv) = v.views.recap.as_ref() else {
        return;
    };
    let recap = rv.recap.clone();
    let (step, slide, count, first_week) = (rv.step(), rv.slide, rv.steps.len(), rv.first_week);
    let t = rv.started.elapsed().as_secs_f32();
    let since_open = rv.opened.elapsed().as_secs_f32();
    // the step before, still on its way out: (step, its own clock, how far the switch is, moving forward)
    let leaving = rv.prev.as_ref().and_then(|p| {
        let a = p.switched.elapsed().as_secs_f32() / SWITCH;
        (a < 1.).then(|| {
            (
                rv.steps[p.slide],
                p.started.elapsed().as_secs_f32(),
                ease_in_out(a),
                p.forward,
            )
        })
    });
    let screen = ctx.content_rect();
    let mut drawn = Drawn::default();
    let mut advance = false;
    Area::new(Id::unique("weekly recap"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, bg) = ui.allocate_exact_size(screen.size(), Sense::click());
            let p = ui.painter().clone();
            p.rect_filled(rect, 0, pal().bg);
            let k = (rect.width() / 1040.)
                .min(rect.height() / 680.)
                .clamp(0.5, 1.8);
            let stage = Stage {
                origin: rect.center() - STAGE * k / 2.,
                k,
            };
            // where you are: a hairline per step, the one now filling as it goes
            let (x0, x1) = (40., 920.);
            let w = (x1 - x0 - 8. * (count - 1) as f32) / count as f32;
            for i in 0..count {
                let r = stage.rect(x0 + i as f32 * (w + 8.), 22., w, 2.);
                p.rect_filled(r, 0, pal().hair2);
                let fill = if i < slide || (i == slide && step == Step::Summary) {
                    1.
                } else if i == slide {
                    (t / SLIDE_SECS as f32).min(1.)
                } else {
                    0.
                };
                if fill > 0. {
                    let c = if i == slide { pal().text } else { pal().muted };
                    p.rect_filled(r.with_max_x(r.left() + r.width() * fill), 0, c);
                }
            }
            // the step before slides out the way the person is going while this one slides in
            let (enter, forward) = leaving.map_or((1., true), |l| (l.2, l.3));
            let way = if forward { 1. } else { -1. };
            if let Some((before, bt, a, _)) = leaving {
                let out = faded(&p, 1. - a);
                let s = stage.shifted(-way * 80. * a);
                draw(ui, &out, v, &s, before, &recap, first_week, bt, false);
            }
            let here = faded(&p, enter);
            let s = stage.shifted(way * 80. * (1. - enter));
            drawn = draw(
                ui,
                &here,
                v,
                &s,
                step,
                &recap,
                first_week,
                t,
                leaving.is_none(),
            );
            text(
                &faded(&p, appear(since_open, 1.6)),
                stage.at(480., 588.),
                Align2::CENTER_CENTER,
                "click or → for the next  ·  ← back  ·  Esc closes",
                "Mono",
                10.5 * k,
                pal().ghost,
            );
            if bg.clicked() && drawn.song.is_none() {
                advance = true;
            }
        });
    let mut save = None;
    if let Some(rv) = &mut v.views.recap {
        rv.card = drawn.card;
        if std::mem::take(&mut rv.save)
            && let Some(card) = drawn.card
        {
            save = Some((card, rv.recap.from));
        }
    }
    if let Some((card, monday)) = save {
        save_card(ctx, v, card, monday);
    }
    if drawn.close {
        close(v);
        return;
    }
    if let Some(i) = drawn.song {
        play_from(v, &recap, i);
    } else if advance && step != Step::Summary {
        next(v);
    }
    crate::ui::next_frame(ctx);
}

/// One step, `t` seconds after it began; `live`: the step the person is on (the one leaving takes no clicks).
#[allow(clippy::too_many_arguments)]
fn draw(
    ui: &mut Ui,
    p: &Painter,
    v: &mut View<'_>,
    s: &Stage,
    step: Step,
    r: &Recap,
    first_week: bool,
    t: f32,
    live: bool,
) -> Drawn {
    let mut out = Drawn::default();
    match step {
        Step::Hours => hours(ui, p, v, s, r, first_week, t),
        Step::Artist => artist(ui, p, v, s, r, t),
        Step::Five => out.song = five(ui, p, v, s, r, t, live),
        Step::When => when(ui, p, s, r, t),
        Step::Find => out.song = find(ui, p, v, s, r, t, live),
        Step::Summary => {
            let (card, close) = summary(ui, p, v, s, r, first_week, t, live);
            out.card = Some(card);
            out.close = close;
        }
    }
    out
}

// ---- motion ----

fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    if t < 0.5 {
        4. * t * t * t
    } else {
        1. - (-2. * t + 2.).powi(3) / 2.
    }
}
/// Out with a little overshoot, like something set down a bit hard.
fn back_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let (c1, c3) = (1.40158, 2.40158);
    1. + c3 * (t - 1.).powi(3) + c1 * (t - 1.).powi(2)
}
/// How far something has come in, starting `delay` seconds into its step.
fn appear(t: f32, delay: f32) -> f32 {
    ease((t - delay) / 0.55)
}
/// Stage units below its place while something comes in.
fn rise(a: f32) -> f32 {
    (1. - a) * 16.
}
/// A painter at `a` of its opacity.
fn faded(p: &Painter, a: f32) -> Painter {
    let mut q = p.clone();
    q.multiply_opacity(a.clamp(0., 1.));
    q
}
/// A record's angle `t` seconds into its step: it spins up like a turntable starting, then turns at an even pace.
fn spun(t: f32) -> f32 {
    let w = TURN.to_radians();
    let ramp = 1.2;
    let t = t.max(0.);
    if t < ramp {
        w * t * t / (2. * ramp)
    } else {
        w * ramp / 2. + w * (t - ramp)
    }
}

/// The tonearm: parked off the record, it swings in (`swing` 0 to 1) and sets the stylus at `radius` from the centre.
fn tonearm(p: &Painter, c: Pos2, r: f32, radius: f32, k: f32, swing: f32) {
    let pivot = c + vec2(1.06 * r, -1.0 * r);
    let target = c + Vec2::angled(-0.55) * radius - pivot;
    let stylus = pivot + egui::emath::Rot2::from_angle(-0.62 * (1. - swing)) * target;
    p.circle_filled(pivot, 13. * k, pal().panel2);
    p.circle_stroke(pivot, 13. * k, (1., pal().hair3));
    let dir = (stylus - pivot).normalized();
    p.line_segment(
        [pivot, stylus - dir * 8. * k],
        Stroke::new(2.2 * k, pal().muted),
    );
    p.line_segment(
        [stylus - dir * 12. * k, stylus + dir * 2. * k],
        Stroke::new(7. * k, pal().secondary),
    );
}

// ---- the steps ----

#[allow(clippy::too_many_arguments)]
fn hours(ui: &Ui, p: &Painter, v: &mut View<'_>, s: &Stage, r: &Recap, first_week: bool, t: f32) {
    let (c, rr) = (s.at(250., 330.), 228. * s.k);
    let top = r.songs.first().and_then(|(tr, _)| cover_of(v, tr));
    let tex = texture(v, top.as_ref(), Size::Small);
    // the record comes up, its grooves press in from the edge, and the needle swings over to the busiest day
    record::paint_week_pressed(
        &faded(p, ease(t / 0.6)),
        c,
        rr,
        &r.days,
        r.busiest_day,
        tex,
        spun(t),
        ease((t - 0.1) / 1.3),
    );
    let band = record::week_bands(rr, 0.34, &r.days)[r.busiest_day];
    tonearm(
        &faded(p, appear(t, 0.4)),
        c,
        rr,
        (band.0 + band.1) / 2.,
        s.k,
        ease_in_out((t - 0.9) / 1.0),
    );
    let a = appear(t, 0.15);
    let shown = r.total / 3600. * ease((t - 0.15) / 1.6) as f64;
    text(
        &faded(p, a),
        s.at(548., 116. + rise(a)),
        Align2::LEFT_CENTER,
        &format!("{shown:.1}"),
        "HUD",
        96. * s.k,
        pal().text,
    );
    let a = appear(t, 0.4);
    caps(
        ui,
        &faded(p, a),
        s.at(552., 178. + rise(a)),
        Align2::LEFT_CENTER,
        "hours of music",
        13. * s.k,
        pal().muted,
    );
    let a = appear(t, 0.5);
    text(
        &faded(p, a),
        s.at(552., 204. + rise(a)),
        Align2::LEFT_CENTER,
        &format!("{} · {}", week_words(r), compared(r, first_week)),
        "Mono",
        11.5 * s.k,
        pal().faint,
    );
    let max = r.days.iter().cloned().fold(1., f64::max);
    for (i, secs) in r.days.iter().enumerate() {
        let start = 0.65 + i as f32 * 0.08;
        let a = appear(t, start);
        let q = faded(p, a);
        let y = 250. + i as f32 * 27. + rise(a) * 0.5;
        let lit = i == r.busiest_day;
        let ink = if lit { pal().text } else { pal().muted };
        text(
            &q,
            s.at(552., y),
            Align2::LEFT_CENTER,
            &DAYS[i][..3],
            "Mono",
            12. * s.k,
            ink,
        );
        q.rect_filled(s.rect(604., y - 0.5, 190., 1.), 0, pal().hair2);
        let wbar = 190. * (secs / max) as f32 * ease((t - start) / 0.9);
        q.rect_filled(
            s.rect(604., y - 2.5, wbar, 5.),
            0,
            if lit { pal().text } else { pal().faint },
        );
        text(
            &q,
            s.at(910., y),
            Align2::RIGHT_CENTER,
            &duration(*secs),
            "Mono",
            12. * s.k,
            ink,
        );
    }
    let a = appear(t, 1.7);
    text(
        &faded(p, a),
        s.at(552., 470. + rise(a)),
        Align2::LEFT_CENTER,
        &format!(
            "The needle sits on {}, your busiest day.",
            DAYS[r.busiest_day]
        ),
        "UI",
        13. * s.k,
        pal().muted,
    );
    let a = appear(t, 1.85);
    text(
        &faded(p, a),
        s.at(552., 494. + rise(a)),
        Align2::LEFT_CENTER,
        &format!("You listened most around {}.", hour_words(r.busiest_hour)),
        "UI",
        13. * s.k,
        pal().muted,
    );
}

fn artist(ui: &Ui, p: &Painter, v: &mut View<'_>, s: &Stage, r: &Recap, t: f32) {
    let Some((name, secs)) = r.artists.first() else {
        return;
    };
    let pic = artist_cover(v, r);
    let tex = texture(v, pic.as_ref(), Size::Medium);
    // the record rolls in from the right, the way the step came, and keeps turning
    let a = ease(t / 1.0);
    let travel = 160. * (1. - a);
    let rr = 212.;
    record::paint(
        &faded(p, a),
        s.at(280. + travel, 320.),
        rr * s.k,
        tex,
        spun(t) - travel / rr,
    );
    let a = appear(t, 0.3);
    caps(
        ui,
        &faded(p, a),
        s.at(560., 150. + rise(a)),
        Align2::LEFT_CENTER,
        "the artist of your week",
        12. * s.k,
        pal().faint,
    );
    let a = appear(t, 0.45);
    let h = wrapped(
        &faded(p, a),
        s.at(558., 176. + rise(a)),
        &name.to_uppercase(),
        "HUD",
        46. * s.k,
        pal().text,
        360. * s.k,
    );
    let y = 176. + h / s.k + 22.;
    let in_five = r.songs.iter().filter(|(t, _)| t.2 == *name).count();
    let five = match in_five {
        0 => String::new(),
        1 => " · one of your top five".into(),
        n => format!(
            " · {} of your top five",
            ["", "one", "two", "three", "four", "all five"][n.min(5)]
        ),
    };
    let a = appear(t, 0.75);
    text(
        &faded(p, a),
        s.at(560., y + rise(a)),
        Align2::LEFT_TOP,
        &format!("{}{five}", duration(*secs)),
        "UI",
        15. * s.k,
        pal().secondary,
    );
    for (i, (who, secs)) in r.artists.iter().skip(1).take(2).enumerate() {
        let a = appear(t, 0.95 + i as f32 * 0.14);
        let word = if i == 0 { "then" } else { "and" };
        text(
            &faded(p, a),
            s.at(560., y + 40. + i as f32 * 22. + rise(a)),
            Align2::LEFT_TOP,
            &format!("{word} {who}  {}", duration(*secs)),
            "Mono",
            12. * s.k,
            pal().muted,
        );
    }
}

/// The top five roll in one after another and settle; a click on one plays the week's top songs from it.
fn five(
    ui: &mut Ui,
    p: &Painter,
    v: &mut View<'_>,
    s: &Stage,
    r: &Recap,
    t: f32,
    live: bool,
) -> Option<usize> {
    let first = r.songs.first().map_or(1., |(_, secs)| *secs);
    let radii: Vec<f32> = r
        .songs
        .iter()
        .map(|(_, secs)| 58. + 52. * (secs / first).sqrt() as f32)
        .collect();
    let mut xs = Vec::new();
    let mut x = 0.;
    for (i, rad) in radii.iter().enumerate() {
        if i > 0 {
            x += radii[i - 1] + rad - 16.;
        }
        xs.push(x);
    }
    let span = xs.last().copied().unwrap_or(0.)
        + radii.first().copied().unwrap_or(0.)
        + radii.last().copied().unwrap_or(0.);
    let shift = (960. - span) / 2. + radii.first().copied().unwrap_or(0.);
    let mut picked = None;
    // drawn last first, so the bigger ones lie on top
    for i in (0..r.songs.len()).rev() {
        let start = 0.12 + 0.16 * i as f32;
        if t < start {
            continue;
        }
        let travel = 300. * (1. - back_out((t - start) / 0.85));
        let (track, _) = &r.songs[i];
        let c = s.at(shift + xs[i] + travel, 236.);
        let src = cover_of(v, track);
        let tex = texture(v, src.as_ref(), Size::Small);
        // rolling: as it comes in from the right it turns the other way, then spins on
        let spin = spun(t - start) - travel / radii[i];
        record::paint(
            &faded(p, ease((t - start) / 0.35)),
            c,
            radii[i] * s.k,
            tex,
            spin,
        );
        if live && src.is_some() {
            let hot = Rect::from_center_size(c, Vec2::splat(radii[i] * 1.4 * s.k));
            if ui
                .interact(hot, Id::unique(("recap five", i)), Sense::click())
                .clicked()
            {
                picked = Some(i);
            }
        }
    }
    let cols = r.songs.len().max(1);
    let cw = (880. - 14. * (cols - 1) as f32) / cols as f32;
    for (i, (track, secs)) in r.songs.iter().enumerate() {
        let a = appear(t, 0.45 + 0.16 * i as f32);
        if a <= 0. {
            continue;
        }
        let q = faded(p, a);
        let x = 40. + i as f32 * (cw + 14.);
        let y = rise(a);
        q.rect_filled(s.rect(x, 438. + y, cw * a, 1.), 0, pal().hair2);
        text(
            &q,
            s.at(x, 456. + y),
            Align2::LEFT_CENTER,
            &format!("A{}", i + 1),
            "Mono",
            10.5 * s.k,
            pal().faint,
        );
        let face = if i == 0 { "HUD" } else { "UI" };
        line_to(
            &q,
            s.at(x, 468. + y),
            &track.1,
            face,
            14. * s.k,
            pal().text,
            cw * s.k,
        );
        line_to(
            &q,
            s.at(x, 490. + y),
            &track.2,
            "UI",
            12. * s.k,
            pal().muted,
            cw * s.k,
        );
        text(
            &q,
            s.at(x, 522. + y),
            Align2::LEFT_CENTER,
            &duration(*secs),
            "Mono",
            11.5 * s.k,
            pal().secondary,
        );
        if live
            && visible_cover(v.s, &track.0).is_some()
            && ui
                .interact(
                    s.rect(x, 440., cw, 92.),
                    Id::unique(("recap five row", i)),
                    Sense::click(),
                )
                .clicked()
        {
            picked = Some(i);
        }
    }
    picked
}

fn when(ui: &Ui, p: &Painter, s: &Stage, r: &Recap, t: f32) {
    let a = appear(t, 0.);
    caps(
        ui,
        &faded(p, a),
        s.at(480., 74. + rise(a)),
        Align2::CENTER_CENTER,
        "when you listened",
        13. * s.k,
        pal().faint,
    );
    let max = r.days.iter().cloned().fold(1., f64::max);
    let bw = (720. - 6. * 24.) / 7.;
    for (i, secs) in r.days.iter().enumerate() {
        let lit = i == r.busiest_day;
        let x = 120. + i as f32 * (bw + 24.);
        let full = 230. * (secs / max) as f32;
        let start = 0.25 + i as f32 * 0.08;
        let h = full * back_out((t - start) / 0.9).max(0.);
        // a meter of fine rungs, so its height reads as an amount
        let mut y = 400.;
        while y > 400. - h {
            p.rect_filled(
                s.rect(x, y - 3., bw, 3.),
                0,
                if lit { pal().text } else { pal().ghost },
            );
            y -= 5.;
        }
        if *secs > 0. {
            let a = appear(t, start + 0.6);
            text(
                &faded(p, a),
                s.at(x + bw / 2., 400. - full - 14. + rise(a) * 0.5),
                Align2::CENTER_CENTER,
                &format!("{:.1} h", secs / 3600.),
                "Mono",
                11.5 * s.k,
                if lit { pal().text } else { pal().faint },
            );
        }
        text(
            &faded(p, appear(t, start)),
            s.at(x + bw / 2., 418.),
            Align2::CENTER_CENTER,
            &DAYS[i][..3],
            "Mono",
            12. * s.k,
            if lit { pal().text } else { pal().muted },
        );
    }
    p.rect_filled(s.rect(120., 402., 720. * ease(t / 0.6), 1.), 0, pal().hair2);
    // the hours of the day light up across the strip, darker to brighter by time
    let hmax = r.hours.iter().cloned().fold(1., f64::max);
    let cw = 720. / 24.;
    for (h, secs) in r.hours.iter().enumerate() {
        let a = appear(t, 1.0 + h as f32 * 0.03);
        if a <= 0. {
            continue;
        }
        let level = (secs / hmax) as f32;
        let cell = s.rect(120. + h as f32 * cw + 1., 462., cw - 2., 26.);
        p.rect_filled(
            cell,
            0,
            Color32::from_white_alpha(((6. + level * 70.) * a) as u8),
        );
        if h == r.busiest_hour {
            faded(p, appear(t, 1.9)).rect_stroke(
                cell.expand(1.5),
                0,
                (1., pal().text),
                StrokeKind::Outside,
            );
        }
    }
    let a = appear(t, 1.3);
    for (h, word) in [(0, "midnight"), (6, "6 am"), (12, "noon"), (18, "6 pm")] {
        text(
            &faded(p, a),
            s.at(120. + h as f32 * cw + 1., 504.),
            Align2::LEFT_CENTER,
            word,
            "Mono",
            10.5 * s.k,
            pal().faint,
        );
    }
    let a = appear(t, 2.0);
    text(
        &faded(p, a),
        s.at(480., 548. + rise(a)),
        Align2::CENTER_CENTER,
        &format!(
            "{} was your busiest day  ·  most often around {}",
            DAYS[r.busiest_day],
            hour_words(r.busiest_hour)
        ),
        "UI",
        14. * s.k,
        pal().secondary,
    );
}

fn find(
    ui: &mut Ui,
    p: &Painter,
    v: &mut View<'_>,
    s: &Stage,
    r: &Recap,
    t: f32,
    live: bool,
) -> Option<usize> {
    let (track, secs) = r.new_song.as_ref()?;
    let src = cover_of(v, track);
    let tex = texture(v, src.as_ref(), Size::Medium);
    // the new find rolls in from the right
    let a = ease(t / 1.1);
    let travel = 420. * (1. - a);
    let rr = 200.;
    let c = s.at(280. + travel, 320.);
    record::paint(
        &faded(p, ease(t / 0.5)),
        c,
        rr * s.k,
        tex,
        spun(t) - travel / rr,
    );
    let a = appear(t, 0.55);
    caps(
        ui,
        &faded(p, a),
        s.at(560., 170. + rise(a)),
        Align2::LEFT_CENTER,
        "your new find",
        12. * s.k,
        pal().faint,
    );
    let a = appear(t, 0.7);
    let h = wrapped(
        &faded(p, a),
        s.at(558., 196. + rise(a)),
        &track.1,
        "HUD",
        36. * s.k,
        pal().text,
        360. * s.k,
    );
    let y = 196. + h / s.k + 12.;
    let a = appear(t, 0.9);
    text(
        &faded(p, a),
        s.at(560., y + rise(a)),
        Align2::LEFT_TOP,
        &track.2,
        "UI",
        16. * s.k,
        pal().muted,
    );
    let a = appear(t, 1.05);
    text(
        &faded(p, a),
        s.at(560., y + 34. + rise(a)),
        Align2::LEFT_TOP,
        &format!("{} in its first week with you", duration(*secs)),
        "Mono",
        12. * s.k,
        pal().secondary,
    );
    let index = r.songs.iter().position(|(t, _)| t.0 == track.0);
    let hot = Rect::from_center_size(c, Vec2::splat(280. * s.k));
    if live
        && src.is_some()
        && ui
            .interact(hot, Id::unique("recap find"), Sense::click())
            .clicked()
    {
        // a find outside the top five plays on its own
        match index {
            Some(i) => return Some(i),
            None => {
                let ctx = json!({"kind": "recap", "key": r.from.to_string(), "name": "Your week"});
                if v.s.models.by_id.contains_key(&track.0) {
                    if v.s
                        .play_ids(v.player, std::slice::from_ref(&track.0), 0, ctx)
                    {
                        chose(v);
                    }
                }
            }
        }
    }
    None
}

/// The card to keep: the week's record, its total, the top artist and songs. It rises into place; returns the card's
/// rect, and whether Close was pressed.
#[allow(clippy::too_many_arguments)]
fn summary(
    ui: &mut Ui,
    p: &Painter,
    v: &mut View<'_>,
    s: &Stage,
    r: &Recap,
    first_week: bool,
    t: f32,
    live: bool,
) -> (Rect, bool) {
    let a = ease(t / 0.7);
    let lift = rise(a) * 1.5;
    let card = s.rect(120., 64. + lift, 720., 460.);
    let q = faded(p, a);
    q.rect_filled(card, 0, pal().panel);
    q.rect_stroke(card, 0, (1., pal().hair2), StrokeKind::Inside);
    let top = r.songs.first().and_then(|(tr, _)| cover_of(v, tr));
    let tex = texture(v, top.as_ref(), Size::Small);
    record::paint_week_pressed(
        &q,
        s.at(312., 294. + lift),
        170. * s.k,
        &r.days,
        r.busiest_day,
        tex,
        spun(t),
        ease((t - 0.15) / 1.1),
    );
    let row = |delay: f32| {
        let a = appear(t, delay) * ease(t / 0.7);
        (faded(p, a), lift + rise(a) * 0.6)
    };
    let (q1, y) = row(0.25);
    caps(
        ui,
        &q1,
        s.at(520., 112. + y),
        Align2::LEFT_CENTER,
        "your week",
        12. * s.k,
        pal().faint,
    );
    text(
        &q1,
        s.at(520., 136. + y),
        Align2::LEFT_CENTER,
        &week_words(r),
        "Mono",
        11.5 * s.k,
        pal().muted,
    );
    let (q2, y) = row(0.35);
    text(
        &q2,
        s.at(518., 184. + y),
        Align2::LEFT_CENTER,
        &format!("{:.1} h", r.total / 3600.),
        "HUD",
        52. * s.k,
        pal().text,
    );
    text(
        &q2,
        s.at(520., 218. + y),
        Align2::LEFT_CENTER,
        &compared(r, first_week),
        "Mono",
        11. * s.k,
        pal().faint,
    );
    if let Some((name, secs)) = r.artists.first().filter(|(n, _)| !n.trim().is_empty()) {
        let (q3, y) = row(0.5);
        caps(
            ui,
            &q3,
            s.at(520., 258. + y),
            Align2::LEFT_CENTER,
            "top artist",
            11. * s.k,
            pal().faint,
        );
        line_to(
            &q3,
            s.at(520., 270. + y),
            name,
            "UI",
            17. * s.k,
            pal().text,
            290. * s.k,
        );
        text(
            &q3,
            s.at(520., 302. + y),
            Align2::LEFT_CENTER,
            &duration(*secs),
            "Mono",
            11. * s.k,
            pal().muted,
        );
    }
    let (q4, y) = row(0.62);
    caps(
        ui,
        &q4,
        s.at(520., 340. + y),
        Align2::LEFT_CENTER,
        "top songs",
        11. * s.k,
        pal().faint,
    );
    for (i, (track, secs)) in r.songs.iter().take(3).enumerate() {
        let (qi, y) = row(0.72 + i as f32 * 0.1);
        let y = 356. + i as f32 * 46. + y;
        let src = cover_of(v, track);
        let tint = v.mono.then_some(v.tint);
        let art = src
            .as_ref()
            .and_then(|c| v.covers.get(c, Size::Small, tint));
        let sq = s.rect(520., y, 34., 34.);
        match art {
            Some(a) => {
                qi.image(
                    a.cover.id(),
                    sq,
                    Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                    Color32::WHITE,
                );
            }
            None => {
                qi.rect_filled(sq, 0, pal().panel2);
            }
        }
        line_to(
            &qi,
            s.at(564., y + 1.),
            &track.1,
            "UI",
            13.5 * s.k,
            pal().text,
            200. * s.k,
        );
        text(
            &qi,
            s.at(564., y + 26.),
            Align2::LEFT_CENTER,
            &duration(*secs),
            "Mono",
            10.5 * s.k,
            pal().muted,
        );
    }
    let (q5, _) = row(1.0);
    caps(
        ui,
        &q5,
        s.at(822., 504. + lift),
        Align2::RIGHT_CENTER,
        "string",
        10. * s.k,
        pal().ghost,
    );
    let mut close_it = false;
    if live {
        let row = s.rect(120., 540. + lift, 720., 34.);
        let mut b = crate::ui::child(ui, row, "recap buttons");
        b.multiply_opacity(appear(t, 0.9));
        b.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            if panel::Btn::new("Save picture", v.tint)
                .icon("image")
                .show(ui)
                .clicked()
                && let Some(rv) = &mut v.views.recap
            {
                rv.save = true;
            }
            if panel::Btn::new("Close", v.tint).show(ui).clicked() {
                close_it = true;
            }
        });
    }
    (card, close_it)
}

/// Where a week's picture goes: `<folder>\String week <monday>.png`.
pub fn picture_path(folder: &Path, monday: NaiveDate) -> PathBuf {
    folder.join(format!("String week {monday}.png"))
}
/// `Pictures\String` (a self-test: `<data>\pictures`).
fn pictures(v: &View<'_>) -> std::io::Result<PathBuf> {
    if v.platform.smoke() {
        return Ok(v.platform.root().join("pictures"));
    }
    Ok(string_platform::files::pictures_folder()?.join("String"))
}
/// The part of a window picture under `rect` (in points), kept inside the picture.
pub fn crop(im: &egui::ColorImage, rect: Rect, ppp: f32) -> image::RgbaImage {
    let [w, h] = im.size;
    let x0 = ((rect.min.x * ppp).round().max(0.) as usize).min(w);
    let y0 = ((rect.min.y * ppp).round().max(0.) as usize).min(h);
    let x1 = ((rect.max.x * ppp).round().max(0.) as usize).clamp(x0, w);
    let y1 = ((rect.max.y * ppp).round().max(0.) as usize).clamp(y0, h);
    image::RgbaImage::from_fn((x1 - x0) as u32, (y1 - y0) as u32, |x, y| {
        let c = im.pixels[(y0 + y as usize) * w + x0 + x as usize];
        image::Rgba([c.r(), c.g(), c.b(), 255])
    })
}
/// What the last save came to, handed over from the screenshot's callback.
static SAVED: Mutex<Option<Result<PathBuf, String>>> = Mutex::new(None);

/// Save the card once this frame is on screen (egui hands over the whole window).
fn save_card(ctx: &Context, v: &View<'_>, card: Rect, monday: NaiveDate) {
    let folder = match pictures(v) {
        Ok(f) => f,
        Err(e) => {
            *SAVED.lock().unwrap() = Some(Err(e.to_string()));
            return;
        }
    };
    let ppp = ctx.pixels_per_point();
    let wake = ctx.clone();
    ctx.request_screenshot(move |im| {
        let path = picture_path(&folder, monday);
        let result = std::fs::create_dir_all(&folder)
            .map_err(|e| e.to_string())
            .and_then(|()| crop(&im, card, ppp).save(&path).map_err(|e| e.to_string()))
            .map(|()| path);
        *SAVED.lock().unwrap() = Some(result);
        wake.request_repaint();
    });
}
/// A finished save: a toast, and the error log when it failed.
fn saved(v: &mut View<'_>) {
    let Some(result) = SAVED.lock().unwrap().take() else {
        return;
    };
    match result {
        Ok(_) => v.views.toast.set("Saved to Pictures\\String"),
        Err(e) => {
            v.platform
                .log
                .write("weekly recap", format!("couldn't save the picture: {e}"));
            v.views.toast.set("Couldn't save the picture");
        }
    }
}

/// What the Home card and Stats offer: last full week's Monday, when it has a recap.
pub fn latest(v: &View<'_>) -> Option<NaiveDate> {
    let monday = string_core::stats::last_full_week(Local::now().date_naive());
    recap_for(v, monday).map(|_| monday)
}

pub mod smoke {
    use super::*;
    use string_core::stats::last_full_week;

    /// Listening last week for the test songs: a few hours spread over the days.
    pub fn seed(v: &mut View<'_>) {
        crate::ui::edit_info::close();
        let monday = last_full_week(Local::now().date_naive());
        let ids: Vec<String> =
            v.s.models
                .songs
                .iter()
                .take(4)
                .map(ToString::to_string)
                .collect();
        for (i, id) in ids.iter().enumerate() {
            let song = &v.s.models.by_id[id];
            let track = Track(id.clone(), song.title.to_string(), song.artist.to_string());
            for day in 0..7u64 {
                let at = (monday + chrono::Days::new(day))
                    .and_hms_opt(((8 + i * 5 + day as usize * 3) % 24) as u32, 0, 0)
                    .unwrap();
                for _ in 0..((4 - i) * (day as usize % 3 + 1) * 6) {
                    v.s.listening.add(&track, 30., at);
                }
            }
        }
        v.s.listening_dirty = true;
        *BEFORE.lock().unwrap() = v.s.state.queue.current().map(str::to_owned);
        if !open(v, monday) {
            crate::smoke::fail("the recap didn't open".into());
        }
    }
    pub fn forward(v: &mut View<'_>) {
        next(v);
    }
    /// Nothing to do: the step is already on screen.
    pub fn stay(_: &mut View<'_>) {}
    /// Early in the first step: the record spinning up, the needle swinging over.
    pub fn opening(v: &mut View<'_>) -> bool {
        v.views
            .recap
            .as_ref()
            .is_some_and(|r| r.started.elapsed() > Duration::from_millis(800))
    }
    /// In the middle of a change of step: the one before sliding out, the next sliding in.
    pub fn switching(v: &mut View<'_>) -> bool {
        v.views.recap.as_ref().is_some_and(|r| {
            r.prev
                .as_ref()
                .is_some_and(|p| p.switched.elapsed() > Duration::from_millis(60))
        })
    }
    /// On `step` and settled (its numbers counted up, its records arrived).
    pub fn on(v: &View<'_>, step: Step) -> bool {
        v.views
            .recap
            .as_ref()
            .is_some_and(|r| r.step() == step && r.started.elapsed() > Duration::from_millis(1700))
    }
    /// The song in the queue when the recap opened.
    static BEFORE: Mutex<Option<String>> = Mutex::new(None);
    pub fn hours(v: &mut View<'_>) -> bool {
        let here = on(v, Step::Hours);
        if here && !v.s.previewing() {
            crate::smoke::fail("the recap isn't playing its song".into());
        }
        if here && v.s.state.queue.current().map(str::to_owned) != *BEFORE.lock().unwrap() {
            crate::smoke::fail("the recap's song changed the queue".into());
        }
        here
    }
    pub fn artist(v: &mut View<'_>) -> bool {
        on(v, Step::Artist)
    }
    pub fn five(v: &mut View<'_>) -> bool {
        on(v, Step::Five)
    }
    pub fn when(v: &mut View<'_>) -> bool {
        on(v, Step::When)
    }
    /// The step after When: the new find when there is one, else the summary.
    pub fn after_when(v: &mut View<'_>) -> bool {
        on(v, Step::Find) || summary(v)
    }
    pub fn summary(v: &mut View<'_>) -> bool {
        let seen = v.s.setting("recapSeen").as_str().map(str::to_owned);
        let monday = last_full_week(Local::now().date_naive()).to_string();
        if on(v, Step::Summary) && seen.as_deref() != Some(monday.as_str()) {
            crate::smoke::fail(format!("recapSeen is {seen:?}, not {monday}"));
        }
        on(v, Step::Summary)
    }
    /// Save picture on the summary; the picture lands in the test's data folder, under `pictures`.
    pub fn save(v: &mut View<'_>) {
        if let Some(rv) = &mut v.views.recap {
            rv.save = true;
        }
    }
    pub fn saved(v: &mut View<'_>) -> bool {
        let monday = last_full_week(Local::now().date_naive());
        let path = picture_path(&v.platform.root().join("pictures"), monday);
        let Ok(im) = image::open(&path) else {
            return false;
        };
        let card = v.views.recap.as_ref().and_then(|r| r.card);
        if im.width() < 200 || im.height() < 120 {
            crate::smoke::fail(format!(
                "the saved picture is only {}×{}",
                im.width(),
                im.height()
            ));
        } else if card.is_none() {
            crate::smoke::fail("no card was drawn to save".into());
        }
        true
    }
    /// Home with this week's recap not yet seen: the card shows.
    pub fn home_card(v: &mut View<'_>) {
        close(v);
        v.s.set_setting("recapSeen", "".into());
        crate::screens::home::RECAP_CARD.store(false, std::sync::atomic::Ordering::Relaxed);
        v.go(crate::route::Route::Home);
    }
    pub fn home_card_shown(v: &mut View<'_>) -> bool {
        v.views.history.current == crate::route::Route::Home
            && crate::screens::home::RECAP_CARD.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// "Not now": the card goes and the week counts as seen.
    pub fn home_card_dismiss(v: &mut View<'_>) {
        crate::screens::home::dismiss_recap(v);
        crate::screens::home::RECAP_CARD.store(false, std::sync::atomic::Ordering::Relaxed);
        CARD_GONE_AT.lock().unwrap().replace(Instant::now());
    }
    static CARD_GONE_AT: Mutex<Option<Instant>> = Mutex::new(None);
    pub fn home_card_gone(v: &mut View<'_>) -> bool {
        let monday = last_full_week(Local::now().date_naive()).to_string();
        if crate::screens::home::RECAP_CARD.load(std::sync::atomic::Ordering::Relaxed) {
            crate::smoke::fail("the card came back after Not now".into());
        }
        if v.s.setting("recapSeen").as_str() != Some(monday.as_str()) {
            crate::smoke::fail("Not now didn't mark the week seen".into());
        }
        CARD_GONE_AT
            .lock()
            .unwrap()
            .is_some_and(|t| t.elapsed() > Duration::from_millis(400))
    }
    pub fn leave_to_summary(v: &mut View<'_>) {
        while v
            .views
            .recap
            .as_ref()
            .is_some_and(|r| r.step() != Step::Summary)
        {
            next(v);
        }
    }
    /// Past the summary: Esc closes.
    pub fn leave(v: &mut View<'_>) {
        if v.views
            .recap
            .as_ref()
            .is_some_and(|r| r.step() != Step::Summary)
        {
            while v
                .views
                .recap
                .as_ref()
                .is_some_and(|r| r.step() != Step::Summary)
            {
                next(v);
            }
        }
        close(v);
    }
    pub fn closed(v: &mut View<'_>) -> bool {
        if !is_open(v) && v.s.previewing() {
            crate::smoke::fail("closing the recap didn't put back what was playing".into());
        }
        if !is_open(v) && v.s.state.queue.current().map(str::to_owned) != *BEFORE.lock().unwrap() {
            crate::smoke::fail("after the recap a different song is in the queue".into());
        }
        !is_open(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_time() {
        assert_eq!(duration(23040.), "6 h 24 min");
        assert_eq!(duration(2700.), "45 min");
        assert_eq!(duration(3600.), "1 h");
        assert_eq!(duration(20.), "under a minute");
        assert_eq!(hour_words(0), "midnight");
        assert_eq!(hour_words(12), "noon");
        assert_eq!(hour_words(9), "9 am");
        assert_eq!(hour_words(23), "11 pm");
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    #[test]
    fn picture_name_uses_the_monday() {
        let monday = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        assert_eq!(
            picture_path(std::path::Path::new(r"C:\Pics\String"), monday),
            std::path::PathBuf::from(r"C:\Pics\String\String week 2026-11-16.png")
        );
    }

    #[test]
    fn crop_takes_the_card() {
        // a 10 × 8 picture, each pixel's red = x, green = y
        let mut im = egui::ColorImage::new([10, 8], vec![Color32::BLACK; 80]);
        for y in 0..8 {
            for x in 0..10 {
                im.pixels[y * 10 + x] = Color32::from_rgb(x as u8, y as u8, 0);
            }
        }
        // at 2 pixels a point, the rect (1,1)–(3,3) in points is (2,2)–(6,6) in pixels
        let out = crop(&im, Rect::from_min_max(pos2(1., 1.), pos2(3., 3.)), 2.);
        assert_eq!(out.dimensions(), (4, 4));
        assert_eq!(out.get_pixel(0, 0).0, [2, 2, 0, 255]);
        assert_eq!(out.get_pixel(3, 3).0, [5, 5, 0, 255]);
        // a card partly outside the window keeps to the window
        let out = crop(&im, Rect::from_min_max(pos2(3., 2.), pos2(9., 9.)), 2.);
        assert_eq!(out.dimensions(), (4, 4));
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use crate::playback::Session;
    use serde_json::json;
    use string_core::library::Library;

    fn pass_with_keys(keys: &[Key], check: impl Fn(&Context)) {
        let ctx = Context::default();
        let mut input = egui::RawInput::default();
        for k in keys {
            input.events.push(egui::Event::Key {
                key: *k,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
        let _ = ctx.run_ui(input, |ui| check(ui.ctx()));
    }

    #[test]
    fn keys_go_to_the_recap_only() {
        pass_with_keys(&[Key::Space, Key::Enter, Key::Tab], |ctx| {
            assert_eq!(
                take_keys(ctx),
                Keys {
                    next: true,
                    back: false,
                    close: false
                }
            );
            assert!(
                !ctx.input(|i| i.key_pressed(Key::Enter)
                    || i.key_pressed(Key::Tab)
                    || i.key_pressed(Key::Space)),
                "nothing under the recap sees them"
            );
        });
        pass_with_keys(&[Key::ArrowLeft, Key::Escape], |ctx| {
            assert_eq!(
                take_keys(ctx),
                Keys {
                    next: false,
                    back: true,
                    close: true
                }
            );
        });
    }

    #[test]
    fn hidden_time_does_not_count() {
        let now = Instant::now();
        let mut started = now - Duration::from_secs(8);
        let mut opened = now - Duration::from_secs(9);
        // the last frame drawn was 7 s ago (String was minimised): the 7 s don't count
        catch_up(
            &mut started,
            &mut opened,
            now - Duration::from_secs(7),
            now,
            false,
        );
        assert!((now - started).as_secs_f64() < 1.1, "{:?}", now - started);
        assert!((now - opened).as_secs_f64() < 2.1);
        // frames a moment apart change nothing
        let before = started;
        catch_up(
            &mut started,
            &mut opened,
            now - Duration::from_millis(16),
            now,
            false,
        );
        assert_eq!(started, before);
        // covered by other windows, String draws every quarter second: those gaps don't count either, whatever
        // their length
        for gap in [240, 250, 260] {
            let before = started;
            catch_up(
                &mut started,
                &mut opened,
                now - Duration::from_millis(gap),
                now,
                true,
            );
            assert_eq!(started - before, Duration::from_millis(gap));
        }
    }

    #[test]
    fn hidden_songs_show_no_cover() {
        let mut library = Library::default();
        library.tracks.push(
            serde_json::from_value(json!({"path": "a.mp3", "title": "A", "cover": "a.png"}))
                .unwrap(),
        );
        let mut s = Session::new(Default::default(), Default::default(), library);
        assert!(visible_cover(&s, "a.mp3").is_some());
        s.state
            .fields
            .insert("hidden".into(), json!({"a.mp3": true}));
        assert!(visible_cover(&s, "a.mp3").is_none());
        assert!(visible_cover(&s, "gone.mp3").is_none());
    }

    #[test]
    fn the_home_offer_changes_only_with_that_week() {
        use chrono::NaiveDate;
        let monday = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        let mut m = string_core::stats::Listening::default();
        let t = Track("a".into(), "A".into(), "X".into());
        let at = |d: u32| {
            NaiveDate::from_ymd_opt(2026, 11, d)
                .unwrap()
                .and_hms_opt(9, 0, 0)
                .unwrap()
        };
        m.add(&t, 20., at(17));
        let key = week_key(&m, monday);
        m.add(&t, 20., at(24));
        assert_eq!(
            week_key(&m, monday),
            key,
            "a play this week leaves last week's recap alone"
        );
        m.add(&t, 20., at(18));
        assert_ne!(
            week_key(&m, monday),
            key,
            "an import into last week changes it"
        );
    }
}

#[cfg(test)]
mod sound_tests {
    use super::*;
    use chrono::NaiveDate;

    fn recap() -> Recap {
        let t = |id: &str, artist: &str| (Track(id.into(), id.to_uppercase(), artist.into()), 60.);
        Recap {
            from: NaiveDate::from_ymd_opt(2026, 11, 16).unwrap(),
            to: NaiveDate::from_ymd_opt(2026, 11, 22).unwrap(),
            total: 3600.,
            previous: None,
            artists: vec![("B".into(), 100.), ("A".into(), 90.)],
            songs: vec![
                t("one", "A"),
                t("two", "B"),
                t("three", "A"),
                t("four", "C"),
            ],
            days: [0.; 7],
            hours: [0.; 24],
            busiest_day: 0,
            busiest_hour: 0,
            new_song: Some(t("new", "D")),
        }
    }

    #[test]
    fn each_step_has_its_song() {
        let r = recap();
        let all = |_: &str| true;
        assert_eq!(song_for(Step::Hours, &r, all).as_deref(), Some("one"));
        assert_eq!(
            song_for(Step::Artist, &r, all).as_deref(),
            Some("two"),
            "the top artist's own song"
        );
        assert_eq!(song_for(Step::Five, &r, all).as_deref(), Some("two"));
        assert_eq!(song_for(Step::When, &r, all).as_deref(), Some("three"));
        assert_eq!(song_for(Step::Find, &r, all).as_deref(), Some("new"));
        assert_eq!(song_for(Step::Summary, &r, all).as_deref(), Some("one"));
        // songs hidden or gone don't play; the step keeps what is playing
        assert_eq!(song_for(Step::Find, &r, |id| id != "new"), None);
        assert_eq!(song_for(Step::Hours, &r, |id| id != "one"), None);
    }

    #[test]
    fn previews_start_a_third_in() {
        assert_eq!(preview_from(200.), 60.);
        assert_eq!(preview_from(60.), 18.);
        assert_eq!(preview_from(30.), 5.);
        assert_eq!(preview_from(10.), 0.);
        assert_eq!(preview_from(0.), 0.);
    }
}
