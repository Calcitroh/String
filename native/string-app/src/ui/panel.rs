//! The HUD kit for pages made of panels: headers, rows, switches, segments, buttons, fields and dialogs.
use super::{glow, glyph, gradient, text_glow};
use crate::theme::*;
use egui::{
    Align, Color32, Context, CornerRadius, Frame, Id, Key, Label, Layout, Margin, Rect, Response,
    RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo, pos2, text::LayoutJob, vec2,
};
use std::sync::Arc;

#[path = "settings_select.rs"]
pub mod select;

pub const INK: Color32 = Color32::from_rgb(5, 5, 6);
pub fn white(opacity: f32) -> Color32 {
    Color32::from_white_alpha((opacity * 255.) as u8)
}
pub fn black(opacity: f32) -> Color32 {
    Color32::from_black_alpha((opacity * 255.) as u8)
}
/// One line in the given face, with letter spacing in ems. Its colour comes from the paint call.
pub fn line(ui: &Ui, text: &str, face: &str, size: f32, spacing: f32) -> Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.into(), font(face, size), Color32::PLACEHOLDER);
    job.sections[0].format.extra_letter_spacing = size * spacing;
    ui.painter().layout_job(job)
}
/// `line`, going on to more lines `height` apart where it runs out of `room`.
fn wrapped(
    ui: &Ui,
    text: &str,
    face: &str,
    size: f32,
    spacing: f32,
    room: f32,
    height: f32,
) -> Arc<egui::Galley> {
    let mut job = LayoutJob::simple(text.into(), font(face, size), Color32::PLACEHOLDER, room);
    job.sections[0].format.extra_letter_spacing = size * spacing;
    job.sections[0].format.line_height = Some(height);
    ui.painter().layout_job(job)
}
fn caps(ui: &Ui, text: &str, size: f32, spacing: f32) -> Arc<egui::Galley> {
    line(ui, &text.to_uppercase(), "HUD", size, spacing)
}
/// Body text of a row or a paragraph.
pub fn body(text: &str) -> RichText {
    RichText::new(text)
        .font(font("UI", 14.))
        .color(pal().secondary)
}
pub fn page_title(ui: &mut Ui, title: &str, sub: &str, actions: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(30.);
        let t = line(ui, &title.to_uppercase(), "HUD", 22., 0.3);
        let s = line(ui, &sub.to_uppercase(), "Mono", 11., 0.08);
        let (r, _) =
            ui.allocate_exact_size(vec2(t.size().x + 10. + s.size().x, 26.), Sense::hover());
        // capitals sit high in their line: this puts them level with the buttons, where `library::heading` has them
        let r = r.translate(vec2(0., 3.));
        let p = ui.painter();
        p.galley(
            pos2(r.left(), r.center().y - t.size().y * 0.5),
            t.clone(),
            pal().text,
        );
        p.galley(
            pos2(r.left() + t.size().x + 10., r.bottom() - s.size().y - 4.),
            s,
            pal().faint,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), actions);
    });
    ui.add_space(16.);
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Primary,
    Ghost,
    Danger,
}
/// The main button's plate: dark, two corners cut `cut` deep, with a lit edge that brightens with `light` (0 to 1, the
/// pointer over it). It leads by its edge, so no solid block glares out of a dark page. Returns the ink for its words.
pub fn main_plate(p: &egui::Painter, r: Rect, cut: f32, tint: Tint, light: f32, fade: f32) -> Color32 {
    // the line runs along the middle of its pixels, inside the plate
    let r = r.shrink(0.5);
    p.add(Shape::convex_polygon(
        vec![
            pos2(r.left() + cut, r.top()),
            r.right_top(),
            pos2(r.right(), r.bottom() - cut),
            pos2(r.right() - cut, r.bottom()),
            r.left_bottom(),
            pos2(r.left(), r.top() + cut),
        ],
        tint.ink(0.07 + 0.1 * light).gamma_multiply(fade),
        Stroke::new(1., tint.ink(0.7 + 0.3 * light).gamma_multiply(fade)),
    ));
    pal().text.lerp_to_gamma(Color32::WHITE, light).gamma_multiply(fade)
}
/// A HUD button: `Btn::new("Rescan", tint).icon("reload").sm().show(ui)`.
pub struct Btn<'a> {
    text: &'a str,
    icon: Option<&'a str>,
    kind: Kind,
    small: bool,
    enabled: bool,
    hint: &'a str,
    tint: Tint,
}
impl<'a> Btn<'a> {
    pub fn new(text: &'a str, tint: Tint) -> Self {
        Self {
            text,
            icon: None,
            kind: Kind::Plain,
            small: false,
            enabled: true,
            hint: "",
            tint,
        }
    }
    pub fn icon(mut self, name: &'a str) -> Self {
        self.icon = Some(name);
        self
    }
    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }
    pub fn sm(mut self) -> Self {
        self.small = true;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }
    pub fn show(self, ui: &mut Ui) -> Response {
        let (size, spacing, h, pad, icon) = if self.small {
            (10.5, 0.12, 28., 11., 14.)
        } else {
            (11.5, 0.14, 36., 17., 15.)
        };
        let text = caps(ui, self.text, size, spacing);
        let lead = if self.icon.is_some() { icon + 9. } else { 0. };
        let w = (pad * 2. + lead + text.size().x - size * spacing).min(ui.max_rect().width());
        let sense = if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (r, resp) = ui.allocate_exact_size(vec2(w, h), sense);
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, self.enabled, self.text));
        let hot = self.enabled && (resp.hovered() || resp.has_focus());
        let t = self.tint;
        // A warning swaps black and white. Blending those states would hide the text halfway.
        let light = if self.kind == Kind::Danger {
            f32::from(hot)
        } else {
            super::feedback(&resp, hot)
        };
        let colors = |active| match (self.kind, active) {
            (Kind::Plain, false) => (white(0.03), pal().hair3, pal().secondary),
            (Kind::Plain, true) => (t.ink(0.08), t.ink(0.6), pal().text),
            // drawn by `main_plate`
            (Kind::Primary, _) | (Kind::Ghost, false) => {
                (Color32::TRANSPARENT, Color32::TRANSPARENT, pal().muted)
            }
            (Kind::Ghost, true) => (white(0.04), pal().hair2, pal().text),
            (Kind::Danger, false) => (Color32::TRANSPARENT, white(0.5), pal().text),
            (Kind::Danger, true) => (Color32::WHITE, Color32::WHITE, INK),
        };
        let (base, line, label) = colors(false);
        let (lit, outline, text_ink) = colors(true);
        let fill = base.lerp_to_gamma(lit, light);
        let edge = line.lerp_to_gamma(outline, light);
        let mut ink = label.lerp_to_gamma(text_ink, light);
        let fade = if self.enabled { 1. } else { 0.35 };
        let (fill, edge) = (fill.gamma_multiply(fade), edge.gamma_multiply(fade));
        ink = ink.gamma_multiply(fade);
        let p = ui.painter();
        if self.kind == Kind::Primary {
            ink = main_plate(p, r, if self.small { 5. } else { 8. }, t, light, fade);
        } else {
            p.rect_filled(r, 0, fill);
            if self.kind == Kind::Danger && !hot {
                let stripes = p.with_clip_rect(r.intersect(p.clip_rect()));
                let mut x = r.left() - r.height();
                while x < r.right() {
                    stripes.line_segment(
                        [pos2(x, r.bottom()), pos2(x + r.height(), r.top())],
                        (6., white(0.07 * fade)),
                    );
                    x += 17.;
                }
            }
            p.rect_stroke(r, 0, (1., edge), StrokeKind::Inside);
        }
        if let Some(name) = self.icon {
            glyph::draw(
                p,
                Rect::from_center_size(
                    pos2(r.left() + pad + icon * 0.5, r.center().y),
                    vec2(icon, icon),
                ),
                name,
                ink,
            );
        }
        p.with_clip_rect(r.intersect(ui.clip_rect())).galley(
            pos2(
                r.left() + pad + lead,
                r.center().y + 1.5 - text.size().y * 0.5,
            ),
            text,
            ink,
        );
        let resp = if self.enabled {
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            resp
        };
        if self.hint.is_empty() {
            resp
        } else {
            resp.on_hover_text(self.hint)
        }
    }
}
/// A panel: border, a faint light from the top, and room inside. Returns its height before `min_height` stretched
/// it, so a row of panels can share the tallest one's.
pub fn panel<R>(ui: &mut Ui, min_height: f32, add: impl FnOnce(&mut Ui) -> R) -> (R, f32) {
    Frame::new()
        .fill(tone(Color32::from_rgba_unmultiplied(7, 7, 9, 209)))
        .stroke((1., edge_or(pal().hair2)))
        .inner_margin(Margin::symmetric(22, 20))
        .show(ui, |ui| {
            let glow = ui.painter().add(Shape::Noop);
            ui.set_width(ui.available_width());
            let out = add(ui);
            let natural = ui.min_rect().height() + 42.;
            let inner = ui.min_rect();
            ui.expand_to_include_rect(Rect::from_min_size(
                inner.min,
                vec2(inner.width(), min_height - 42.),
            ));
            let r = ui.min_rect().expand2(vec2(22., 20.));
            let mut mesh = egui::Mesh::default();
            mesh.reserve_vertices(4);
            mesh.reserve_triangles(2);
            let low = r.top() + 120.0_f32.min(r.height());
            for (pt, c) in [
                (r.left_top(), white(0.03)),
                (r.right_top(), white(0.03)),
                (pos2(r.right(), low), Color32::TRANSPARENT),
                (pos2(r.left(), low), Color32::TRANSPARENT),
            ] {
                mesh.colored_vertex(pt, c);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            ui.painter().set(glow, mesh);
            (out, natural)
        })
        .inner
}
/// A panel's header: its name, a hairline, and a note at the right.
pub fn panel_h(ui: &mut Ui, label: &str, note: &str, tint: Tint) {
    let layout = |tracking, note_tracking| {
        let name = caps(ui, label, 10.5, tracking);
        let mut job = LayoutJob::simple_singleline(note.into(), font("Mono", 10.5), pal().faint);
        job.sections[0].format.extra_letter_spacing = note_tracking;
        job.sections[0].format.line_height = Some(10.5);
        // Let the decorative rule disappear before wrapping the note.
        job.wrap.max_width = (ui.available_width() - name.size().x - 8.).max(1.);
        job.halign = Align::Max;
        (name, ui.painter().layout_job(job))
    };
    let (mut name, mut note) = layout(0.2, 0.63);
    if note.rows.len() > 1 {
        // A panel can narrow to 320 px before Settings changes its column count.
        // Keep both font sizes and tighten the tracking if one line then fits.
        let compact = layout(0.08, 0.);
        if compact.1.rows.len() == 1 {
            (name, note) = compact;
        }
    }
    let (r, heading) = ui.allocate_exact_size(
        vec2(ui.available_width(), note.size().y.max(10.5)),
        Sense::hover(),
    );
    // Painted, so screen readers are given the panel's name as its heading.
    heading.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Heading, true, label));
    let p = ui
        .painter()
        .with_clip_rect(r.expand2(vec2(0., 8.)).intersect(ui.clip_rect()));
    // The heading stays level with its neighbours' when its note goes on to a second line.
    let row = (note.size().y / note.rows.len().max(1) as f32).max(10.5);
    let y = r.top() + row * 0.5;
    let from = r.left() + name.size().x + 10.;
    let to = if note.size().x > 0. {
        (r.right() - note.size().x - 10.).max(from)
    } else {
        r.right()
    };
    let at = pos2(r.left(), y - name.size().y * 0.5);
    p.add(text_glow(
        name.mesh_bounds.translate(at.to_vec2()),
        8.,
        0.35,
        tint,
    ));
    p.galley(at, name, tint.ink(1.));
    if to > from {
        gradient(
            &p,
            Rect::from_min_max(pos2(from, y), pos2(to, y + 1.)),
            pal().hair2,
            Color32::TRANSPARENT,
            true,
        );
    }
    p.galley(pos2(r.right(), r.top()), note, pal().faint);
    ui.add_space(16.);
}

