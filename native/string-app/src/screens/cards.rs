use super::library::{clip_label, is_now, page_context, play, section};
use super::motion::Motion;
use crate::{
    model::{CoverSource, Ids, Song},
    route::Route,
    theme::*,
    ui::{self, area, covers::Size},
    view::View,
};
use egui::{Color32, Id, Mesh, Painter, Rect, Shape, StrokeKind, Ui, Vec2, pos2, vec2};
use serde_json::Value;
use std::sync::{Arc, LazyLock};

#[derive(Clone)]
pub enum Art {
    Cover(Arc<CoverSource>),
    Mosaic(Vec<Arc<CoverSource>>),
    Heart,
    Shuffle,
}
pub enum Target {
    Page(Route),
    Track(String),
    Shuffle,
}
pub struct Card {
    pub target: Target,
    pub title: String,
    pub subtitle: String,
    pub art: Art,
}
impl Card {
    pub fn page(route: Route, title: &str, subtitle: String, art: Art) -> Self {
        Self {
            target: Target::Page(route),
            title: title.into(),
            subtitle,
            art,
        }
    }
    pub fn track(s: &Song) -> Self {
        Self {
            target: Target::Track(s.id.clone()),
            title: s.title.clone(),
            subtitle: s.artist_name().into(),
            art: Art::Cover(s.cover.clone()),
        }
    }
    pub fn is(&self, r: &Route) -> bool {
        matches!(&self.target,Target::Page(route) if route==r)
    }
}

fn circle_image(p: &Painter, r: Rect, texture: egui::TextureId, zoom: f32, color: Color32) {
    let mut mesh = Mesh::with_texture(texture);
    let uv_center = pos2(0.5, 0.5);
    mesh.vertices.push(egui::epaint::Vertex {
        pos: r.center(),
        uv: uv_center,
        color,
    });
    for i in 0..=96 {
        let dir = Vec2::angled(i as f32 * std::f32::consts::TAU / 96.);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: r.center() + dir * r.width() * 0.5,
            uv: uv_center + dir * (0.5 / zoom),
            color,
        });
        if i > 0 {
            mesh.add_triangle(0, i, i + 1);
        }
    }
    p.add(mesh);
}
/// A liked heart: filled, with a soft glow around it (the player bar's and the song rows').
pub fn lit_heart(p: &Painter, r: Rect, t: Tint) {
    let w = r.width();
    crate::ui::glow(p, r.shrink(w * 0.12), w * 0.3, w * 0.75, t.ink(0.5));
    heart(p, r, t);
}
pub fn heart(p: &Painter, r: Rect, t: Tint) {
    static OUTLINE: LazyLock<[Vec2; 65]> = LazyLock::new(|| {
        std::array::from_fn(|i| {
            let a = i as f32 * std::f32::consts::TAU / 64.;
            let x = 16. * a.sin().powi(3);
            let y = 13. * a.cos() - 5. * (2. * a).cos() - 2. * (3. * a).cos() - (4. * a).cos();
            vec2(x, -y - 2.)
        })
    });
    // A triangle fan preserves the notch at the top of the heart.
    let (center, scale, color) = (r.center(), r.width() / 32., t.ink(1.));
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(66);
    mesh.reserve_triangles(64);
    mesh.colored_vertex(center, color);
    for (i, &point) in OUTLINE.iter().enumerate() {
        mesh.colored_vertex(center + point * scale, color);
        if i > 0 {
            mesh.add_triangle(0, i as u32, i as u32 + 1);
        }
    }
    p.add(mesh);
}

