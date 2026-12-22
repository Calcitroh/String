pub mod covers;
pub mod credit;
pub mod edit_info;
pub mod genre_row;
pub mod glyph;
pub(crate) mod images;
pub mod labels;
pub mod library_motion;
pub mod logo_disc;
pub use library_motion::feedback;
pub mod menus;
pub mod panel;
pub mod queue_drawer;
pub mod record;
pub(crate) mod row_dates;
pub mod side_playlists;
pub mod songs;
pub mod theme_card;
use crate::theme::*;
use egui::{
    Align2, Color32, Context, Id, Painter, Pos2, Rect, Response, Role, Sense, StrokeKind, Ui, Vec2,
    WidgetInfo, pos2, vec2,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
/// Whether other windows hide all of String's window (`app.rs` keeps it, from `string_platform::covered`).
static HIDDEN: AtomicBool = AtomicBool::new(false);
/// How often what moves is drawn while String is hidden behind other windows: the frames between would never be
/// seen, and coming back shows a picture at most this old.
pub const HIDDEN_FRAME: Duration = Duration::from_millis(250);
pub fn set_hidden(on: bool) {
    HIDDEN.store(on, Ordering::Relaxed);
}
pub fn hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}
/// Asks for the next frame of something that keeps moving: at the next screen refresh, or [`HIDDEN_FRAME`] on while
/// other windows hide String.
pub fn next_frame(ctx: &Context) {
    if hidden() {
        ctx.request_repaint_after(HIDDEN_FRAME);
    } else {
        ctx.request_repaint();
    }
}
pub fn area(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w.max(0.), h.max(0.)))
}
pub fn child(ui: &mut Ui, r: Rect, id: impl egui::AsIdSalt) -> Ui {
    let mut u = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(r)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    u.set_clip_rect(ui.clip_rect().intersect(r));
    u
}

// Skip clipped widgets only for a simple vertical list. Keyboard navigation,
// screen readers and pointer gestures still get the full interaction list.
pub(crate) fn can_skip_rows(ui: &Ui) -> bool {
    // Match child() exactly: top_down(Min) is left aligned across the row,
    // but centers a smaller widget vertically inside its allocated space.
    *ui.layout() == egui::Layout::top_down(egui::Align::Min)
        && ui.spacing().item_spacing.y == 0.
        && !ui.ctx().options(|options| options.screen_reader)
        && ui.memory(|m| m.focused().is_none())
        && !ui.input(|i| i.key_pressed(egui::Key::Tab) || i.pointer.any_down())
}

#[test]
fn scroll_lists_skip_at_rest_and_keep_keyboard_and_accessibility_targets() {
    let ctx = Context::default();
    let output = ctx.run_ui(Default::default(), |root| {
        let mut list = child(root, area(0., 0., 280., 500.), "list");
        list.spacing_mut().item_spacing = Vec2::ZERO;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut list, |ui| {
                assert!(can_skip_rows(ui));
                ui.spacing_mut().item_spacing.y = 1.;
                assert!(!can_skip_rows(ui));
                ui.spacing_mut().item_spacing.y = 0.;
                ui.ctx().options_mut(|o| o.screen_reader = true);
                assert!(!can_skip_rows(ui));
                ui.ctx().options_mut(|o| o.screen_reader = false);
                let button = ui.button("Focusable");
                button.request_focus();
                assert!(!can_skip_rows(ui));
                button.surrender_focus();
                assert!(can_skip_rows(ui));
                ui.input_mut(|input| {
                    input.events.push(egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::default(),
                    })
                });
                assert!(!can_skip_rows(ui));
            });
    });
    output.drop_without_applying_deltas();
}