#[test]
fn music_folders_note_fits_the_narrowest_settings_column() {
    let ctx = Context::default();
    crate::theme::install(&ctx);
    let note = "read in place, never changed";
    let output = ctx.run_ui(Default::default(), |ui| {
        // A 320 px panel has two 22 px margins and two 1 px borders.
        ui.set_width(274.);
        panel_h(ui, "Music folders", note, Tint::Mono);
    });
    assert!(output.shapes.iter().any(|shape| matches!(
        &shape.shape, Shape::Text(t) if t.galley.text() == note && t.galley.rows.len() == 1
    )));
    output.drop_without_applying_deltas();
}

#[test]
fn long_settings_labels_wrap_inside_a_narrow_panel() {
    let ctx = Context::default();
    crate::theme::install(&ctx);
    let mut place = Rect::NOTHING;
    let output = ctx.run_ui(Default::default(), |ui| {
        // A 320 px panel has two 22 px margins and two 1 px borders.
        ui.set_width(274.);
        lbl(ui, "Discogs personal token (optional, deepest sub-styles)");
        switch(
            ui,
            "Curated genres from MusicBrainz (no key needed)",
            &mut false,
            Tint::Mono,
        );
        place = ui.min_rect();
    });
    assert!(place.width() <= 274., "the panel grew to {}", place.width());
    let texts: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
            _ => None,
        })
        .collect();
    assert_eq!(texts.len(), 2);
    for (text, r) in texts {
        // The switch itself takes the last 44 px of its row.
        let end = if text.starts_with("Curated") { 274. - 44. } else { 274. };
        assert!(r.right() <= place.left() + end, "{text} ends at {}", r.right());
        assert!(place.y_range().contains(r.bottom()), "{text} hangs out below");
    }
    output.drop_without_applying_deltas();
}