fn liked_gradient(p: &Painter, r: Rect, tint: Tint) {
    const SEGMENTS: u32 = 48;
    const RINGS: u32 = 8;
    const EDGE: Color32 = Color32::from_rgb(7, 7, 10);
    static DIRECTIONS: LazyLock<[Vec2; SEGMENTS as usize]> = LazyLock::new(|| {
        std::array::from_fn(|i| Vec2::angled(std::f32::consts::TAU * i as f32 / SEGMENTS as f32))
    });

    let center = pos2(r.center().x, r.top() + r.height() * 0.4);
    let radius = center.distance(r.right_bottom());
    let inner = tint.ink(0.22);
    let mut mesh = Mesh::default();
    mesh.reserve_vertices((1 + (RINGS + 1) * SEGMENTS) as usize);
    mesh.reserve_triangles(((2 * RINGS + 1) * SEGMENTS) as usize);
    mesh.colored_vertex(center, inner);
    for ring in 1..=RINGS + 1 {
        let fraction = ring as f32 / RINGS as f32;
        let (distance, color) = if ring <= RINGS {
            (radius * 0.7 * fraction, inner.lerp_to_gamma(EDGE, fraction))
        } else {
            // Enclose even a corner that falls between two vertices of the outer ring.
            (radius * 1.01, EDGE)
        };
        let first = mesh.vertices.len() as u32;
        for (i, &direction) in DIRECTIONS.iter().enumerate() {
            mesh.colored_vertex(center + direction * distance, color);
            let a = first + i as u32;
            let b = first + (i as u32 + 1) % SEGMENTS;
            if ring == 1 {
                mesh.add_triangle(0, a, b);
            } else {
                mesh.add_triangle(a - SEGMENTS, a, b);
                mesh.add_triangle(a - SEGMENTS, b, b - SEGMENTS);
            }
        }
    }
    p.with_clip_rect(r.intersect(p.clip_rect())).add(mesh);
}
pub struct Sleeve {
    pub round: bool,
    pub size: Size,
    pub zoom: f32,
}
pub fn art(
    p: &Painter,
    r: Rect,
    art: &Art,
    sleeve_style: Sleeve,
    motion: Motion,
    v: &mut View<'_>,
) {
    let Sleeve { round, size, zoom } = sleeve_style;
    let mut sleeve = |r: Rect, c: &Arc<CoverSource>, size, round| {
        if round {
            p.circle_filled(r.center(), r.width() / 2., pal().panel);
        } else {
            p.rect_filled(r, 1, pal().panel2);
        }
        if let Some(img) = v.covers.get(c, size, v.mono.then_some(v.tint)) {
            let opacity = if c.file.is_empty() && c.embedded.is_empty() && c.fallback.is_empty() {
                1.
            } else {
                motion.reveal(p.ctx(), img.cover.id(), 0.45)
            };
            let shade = if v.mono { 200 } else { 230 };
            let color = Color32::from_rgba_unmultiplied(
                shade,
                shade,
                shade,
                (255. * opacity).round() as u8,
            );
            if round {
                circle_image(p, r, img.cover.id(), zoom, color);
            } else {
                let uv = Rect::from_center_size(pos2(0.5, 0.5), Vec2::splat(1. / zoom));
                p.image(img.cover.id(), r, uv, color);
            }
        }
        if round {
            p.circle_stroke(r.center(), r.width() / 2., (1., pal().hair));
        } else {
            p.rect_stroke(r, 1, (1., pal().hair), StrokeKind::Inside);
        }
    };
    match art {
        Art::Cover(c) => sleeve(r, c, size, round),
        Art::Mosaic(cs) => {
            for (i, c) in cs.iter().enumerate() {
                let side = r.width() / 2.;
                let tile = area(
                    r.left() + (i % 2) as f32 * side,
                    r.top() + (i / 2) as f32 * side,
                    side,
                    side,
                );
                sleeve(tile, c, Size::Small, false);
            }
        }
        Art::Heart => {
            liked_gradient(p, r, v.tint);
            heart(
                p,
                Rect::from_center_size(r.center(), r.size() * 0.30),
                v.tint,
            );
        }
        Art::Shuffle => {
            p.rect_filled(r, 0, pal().panel);
            for i in 0..15 {
                let y = r.top() + r.height() * i as f32 / 15.;
                let points = (0..=20)
                    .map(|j| {
                        let f = j as f32 / 20.;
                        pos2(
                            r.left() + r.width() * f,
                            y + 3. * (f * 5. + i as f32 * 0.2).sin(),
                        )
                    })
                    .collect();
                p.with_clip_rect(r.intersect(p.clip_rect()))
                    .add(Shape::line(points, (0.75, pal().muted)));
            }
            ui::glyph::draw(
                p,
                Rect::from_center_size(r.center(), Vec2::splat(25.)),
                "shuffle",
                pal().text,
            );
        }
    }
}
type RowList<'a> = Option<(&'a Ids, &'a Value)>;

