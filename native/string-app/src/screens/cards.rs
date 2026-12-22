use super::library::{clip_label, page_context, page_is_now, play, section};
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
use string_core::queue::SongId;
use std::sync::{Arc, LazyLock};

#[derive(Clone)]
pub enum Art {
    Cover(Arc<CoverSource>),
    Mosaic(Vec<Arc<CoverSource>>),
    Heart,
    Shuffle,
}
#[derive(Clone)]
pub enum Target {
    Page(Route),
    Track(SongId),
    Shuffle,
}
#[derive(Clone)]
pub struct Card {
    pub target: Target,
    pub title: Arc<str>,
    pub subtitle: String,
    pub art: Art,
}

/// Shelves change the caption only. Their titles, targets and covers
/// belong to the library index for the entire life of the grid.
#[derive(Clone, Copy)]
pub struct Captioned<'a> {
    pub card: &'a Card,
    pub subtitle: &'a str,
}
impl<'a> From<&'a Card> for Captioned<'a> {
    fn from(card: &'a Card) -> Self {
        Self {
            card,
            subtitle: &card.subtitle,
        }
    }
}
impl Card {
    pub fn page(route: Route, title: impl Into<Arc<str>>, subtitle: String, art: Art) -> Self {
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
    let circle = CircleCover::new(r, texture, zoom, color, ui::half_pixel(p.ctx()));
    if p.opacity() < 1.0 {
        // The painter edits the vertex colors in place during a page fade.
        p.add(circle.mesh());
    } else {
        p.add(Shape::Mesh(circle.cached(p.ctx())));
    }
}

// A stationary Artists page otherwise recreates 195 vertices and 864
// indices for each visible cover on every pass. Store only the geometry,
// never a texture handle. Exact float bits distinguish even subpixel motion.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CircleCover {
    center: [u32; 2],
    width: u32,
    texture: egui::TextureId,
    zoom: u32,
    color: Color32,
    /// How far the edge fades to either side of the circle.
    fade: u32,
}

#[derive(Default)]
struct CircleBuilder;
impl egui::cache::ComputerMut<CircleCover, (CircleCover, Arc<Mesh>)> for CircleBuilder {
    fn compute(&mut self, key: CircleCover) -> (CircleCover, Arc<Mesh>) {
        (key, Arc::new(key.mesh()))
    }
}

impl CircleCover {
    fn new(r: Rect, texture: egui::TextureId, zoom: f32, color: Color32, fade: f32) -> Self {
        Self {
            center: <[f32; 2]>::from(r.center()).map(f32::to_bits),
            width: r.width().to_bits(),
            texture,
            zoom: zoom.to_bits(),
            color,
            fade: fade.to_bits(),
        }
    }

    fn cached(self, ctx: &egui::Context) -> Arc<Mesh> {
        type Circles = egui::cache::FrameCache<(CircleCover, Arc<Mesh>), CircleBuilder>;
        ctx.memory_mut(|m| {
            // FrameCache drops unused entries after one pass. It keys by
            // hash alone, so also check the exact inputs before reuse.
            let (key, mesh) = m.caches.cache::<Circles>().get(self);
            if *key == self {
                mesh.clone()
            } else {
                Arc::new(self.mesh())
            }
        })
    }