pub fn label(p: &Painter, r: Rect, text: &str, face: &str, size: f32, color: Color32) {
    spaced(p, r, text, face, size, 0., color, Align2::LEFT_CENTER);
}
/// One line of text placed in `r`, cut with "…" wherever it runs out of room (as CSS's `text-overflow: ellipsis`,
/// mid-word too), with `spacing` px between letters (CSS `letter-spacing`). Returns where the text went.
#[allow(clippy::too_many_arguments)]
pub fn spaced(
    p: &Painter,
    r: Rect,
    text: &str,
    face: &str,
    size: f32,
    spacing: f32,
    color: Color32,
    align: Align2,
) -> Rect {
    match place(p, r, text, face, size, spacing, color, align) {
        Some((at, g)) => {
            paint_placed(p, r, spacing, at, g, color);
            at
        }
        None => Rect::from_min_size(align.pos_in_rect(&r), Vec2::ZERO),
    }
}
/// `spaced`, with the web version's `text-shadow: 0 0 <blur> <tint at alpha>` behind the letters.
#[allow(clippy::too_many_arguments)]
pub fn glowing(
    p: &Painter,
    r: Rect,
    text: &str,
    face: &str,
    size: f32,
    spacing: f32,
    color: Color32,
    align: Align2,
    (blur, alpha, t): (f32, f32, Tint),
) -> Rect {
    match place(p, r, text, face, size, spacing, color, align) {
        Some((at, g)) => {
            p.add(text_glow(
                g.mesh_bounds.translate(at.min.to_vec2()),
                blur,
                alpha,
                t,
            ));
            paint_placed(p, r, spacing, at, g, color);
            at
        }
        None => Rect::from_min_size(align.pos_in_rect(&r), Vec2::ZERO),
    }
}
pub(crate) fn paint_placed(
    p: &Painter,
    r: Rect,
    spacing: f32,
    at: Rect,
    g: std::sync::Arc<egui::Galley>,
    color: Color32,
) {
    let bounds = r.expand2(vec2(spacing, 3.));
    let clip = p.clip_rect().intersect(bounds);
    if clip == p.clip_rect() || label_fits(p, bounds, at.min, &g) {
        // Keep the surrounding scroll area or panel clip. Adjacent labels
        // can share it when their own box cannot remove a single pixel.
        p.galley(at.min, g, color);
    } else {
        p.with_clip_rect(clip).galley(at.min, g, color);
    }
}