struct Entrance {
    motion: Motion,
    age: f64,
    group: Id,
    tile: bool,
}
impl Entrance {
    fn new(ui: &Ui, v: &View<'_>, group: Id, tile: bool) -> Self {
        let motion = Motion::for_page(ui.ctx(), &v.views.history.current);
        // Not `generation`: a like or a playlist edit changes no card, and replaying every grid's rise for one was a
        // visible refresh of the whole page.
        let revision = group.with((
            v.s.cards_revision,
            &v.views.query,
            v.s.field("albumSort").as_str(),
        ));
        Self {
            motion,
            age: motion.age(ui.ctx(), revision),
            group,
            tile,
        }
    }
}

fn card_play_button(
    ui: &mut Ui,
    button: Rect,
    [opacity, progress]: [f32; 2],
    tile: bool,
    playing: bool,
    tint: Tint,
) -> egui::Response {
    if opacity == 0. {
        // egui hit-tests the preceding frame. Register the resting target even before hover.
        return ui::hit(
            ui,
            button,
            "transport",
            if playing { "Pause" } else { "Play" },
        );
    }
    ui.multiply_opacity(opacity);
    let first = ui.painter().circle_filled(
        button.center(),
        button.width() / 2.,
        Color32::from_black_alpha(198),
    );
    let play = ui::play_big(ui, button, playing, tint);
    if progress != 1. {
        let scale = egui::lerp((if tile { 0.85 } else { 0.9 })..=1., progress);
        let down = if tile { 0. } else { 10. * (1. - progress) };
        let offset = button.center().to_vec2() * (1. - scale) + vec2(0., down);
        let transform = egui::emath::TSTransform::new(offset, scale);
        // Scale the glow and icon with the button, keeping its hit target and scroll clip fixed.
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(ui.layer_id());
            for i in first.0..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(i), |s| s.shape.transform(transform));
            }
        });
    }
    play
}

