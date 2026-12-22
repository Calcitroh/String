//! A record drawn for any song: black vinyl with fine grooves, a smooth run-out and a polished lip, made once as a
//! picture (with mipmaps, so it stays smooth at any size) and turned by `angle` (radians, clockwise), the song's cover
//! as its label; a soft shadow under it and a sheen that stays where the light is while the record turns. The week's
//! recap presses the whole week into one: each day a band of grooves as wide as its listening, Monday at the edge,
//! smooth lands between the days.

use crate::theme::*;
use egui::{
    Color32, ColorImage, Context, Mesh, Painter, Pos2, Rect, Shape, TextureFilter, TextureHandle,
    TextureId, TextureOptions, Vec2, emath::Rot2, epaint::Vertex, pos2, vec2,
};
use std::{f32::consts::TAU, sync::Mutex};

const SEGMENTS: usize = 64;
const DISC_SEGMENTS: usize = 160;
static RIM: std::sync::LazyLock<[Vec2; DISC_SEGMENTS + 1]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|i| Vec2::angled(TAU * i as f32 / DISC_SEGMENTS as f32))
});
/// The label's share of the radius on a plain record.
pub const LABEL: f32 = 0.4;
const WEEK_LABEL: f32 = 0.34;
/// The light falls along this axis (radians): the grooves catch it in two opposite wedges.
pub const SHEEN_AXIS: f32 = -0.75;
/// Where the light comes from, for the lip's highlight: the upper left.
const LIGHT: f32 = -2.3;

/// The label: the cover cut round, turned `angle` (the same mapping as the sidebar's logo disc), its edge fading out
/// `fade` either side of `r`.
pub fn label_mesh(c: Pos2, r: f32, texture: TextureId, angle: f32, fade: f32) -> Mesh {
    static EDGE: std::sync::LazyLock<[Vec2; SEGMENTS]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|i| Vec2::angled(TAU * i as f32 / SEGMENTS as f32))
    });
    let rot = Rot2::from_angle(-angle);
    let mid = pos2(0.5, 0.5);
    let mut mesh = Mesh::with_texture(texture);
    mesh.reserve_vertices(2 * SEGMENTS + 1);
    mesh.reserve_triangles(3 * SEGMENTS);
    mesh.vertices.push(Vertex {
        pos: c,
        uv: mid,
        color: Color32::WHITE,
    });
    let fade = fade.min(r);
    for (i, &v) in EDGE.iter().enumerate() {
        mesh.vertices.push(Vertex {
            pos: c + v * (r - fade),
            uv: mid + rot * v * (0.5 - 0.5 * fade / r),
            color: Color32::WHITE,
        });
        mesh.vertices.push(Vertex {
            pos: c + v * (r + fade),
            uv: mid + rot * v * 0.5,
            color: Color32::TRANSPARENT,
        });
        let a = 1 + 2 * i as u32;
        let b = 1 + 2 * ((i + 1) % SEGMENTS) as u32;
        mesh.add_triangle(0, a, b);
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(b, a + 1, b + 1);
    }
    mesh
}