#[test]
fn a_panels_heading_stays_level_when_its_note_wraps() {
    let ctx = Context::default();
    crate::theme::install(&ctx);
    let heading = |note: &str| {
        let output = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(274.);
            panel_h(ui, "Genres & Sound", note, Tint::Mono);
        });
        let y = output.shapes.iter().find_map(|shape| match &shape.shape {
            Shape::Text(t) if t.galley.text() == "GENRES & SOUND" => Some(t.pos.y),
            _ => None,
        });
        output.drop_without_applying_deltas();
        y.expect("the heading")
    };
    let long = "Genres on Home and playlist suggestions";
    assert_eq!(heading(long), heading("short"));
}

#[test]
fn short_settings_labels_keep_their_height() {
    let ctx = Context::default();
    crate::theme::install(&ctx);
    let mut heights = [0.; 2];
    ctx.run_ui(Default::default(), |ui| {
        ui.set_width(274.);
        let top = ui.cursor().top();
        switch(ui, "Autoplay when a list ends", &mut false, Tint::Mono);
        let middle = ui.cursor().top();
        lbl(ui, "Application ID");
        heights = [middle - top, ui.cursor().top() - middle].map(|h| h - ui.spacing().item_spacing.y);
    })
    .drop_without_applying_deltas();
    assert_eq!(heights, [38., 12.]);
}