    fn mesh(self) -> Mesh {
        let center = egui::Pos2::from(self.center.map(f32::from_bits));
        let radius = f32::from_bits(self.width) * 0.5;
        let fade = f32::from_bits(self.fade).min(radius);
        let zoom = f32::from_bits(self.zoom);
        let color = self.color;
        // Retain the original endpoint at 2π including its floating-point
        // rounding. Only the center, radius, zoom and color vary by frame.
        static DIRECTIONS: LazyLock<[Vec2; 97]> = LazyLock::new(|| {
            std::array::from_fn(|i| Vec2::angled(i as f32 * std::f32::consts::TAU / 96.))
        });
        let mut mesh = Mesh::with_texture(self.texture);
        mesh.reserve_vertices(195);
        mesh.reserve_triangles(288);
        let uv_center = pos2(0.5, 0.5);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: center,
            uv: uv_center,
            color,
        });
        let uv_radius = 0.5 / zoom;
        let inner = 1. - fade / radius;
        for (i, &dir) in DIRECTIONS.iter().enumerate() {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: center + dir * (radius - fade),
                uv: uv_center + dir * (uv_radius * inner),
                color,
            });
            mesh.vertices.push(egui::epaint::Vertex {
                pos: center + dir * (radius + fade),
                uv: uv_center + dir * uv_radius,
                color: Color32::TRANSPARENT,
            });
            if i > 0 {
                let b = 2 * i as u32 + 1;
                mesh.add_triangle(0, b - 2, b);
                mesh.add_triangle(b - 2, b - 1, b);
                mesh.add_triangle(b, b - 1, b + 1);
            }
        }
        mesh
    }
}
/// A liked heart: filled, with a soft glow around it (the player bar's and the song rows').
pub fn lit_heart(p: &Painter, r: Rect, t: Tint) {
    let w = r.width();
    crate::ui::glow(p, r.shrink(w * 0.12), w * 0.3, w * 0.75, t.ink(0.5));
    heart(p, r, t);
}
pub fn heart(p: &Painter, r: Rect, t: Tint) {
    // Each point with its direction from the middle, along which the edge fades.
    static OUTLINE: LazyLock<[(Vec2, Vec2); 65]> = LazyLock::new(|| {
        std::array::from_fn(|i| {
            let a = i as f32 * std::f32::consts::TAU / 64.;
            let x = 16. * a.sin().powi(3);
            let y = 13. * a.cos() - 5. * (2. * a).cos() - 2. * (3. * a).cos() - (4. * a).cos();
            let point = vec2(x, -y - 2.);
            (point, point.normalized())
        })
    });
    // A triangle fan preserves the notch at the top of the heart.
    let (center, scale, color) = (r.center(), r.width() / 32., t.ink(1.));
    let fade = ui::half_pixel(p.ctx());
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(131);
    mesh.reserve_triangles(192);
    mesh.colored_vertex(center, color);
    for (i, &(point, out)) in OUTLINE.iter().enumerate() {
        mesh.colored_vertex(center + point * scale - out * fade, color);
        mesh.colored_vertex(center + point * scale + out * fade, Color32::TRANSPARENT);
        if i > 0 {
            let b = 2 * i as u32 + 1;
            mesh.add_triangle(0, b - 2, b);
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b, b - 1, b + 1);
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
            let opacity = if !c.has_image() {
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
                ui::images::paint(p, img.cover.id(), r, uv, color);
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
    Captioned { card, subtitle }: Captioned<'_>,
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
    let now = match &card.target {
        Target::Track(id) => v.s.state.queue.current() == Some(id.as_str()),
        Target::Page(route) => page_is_now(v, route),
        Target::Shuffle => false,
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
        && !c.has_image()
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
            subtitle,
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
        && let Target::Page(route @ (Route::Album(_) | Route::Artist(_))) = &card.target
    {
        let ctx = page_context(route, &card.title);
        ui::menus::track_menu(
            v.s.models.context_ids(&ctx),
            at,
            ui::menus::Origin {
                ctx: Some(ctx),
                ..Default::default()
            },
        );
    }
    if !fab && !response.clicked() {
        return;
    }
    match &card.target {
        Target::Page(route) if !fab => v.go(route.clone()),
        Target::Page(route) => {
            let ctx = page_context(route, &card.title);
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

pub fn grid<'a, T: Into<Captioned<'a>>>(
    ui: &mut Ui,
    v: &mut View<'_>,
    cards: impl IntoIterator<Item = T, IntoIter: ExactSizeIterator>,
    tile: bool,
) {
    let (min, gap) = if tile { (250., 10.) } else { (168., 18.) };
    let width = ui.available_width();
    let cols = (((width + gap) / (min + gap)).floor() as usize).max(1);
    let w = (width - gap * (cols - 1) as f32) / cols as f32;
    let h = if tile { 62. } else { w + 48. };
    let entry = Entrance::new(ui, v, ui.next_auto_id().with("card grid"), tile);
    let mut cards = cards.into_iter();
    let len = cards.len();
    let mut next = 0;
    grid_rows(ui, vec2(width, h), gap, len.div_ceil(cols), |ui, row, n| {
        let start = n * cols;
        for i in start..len.min(start + cols) {
            let card = cards.nth(i - next).expect("card in a visible row");
            next = i + 1;
            let rect = area(row.left() + (i - start) as f32 * (w + gap), row.top(), w, h);
            draw(ui, v, rect, card.into(), &entry, i, None);
        }
    });
}

/// Keep the same layout, ID sequence and 14-point entrance margin as draw.
/// Entirely off-screen rows need neither a card lookup nor a child UI.
fn grid_rows(
    ui: &mut Ui,
    size: Vec2,
    gap: f32,
    count: usize,
    mut visit: impl FnMut(&mut Ui, Rect, usize),
) {
    use egui::emath::GuiRounding;
    let clip = ui.clip_rect().expand(16.);
    let spacing = ui.spacing().item_spacing.y;
    let extra = (gap - spacing).max(0.).round_ui();
    let layout = ui.layout();
    let vertical = layout.main_dir == egui::Direction::TopDown
        && !layout.main_wrap
        && !layout.main_justify
        && layout.main_align == egui::Align::Min;
    let stride = size.y + spacing + extra;
    // egui rounds each edge to 1/32 point. When the step is exact and
    // the whole run fits the 24-bit mantissa we can jump in one operation.
    // Otherwise repeat only the two rounded y-coordinate additions.
    let exact = size.y == size.y.round_ui()
        && spacing == spacing.round_ui()
        && ui.cursor().top().abs() + count as f32 * stride < 524_288.;
    let mut n = 0;
    while n < count {
        if n > 0 {
            ui.add_space(extra);
        }
        let row = ui.allocate_space(size).1;
        let before = row.bottom() < clip.top();
        let after = row.top() > clip.bottom();
        if !before && !after {
            visit(ui, row, n);
        }
        n += 1;
        if !vertical || n == count || !(before || after) {
            continue;
        }
        let mut last = row;
        let first = n;
        if exact {
            let skip = if after {
                count - n
            } else {
                ((clip.top() - row.bottom()) / stride).floor() as usize
            }
            .min(count - n);
            last = row.translate(vec2(0., skip as f32 * stride));
            n += skip;
        } else {
            while n < count {
                let top = (last.bottom() + spacing + extra).round_ui();
                let bottom = (top + size.y).round_ui();
                if !after && bottom >= clip.top() {
                    break;
                }
                last.min.y = top;
                last.max.y = bottom;
                n += 1;
            }
        }
        if n != first {
            ui.advance_cursor_after_rect(last);
            ui.skip_ahead_auto_ids(n - first - 1);
        }
    }
}
/// One line of cards `card_w` wide, drawn as the grid draws them: a page of one of the Albums page's shelves.
pub fn strip<'a>(
    ui: &mut Ui,
    v: &mut View<'_>,
    id: Id,
    cards: impl IntoIterator<Item = Captioned<'a>>,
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
                    draw(ui, v, r, card.into(), &entry, i, list);
                }
            });
        });
    ui.add_space(6.);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_heart_fades_out_over_its_last_pixel() {
        let ctx = egui::Context::default();
        let r = area(20., 20., 13., 13.);
        let output = ctx.run_ui(Default::default(), |ui| heart(ui.painter(), r, Tint::Mono));
        let mesh = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Mesh(m) => Some(m.clone()),
                _ => None,
            })
            .expect("the heart");
        // Its lowest point is 15 of the outline's 32 units under the middle.
        let tip = r.center().y + 15. * 13. / 32.;
        let lowest = |clear: bool| {
            let ink = mesh.vertices.iter().filter(|v| (v.color.a() == 0) == clear);
            ink.map(|v| v.pos.y).fold(0., f32::max)
        };
        assert!((lowest(false) - (tip - 0.5)).abs() < 0.01, "solid to {}", lowest(false));
        assert!((lowest(true) - (tip + 0.5)).abs() < 0.01, "clear by {}", lowest(true));
        output.drop_without_applying_deltas();
    }

    #[test]
    fn round_pictures_fade_out_over_their_last_pixel() {
        let r = area(20., 20., 128., 128.);
        let mesh = CircleCover::new(r, egui::TextureId::Managed(3), 1., Color32::WHITE, 0.5).mesh();
        let far = |v: &egui::epaint::Vertex| (v.pos - r.center()).length();
        let edge = mesh.vertices.iter().map(far).fold(0., f32::max);
        assert!((edge - 64.5).abs() < 0.01, "half a pixel past the circle, not {edge}");
        for v in &mesh.vertices {
            let clear = far(v) > 64.;
            assert_eq!(v.color.a(), if clear { 0 } else { 255 }, "at {}", far(v));
        }
    }

    #[test]
    fn circles_keep_exact_vertices_and_expire_when_the_card_leaves() {
        let ctx = egui::Context::default();
        let r = area(32.25, -19.75, 127.375, 127.375);
        let texture = egui::TextureId::Managed(34);
        let color = Color32::from_rgba_unmultiplied(230, 230, 230, 183);
        let zoom = 1.013;
        let cover = CircleCover::new(r, texture, zoom, color, 0.5);
        let first = cover.cached(&ctx);
        assert_eq!(first.texture_id, texture);
        assert_eq!(first.vertices.len(), 195);
        assert_eq!(first.indices.len(), 864);
        assert_eq!(first.vertices[0].pos, r.center());
        assert_eq!(first.vertices[0].uv, pos2(0.5, 0.5));
        for i in 0..=96 {
            let dir = Vec2::angled(i as f32 * std::f32::consts::TAU / 96.);
            let radius = r.width() * 0.5;
            let [vertex, edge] = [first.vertices[2 * i + 1], first.vertices[2 * i + 2]];
            assert_eq!(vertex.pos, r.center() + dir * (radius - 0.5));
            assert_eq!(vertex.uv, pos2(0.5, 0.5) + dir * (0.5 / zoom * (1. - 0.5 / radius)));
            assert_eq!(vertex.color, color);
            assert_eq!(edge.pos, r.center() + dir * (radius + 0.5));
            assert_eq!(edge.uv, pos2(0.5, 0.5) + dir * (0.5 / zoom));
            assert_eq!(edge.color, Color32::TRANSPARENT);
            if i > 0 {
                let b = 2 * i as u32 + 1;
                assert_eq!(
                    &first.indices[(i - 1) * 9..i * 9],
                    &[0, b - 2, b, b - 2, b - 1, b, b, b - 1, b + 1]
                );
            }
        }
        ctx.memory_mut(|m| m.caches.update());
        assert!(Arc::ptr_eq(&first, &cover.cached(&ctx)));
        for changed in [
            CircleCover::new(r.translate(vec2(0., 0.125)), texture, zoom, color, 0.5),
            CircleCover::new(r.expand(0.125), texture, zoom, color, 0.5),
            CircleCover::new(r, egui::TextureId::Managed(35), zoom, color, 0.5),
            CircleCover::new(r, texture, zoom.next_up(), color, 0.5),
            CircleCover::new(r, texture, zoom, Color32::WHITE, 0.5),
            CircleCover::new(r, texture, zoom, color, 0.25),
        ] {
            let mesh = changed.cached(&ctx);
            assert!(!Arc::ptr_eq(&first, &mesh));
            assert_eq!(*mesh, changed.mesh());
        }
        let weak = Arc::downgrade(&first);
        drop(first);
        ctx.memory_mut(|m| m.caches.update());
        assert!(weak.upgrade().is_some());
        ctx.memory_mut(|m| m.caches.update());
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn skipped_rows_match_full_layout_at_scroll_edges_and_fractional_widths() {
        let ctx = egui::Context::default();
        let out = ctx.run_ui(Default::default(), |root| {
            for (h, gap, spacing, count) in [
                (62., 10., 0., 3),
                (217., 18., 6., 27),
                (239.75, 18., 6., 1500),
                (247.33333, 18., 6., 1786),
                (217.015625, 18., 6.1, 701),
                (217.984375, 18., 7.25, 7300),
                (270.625, 18., 21., 9000),
            ] {
                let size = vec2(1307.2, h);
                for fraction in [0., 0.03, 0.54, 0.99, 1.] {
                    for adjust in [-14.03125, 0., 14., 14.03125] {
                        let top = 133.375 - (h + gap) * count as f32 * fraction + adjust;
                        let run = |fast| {
                            let mut ui = Ui::new(
                                root.ctx().clone(),
                                Id::unique("test grid"),
                                egui::UiBuilder::new()
                                    .max_rect(area(27.1, top, 1307.2, 5000.))
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            ui.spacing_mut().item_spacing.y = spacing;
                            ui.set_clip_rect(area(21., 133.375, 1316., 702.));
                            let mut drawn = Vec::new();
                            let mut visit = |ui: &mut Ui, row: Rect, i| {
                                let card = area(row.left(), row.top(), 172., h);
                                if ui.is_rect_visible(card.expand2(vec2(0., 14.))) {
                                    drawn.push((i, card, ui.next_auto_id()));
                                    ui.skip_ahead_auto_ids(3);
                                }
                            };
                            if fast {
                                grid_rows(&mut ui, size, gap, count, visit);
                            } else {
                                for i in 0..count {
                                    if i > 0 {
                                        ui.add_space((gap - spacing).max(0.));
                                    }
                                    let row = ui.allocate_space(size).1;
                                    visit(&mut ui, row, i);
                                }
                            }
                            (drawn, ui.min_rect(), ui.cursor(), ui.next_auto_id())
                        };
                        assert_eq!(run(true), run(false), "h={h} top={top} spacing={spacing}");
                    }
                }
            }
        });
        out.drop_without_applying_deltas();
    }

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