/// The ring of a disc picture between `inner` and 1 (fractions of the radius), turned `angle`.
fn ring(c: Pos2, r: f32, inner: f32, texture: TextureId, angle: f32) -> Mesh {
    let rot = Rot2::from_angle(-angle);
    let mid = pos2(0.5, 0.5);
    let mut mesh = Mesh::with_texture(texture);
    mesh.reserve_vertices(2 * (DISC_SEGMENTS + 1));
    mesh.reserve_triangles(2 * DISC_SEGMENTS);
    for (i, &v) in RIM.iter().enumerate() {
        for f in [1., inner] {
            mesh.vertices.push(Vertex {
                pos: c + v * r * f,
                uv: mid + rot * v * 0.5 * f,
                color: Color32::WHITE,
            });
        }
        if i > 0 {
            let b = (2 * i) as u32;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    mesh
}

/// The week's bands (outer, inner radius), Monday first at the edge, each as wide as its day's share of the week.
pub fn week_bands(r: f32, label: f32, days: &[f64; 7]) -> Vec<(f32, f32)> {
    bands(r, label, days)
}

/// Bands (outer, inner radius) for any list of weights, the first at the edge, each as wide as its share of them all.
pub fn bands(r: f32, label: f32, weights: &[f64]) -> Vec<(f32, f32)> {
    let (outer, inner) = (r - 4., r * label + 6.);
    let total: f64 = weights.iter().sum();
    let mut at = outer;
    weights
        .iter()
        .map(|s| {
            let w = if total > 0. {
                ((outer - inner) as f64 * s / total) as f32
            } else {
                0.
            };
            let band = (at, at - w);
            at -= w;
            band
        })
        .collect()
}

/// A number from 0 to 1 for a groove, so each ring is a little different.
fn hash(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B1);
    x ^= x >> 15;
    x = x.wrapping_mul(0x85EB_CA77);
    x ^= x >> 13;
    (x & 0xffff) as f32 / 65535.
}

/// Black vinyl as an `n`×`n` picture: grooves with a little ring-to-ring variation, a smooth run-out with its lock
/// groove by the label, a lead-in and a polished lip; clear outside the disc. With `bands` (outer, inner, as fractions
/// of the radius) the days are pressed apart by smooth dark lands, the `lit` one's grooves brighter.
pub fn vinyl_pixels(
    n: usize,
    label: f32,
    bands: Option<&[(f32, f32)]>,
    lit: Option<usize>,
) -> ColorImage {
    let half = n as f32 / 2.;
    let px = 1. / half;
    let pitch = 2.3 * px;
    let mut pixels = vec![Color32::TRANSPARENT; n * n];
    for y in 0..n {
        for x in 0..n {
            let dx = (x as f32 + 0.5 - half) / half;
            let dy = (y as f32 + 0.5 - half) / half;
            let r = dx.hypot(dy);
            if r > 1. + px {
                continue;
            }
            let alpha = ((1. - r) / px + 0.5).clamp(0., 1.);
            let v = if r < label + 0.012 {
                8.
            } else if r < label + 0.06 {
                if (r - (label + 0.035)).abs() < px * 1.2 {
                    4.
                } else {
                    11.
                }
            } else if r > 0.975 {
                let t = (r - 0.975) / 0.025;
                14. + 18. * (1. - (t - 0.55).abs() * 2.).max(0.)
            } else if r > 0.955 {
                12.
            } else {
                let g = 0.5 + 0.5 * ((r / pitch).fract() * TAU).sin();
                let mut v = 8. + 9. * g * (0.65 + 0.35 * hash((r / pitch) as u32));
                if let Some(bands) = bands {
                    let day = bands.iter().position(|(o, i)| r <= *o && r > *i);
                    let land = bands
                        .iter()
                        .any(|(o, i)| o > i && (r - i).abs() < px * 2.5 && *i > label + 0.06);
                    if land {
                        v = 4.;
                    } else if day.is_none() {
                        v = 10.;
                    } else if day == lit {
                        v += 6.;
                    }
                }
                v
            };
            let c = v.clamp(0., 250.) as u8;
            pixels[y * n + x] = Color32::from_rgba_unmultiplied(c, c, c + 1, (alpha * 255.) as u8);
        }
    }
    ColorImage::new([n, n], pixels)
}

/// The light on a record, as white of varying strength: two opposite wedges across the grooves and a highlight along
/// the lip on the side the light comes from. It stays put while the record turns under it.
pub fn sheen_pixels(n: usize, label: f32) -> ColorImage {
    let half = n as f32 / 2.;
    let mut pixels = vec![Color32::TRANSPARENT; n * n];
    for y in 0..n {
        for x in 0..n {
            let dx = (x as f32 + 0.5 - half) / half;
            let dy = (y as f32 + 0.5 - half) / half;
            let (r, theta) = (dx.hypot(dy), dy.atan2(dx));
            if r > 1. {
                continue;
            }
            let mut a = 0.;
            if r > label + 0.06 && r < 0.975 {
                a += (2. * (theta - SHEEN_AXIS)).cos().max(0.).powi(6) * 30. * (0.55 + 0.45 * r);
            }
            if r > 0.97 {
                let edge = 1. - ((r - 0.988) / 0.014).abs().min(1.);
                a += (theta - LIGHT).cos().max(0.) * 70. * edge;
            }
            pixels[y * n + x] = Color32::from_rgba_unmultiplied(255, 255, 255, a.min(255.) as u8);
        }
    }
    ColorImage::new([n, n], pixels)
}

/// Each picture is made once (the week's for its own days) and kept; the last few stay.
static TEXTURES: Mutex<Vec<(String, TextureHandle)>> = Mutex::new(Vec::new());
fn texture(ctx: &Context, key: String, make: impl FnOnce() -> ColorImage) -> TextureId {
    let mut all = TEXTURES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, t)) = all.iter().find(|(k, _)| *k == key) {
        return t.id();
    }
    let options = TextureOptions {
        mipmap_mode: Some(TextureFilter::Linear),
        ..TextureOptions::LINEAR
    };
    let t = ctx.load_texture(&key, make(), options);
    let id = t.id();
    all.push((key, t));
    if all.len() > 16 {
        drop(all.remove(0));
    }
    id
}