fn draw(
    ui: &mut Ui,
    v: &mut View<'_>,
    r: Rect,
    card: &Card,
    entry: &Entrance,
    i: usize,
    list: RowList<'_>,
) {
    if !ui.is_rect_visible(r.expand2(vec2(0., 14.))) {
        return;
    }
    let tile = entry.tile;
    let appear = entry.motion.card(ui.ctx(), entry.age, i, tile);
    let r = r.translate(vec2(0., 14. * (1. - appear)));
    let mut u = ui::child(ui, r.with_min_y(r.top() - 3.), entry.group.with(i));
    u.multiply_opacity(appear);
    let ctx = match &card.target {
        Target::Page(route) => Some(page_context(route, &card.title)),
        _ => None,
    };
    let now = match &card.target {
        Target::Track(id) => v.s.state.queue.current() == Some(id.as_str()),
        _ => ctx.as_ref().is_some_and(|c| is_now(v, c)),
    };
    let response =
        ui::hit(&mut u, r, "open", &card.title).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = u.rect_contains_pointer(r)
        || response.has_focus()
        || u.memory(|m| m.has_focus(u.scope_id().with("transport")));
    // a card lifts 3 px under the pointer, as in the web version
    let [highlight, rise, enlarge] = entry.motion.hover(u.ctx(), response.id, hover, tile);
    let (lift, zoom) = if tile {
        (0., 1.)
    } else {
        (3. * rise, 1. + 0.045 * enlarge)
    };
    let r = r.translate(vec2(0., -lift));
    let p = u.painter().clone();
    // the web version's colours: cards white at 1.8 % (5 % under the pointer), home tiles at 3 % with a hairline,
    // lit by the tint under the pointer
    let (fill, line) = if tile {
        (
            white(0.03).lerp_to_gamma(v.tint.ink(0.07), highlight),
            pal().hair.lerp_to_gamma(v.tint.ink(0.25), highlight),
        )
    } else {
        (
            white(egui::lerp(0.018..=0.05, highlight)),
            Color32::TRANSPARENT.lerp_to_gamma(pal().hair2, highlight),
        )
    };
    p.rect(
        r,
        0,
        fill,
        (1., if now { v.tint.ink(0.35) } else { line }),
        StrokeKind::Inside,
    );
    let side = if tile {
        r.height() - 2.
    } else {
        r.width() - 26.
    };
    let cover = Rect::from_min_size(
        r.min + Vec2::splat(if tile { 1. } else { 13. }),
        Vec2::splat(side),
    );
    art(
        &p,
        cover,
        &card.art,
        Sleeve {
            round: !tile && matches!(card.target, Target::Page(Route::Artist(_))),
            size: if tile { Size::Small } else { Size::Medium },
            zoom,
        },
        entry.motion,
        v,
    );
    if !tile
        && let Art::Cover(c) = &card.art
        && c.file.is_empty()
        && c.embedded.is_empty()
        && c.fallback.is_empty()
    {
        let initials: String = card
            .title
            .split(|c: char| !c.is_alphanumeric())
            .filter_map(|w| w.chars().next())
            .take(2)
            .flat_map(char::to_uppercase)
            .collect();
        let round = matches!(&card.target, Target::Page(Route::Artist(_)));
        let x = cover.left() + side * 0.07;
        let y = cover.bottom() - side * 0.05;
        let ink_rect = if round {
            cover
                .with_min_x(cover.left() + side * 0.17)
                .with_max_y(cover.bottom() - side * 0.09)
        } else {
            cover
        };
        p.with_clip_rect(ink_rect.intersect(p.clip_rect())).text(
            pos2(x, y),
            egui::Align2::LEFT_BOTTOM,
            initials,
            font("HUD", side * 0.15),
            v.tint.ink(0.75),
        );
    }
    let button = if tile {
        clip_label(
            &u,
            area(
                cover.right() + 14.,
                r.top(),
                (r.width() - 125.).max(1.),
                r.height(),
            ),
            &card.title,
            "Strong",
            13.,
            if now { v.tint.ink(1.) } else { pal().text },
        );
        Rect::from_center_size(pos2(r.right() - 31., r.center().y), Vec2::splat(38.))
    } else {
        clip_label(
            &u,
            area(cover.left(), cover.bottom() + 10., side, 20.),
            &card.title,
            "Strong",
            13.5,
            if now { v.tint.ink(1.) } else { pal().text },
        );
        clip_label(
            &u,
            area(cover.left(), cover.bottom() + 33., side, 16.),
            &card.subtitle,
            "Mono",
            11.5,
            pal().faint,
        );
        Rect::from_min_size(cover.right_bottom() - Vec2::splat(52.), Vec2::splat(44.))
    };
    let visibility = entry
        .motion
        .play_button(u.ctx(), response.id, hover, now, tile);
    let play_button = card_play_button(
        &mut u,
        button,
        visibility,
        tile,
        now && v.st.playing,
        v.tint,
    );
    let fab = play_button.clicked();
    let menu_at = ui::menus::menu_pos(&response).or_else(|| ui::menus::menu_pos(&play_button));
    if let Some(at) = menu_at
        && let Some(ctx) = &ctx
        && matches!(
            card.target,
            Target::Page(Route::Album(_) | Route::Artist(_))
        )
    {
        ui::menus::track_menu(
            v.s.models.context_ids(ctx),
            at,
            ui::menus::Origin {
                ctx: Some(ctx.clone()),
                ..Default::default()
            },
        );
    }
    if !fab && !response.clicked() {
        return;
    }
    match &card.target {
        Target::Page(route) if !fab => v.go(route.clone()),
        Target::Page(_) => {
            let ctx = ctx.unwrap();
            play(v, &v.s.models.context_ids(&ctx), ctx, false, false);
        }
        Target::Track(id) => {
            if now {
                v.s.toggle(v.player);
            } else if let Some((ids, ctx)) = list
                && let Some(i) = ids.iter().position(|s| s == id)
            {
                v.s.play_ids(v.player, ids, i as isize, ctx.clone());
            }
        }
        Target::Shuffle => play(
            v,
            &v.s.models.songs.clone(),
            page_context(&Route::Songs, "All songs"),
            true,
            false,
        ),
    }
}