#[test]
fn the_main_button_is_dark_with_a_lit_edge() {
    let ctx = Context::default();
    crate::theme::install(&ctx);
    let output = ctx.run_ui(Default::default(), |ui| {
        Btn::new("Add folder", Tint::Mono).kind(Kind::Primary).show(ui);
    });
    let button = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Path(p) if p.closed => Some(p),
            _ => None,
        })
        .expect("the button's cut-corner shape");
    assert!(button.fill.r() < 48, "a dark fill, not {:?}", button.fill);
    let egui::epaint::ColorMode::Solid(edge) = button.stroke.color else {
        panic!("a plain edge");
    };
    assert!(button.stroke.width > 0. && edge.r() > 128, "a lit edge, not {edge:?}");
    output.drop_without_applying_deltas();
}

/// A settings row: its name at the left, the control at the right.
pub fn row<R>(ui: &mut Ui, label: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .inner_margin(Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 20.),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.;
                    let out = control(ui);
                    ui.add_space(6.);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(label)
                                    .font(font("UI", 13.5))
                                    .line_height(Some(20.))
                                    .color(pal().text),
                            )
                            .selectable(false)
                            .wrap(),
                        );
                    });
                    out
                },
            )
            .inner
        })
        .inner
}
/// A settings row whose control is too wide to share a line with its name.
pub fn segment_row<'a>(
    ui: &mut Ui,
    label: &str,
    options: &[(&'a str, &str)],
    current: &str,
    tint: Tint,
) -> Option<&'a str> {
    let width = options
        .iter()
        .map(|(_, name)| caps(ui, name, 10.5, 0.12).size().x + 20.)
        .sum::<f32>()
        + 6.;
    let label_width = line(ui, label, "UI", 13.5, 0.).size().x.min(120.);
    if ui.available_width() >= width + label_width + 36. {
        return row(ui, label, |ui| seg(ui, options, current, tint));
    }
    Frame::new()
        .inner_margin(Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.label(
                RichText::new(label)
                    .font(font("UI", 13.5))
                    .color(pal().text),
            );
            ui.add_space(8.);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 30.),
                Layout::right_to_left(Align::Center),
                |ui| seg(ui, options, current, tint),
            )
            .inner
        })
        .inner
}
/// A row with a switch. True when the person flipped it.
pub fn switch(ui: &mut Ui, label: &str, on: &mut bool, tint: Tint) -> bool {
    let w = ui.available_width();
    // A long name goes on to a second line rather than under the switch.
    let room = (w - 10. - 44. - 12.).max(60.);
    let mut name = line(ui, label, "UI", 13.5, 0.);
    let mut height = 38.;
    if name.size().x > room {
        name = wrapped(ui, label, "UI", 13.5, 0., room, 20.);
        height = name.size().y + 18.;
    }
    let (r, mut resp) = ui.allocate_exact_size(vec2(w, height), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let state = *on;
    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, state, label));
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let light = super::feedback(&resp, resp.hovered() || resp.has_focus());
    if light > 0. {
        p.rect_filled(r, 0, white(0.04 * light));
    }
    p.galley(
        pos2(r.left() + 10., r.center().y - name.size().y * 0.5),
        name,
        pal().secondary,
    );
    let b = Rect::from_min_size(pos2(r.right() - 44., r.center().y - 8.), vec2(34., 16.));
    let k = if super::library_motion::Motion::current(ui.ctx()).enabled() {
        ui.ctx().animate_bool_with_time(resp.id, state, 0.2)
    } else {
        f32::from(state)
    };
    p.rect(
        b,
        0,
        black(0.4).lerp_to_gamma(tint.ink(0.14), k),
        (1., pal().hair3.lerp_to_gamma(tint.ink(0.7), k)),
        StrokeKind::Inside,
    );
    let knob = Rect::from_min_size(pos2(b.left() + 3. + 18. * k, b.top() + 3.), vec2(10., 10.));
    if k > 0. {
        glow(&p, knob, 0., 8., tint.ink(0.9 * k));
    }
    p.rect_filled(knob, 0, pal().muted.lerp_to_gamma(tint.ink(1.), k));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}
