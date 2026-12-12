//! How a listener looks in String: their record half out of its sleeve (the sleeve is their picture, the record their
//! most-played songs pressed as tracks with String's logo on the label), then what they share, in String's panels.
use super::demo::Demo;
use crate::{
    theme::{Tint, font, pal, white},
    ui::{self, glyph, panel, record},
};
use egui::{
    Align, Align2, Color32, ColorImage, Context, Id, Layout, Painter, Pos2, Rect, Sense, Shape,
    StrokeKind, TextureFilter, TextureHandle, TextureId, TextureOptions, Ui, UiBuilder, pos2,
    text::LayoutJob, vec2,
};
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// One song on a listener's record.
pub struct Track<'a> {
    pub title: &'a str,
    pub detail: &'a str,
    /// Its listening time in minutes, when shared as a time; songs shared by rank alone have none.
    pub minutes: Option<u64>,
}

/// The songs a shared summary lists, most played first (by rank: the summary keeps no times for them).
pub fn shared_songs(summary: &Value) -> Vec<Track<'_>> {
    summary["songs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some(Track {
                title: row[0].as_str()?,
                detail: row[1].as_str().unwrap_or_default(),
                minutes: None,
            })
        })
        .collect()
}

pub fn demo_songs(demo: &Demo) -> Vec<Track<'_>> {
    demo.tracks
        .iter()
        .map(|t| Track {
            title: &t.title,
            detail: &t.detail,
            minutes: Some(t.minutes),
        })
        .collect()
}

/// Where a profile stands, said at the top of it.
#[derive(Clone, Copy, PartialEq)]
pub enum Standing {
    Public,
    Private,
    Local,
    Demo,
    Preview,
}

/// Who is shown at the top of a profile.
pub struct Identity<'a> {
    pub name: &'a str,
    pub standing: Standing,
    /// Plain words after the standing, such as "listed in People".
    pub note: &'a str,
    pub photo: Option<TextureId>,
    pub total: Option<u64>,
    pub tracks: &'a [Track<'a>],
    /// Seconds since the profile came into view: the record slides out of its sleeve as it opens.
    pub age: f64,
}

pub fn duration(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, mins) => format!("{mins} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, mins) => format!("{hours} h {mins} min"),
    }
}

/// A listening time that never ends. TestingKitty, a listener anyone can find in People, has been listening forever,
/// so its times are drawn as an endless loop instead of a number. The server takes times of at most ten digits, so
/// no real profile can send this one.
pub const ENDLESS: u64 = u64::MAX;

/// Whether `handle` is TestingKitty's (usernames are unique without regard to case).
pub fn is_endless(handle: &str) -> bool {
    handle.eq_ignore_ascii_case("TestingKitty")
}

/// TestingKitty's summary as shown: its total and its week, month and year endless, the rest as shared.
pub fn endless_summary(summary: &Value) -> Value {
    let mut shown = summary.clone();
    if let Some(fields) = shown.as_object_mut() {
        if fields.contains_key("total") {
            fields.insert("total".into(), ENDLESS.into());
        }
        if let Some(periods) = fields.get_mut("periods").and_then(Value::as_array_mut) {
            periods.fill(ENDLESS.into());
        }
    }
    shown
}

/// An endless listening time in `r`: a figure eight with a light running round it, round and round for as long as
/// it's in view.
fn endless_loop(p: &Painter, r: Rect, tint: Tint) {
    use std::f32::consts::TAU;
    // Scrolled out of view, it neither draws nor asks for frames.
    if !p.clip_rect().intersects(r.expand(10.)) {
        return;
    }
    let ctx = p.ctx();
    crate::ui::next_frame(ctx);
    // A lemniscate is four times as wide as it is tall at its fullest, near enough: fit it to the space.
    let a = (r.width() / 2.).min(r.height() * 1.41);
    let at = |th: f32| {
        let (s, c) = th.sin_cos();
        r.center() + vec2(a * c, a * s * c) / (1. + s * s)
    };
    let track: Vec<Pos2> = (0..=96).map(|i| at(i as f32 / 96. * TAU)).collect();
    p.add(Shape::line(track, (1.4, white(0.13))));
    let head = (ctx.input(|i| i.time) / 1.7).fract() as f32 * TAU;
    let tail = TAU * 0.4;
    let steps = 44;
    for i in 0..steps {
        let f0 = i as f32 / steps as f32;
        let f1 = (i + 1) as f32 / steps as f32;
        let from = at(head - tail * (1. - f0));
        let to = at(head - tail * (1. - f1));
        p.line_segment([from, to], (0.8 + 1.8 * f1, tint.ink(f1 * f1)));
    }
    ui::glow(
        p,
        Rect::from_center_size(at(head), vec2(3., 3.)),
        2.,
        8.,
        tint.ink(0.7),
    );
}