pub fn grid<'a>(
    ui: &mut Ui,
    v: &mut View<'_>,
    cards: impl IntoIterator<Item = &'a Card>,
    tile: bool,
) {
    let (min, gap) = if tile { (250., 10.) } else { (168., 18.) };
    let width = ui.available_width();
    let cols = (((width + gap) / (min + gap)).floor() as usize).max(1);
    let w = (width - gap * (cols - 1) as f32) / cols as f32;
    let h = if tile { 62. } else { w + 48. };
    let mut row = Rect::NOTHING;
    let entry = Entrance::new(ui, v, ui.next_auto_id().with("card grid"), tile);
    for (i, card) in cards.into_iter().enumerate() {
        if i % cols == 0 {
            if i > 0 {
                ui.add_space((gap - ui.spacing().item_spacing.y).max(0.));
            }
            row = ui.allocate_space(vec2(width, h)).1;
        }
        let rect = area(row.left() + (i % cols) as f32 * (w + gap), row.top(), w, h);
        draw(ui, v, rect, card, &entry, i, None);
    }
}
/// One line of cards `card_w` wide, drawn as the grid draws them: a page of one of the Albums page's shelves.
pub fn strip<'a>(
    ui: &mut Ui,
    v: &mut View<'_>,
    id: Id,
    cards: impl IntoIterator<Item = &'a Card>,
    card_w: f32,
    gap: f32,
) {
    let h = card_w + 48.;
    let line = ui.allocate_space(vec2(ui.available_width(), h)).1;
    let entry = Entrance::new(ui, v, id, false);
    for (i, card) in cards.into_iter().enumerate() {
        let rect = area(
            line.left() + i as f32 * (card_w + gap),
            line.top(),
            card_w,
            h,
        );
        draw(ui, v, rect, card, &entry, i, None);
    }
}
pub fn row<'a>(
    ui: &mut Ui,
    v: &mut View<'_>,
    title: &str,
    cards: impl IntoIterator<Item = &'a Card>,
    link: Option<Route>,
    list: RowList<'_>,
) {
    let mut cards = cards.into_iter().peekable();
    if cards.peek().is_none() {
        return;
    }
    section(ui, title, link, v);
    egui::ScrollArea::horizontal()
        .id_salt(title)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            // room for a card to lift into
            ui.add_space(4.);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.;
                let entry = Entrance::new(ui, v, ui.scope_id().with(title), false);
                for (i, card) in cards.enumerate() {
                    let (_, r) = ui.allocate_space(vec2(168., 216.));
                    draw(ui, v, r, card, &entry, i, list);
                }
            });
        });
    ui.add_space(6.);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_receives_a_click_on_the_first_hover_frame() {
        let ctx = egui::Context::default();
        let card = area(20., 20., 170., 218.);
        let button = area(126., 126., 44., 44.);
        let pos = button.center_top() + vec2(0., 1.);
        let frame = |events| {
            let mut clicked = (false, false);
            let out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let open = ui::hit(ui, card, "open", "Card");
                    let play = card_play_button(ui, button, [0.; 2], false, false, Tint::Mono);
                    clicked = (open.clicked(), play.clicked());
                },
            );
            out.drop_without_applying_deltas();
            clicked
        };
        frame(vec![]);
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(
            frame(vec![
                egui::Event::PointerMoved(pos),
                press(true),
                press(false)
            ]),
            (false, true)
        );
    }
}