/// A soft shadow under the record, the light being above it.
fn shadow(p: &Painter, c: Pos2, r: f32) {
    let c = c + vec2(0., r * 0.03);
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(2 * (DISC_SEGMENTS + 1));
    mesh.reserve_triangles(2 * DISC_SEGMENTS);
    for (i, &v) in RIM.iter().enumerate() {
        mesh.colored_vertex(c + v * r * 0.92, Color32::from_black_alpha(150));
        mesh.colored_vertex(c + v * r * 1.12, Color32::TRANSPARENT);
        if i > 0 {
            let b = (2 * i) as u32;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    p.add(Shape::mesh(mesh));
}

/// The disc: shadow, vinyl (its grooves shown from `reach` outwards, smooth black inside) and the light on it.
fn vinyl(p: &Painter, c: Pos2, r: f32, disc: TextureId, angle: f32, label: f32, reach: f32) {
    shadow(p, c, r);
    let reach = reach.clamp(label, 1.);
    if reach > label {
        p.circle_filled(c, r * reach, Color32::from_rgb(9, 9, 11));
    }
    p.add(Shape::mesh(ring(c, r, reach.min(0.999), disc, angle)));
    let sheen = texture(p.ctx(), format!("vinyl sheen {label}"), || {
        sheen_pixels(512, label)
    });
    p.image(
        sheen,
        Rect::from_center_size(c, Vec2::splat(2. * r)),
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        Color32::WHITE,
    );
}

/// The label: the cover with a paper edge, and the spindle hole in a thin metal ring.
fn label(p: &Painter, c: Pos2, lr: f32, texture: Option<TextureId>, angle: f32) {
    match texture {
        Some(t) => {
            let fade = super::half_pixel(p.ctx());
            p.add(Shape::mesh(label_mesh(c, lr, t, angle, fade)));
        }
        None => {
            p.circle_filled(c, lr, pal().panel2);
        }
    }
    p.circle_stroke(c, lr, (1.4, Color32::from_black_alpha(150)));
    p.circle_stroke(c, lr - 1.2, (0.8, Color32::from_white_alpha(16)));
    let hole = (lr * 0.08).max(2.5);
    p.circle_filled(c, hole * 1.9, Color32::from_black_alpha(70));
    p.circle_stroke(c, hole * 1.9, (1., Color32::from_white_alpha(40)));
    p.circle_filled(c, hole, pal().bg);
}

/// The vinyl picture's size for a disc of radius `r` points: about one texel per screen pixel (as the sidebar's logo
/// disc), so the fine grooves neither shimmer as it turns nor beat into rings when shrunk; in steps of 128.
fn size_for(p: &Painter, r: f32) -> usize {
    ((2. * r * p.ctx().pixels_per_point() / 128.).ceil() * 128.).clamp(128., 2048.) as usize
}

/// A record with `texture` on its label (`None`: a plain dark label).
pub fn paint(p: &Painter, c: Pos2, r: f32, texture: Option<TextureId>, angle: f32) {
    let n = size_for(p, r);
    let disc = self::texture(p.ctx(), format!("vinyl plain {n}"), || {
        vinyl_pixels(n, LABEL, None, None)
    });

    vinyl(p, c, r, disc, angle, LABEL, LABEL);
    label(p, c, r * LABEL, texture, angle);
}

/// The week pressed into one record: its days as bands (the `lit` day's grooves brighter), the label smaller.
pub fn paint_week(
    p: &Painter,
    c: Pos2,
    r: f32,
    days: &[f64; 7],
    lit: usize,
    texture: Option<TextureId>,
    angle: f32,
) {
    paint_week_pressed(p, c, r, days, lit, texture, angle, 1.);
}

/// `paint_week` while it is being pressed: grooves appear from the edge in (`pressed` 0 to 1).
#[allow(clippy::too_many_arguments)]
pub fn paint_week_pressed(
    p: &Painter,
    c: Pos2,
    r: f32,
    days: &[f64; 7],
    lit: usize,
    texture: Option<TextureId>,
    angle: f32,
    pressed: f32,
) {
    let n = size_for(p, r);
    let half = n as f32 / 2.;
    let bands: Vec<(f32, f32)> = week_bands(half, WEEK_LABEL, days)
        .into_iter()
        .map(|(o, i)| (o / half, i / half))
        .collect();
    let key = format!(
        "vinyl week {n} {:?} {lit}",
        bands
            .iter()
            .map(|(o, i)| ((o * 1000.) as u16, (i * 1000.) as u16))
            .collect::<Vec<_>>()
    );
    let disc = self::texture(p.ctx(), key, || {
        vinyl_pixels(n, WEEK_LABEL, Some(&bands), Some(lit))
    });
    let reach = 1. - (1. - WEEK_LABEL) * pressed.clamp(0., 1.);
    vinyl(p, c, r, disc, angle, WEEK_LABEL, reach);
    label(p, c, r * WEEK_LABEL, texture, angle);
}

/// The label's share of the radius on a listener's record.
pub const TRACKS_LABEL: f32 = 0.38;

/// A listener's record: their songs pressed as tracks, the first at the edge, each band as wide as its weight's share
/// (equal weights for songs known only by rank), the `lit` one's grooves brighter. No weights: plain grooves.
pub fn paint_tracks(
    p: &Painter,
    c: Pos2,
    r: f32,
    weights: &[f64],
    lit: Option<usize>,
    texture: Option<TextureId>,
) {
    let n = size_for(p, r);
    let half = n as f32 / 2.;
    let pressed: Vec<(f32, f32)> = bands(half, TRACKS_LABEL, weights)
        .into_iter()
        .map(|(o, i)| (o / half, i / half))
        .collect();
    let key = format!(
        "vinyl tracks {n} {:?} {lit:?}",
        pressed
            .iter()
            .map(|(o, i)| ((o * 1000.) as u16, (i * 1000.) as u16))
            .collect::<Vec<_>>()
    );
    let disc = self::texture(p.ctx(), key, || {
        vinyl_pixels(
            n,
            TRACKS_LABEL,
            (!pressed.is_empty()).then_some(&pressed[..]),
            lit,
        )
    });
    vinyl(p, c, r, disc, 0., TRACKS_LABEL, TRACKS_LABEL);
    label(p, c, r * TRACKS_LABEL, texture, 0.);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(im: &egui::ColorImage, r: f32, theta: f32) -> (u8, u8) {
        let n = im.size[0] as f32;
        let x = (n / 2. + theta.cos() * r * n / 2.) as usize;
        let y = (n / 2. + theta.sin() * r * n / 2.) as usize;
        let c = im.pixels[y * im.size[0] + x];
        (c.r().max(c.g()).max(c.b()), c.a())
    }

    #[test]
    fn vinyl_is_round_with_clear_corners() {
        let im = vinyl_pixels(256, 0.34, None, None);
        assert_eq!(im.pixels[0].a(), 0, "outside the disc shows what's behind");
        assert_eq!(light(&im, 0.7, 0.3).1, 255);
    }

    #[test]
    fn the_lip_shines_above_the_grooves() {
        let im = vinyl_pixels(512, 0.34, None, None);
        let grooves: u32 = (0..40)
            .map(|i| light(&im, 0.6 + i as f32 * 0.005, 1.).0 as u32)
            .sum::<u32>()
            / 40;
        assert!(
            light(&im, 0.988, 1.).0 as u32 > grooves + 4,
            "lip {:?}, grooves {grooves}",
            light(&im, 0.988, 1.)
        );
    }

    #[test]
    fn lands_part_the_day_bands() {
        let bands = [(0.97, 0.7), (0.7, 0.5)];
        let im = vinyl_pixels(1024, 0.34, Some(&bands), Some(0));
        let land = light(&im, 0.7, 0.5).0;
        let lit: u32 = (0..20)
            .map(|i| light(&im, 0.8 + i as f32 * 0.004, 0.5).0 as u32)
            .sum::<u32>()
            / 20;
        let plain: u32 = (0..20)
            .map(|i| light(&im, 0.55 + i as f32 * 0.004, 0.5).0 as u32)
            .sum::<u32>()
            / 20;
        assert!(
            (land as u32) < plain,
            "a land is smooth and dark: {land} vs {plain}"
        );
        assert!(
            lit > plain,
            "the lit day's grooves are brighter: {lit} vs {plain}"
        );
    }

    #[test]
    fn the_sheen_lies_in_two_opposite_wedges() {
        let im = sheen_pixels(256, 0.34);
        let along = light(&im, 0.7, SHEEN_AXIS).1;
        let across = light(&im, 0.7, SHEEN_AXIS + std::f32::consts::FRAC_PI_2).1;
        let opposite = light(&im, 0.7, SHEEN_AXIS + std::f32::consts::PI).1;
        assert!(
            along > across + 10 && opposite > across + 10,
            "{along} {across} {opposite}"
        );
    }

    #[test]
    fn the_label_fades_out_over_its_last_pixel() {
        let c = pos2(100., 100.);
        let mesh = label_mesh(c, 50., egui::TextureId::Managed(7), 0.3, 0.5);
        let far = |v: &Vertex| (v.pos - c).length();
        let edge = mesh.vertices.iter().map(far).fold(0., f32::max);
        assert!((edge - 50.5).abs() < 0.01, "half a pixel past the label, not {edge}");
        for v in &mesh.vertices {
            let clear = far(v) > 50.;
            assert_eq!(v.color.a(), if clear { 0 } else { 255 }, "at {}", far(v));
        }
    }

    #[test]
    fn label_turns_with_the_angle() {
        let c = pos2(100., 100.);
        let r = 50.;
        let tex = egui::TextureId::Managed(7);
        // the vertex whose picture point is the top middle of the cover
        let top = |mesh: &Mesh| {
            mesh.vertices
                .iter()
                .skip(1)
                .min_by(|a, b| {
                    let da = (a.uv - pos2(0.5, 0.)).length();
                    let db = (b.uv - pos2(0.5, 0.)).length();
                    da.total_cmp(&db)
                })
                .unwrap()
                .pos
        };
        let still = label_mesh(c, r, tex, 0., 0.5);
        let p = top(&still);
        assert!(
            (p - pos2(100., 50.)).length() < 1.5,
            "upright: the top of the picture is at the top, {p:?}"
        );
        let turned = label_mesh(c, r, tex, std::f32::consts::FRAC_PI_2, 0.5);
        let p = top(&turned);
        assert!(
            (p - pos2(150., 100.)).length() < 1.5,
            "a quarter turn clockwise puts it on the right, {p:?}"
        );
        assert_eq!(still.texture_id, tex);
    }

    #[test]
    fn track_bands_share_the_grooves_by_weight() {
        let bands = bands(100., 0.38, &[3., 1.]);
        assert_eq!(bands.len(), 2);
        assert!((bands[0].0 - 96.).abs() < 0.01 && (bands[1].1 - 44.).abs() < 0.01);
        let width = |i: usize| bands[i].0 - bands[i].1;
        assert!((width(0) / width(1) - 3.).abs() < 0.01, "{bands:?}");
    }

    #[test]
    fn week_bands_follow_the_days() {
        let bands = week_bands(100., 0.3, &[420., 0., 200., 0., 0., 0., 400.]);
        assert_eq!(bands.len(), 7);
        assert!(
            (bands[0].0 - 96.).abs() < 0.01,
            "Monday starts at the edge: {bands:?}"
        );
        assert!(
            (bands[6].1 - 36.).abs() < 0.01,
            "Sunday ends by the label: {bands:?}"
        );
        for w in bands.windows(2) {
            assert!((w[0].1 - w[1].0).abs() < 0.01, "bands touch: {bands:?}");
        }
        let width = |i: usize| bands[i].0 - bands[i].1;
        assert!(width(1) == 0. && width(3) == 0., "a quiet day has no band");
        assert!((width(0) / width(6) - 420. / 400.).abs() < 0.01);
    }
}