fn caps(p: &Painter, text: &str, face: &str, size: f32, spacing: f32) -> Arc<egui::Galley> {
    let mut job =
        LayoutJob::simple_singleline(text.to_uppercase(), font(face, size), Color32::PLACEHOLDER);
    job.sections[0].format.extra_letter_spacing = size * spacing;
    p.layout_job(job)
}

/// The record's label: String's logo, made once (mipmapped, so it stays smooth at any size).
fn label_texture(ctx: &Context) -> Option<TextureId> {
    static LABEL: Mutex<Option<TextureHandle>> = Mutex::new(None);
    let mut slot = LABEL.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        let logo = image::load_from_memory(ui::logo_disc::PNG)
            .ok()?
            .into_rgba8();
        let logo = image::imageops::resize(&logo, 256, 256, image::imageops::FilterType::Lanczos3);
        *slot = Some(ctx.load_texture(
            "String record label",
            ColorImage::from_rgba_unmultiplied([256, 256], logo.as_raw()),
            TextureOptions {
                mipmap_mode: Some(TextureFilter::Linear),
                ..TextureOptions::LINEAR
            },
        ));
    }
    slot.as_ref().map(TextureHandle::id)
}

fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map_or("?".into(), |c| c.to_uppercase().collect())
}

/// The sleeve: the picture printed on card, or dark stock with the listener's initial (and, when `big`, their name
/// along the top), a soft shadow under it and the light catching its top.
fn sleeve(p: &Painter, r: Rect, photo: Option<TextureId>, name: &str, big: bool) {
    ui::glow(
        p,
        r.translate(vec2(0., r.height() * 0.03)),
        2.,
        (r.width() * 0.14).min(36.),
        Color32::from_black_alpha(190),
    );
    match photo {
        Some(t) => {
            p.image(
                t,
                r,
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        None => {
            p.rect_filled(r, 0, Color32::from_rgb(13, 13, 15));
            let lines = p.with_clip_rect(r.intersect(p.clip_rect()));
            let step = (r.width() / 30.).max(3.5);
            let mut x = r.left() - r.height();
            while x < r.right() {
                lines.line_segment(
                    [pos2(x, r.bottom()), pos2(x + r.height(), r.top())],
                    (0.7, white(0.024)),
                );
                x += step;
            }
            let letter = initial(name);
            if big {
                let m = r.width() * 0.09;
                let title = caps(p, name, "HUD", 10.5, 0.24);
                let fits = title.size().x <= r.width() - 2. * m;
                if fits {
                    lines.galley(r.left_top() + vec2(m, m), title, pal().muted);
                }
                lines.text(
                    pos2(r.left() + m - r.width() * 0.02, r.bottom() - m * 0.4),
                    Align2::LEFT_BOTTOM,
                    letter,
                    font("Strong", r.width() * 0.56),
                    white(0.62),
                );
            } else {
                lines.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    letter,
                    font("Strong", r.width() * 0.5),
                    white(0.62),
                );
            }
        }
    }
    ui::gradient(
        p,
        Rect::from_min_max(r.min, pos2(r.right(), r.top() + r.height() * 0.42)),
        white(0.045),
        Color32::TRANSPARENT,
        false,
    );
    p.rect_stroke(
        r,
        0,
        (1., Color32::from_black_alpha(170)),
        StrokeKind::Inside,
    );
    p.rect_stroke(r.shrink(1.), 0, (1., white(0.05)), StrokeKind::Inside);
}

/// A record half out of its sleeve: the record at `c` with radius `rr`, the sleeve `s` over it, and the sleeve's
/// shadow falling on the record by its open edge.
#[allow(clippy::too_many_arguments)]
fn sleeve_and_record(
    ctx: &Context,
    p: &Painter,
    s: Rect,
    c: Pos2,
    rr: f32,
    weights: &[f64],
    lit: Option<usize>,
    photo: Option<TextureId>,
    name: &str,
    big: bool,
) {
    record::paint_tracks(p, c, rr, weights, lit, label_texture(ctx));
    let mouth = Rect::from_min_max(
        pos2(s.right(), c.y - rr),
        pos2(s.right() + (rr * 0.22).clamp(4., 20.), c.y + rr),
    );
    ui::gradient(
        p,
        mouth,
        Color32::from_black_alpha(150),
        Color32::TRANSPARENT,
        true,
    );
    sleeve(p, s, photo, name, big);
}

/// A small sleeve and record for a row in People: `r` is the sleeve; the record peeks out about half its width.
pub fn mark(ui: &Ui, r: Rect, photo: Option<TextureId>, name: &str) {
    let rr = r.width() * 0.46;
    let c = pos2(r.right() + rr * 0.14, r.center().y);
    sleeve_and_record(
        ui.ctx(),
        ui.painter(),
        r,
        c,
        rr,
        &[],
        None,
        photo,
        name,
        false,
    );
}

/// The band of the record lit while its song's row is under the pointer.
fn lit_id() -> Id {
    Id::unique("profile record lit band")
}

/// The words under the record: what its bands are.
fn side_caption(tracks: &[Track<'_>]) -> String {
    let n = tracks.len();
    let songs = if n == 1 { "song" } else { "songs" };
    if n == 0 {
        "Side A · nothing pressed yet".into()
    } else if tracks.iter().all(|t| t.minutes.is_some()) {
        format!("Side A · {n} {songs} · bands as wide as their listening")
    } else {
        format!("Side A · top {n} {songs}, most played at the edge")
    }
}

/// Painted words, given to screen readers as text: what `r`'s drawing says.
fn speak(resp: &egui::Response, text: &str) {
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
}

/// A listening time in words: a duration, or "endless".
fn spoken(minutes: u64) -> String {
    if minutes == ENDLESS {
        "endless".into()
    } else {
        duration(minutes)
    }
}

/// Where a profile stands, and whether that is lit (other listeners can see it).
fn standing_label(standing: &Standing) -> (&'static str, bool) {
    match standing {
        Standing::Public => ("Public profile", true),
        Standing::Private => ("Private profile", false),
        Standing::Local => ("Local profile", false),
        Standing::Demo => ("Demo listener", true),
        Standing::Preview => ("Visitor preview", true),
    }
}

/// The diamond and words that say where a profile stands: lit when other listeners can see it.
fn standing(p: &Painter, at: Pos2, who: &Identity<'_>, width: f32, tint: Tint) {
    let (label, lit) = standing_label(&who.standing);
    let d = 3.6;
    let c = at + vec2(d, 0.);
    let diamond = vec![
        c - vec2(0., d),
        c + vec2(d, 0.),
        c + vec2(0., d),
        c - vec2(d, 0.),
    ];
    if lit {
        ui::glow(
            p,
            Rect::from_center_size(c, egui::Vec2::splat(7.)),
            3.,
            9.,
            tint.ink(0.9),
        );
        p.add(Shape::convex_polygon(
            diamond,
            tint.ink(1.),
            egui::Stroke::NONE,
        ));
    } else {
        p.add(Shape::closed_line(diamond, (1., pal().muted)));
    }
    let name = caps(p, label, "HUD", 10.5, 0.2);
    let x = at.x + 2. * d + 10.;
    let ink = if lit { tint.ink(1.) } else { pal().muted };
    let w = name.size().x;
    p.galley(pos2(x, at.y - name.size().y / 2.), name, ink);
    if !who.note.is_empty() {
        ui::spaced(
            p,
            Rect::from_min_max(pos2(x + w + 4., at.y - 8.), pos2(at.x + width, at.y + 8.)),
            &format!("· {}", who.note.to_uppercase()),
            "Mono",
            10.5,
            0.6,
            pal().faint,
            Align2::LEFT_CENTER,
        );
    }
}

/// The name's size: `big`, or smaller (down to `small`) so it fits `width` on one line.
fn fitted(p: &Painter, text: &str, width: f32, big: f32, small: f32) -> f32 {
    let w = p
        .layout_no_wrap(text.into(), font("Strong", big), Color32::WHITE)
        .size()
        .x;
    if w <= width {
        big
    } else {
        (big * width / w).max(small)
    }
}

/// The top of a profile: the sleeve and record, the listener's standing, name and listening time, and `actions`
/// (buttons) under them.
pub fn hero<R>(
    ui: &mut Ui,
    who: &Identity<'_>,
    tint: Tint,
    actions: impl FnOnce(&mut Ui) -> R,
) -> R {
    let w = ui.available_width();
    // Side by side only while the buttons under the name fit beside the record (their width as last drawn).
    let actions_id = Id::unique((
        "profile hero actions",
        who.name,
        std::mem::discriminant(&who.standing),
    ));
    let needed: f32 = ui.data(|d| d.get_temp(actions_id)).unwrap_or(0.);
    let wide = w >= 780. && w - (236. * (1. + 0.46 * 1.42) + 52.) >= needed;
    let s = if wide { 236. } else { 184. };
    let rr = s * 0.46;
    let reach = s + rr * 1.42;
    let caption_h = 34.;
    let block = if who.total.is_some() { 184. } else { 132. };
    let h = if wide {
        s + caption_h
    } else {
        s + caption_h + 10. + block
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    {
        let (where_, _) = standing_label(&who.standing);
        let mut said = format!("{}. {where_}", who.name);
        if !who.note.is_empty() {
            said += &format!(", {}", who.note);
        }
        if let Some(total) = who.total {
            said += &format!(". Listened {} on String", spoken(total));
        }
        speak(&resp, &said);
    }
    let p = ui
        .painter()
        .with_clip_rect(rect.expand2(vec2(30., 40.)).intersect(ui.clip_rect()));
    let ctx = ui.ctx().clone();

    let t = ((who.age - 0.12) / 0.9).clamp(0., 1.) as f32;
    if t < 1. {
        ctx.request_repaint();
    }
    let out = 1. - (1. - t).powi(3);
    let s_rect = Rect::from_min_size(rect.left_top() + vec2(0., 6.), vec2(s, s));
    let c = pos2(
        s_rect.center().x + out * (s * 0.5 + rr * 0.42),
        s_rect.center().y,
    );
    let weights: Vec<f64> = who
        .tracks
        .iter()
        .map(|t| t.minutes.map_or(1., |m| m as f64))
        .collect();
    let lit = ctx
        .data(|d| d.get_temp::<Option<usize>>(lit_id()))
        .flatten();
    sleeve_and_record(
        &ctx, &p, s_rect, c, rr, &weights, lit, who.photo, who.name, true,
    );
    ui::spaced(
        &p,
        Rect::from_min_size(pos2(s_rect.left(), s_rect.bottom() + 12.), vec2(reach, 16.)),
        &side_caption(who.tracks).to_uppercase(),
        "Mono",
        10.,
        0.7,
        pal().faint,
        Align2::LEFT_CENTER,
    );

    let (x, top, width) = if wide {
        let x = rect.left() + reach + 52.;
        (x, s_rect.center().y - block / 2., rect.right() - x)
    } else {
        (rect.left(), s_rect.bottom() + caption_h + 10., w)
    };
    standing(&p, pos2(x, top + 7.), who, width, tint);
    let size = fitted(&p, who.name, width, if wide { 50. } else { 38. }, 24.);
    ui::glowing(
        &p,
        Rect::from_min_size(pos2(x, top + 20.), vec2(width, 64.)),
        who.name,
        "Strong",
        size,
        0.,
        pal().text,
        Align2::LEFT_CENTER,
        (24., 0.35, tint),
    );
    let mut y = top + 96.;
    if let Some(total) = who.total {
        let fw = if total == ENDLESS {
            endless_loop(
                &p,
                Rect::from_min_size(pos2(x, y + 22. - 13.), vec2(74., 26.)),
                tint,
            );
            74.
        } else {
            let figure = p.layout_no_wrap(duration(total), font("Strong", 30.), pal().text);
            let fw = figure.size().x;
            let fy = y + 22. - figure.size().y / 2.;
            p.galley(pos2(x, fy), figure, pal().text);
            fw
        };
        let label = caps(&p, "listened on String", "HUD", 10., 0.2);
        let ly = y + 26. - label.size().y / 2.;
        p.galley(pos2(x + fw + 14., ly), label, pal().faint);
        y += 52.;
    }
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(pos2(x, y), vec2(width, 36.)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 8.;
    let out = actions(&mut child);
    let used = child.min_rect().width().max(0.);
    if (used - needed).abs() > 0.5 {
        ctx.data_mut(|d| d.insert_temp(actions_id, used));
        ctx.request_repaint();
    }
    out
}

/// A button that stays lit while what it opens is open.
pub fn toggle(ui: &mut Ui, text: &str, icon: &str, on: bool, tint: Tint) -> egui::Response {
    let label = caps(ui.painter(), text, "HUD", 11.5, 0.14);
    let w = 17. * 2. + 15. + 9. + label.size().x - 11.5 * 0.14;
    let (r, resp) = ui.allocate_exact_size(vec2(w, 36.), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, text));
    let hot = resp.hovered() || resp.has_focus();
    let p = ui.painter();
    let (fill, edge, ink) = match (on, hot) {
        (true, _) => (tint.ink(0.12), tint.ink(0.55), tint.ink(1.)),
        (false, true) => (tint.ink(0.08), tint.ink(0.6), pal().text),
        (false, false) => (white(0.03), pal().hair3, pal().secondary),
    };
    p.rect_filled(r, 0, fill);
    p.rect_stroke(r, 0, (1., edge), StrokeKind::Inside);
    glyph::draw(
        p,
        Rect::from_center_size(pos2(r.left() + 17. + 7.5, r.center().y), vec2(15., 15.)),
        icon,
        ink,
    );
    let at = pos2(r.left() + 17. + 24., r.center().y - label.size().y / 2.);
    if on {
        ui::glow(
            p,
            Rect::from_min_size(at, label.size()).expand2(vec2(3., 0.)),
            3.,
            8.,
            tint.ink(0.2),
        );
    }
    p.galley(at, label, ink);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The bars' white: the tint a little dimmed, so the glow around it reads.
fn bar_ink(t: Tint) -> Color32 {
    let [r, g, b] = t.rgb().map(|v| (v as f32 * 0.82) as u8);
    Color32::from_rgb(r, g, b)
}

/// A listening-time bar with the feathered glow String's charts have.
fn bar(p: &Painter, r: Rect, minutes: u64, max: u64, tint: Tint) {
    p.rect_filled(r, 2, pal().raised);
    if max > 0 && minutes > 0 {
        let ink = r.with_max_x(r.left() + (r.width() * minutes as f32 / max as f32).min(r.width()));
        ui::glow(p, ink, 2., 20., tint.ink(0.10));
        ui::glow(p, ink, 2., 10., tint.ink(0.28));
        p.rect_filled(ink, 2, bar_ink(tint));
    }
}

/// The songs on the record as a tracklist, A1 first; with times, each with its bar, else (with room) in two columns
/// like the back of a sleeve. Pointing at a row lights its band on the record when `link`.
pub fn tracklist(ui: &mut Ui, tracks: &[Track<'_>], tint: Tint, link: bool) {
    let by_time = !tracks.is_empty() && tracks.iter().all(|t| t.minutes.is_some());
    let max = tracks.iter().filter_map(|t| t.minutes).max().unwrap_or(0);
    panel::panel_h(
        ui,
        "Side A · most-played songs",
        if by_time {
            "listening time"
        } else {
            "most played first"
        },
        tint,
    );
    if tracks.is_empty() {
        panel::note(ui, "No songs yet.");
        return;
    }
    const ROW: f32 = 54.;
    let w = ui.available_width();
    let columns = if !by_time && w >= 700. && tracks.len() > 2 {
        2
    } else {
        1
    };
    let per = tracks.len().div_ceil(columns);
    let gap = 32.;
    let cw = (w - gap * (columns - 1) as f32) / columns as f32;
    let (area, _) = ui.allocate_exact_size(vec2(w, per as f32 * ROW), Sense::hover());
    let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    let mut hovered = None;
    for (i, track) in tracks.iter().enumerate() {
        let (col, row) = (i / per, i % per);
        let r = Rect::from_min_size(
            pos2(
                area.left() + col as f32 * (cw + gap),
                area.top() + row as f32 * ROW,
            ),
            vec2(cw, ROW),
        );
        let row_id = ui.scope_id().with(("profile track", i));
        let mut said = format!("A{}: {}, {}", i + 1, track.title, track.detail);
        if let Some(m) = track.minutes {
            said += &format!(", {}", spoken(m));
        }
        speak(&ui.interact(r, row_id, Sense::hover()), &said);
        let hot = ui.rect_contains_pointer(r);
        if hot {
            hovered = Some(i);
            p.rect_filled(r, 0, white(0.03));
        }
        track_row(&p, r, i, track, max, hot, tint);
        let last = row + 1 == per || i + 1 == tracks.len();
        if !last {
            p.hline(r.x_range(), r.bottom() - 0.5, (1., pal().hair));
        }
    }
    if link {
        let ctx = ui.ctx();
        let before = ctx
            .data(|d| d.get_temp::<Option<usize>>(lit_id()))
            .flatten();
        if before != hovered {
            ctx.data_mut(|d| d.insert_temp(lit_id(), hovered));
            ctx.request_repaint();
        }
    }
}

/// One song of the tracklist in `r`: its place on the side, title, artist, and its time and bar when known.
fn track_row(p: &Painter, r: Rect, i: usize, track: &Track<'_>, max: u64, hot: bool, tint: Tint) {
    p.text(
        pos2(r.left() + 8., r.center().y),
        Align2::LEFT_CENTER,
        format!("A{}", i + 1),
        font("Mono", 12.),
        if hot { tint.ink(1.) } else { pal().faint },
    );
    let x = r.left() + 46.;
    let end = match track.minutes {
        Some(m) => {
            p.text(
                pos2(r.right() - 8., r.center().y),
                Align2::RIGHT_CENTER,
                duration(m),
                font("Mono", 12.),
                pal().secondary,
            )
            .left()
                - 18.
        }
        None => r.right() - 8.,
    };
    let wide = r.width() >= 620. && track.minutes.is_some();
    let label_w = if wide { (end - x) * 0.46 } else { end - x };
    ui::label(
        p,
        Rect::from_min_size(pos2(x, r.top() + 8.), vec2(label_w, 21.)),
        track.title,
        "Strong",
        14.,
        pal().text,
    );
    ui::label(
        p,
        Rect::from_min_size(pos2(x, r.top() + 29.), vec2(label_w, 15.)),
        track.detail,
        "Mono",
        10.5,
        pal().faint,
    );
    if let Some(m) = track.minutes {
        let b = if wide {
            Rect::from_min_max(
                pos2(x + label_w + 18., r.center().y - 3.5),
                pos2(end, r.center().y + 3.5),
            )
        } else {
            Rect::from_min_max(pos2(x, r.bottom() - 8.), pos2(end, r.bottom() - 4.))
        };
        bar(p, b, m, max, tint);
    }
}

/// Forget the lit band (a profile without a linked tracklist is showing).
pub fn unlight(ctx: &Context) {
    ctx.data_mut(|d| d.remove::<Option<usize>>(lit_id()));
}

/// Panels side by side when there is room (each as tall as the tallest), else one under another.
fn panels(ui: &mut Ui, salt: &str, parts: Vec<Box<dyn FnOnce(&mut Ui) + '_>>) {
    if parts.is_empty() {
        return;
    }
    let gap = 18.;
    let w = ui.available_width();
    let cols = if w >= 700. { parts.len() } else { 1 };
    if cols == 1 {
        for draw in parts {
            panel::panel(ui, 0., draw);
            ui.add_space(gap);
        }
        return;
    }
    let cw = ((w - gap * (cols - 1) as f32) / cols as f32).floor();
    let id = ui.scope_id().with(("profile panels", salt, cols));
    let even: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.);
    let mut tallest = 0.0_f32;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for draw in parts {
            ui.allocate_ui_with_layout(vec2(cw, 0.), Layout::top_down(Align::Min), |ui| {
                ui.set_width(cw);
                let (_, natural) = panel::panel(ui, even, draw);
                tallest = tallest.max(natural);
            });
        }
    });
    if tallest != even {
        ui.data_mut(|d| d.insert_temp(id, tallest));
        ui.ctx().request_repaint();
    }
    ui.add_space(gap);
}

/// What a listener shares, in String's panels: the tracklist of their record, their listening time and library, then
/// their favourite artists and albums. Only what they share is drawn. `show_total` adds the total to the listening
/// time (the hero shows it otherwise). `own` is your own profile as you see it, so its words say "your".
pub fn statistics(
    ui: &mut Ui,
    summary: &Value,
    tracks: &[Track<'_>],
    tint: Tint,
    link: bool,
    show_total: bool,
    own: bool,
) {
    // The sharing preview and what's shared now are drawn on one page with different fields: each keeps its own
    // panel heights, or the two would overwrite each other's and redraw every frame.
    ui.push_id(("profile statistics", link, show_total, own), |ui| {
        statistics_in(ui, summary, tracks, tint, link, show_total, own)
    });
}

fn statistics_in(
    ui: &mut Ui,
    summary: &Value,
    tracks: &[Track<'_>],
    tint: Tint,
    link: bool,
    show_total: bool,
    own: bool,
) {
    let periods = summary["periods"]
        .as_array()
        .filter(|values| values.len() == 3);
    let library = summary["library"]
        .as_array()
        .filter(|values| values.len() == 3);
    let total = summary["total"].as_u64().filter(|_| show_total);
    if summary.get("total").is_none()
        && ["periods", "songs", "artists", "albums", "library"]
            .iter()
            .all(|field| summary.get(field).is_none())
    {
        panel::empty_note(ui, "No listening statistics shared");
        ui.add_space(18.);
        return;
    }
    if summary.get("songs").is_some() {
        panels(
            ui,
            "songs",
            vec![Box::new(|ui| tracklist(ui, tracks, tint, link))],
        );
    }
    let mut row: Vec<Box<dyn FnOnce(&mut Ui) + '_>> = Vec::new();
    if periods.is_some() || total.is_some() {
        row.push(Box::new(move |ui| listening_time(ui, periods, total, tint)));
    }
    if let Some(library) = library {
        row.push(Box::new(move |ui| library_counts(ui, library, tint, own)));
    }
    panels(ui, "time", row);
    let mut row: Vec<Box<dyn FnOnce(&mut Ui) + '_>> = Vec::new();
    for (field, title) in [
        ("artists", "Favorite artists"),
        ("albums", "Favorite albums"),
    ] {
        if let Some(rows) = summary[field].as_array() {
            row.push(Box::new(move |ui| ranked(ui, title, rows, tint)));
        }
    }
    panels(ui, "favorites", row);
}

fn listening_time(ui: &mut Ui, periods: Option<&Vec<Value>>, total: Option<u64>, tint: Tint) {
    panel::panel_h(ui, "Listening time", "on String", tint);
    if let Some(total) = total {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::hover());
        speak(&resp, &format!("{} in all", spoken(total)));
        let p = ui.painter();
        let fw = if total == ENDLESS {
            endless_loop(
                p,
                Rect::from_min_size(pos2(r.left() + 8., r.center().y - 12.), vec2(66., 24.)),
                tint,
            );
            66.
        } else {
            let figure = p.layout_no_wrap(duration(total), font("Strong", 28.), pal().text);
            let fw = figure.size().x;
            p.galley(
                pos2(r.left() + 8., r.center().y - figure.size().y / 2.),
                figure,
                pal().text,
            );
            fw
        };
        let label = caps(p, "in all", "HUD", 10., 0.2);
        p.galley(
            pos2(r.left() + 22. + fw, r.center().y + 3. - label.size().y / 2.),
            label,
            pal().faint,
        );
        ui.add_space(8.);
    }
    let Some(periods) = periods else {
        return;
    };
    let max = periods.iter().filter_map(Value::as_u64).max().unwrap_or(0);
    // Every bar ends where the widest figure begins, so the bars' lengths compare only their times.
    const ENDLESS_W: f32 = 34.;
    let figure_w = periods
        .iter()
        .filter_map(Value::as_u64)
        .map(|m| {
            if m == ENDLESS {
                ENDLESS_W
            } else {
                ui.painter()
                    .layout_no_wrap(duration(m), font("Mono", 12.), pal().secondary)
                    .size()
                    .x
            }
        })
        .fold(0., f32::max);
    for (label, minutes) in ["This week", "This month", "This year"]
        .into_iter()
        .zip(periods)
    {
        let Some(minutes) = minutes.as_u64() else {
            continue;
        };
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.), Sense::hover());
        speak(&resp, &format!("{label}: {}", spoken(minutes)));
        let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        p.text(
            pos2(r.left() + 8., r.center().y),
            Align2::LEFT_CENTER,
            label,
            font("UI", 13.5),
            pal().secondary,
        );
        if minutes == ENDLESS {
            let figure = Rect::from_min_max(
                pos2(r.right() - 8. - ENDLESS_W, r.center().y - 7.),
                pos2(r.right() - 8., r.center().y + 7.),
            );
            endless_loop(&p, figure, tint);
        } else {
            p.text(
                pos2(r.right() - 8., r.center().y),
                Align2::RIGHT_CENTER,
                duration(minutes),
                font("Mono", 12.),
                pal().secondary,
            );
        }
        let end = r.right() - 8. - figure_w - 16.;
        let start = r.left() + 112.;
        if end > start + 20. {
            bar(
                &p,
                Rect::from_min_max(
                    pos2(start, r.center().y - 3.5),
                    pos2(end, r.center().y + 3.5),
                ),
                minutes,
                max,
                tint,
            );
        }
    }
}

fn library_counts(ui: &mut Ui, library: &[Value], tint: Tint, own: bool) {
    let whose = if own { "on your PC" } else { "on their PC" };
    panel::panel_h(ui, "Library", whose, tint);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 70.), Sense::hover());
    let counts: Vec<String> = ["songs", "albums", "artists"]
        .into_iter()
        .zip(library)
        .filter_map(|(label, n)| Some(format!("{} {label}", n.as_u64()?)))
        .collect();
    speak(&resp, &format!("Library {whose}: {}", counts.join(", ")));
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let cw = r.width() / 3.;
    for (i, (label, count)) in ["songs", "albums", "artists"]
        .into_iter()
        .zip(library)
        .enumerate()
    {
        let Some(count) = count.as_u64() else {
            continue;
        };
        let x = r.left() + cw * i as f32 + if i == 0 { 8. } else { 20. };
        if i > 0 {
            p.vline(
                r.left() + cw * i as f32,
                r.y_range().shrink(10.),
                (1., pal().hair),
            );
        }
        // A count too wide for its third is set smaller, never over its neighbour.
        let room = (r.left() + cw * (i + 1) as f32 - 8. - x).max(1.);
        let text = crate::screens::settings::num(count);
        let natural = p
            .layout_no_wrap(text.clone(), font("Strong", 26.), pal().text)
            .size()
            .x;
        let size = if natural <= room {
            26.
        } else {
            (26. * room / natural).max(11.)
        };
        p.with_clip_rect(
            Rect::from_x_y_ranges(
                r.left() + cw * i as f32..=r.left() + cw * (i + 1) as f32,
                r.y_range(),
            )
            .intersect(p.clip_rect()),
        )
        .text(
            pos2(x, r.top() + 24.),
            Align2::LEFT_CENTER,
            text,
            font("Strong", size),
            pal().text,
        );
        let name = caps(&p, label, "HUD", 10., 0.2);
        p.galley(pos2(x, r.top() + 46.), name, pal().faint);
    }
}