fn label_fits(p: &Painter, bounds: Rect, pos: Pos2, g: &egui::Galley) -> bool {
    use egui::emath::GuiRounding;
    // Stay conservative for popups, transformed layers and changes in scale.
    let px = p.pixels_per_point();
    let [row] = g.rows.as_slice() else {
        return false;
    };
    if p.layer_id() != egui::LayerId::background()
        || px != g.pixels_per_point
        || p.ctx().layer_transform_to_global(p.layer_id()).is_some()
    {
        return false;
    }
    // Compare the actual glyph extents to the same physical pixel edges
    // used by the label clip. Include the row offset and any overhang,
    // even when the layout stopped early to fit an ellipsis.
    let pos = if p.ctx().tessellation_options(|o| o.round_text_to_pixels) {
        pos.round_to_pixels(px)
    } else {
        pos
    };
    let ink = row
        .visuals
        .mesh_bounds
        .translate((pos + row.pos.to_vec2()).to_vec2());
    ink.min.x * px >= (bounds.min.x * px).round()
        && ink.min.y * px >= (bounds.min.y * px).round()
        && ink.max.x * px <= (bounds.max.x * px).round()
        && ink.max.y * px <= (bounds.max.y * px).round()
}
#[test]
fn shared_panel_clips_only_when_all_label_vertices_fit() {
    use egui::epaint::{ClippedShape, Primitive};
    let ctx = Context::default();
    crate::theme::install(&ctx);
    for (scale, snap) in [0.8, 1., 1.25, 1.5, 1.75, 2., 2.5]
        .into_iter()
        .flat_map(|scale| [(scale, true), (scale, false)])
    {
        ctx.set_pixels_per_point(scale);
        ctx.tessellation_options_mut(|opts| opts.round_text_to_pixels = snap);
        let mut examples = Vec::new();
        let mut tight = 0;
        let output = ctx.run_ui(Default::default(), |ui| {
            let p = ui.painter();
            for (face, size, text) in [
                ("UI", 12., "Song 31"),
                ("Strong", 14., "jazz Ág / déjà vu"),
                ("Mono", 11., "0:33"),
                ("Medium", 18., "『音楽』· α"),
                ("HUD", 13., "ARTIST"),
                ("UI", 12., "Å fÿ̇ 👋"),
            ] {
                for align in [
                    Align2::LEFT_CENTER,
                    Align2::CENTER_CENTER,
                    Align2::RIGHT_CENTER,
                ] {
                    for width in [6., 48., 120., 200.] {
                        for offset in [0., 0.125, 0.45, 0.5, 0.875] {
                            let r = Rect::from_min_size(
                                pos2(44. + offset, 30. - offset),
                                vec2(width, 24.),
                            );
                            let (at, g) =
                                place(p, r, text, face, size, 0., Color32::WHITE, align).unwrap();
                            let bounds = r.expand2(vec2(0., 3.));
                            if label_fits(p, bounds, at.min, &g) {
                                let shape = egui::Shape::galley(at.min, g, Color32::WHITE);
                                examples.push((bounds, ClippedShape::new(p.clip_rect(), shape)));
                            } else {
                                tight += 1;
                            }
                        }
                    }
                }
            }
        });
        let px = output.pixels_per_point;
        assert!((px - scale).abs() < 0.001);
        assert!(!examples.is_empty() && tight > 0);
        for (bounds, shape) in examples {
            let left = (bounds.min.x * px).round();
            let top = (bounds.min.y * px).round();
            let right = (bounds.max.x * px).round();
            let bottom = (bounds.max.y * px).round();
            for item in ctx.tessellate(vec![shape], px) {
                let Primitive::Mesh(mesh) = item.primitive else {
                    panic!("expected text")
                };
                for vertex in mesh.vertices {
                    let pos = vertex.pos * px;
                    assert!(
                        left <= pos.x && pos.x <= right && top <= pos.y && pos.y <= bottom,
                        "vertex {pos:?} beyond {bounds:?} at {px}x"
                    );
                }
            }
        }
        output.drop_without_applying_deltas();
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn place(
    p: &Painter,
    r: Rect,
    text: &str,
    face: &str,
    size: f32,
    spacing: f32,
    color: Color32,
    align: Align2,
) -> Option<(Rect, std::sync::Arc<egui::Galley>)> {
    if text.is_empty() || r.width() <= 0. {
        return None;
    }
    let g = labels::layout(p, text, r.width(), font(face, size), spacing, color);
    let at = align.anchor_size(align.pos_in_rect(&r), g.size());
    Some((at, g))
}
/// The tint this frame is drawn in (set once a frame by the shell), for drawing code that has no `View`.
pub fn tint(ctx: &Context) -> Tint {
    ctx.data(|d| d.get_temp(Id::unique("string tint")))
        .unwrap_or_default()
}
pub fn set_tint(ctx: &Context, t: Tint) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("string tint"), t));
}
/// Half a screen pixel, in points. A picture cut round fades out this far either side of its edge, as egui softens the
/// circles it draws itself; a bare mesh would end in steps.
pub fn half_pixel(ctx: &Context) -> f32 {
    0.5 / ctx.pixels_per_point()
}
/// A soft glow around `r` (CSS `box-shadow: 0 0 <blur> <color>`), drawn by egui's own feathered shadow, so it costs a
/// handful of triangles.
pub fn glow(p: &Painter, r: Rect, radius: f32, blur: f32, color: Color32) {
    p.add(glow_shape(r, radius, blur, color));
}
pub fn glow_shape(r: Rect, radius: f32, blur: f32, color: Color32) -> egui::Shape {
    egui::epaint::Shadow {
        offset: [0, 0],
        blur: blur.clamp(0., 255.) as u8,
        spread: 0,
        color,
    }
    .as_shape(r, radius.clamp(0., 255.) as u8)
    .into()
}
/// The haze of a CSS `text-shadow: 0 0 <blur> <tint at alpha>` around letters whose ink fills `ink` (a galley's
/// `mesh_bounds`, placed). Three very faint soft pills, each wider and softer than the last, so it fades out with no
/// edge to read as a highlight: about 10 levels brighter on the letters and 2 or 3 at the blur's distance, as the web
/// version's page titles measure.
pub fn text_glow(ink: Rect, blur: f32, alpha: f32, t: Tint) -> egui::Shape {
    let k = alpha / 0.35;
    egui::Shape::Vec(
        [(0.0, 0.65, 0.018), (0.3, 1.2, 0.014), (0.8, 2.0, 0.012)]
            .iter()
            .map(|&(grow, soft, a)| {
                let r = ink.expand(blur * grow);
                glow_shape(r, r.height() / 2., blur * soft, t.ink(a * k))
            })
            .collect(),
    )
}
/// A rectangle fading from `a` to `b`: left to right when `across`, else top to bottom (a CSS linear-gradient).
pub fn gradient(p: &Painter, r: Rect, a: Color32, b: Color32, across: bool) {
    let mut m = egui::Mesh::default();
    m.reserve_vertices(4);
    m.reserve_triangles(2);
    let (c1, c3) = if across { (b, a) } else { (a, b) };
    m.colored_vertex(r.left_top(), a);
    m.colored_vertex(r.right_top(), c1);
    m.colored_vertex(r.right_bottom(), b);
    m.colored_vertex(r.left_bottom(), c3);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(m);
}
/// A rectangle filled top to bottom through `stops` (place 0–1, colour): a CSS linear-gradient with several stops,
/// one `gradient` band between each two.
pub fn stops(p: &Painter, r: Rect, stops: &[(f32, Color32)]) {
    for w in stops.windows(2) {
        let (a, b) = (w[0], w[1]);
        let band = Rect::from_min_max(
            egui::pos2(r.left(), r.top() + r.height() * a.0),
            egui::pos2(r.right(), r.top() + r.height() * b.0),
        );
        gradient(p, band, a.1, b.1, false);
    }
}
// Keep the original closing sample too. Its sine isn't exactly zero.
const STEPS: usize = 48;
static CIRCLE: std::sync::LazyLock<[Vec2; STEPS + 1]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|i| Vec2::angled(i as f32 * std::f32::consts::TAU / STEPS as f32))
});
/// A disc filled from `inner` at `focus` out to `outer` at its edge (a CSS radial-gradient), as one triangle fan.
pub fn radial(p: &Painter, center: Pos2, radius: f32, focus: Pos2, inner: Color32, outer: Color32) {
    let mut m = egui::Mesh::default();
    m.reserve_vertices(STEPS + 2);
    m.reserve_triangles(STEPS);
    m.colored_vertex(focus, inner);
    for (i, &d) in CIRCLE.iter().enumerate() {
        let at = center + d * radius;
        m.colored_vertex(at, outer);
        if i > 0 {
            m.add_triangle(0, i as u32, i as u32 + 1);
        }
    }
    p.add(m);
}
/// A ring from `outer` colour at radius `r1` fading to `inner` at `r0` (CSS `box-shadow: inset 0 0 …` on a circle).
pub fn ring(p: &Painter, center: Pos2, r1: f32, r0: f32, outer: Color32, inner: Color32) {
    let mut m = egui::Mesh::default();
    m.reserve_vertices(2 * (STEPS + 1));
    m.reserve_triangles(2 * STEPS);
    for (i, &d) in CIRCLE.iter().enumerate() {
        m.colored_vertex(center + d * r1, outer);
        m.colored_vertex(center + d * r0, inner);
        if i > 0 {
            let k = 2 * i as u32;
            m.add_triangle(k - 2, k - 1, k);
            m.add_triangle(k - 1, k, k + 1);
        }
    }
    p.add(m);
}
pub fn hit(ui: &mut Ui, r: Rect, id: impl egui::AsIdSalt, label: &str) -> Response {
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    resp
}
/// The web version's square icon button: lit while on (the tint inside a faint ring of it), a faint box on hover.
pub fn icon_btn(ui: &mut Ui, r: Rect, name: &str, title: &str, on: bool, t: Tint) -> Response {
    styled_btn(ui, r, name, title, on, false, false, t)
}
/// The round icon button of the player bar and the top bar. `mode` (shuffle, repeat) adds the small glowing dot
/// under it while on.
pub fn round_btn(
    ui: &mut Ui,
    r: Rect,
    name: &str,
    title: &str,
    on: bool,
    mode: bool,
    t: Tint,
) -> Response {
    styled_btn(ui, r, name, title, on, true, mode, t)
}
#[allow(clippy::too_many_arguments)]
fn styled_btn(
    ui: &mut Ui,
    r: Rect,
    name: &str,
    title: &str,
    on: bool,
    round: bool,
    mode: bool,
    t: Tint,
) -> Response {
    let resp = hit(ui, r, title, title);
    let light = feedback(&resp, resp.hovered() || resp.has_focus());
    let p = ui.painter();
    let (fill, line) = if on {
        (t.ink(0.08 + light * 0.06), t.ink(0.25 + light * 0.2))
    } else if light > 0. {
        (white(0.06 * light), pal().hair.gamma_multiply(light))
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT)
    };
    if fill != Color32::TRANSPARENT {
        if round {
            p.circle(r.center(), r.width() / 2. - 0.5, fill, (1., line));
        } else {
            p.rect(r, 0, fill, (1., line), StrokeKind::Inside);
        }
    }
    glyph::draw(
        p,
        Rect::from_center_size(r.center(), Vec2::splat(if round { 18. } else { 16. })),
        name,
        if on {
            t.ink(1.)
        } else {
            pal().muted.lerp_to_gamma(pal().text, light)
        },
    );
    if on && mode {
        let dot = r.center_bottom() - vec2(0., 3.);
        glow(
            p,
            Rect::from_center_size(dot, Vec2::splat(4.)),
            2.,
            6.,
            t.ink(0.5),
        );
        p.circle_filled(dot, 2., t.ink(1.));
    }
    resp.on_hover_text(title)
}
/// The like button: an outline heart, or once liked a filled, softly glowing one with no box around it.
pub fn like_btn(ui: &mut Ui, r: Rect, title: &str, liked: bool, t: Tint) -> Response {
    if !liked {
        return styled_btn(ui, r, "heart", title, false, true, false, t);
    }
    let resp = hit(ui, r, title, title);
    let p = ui.painter();
    let heart = Rect::from_center_size(r.center() + vec2(0., 0.5), Vec2::splat(15.));
    crate::screens::cards::lit_heart(p, heart, t);
    resp.on_hover_text(title)
}
/// The big round play button: a lit rim, a soft halo and a glowing glyph (the web version's `.play-big`).
pub fn play_big(ui: &mut Ui, r: Rect, playing: bool, t: Tint) -> Response {
    let name = if playing { "Pause" } else { "Play" };
    let res = hit(ui, r, "transport", name);
    let light = feedback(&res, res.hovered() || res.has_focus());
    let p = ui.painter();
    let c = r.center();
    let radius = r.width() * 0.5;
    glow(p, r, radius, 24. + 10. * light, t.ink(0.11 + light * 0.09));
    radial(
        p,
        c,
        radius - 0.5,
        pos2(c.x, r.top() + r.height() * 0.35),
        t.ink(0.2 + light * 0.1),
        Color32::from_black_alpha(153 - (13. * light) as u8),
    );
    ring(
        p,
        c,
        radius - 0.5,
        radius * 0.55,
        t.ink(0.12 + 0.08 * light),
        Color32::TRANSPARENT,
    );
    p.circle_stroke(c, radius - 0.5, (1., t.ink(0.7)));
    let icon = Rect::from_center_size(c, Vec2::splat(radius));
    glow(p, icon.shrink(radius * 0.2), radius * 0.2, 6., t.ink(0.3));
    glyph::draw(p, icon, if playing { "pausef" } else { "playf" }, t.ink(1.));
    res.on_hover_text(name)
}
pub fn btn(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).font(font("HUD", 13.)))
            .corner_radius(3)
            .min_size(vec2(0., 31.)),
    )
}
pub fn seg(ui: &mut Ui, text: &str, selected: bool) -> Response {
    ui.add(
        egui::Button::new(hud(text, 11.))
            .selected(selected)
            .corner_radius(1)
            .min_size(vec2(58., 24.)),
    )
}
pub fn rail(ui: &mut Ui, r: Rect, name: &str, frac: f32, t: Tint) -> (Response, Option<f32>) {
    let resp = ui.interact(r, ui.scope_id().with(name), Sense::click_and_drag());
    let primary = egui::PointerButton::Primary;
    let released = resp.clicked_by(primary) || resp.drag_stopped_by(primary);
    let held = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    let value = if released || held {
        ui.input(|i| i.pointer.interact_pos())
            .map(|pt| ((pt.x - r.left()) / r.width().max(1.)).clamp(0., 1.))
    } else {
        None
    };
    let frac = value.unwrap_or(frac);
    resp.widget_info(|| {
        WidgetInfo::labeled(
            Role::Slider,
            true,
            format!("{name} {:.0} percent", frac * 100.),
        )
    });
    let y = r.center().y;
    let range = r.x_range();
    let x = egui::lerp(range, frac.clamp(0., 1.));
    let p = ui.painter();
    // the web version's slider: a faint 3 px rail (5 px under the pointer), filled with a glowing tint gradient
    let hot = resp.hovered() || resp.dragged() || resp.has_focus();
    let light = feedback(&resp, hot);
    let h = 3. + 2. * light;
    let rail = Rect::from_min_max(pos2(r.left(), y - h / 2.), pos2(r.right(), y + h / 2.));
    p.rect_filled(rail, 0, white(0.1));
    let fill = rail.with_max_x(x);
    if fill.width() > 0.5 {
        glow(p, fill, 0., 10., t.ink(0.16));
        gradient(p, fill, t.ink(0.5), t.ink(1.), true);
    }
    if light > 0. {
        let radius = 3. + 3. * light;
        let knob = Rect::from_center_size(pos2(x, y), Vec2::splat(radius * 2.));
        glow(p, knob, radius, 12., t.ink(0.45 * light));
        p.circle_filled(pos2(x, y), radius, t.ink(light));
    }
    (resp, value)
}
pub fn sleeve(p: &Painter, r: Rect, art: Option<std::sync::Arc<covers::Art>>) {
    p.rect_filled(r, 1, pal().panel2);
    if let Some(art) = art {
        image(p, r, &art.cover)
    }
    p.rect_stroke(r, 1, (1., pal().hair), StrokeKind::Inside);
}
pub fn image(p: &Painter, r: Rect, tex: &egui::TextureHandle) {
    images::paint(
        p,
        tex.id(),
        r,
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}
pub fn context_menu(r: &Response, items: impl FnOnce(&mut Ui)) {
    r.context_menu(items);
}
#[derive(Default)]
pub struct Toast {
    current: Option<(String, Instant)>,
}
impl Toast {
    // CSS cubic-bezier uses the curve's x coordinate for time and y for progress.
    fn ease(time: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
        if time >= 1. {
            return 1.;
        }
        let curve = |t: f32, a, b| {
            let u = 1. - t;
            3. * u * u * t * a + 3. * u * t * t * b + t * t * t
        };
        let mut t = time;
        for _ in 0..4 {
            let u = 1. - t;
            let slope = 3. * (u * u * x1 + 2. * u * t * (x2 - x1) + t * t * (1. - x2));
            t = (t - (curve(t, x1, x2) - time) / slope).clamp(0., 1.);
        }
        curve(t, y1, y2)
    }

    pub fn set(&mut self, message: impl Into<String>) {
        self.current = Some((message.into(), Instant::now()));
    }
    pub fn show(&mut self, ctx: &Context) {
        if let Some((msg, at)) = &self.current {
            const HOLD: Duration = Duration::from_millis(3200);
            const SLIDE: Duration = Duration::from_millis(350);
            let age = at.elapsed();
            if age >= HOLD + SLIDE {
                self.current = None;
                return;
            }
            let exiting = age >= HOLD;
            let elapsed = age.saturating_sub(if exiting { HOLD } else { Duration::ZERO });
            let seconds = elapsed.as_secs_f32();
            let fade = Self::ease(seconds / 0.25, 0.25, 0.1, 0.25, 1.);
            let slide = Self::ease(seconds / SLIDE.as_secs_f32(), 0.34, 1.4, 0.5, 1.);
            let offset = 12. * if exiting { slide } else { 1. - slide };
            let max_width = (0.9 * ctx.viewport_rect().width()).min(560.);
            let tint = tint(ctx);
            // Each message measures independently, above the other floating panels.
            egui::Area::new(Id::unique(("toast", msg.as_str())))
                .anchor(Align2::CENTER_BOTTOM, [0., -BAR - 16. + offset])
                .order(egui::Order::Tooltip)
                .interactable(false)
                .fade_in(false)
                .show(ctx, |ui| {
                    ui.set_opacity(if exiting { 1. - fade } else { fade });
                    egui::Frame::new()
                        .fill(tone(Color32::from_rgba_unmultiplied(8, 8, 10, 245)))
                        .stroke((1., edge_or(pal().hair3)))
                        .inner_margin(egui::Margin::symmetric(16, 10))
                        .shadow(egui::epaint::Shadow {
                            offset: [0, 24],
                            blur: 70,
                            spread: 0,
                            color: Color32::from_black_alpha(179),
                        })
                        .show(ui, |ui| {
                            let name = panel::line(ui, "STRING", "HUD", 10.5, 0.2);
                            let message_x = 6. + 10. + name.size().x + 10.;
                            let mut job = egui::text::LayoutJob::single_section(
                                msg.clone(),
                                egui::TextFormat {
                                    font_id: font("Mono", 12.),
                                    line_height: Some(16.8),
                                    color: pal().secondary,
                                    ..Default::default()
                                },
                            );
                            job.wrap.max_width = (max_width - 2. - 32. - message_x).max(1.);
                            let text = ui.painter().layout_job(job);
                            let (r, _) = ui.allocate_exact_size(
                                vec2(message_x + text.size().x, text.size().y.max(name.size().y)),
                                Sense::hover(),
                            );
                            let p = ui.painter();
                            let c = pos2(r.left() + 3., r.center().y);
                            glow(
                                p,
                                Rect::from_center_size(c, Vec2::splat(6.)),
                                3.,
                                8.,
                                tint.ink(1.),
                            );
                            let d = 3. * std::f32::consts::SQRT_2;
                            p.add(egui::Shape::convex_polygon(
                                vec![
                                    c - vec2(0., d),
                                    c + vec2(d, 0.),
                                    c + vec2(0., d),
                                    c - vec2(d, 0.),
                                ],
                                tint.ink(1.),
                                egui::Stroke::NONE,
                            ));
                            p.galley(
                                pos2(r.left() + 16., c.y - name.size().y / 2.),
                                name,
                                pal().text,
                            );
                            p.galley(
                                pos2(r.left() + message_x, c.y - text.size().y / 2.),
                                text,
                                pal().secondary,
                            );
                        });
                });
            if elapsed < SLIDE {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(HOLD - age);
            }
        }
    }
}
pub fn confirm(ctx: &Context, title: &str, message: &str, accept: &str) -> Option<bool> {
    let response = egui::Modal::new(Id::unique("confirm")).show(ctx, |ui| {
        ui.set_max_width(420.);
        ui.heading(title);
        ui.label(message);
        ui.separator();
        ui.horizontal(|ui| {
            if btn(ui, "Cancel").clicked() {
                Some(false)
            } else if btn(ui, accept).clicked() {
                Some(true)
            } else {
                None
            }
        })
        .inner
    });
    response
        .inner
        .or_else(|| response.should_close().then_some(false))
}