/// A segmented choice. Returns the key the person picked.
pub fn seg<'a>(
    ui: &mut Ui,
    options: &[(&'a str, &str)],
    current: &str,
    tint: Tint,
) -> Option<&'a str> {
    let texts: Vec<_> = options
        .iter()
        .map(|(_, name)| caps(ui, name, 10.5, 0.12))
        .collect();
    let w: f32 = texts.iter().map(|g| g.size().x + 20.).sum::<f32>() + 6.;
    let (r, group) = ui.allocate_exact_size(vec2(w, 30.), Sense::hover());
    ui.painter()
        .rect(r, 0, black(0.35), (1., pal().hair2), StrokeKind::Inside);
    let mut picked = None;
    if let Some(i) = options.iter().position(|(key, _)| *key == current) {
        let left = texts[..i].iter().map(|g| g.size().x + 20.).sum::<f32>();
        let target = vec2(left, texts[i].size().x + 20.);
        let marker =
            super::library_motion::Motion::current(ui.ctx()).marker(ui.ctx(), group.id, target);
        let cell = Rect::from_min_size(r.min + vec2(marker.x + 3., 3.), vec2(marker.y, 24.));
        ui.painter().rect(
            cell,
            0,
            tint.ink(0.14),
            (1., tint.ink(0.35)),
            StrokeKind::Inside,
        );
    }
    let mut x = r.left() + 3.;
    for ((key, name), text) in options.iter().zip(texts) {
        let cell = Rect::from_min_size(pos2(x, r.top() + 3.), vec2(text.size().x + 20., 24.));
        x = cell.right();
        let on = *key == current;
        // The name keeps two switches on one panel apart when they share a key (both have "mono").
        let resp = ui.interact(
            cell,
            ui.scope_id().with(("seg", key, *name)),
            Sense::click(),
        );
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *name));
        let p = ui.painter();
        let light = super::feedback(&resp, resp.hovered() || resp.has_focus());
        let ink = if on {
            tint.ink(1.)
        } else {
            pal().muted.lerp_to_gamma(pal().text, light)
        };
        let at = pos2(
            cell.left() + 10.,
            cell.center().y + 1.5 - text.size().y * 0.5,
        );
        if on {
            // the chosen name glows softly, inside its own cell
            let lit = Rect::from_min_size(at, text.size()).expand2(vec2(3., 0.));
            glow(p, lit, 3., 7., tint.ink(0.22));
        }
        p.galley(at, text, ink);
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && !on
        {
            picked = Some(*key);
        }
    }
    picked
}
/// Small print under a row.
pub fn note(ui: &mut Ui, text: &str) {
    Frame::new()
        .inner_margin(Margin {
            left: 10,
            right: 10,
            top: 0,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.add(Label::new(mono(text, 10.5).line_height(Some(10.5)).color(pal().faint)).wrap());
        });
}
/// Small print with a link at its end. True when the link was clicked.
pub fn note_link(ui: &mut Ui, text: &str, link: &str) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        ui.add(Label::new(mono(&format!("{text} · "), 11.).color(pal().faint)).selectable(false));
        let resp = ui.add(
            Label::new(mono(link, 11.).color(pal().muted).underline())
                .selectable(false)
                .sense(Sense::click()),
        );
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    })
    .inner
}
pub fn empty_note(ui: &mut Ui, text: &str) {
    let g = line(ui, &text.to_uppercase(), "Mono", 11., 0.08);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.), Sense::hover());
    let p = ui.painter();
    let c = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    p.extend(Shape::dashed_line(&c, (1., pal().hair2), 4., 3.));
    p.galley(r.center() - g.size() * 0.5, g, pal().faint);
}
/// A text box in the HUD look.
pub fn field(ui: &mut Ui, text: &mut String, hint: &str, face: &str, width: f32) -> Response {
    any_field(ui, text, hint, face, width, false)
}
/// `field` for a secret: dots instead of the text.
pub fn secret_field(
    ui: &mut Ui,
    text: &mut String,
    hint: &str,
    face: &str,
    width: f32,
) -> Response {
    any_field(ui, text, hint, face, width, true)
}
fn any_field(
    ui: &mut Ui,
    text: &mut String,
    hint: &str,
    face: &str,
    width: f32,
    secret: bool,
) -> Response {
    let response = ui.add(
        egui::TextEdit::singleline(text)
            .password(secret)
            .frame(
                Frame::new()
                    .fill(black(0.5))
                    .inner_margin(Margin::symmetric(13, 0)),
            )
            .font(font(face, 13.5))
            .text_color(pal().text)
            .hint_text(
                RichText::new(hint)
                    .font(font(face, 13.5))
                    .color(pal().faint),
            )
            .desired_width(width)
            .min_size(vec2(0., 40.))
            .align(egui::Align2::LEFT_CENTER),
    );
    let tint = super::tint(ui.ctx());
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(1.5),
            0,
            (3., tint.ink(0.08)),
            StrokeKind::Middle,
        );
    }
    ui.painter().rect_stroke(
        response.rect,
        0,
        (
            1.,
            if response.has_focus() {
                tint.ink(0.6)
            } else {
                pal().hair2
            },
        ),
        StrokeKind::Inside,
    );
    response
}
/// A small label above a field. One too long for its panel goes on to a second line.
pub fn lbl(ui: &mut Ui, text: &str) {
    let room = ui.available_width().max(60.);
    let mut g = caps(ui, text, 10.5, 0.2);
    let mut height = 12.;
    if g.size().x > room {
        g = wrapped(ui, &text.to_uppercase(), "HUD", 10.5, 0.2, room, 15.);
        height = g.size().y;
    }
    let (r, _) = ui.allocate_exact_size(vec2(g.size().x, height), Sense::hover());
    ui.painter().galley(r.min, g, pal().faint);
}
/// A number with its name above and a line below.
pub fn kpi(ui: &mut Ui, width: f32, label: &str, value: &str, sub: &str, size: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(width, 100.), Sense::hover());
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    p.rect(r, 0, white(0.02), (1., pal().hair2), StrokeKind::Inside);
    let inner = r.shrink2(vec2(16., 15.));
    let name = caps(ui, label, 10.5, 0.2);
    p.galley(inner.min, name, pal().faint);
    let clip = p.with_clip_rect(inner.intersect(p.clip_rect()));
    let mut job = LayoutJob::simple_singleline(value.into(), font("Mono", size), Color32::WHITE);
    job.wrap = egui::text::TextWrapping::truncate_at_width(inner.width());
    let text = clip.layout_job(job);
    let at = pos2(inner.left(), inner.top() + 36. - text.size().y / 2.);
    clip.add(text_glow(
        text.mesh_bounds.translate(at.to_vec2()),
        18.,
        0.3,
        super::tint(ui.ctx()),
    ));
    clip.galley(at, text, Color32::WHITE);
    clip.text(
        pos2(inner.left(), inner.bottom() - 6.),
        egui::Align2::LEFT_CENTER,
        sub,
        font("Mono", 11.),
        pal().faint,
    );
}
/// A dialog over a dimmed page. The second value is true when the person dismissed it.
pub fn dialog<R>(
    ctx: &Context,
    id: &str,
    title: &str,
    tint: Tint,
    add: impl FnOnce(&mut Ui) -> R,
) -> (R, bool) {
    let m = egui::Modal::new(Id::unique(id))
        .backdrop_color(black(0.62))
        .frame(
            Frame::new()
                .fill(tone(Color32::from_rgb(8, 8, 10)))
                .stroke((1., edge_or(pal().hair3)))
                .corner_radius(CornerRadius::ZERO)
                .inner_margin(Margin::symmetric(24, 22)),
        )
        .show(ctx, |ui| {
            ui.set_width(412.);
            let t = caps(ui, title, 13., 0.24);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.), Sense::hover());
            ui.painter()
                .with_clip_rect(r.expand(2.))
                .galley(r.min, t, tint.ink(1.));
            ui.add_space(10.);
            add(ui)
        });
    let closed = m.should_close();
    (m.inner, closed)
}
/// Takes this frame's repeats of these keys out of egui's input, so a held key acts once, as its first press. egui
/// counts every repeat as a press: a dialog's Escape, a focused button's Enter and Space.
pub fn drop_repeats(ctx: &Context, keys: &[Key]) {
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            !matches!(e, egui::Event::Key { key, pressed: true, repeat: true, .. } if keys.contains(key))
        })
    });
}
/// A yes-or-no question. `Some(true)` for yes, `Some(false)` for no, `None` while it waits.
pub fn ask(
    ctx: &Context,
    title: &str,
    text: &str,
    ok: &str,
    danger: bool,
    tint: Tint,
) -> Option<bool> {
    // The key press that opened the question (Enter on a focused button) must not also answer it, neither in the frame
    // it opens nor by the keyboard repeating that key while it's held: Enter answers only as a new press, once a key
    // held when the question opened has been let go.
    let frame = ctx.cumulative_frame_nr();
    let shown = Id::unique(("panel ask shown", title, text));
    let (down, let_go, fresh) = ctx.input(|i| {
        let enter = |pressed: bool, repeat: Option<bool>| {
            i.events.iter().any(|e| match e {
                egui::Event::Key {
                    key: Key::Enter,
                    pressed: p,
                    repeat: r,
                    modifiers,
                    ..
                } => *p == pressed && repeat.is_none_or(|want| *r == want) && modifiers.is_none(),
                _ => false,
            })
        };
        (
            i.key_down(Key::Enter),
            enter(false, None),
            enter(true, Some(false)),
        )
    });
    // Nor does a repeat answer as a click: egui clicks a focused button on every Enter or Space press, repeats too.
    drop_repeats(ctx, &[Key::Enter, Key::Space]);
    let earlier = ctx.data(|d| d.get_temp::<(u64, u64, bool)>(shown));
    let (first, free) = match earlier {
        // on screen last frame (or earlier this frame): the same question
        Some((first, last, free)) if last + 1 >= frame => {
            (first, free || (frame > first && (let_go || !down)))
        }
        // it opens now; a key down now is the one that opened it
        _ => (frame, !down),
    };
    let settled = first < frame && free;
    ctx.data_mut(|d| d.insert_temp(shown, (first, frame, free)));
    let (answer, closed) = dialog(ctx, "ask", title, tint, |ui| {
        ui.add(Label::new(body(text)).wrap());
        ui.add_space(14.);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let kind = if danger { Kind::Danger } else { Kind::Primary };
            let yes = Btn::new(ok, tint).kind(kind).show(ui);
            let no = Btn::new("Cancel", tint).kind(Kind::Ghost).show(ui);
            // Enter on a focused Cancel is Cancel's click, never the answer.
            if no.clicked() {
                Some(false)
            } else if yes.clicked() || (settled && fresh && !no.has_focus()) {
                Some(true)
            } else {
                None
            }
        })
        .inner
    });
    let answered = answer.or(closed.then_some(false));
    if answered.is_some() {
        // asked again, even on the very next frame, it's a new question that waits for a new press
        ctx.data_mut(|d| d.remove::<(u64, u64, bool)>(shown));
    }
    answered
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame's input with these key events: `(key, pressed, repeat)`.
    fn keys(events: &[(Key, bool, bool)]) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900., 600.))),
            events: events
                .iter()
                .map(|&(key, pressed, repeat)| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat,
                    modifiers: egui::Modifiers::NONE,
                })
                .collect(),
            ..Default::default()
        }
    }

    /// What `ask` answers over frames with these Enter events: `Some((pressed, repeat))` or none.
    fn answers_to(frames: &[Option<(bool, bool)>]) -> Vec<Option<bool>> {
        let frames: Vec<Vec<(bool, bool)>> =
            frames.iter().map(|e| e.iter().copied().collect()).collect();
        answers_over(&frames)
    }

    /// What `ask` answers over frames, each with any number of Enter events `(pressed, repeat)`.
    fn answers_over(frames: &[Vec<(bool, bool)>]) -> Vec<Option<bool>> {
        let ctx = Context::default();
        crate::theme::install(&ctx);
        frames
            .iter()
            .map(|enter| {
                let events: Vec<_> = enter.iter().map(|&(p, r)| (Key::Enter, p, r)).collect();
                let input = keys(&events);
                let mut answer = None;
                let out = ctx.run_ui(input, |ui| {
                    answer = ask(
                        ui.ctx(),
                        "Make public",
                        "Anyone can see it.",
                        "Make public",
                        false,
                        Tint::Mono,
                    );
                });
                out.drop_without_applying_deltas();
                answer
            })
            .collect()
    }

    #[test]
    fn a_question_never_takes_the_key_that_opened_it_as_its_answer() {
        let press = Some((true, false));
        let repeat = Some((true, true));
        let release = Some((false, false));
        assert_eq!(
            answers_to(&[press, release, None, press]),
            [None, None, None, Some(true)],
            "the Enter that opened it is ignored, the next one answers"
        );
        assert_eq!(
            answers_to(&[press, repeat, repeat, None, repeat]),
            [None, None, None, None, None],
            "holding the Enter that opened it never answers, however long it repeats"
        );
        assert_eq!(
            answers_to(&[press, repeat, release, press]),
            [None, None, None, Some(true)],
            "let go and pressed again, it answers"
        );
        assert_eq!(
            answers_to(&[None, press]),
            [None, Some(true)],
            "opened by the mouse, the first Enter answers"
        );
        let (press, release) = ((true, false), (false, false));
        assert_eq!(
            answers_over(&[
                vec![],
                vec![press],
                vec![release, press],
                vec![release],
                vec![press]
            ]),
            [None, Some(true), None, None, Some(true)],
            "answered, then asked again on the very next frame by a new press: that press opened it, the next answers"
        );
    }

    #[test]
    fn a_held_escape_closes_a_dialog_once_and_only_as_a_new_press() {
        let ctx = Context::default();
        crate::theme::install(&ctx);
        // as the shell does while a dialog is up; `left_box`: the Escape only left a text box (the shell takes it)
        let frame = |events: &[(Key, bool, bool)], left_box: bool| {
            let mut closed = false;
            let out = ctx.run_ui(keys(events), |ui| {
                drop_repeats(ui.ctx(), &[Key::Escape]);
                if left_box {
                    ui.ctx()
                        .input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
                }
                closed = dialog(ui.ctx(), "held escape", "Edit info", Tint::Mono, |_| ()).1;
            });
            out.drop_without_applying_deltas();
            closed
        };
        // egui calls a press of a key already down a repeat (and any other press a first one), whatever the event says
        let press = (Key::Escape, true, false);
        let repeat = (Key::Escape, true, true);
        let release = (Key::Escape, false, false);
        assert!(!frame(&[], false), "open");
        assert!(
            !frame(&[press], true),
            "the Escape that leaves a text box doesn't close it"
        );
        assert!(
            !frame(&[repeat], false),
            "nor does that Escape held, repeating"
        );
        assert!(!frame(&[repeat, repeat], false), "however long");
        assert!(!frame(&[release], false), "let go");
        assert!(frame(&[press], false), "a new press closes it");
    }

    #[test]
    fn hover_and_selection_paint_the_hud_switch_and_segment_states() {
        let ctx = Context::default();
        crate::theme::install(&ctx);
        let tint = Tint::Mono;
        let frame = |time, pointer, mut on, selected| {
            let options = [("a", "First"), ("b", "Second")];
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300., 120.))),
                    time: Some(time),
                    events: vec![egui::Event::PointerMoved(pointer)],
                    ..Default::default()
                },
                |ui| {
                    switch(ui, "Example", &mut on, tint);
                    seg(ui, &options, selected, tint);
                },
            );
            let mut row_hovered = false;
            let mut thumb = None;
            let mut second = None;
            for clipped in &out.shapes {
                match &clipped.shape {
                    Shape::Rect(r) if r.rect.height() == 38. && r.fill == white(0.04) => {
                        row_hovered = true
                    }
                    Shape::Rect(r) if r.rect.size() == vec2(10., 10.) => {
                        thumb = Some((r.rect.left(), r.fill))
                    }
                    Shape::Text(t) if t.galley.job.text == "SECOND" => {
                        second = Some((t.pos, t.fallback_color))
                    }
                    _ => {}
                }
            }
            out.drop_without_applying_deltas();
            (row_hovered, thumb.unwrap(), second.unwrap())
        };
        let outside = pos2(290., 110.);
        let (hovered, off, second) = frame(0., outside, false, "a");
        assert!(!hovered);
        assert_eq!(off.1, pal().muted);
        assert_eq!(second.1, pal().muted);
        assert!(frame(0.1, pos2(12., 15.), false, "a").0);
        let over_second = second.0 + vec2(2., 5.);
        assert_eq!(frame(0.2, over_second, true, "a").2.1, pal().text);
        let (_, on, selected) = frame(1., over_second, true, "b");
        assert_eq!(on, (off.0 + 18., tint.ink(1.)));
        assert_eq!(selected.1, tint.ink(1.));
    }

    /// The answers of `ask` over a few frames, pressing these keys one frame each after the first.
    fn ask_with_keys(keys: &[Key]) -> Option<bool> {
        let ctx = Context::default();
        crate::theme::install(&ctx);
        let mut answer = None;
        let frames = std::iter::once(None).chain(keys.iter().copied().map(Some));
        for (i, key) in frames.enumerate() {
            let events = key
                .map(|key| {
                    vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }]
                })
                .unwrap_or_default();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800., 600.))),
                time: Some(i as f64 * 0.1),
                events,
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                answer = answer.or(ask(ui.ctx(), "Delete", "Sure?", "Delete", true, Tint::Mono));
            });
            out.drop_without_applying_deltas();
        }
        answer
    }

    #[test]
    fn enter_answers_yes_but_on_a_focused_cancel_it_cancels() {
        assert_eq!(ask_with_keys(&[Key::Enter]), Some(true));
        // Tab reaches the answer button, then Cancel
        assert_eq!(ask_with_keys(&[Key::Tab, Key::Enter]), Some(true));
        assert_eq!(
            ask_with_keys(&[Key::Tab, Key::Tab, Key::Enter]),
            Some(false)
        );
    }
}