fn ranked(ui: &mut Ui, title: &str, rows: &[Value], tint: Tint) {
    panel::panel_h(ui, title, "most played first", tint);
    if rows.is_empty() {
        panel::note(ui, "No entries yet.");
    }
    let named: Vec<_> = rows
        .iter()
        .filter_map(|row| Some((row[0].as_str()?, row[1].as_str())))
        .collect();
    for (i, (name, detail)) in named.iter().enumerate() {
        let h = if detail.is_some() { 48. } else { 38. };
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        speak(
            &resp,
            &match detail {
                Some(detail) => format!("{}. {name}, {detail}", i + 1),
                None => format!("{}. {name}", i + 1),
            },
        );
        let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        p.text(
            pos2(r.left() + 8., r.center().y),
            Align2::LEFT_CENTER,
            format!("{:02}", i + 1),
            font("Mono", 12.),
            pal().faint,
        );
        let x = r.left() + 46.;
        let w = r.right() - 8. - x;
        match detail {
            Some(detail) => {
                ui::label(
                    &p,
                    Rect::from_min_size(pos2(x, r.top() + 6.), vec2(w, 21.)),
                    name,
                    "Strong",
                    13.5,
                    pal().text,
                );
                ui::label(
                    &p,
                    Rect::from_min_size(pos2(x, r.top() + 26.), vec2(w, 15.)),
                    detail,
                    "Mono",
                    10.5,
                    pal().faint,
                );
            }
            None => {
                ui::label(
                    &p,
                    Rect::from_min_size(pos2(x, r.center().y - 10.5), vec2(w, 21.)),
                    name,
                    "Strong",
                    13.5,
                    pal().text,
                );
            }
        }
        if i + 1 < named.len() {
            p.hline(r.x_range(), r.bottom() - 0.5, (1., pal().hair));
        }
    }
}
