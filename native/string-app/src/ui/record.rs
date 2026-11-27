//! A record drawn for any song: a dark disc of hairline grooves with the cover as its round label, turned by `angle`
//! (radians, clockwise). The week's recap presses the whole week into one: each day a band of grooves as wide as its
//! listening, Monday at the edge.

use crate::theme::*;
use egui::{
    Color32, Mesh, Painter, Pos2, Shape, TextureId, Vec2, emath::Rot2, epaint::Vertex, pos2,
};
use std::f32::consts::TAU;

const SEGMENTS: usize = 64;
const GROOVE_STEP: f32 = 1.7;
/// The label's share of the radius on a plain record.
pub const LABEL: f32 = 0.4;

/// The label: the cover cut round, turned `angle` (the same mapping as the sidebar's logo disc).
pub fn label_mesh(c: Pos2, r: f32, texture: TextureId, angle: f32) -> Mesh {
    let rot = Rot2::from_angle(-angle);
    let mid = pos2(0.5, 0.5);
    let mut mesh = Mesh::with_texture(texture);
    mesh.vertices.push(Vertex {
        pos: c,
        uv: mid,
        color: Color32::WHITE,
    });
    for i in 0..SEGMENTS {
        let v = Vec2::angled(TAU * i as f32 / SEGMENTS as f32);
        mesh.vertices.push(Vertex {
            pos: c + v * r,
            uv: mid + rot * v * 0.5,
            color: Color32::WHITE,
        });
        mesh.add_triangle(0, 1 + i as u32, 1 + ((i + 1) % SEGMENTS) as u32);
    }
    mesh
}

/// Groove radii between the edge and the label.
pub fn grooves(r: f32, label: f32) -> Vec<f32> {
    let (outer, inner) = (r - 4., r * label + 4.);
    let mut out = Vec::new();
    let mut at = outer;
    while at > inner {
        out.push(at);
        at -= GROOVE_STEP;
    }
    out
}

/// The week's bands (outer, inner radius), Monday first at the edge, each as wide as its day's share of the week.
pub fn week_bands(r: f32, label: f32, days: &[f64; 7]) -> Vec<(f32, f32)> {
    let (outer, inner) = (r - 4., r * label + 6.);
    let total: f64 = days.iter().sum();
    let mut at = outer;
    days.iter()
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

fn disc(p: &Painter, c: Pos2, r: f32) {
    p.circle_filled(c, r, Color32::from_rgb(8, 8, 10));
    p.circle_stroke(c, r - 0.5, (1., HAIR3));
}

fn label(p: &Painter, c: Pos2, lr: f32, texture: Option<TextureId>, angle: f32) {
    match texture {
        Some(t) => {
            p.add(Shape::mesh(label_mesh(c, lr, t, angle)));
        }
        None => {
            p.circle_filled(c, lr, PANEL2);
            p.circle_stroke(c, lr, (1., HAIR2));
        }
    }
    p.circle_filled(c, (lr * 0.08).max(2.5), BG);
}

/// A record with `texture` on its label (`None`: a plain dark label).
pub fn paint(p: &Painter, c: Pos2, r: f32, texture: Option<TextureId>, angle: f32) {
    disc(p, c, r);
    for rr in grooves(r, LABEL) {
        p.circle_stroke(c, rr, (0.6, Color32::from_white_alpha(17)));
    }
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
    const WEEK_LABEL: f32 = 0.34;
    disc(p, c, r);
    let reach = (r - 4.) - (r - 4. - (r * WEEK_LABEL + 6.)) * pressed.clamp(0., 1.);
    for (i, (outer, inner)) in week_bands(r, WEEK_LABEL, days).into_iter().enumerate() {
        let ink = Color32::from_white_alpha(if i == lit { 26 } else { 11 });
        let mut rr = outer - 1.;
        while rr > inner + 1.5 && rr >= reach {
            p.circle_stroke(c, rr, (0.6, ink));
            rr -= GROOVE_STEP;
        }
        if outer - inner > 0. && inner >= reach {
            p.circle_stroke(c, inner + 0.6, (1.6, Color32::from_rgb(3, 3, 4)));
        }
    }
    label(p, c, r * WEEK_LABEL, texture, angle);
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let still = label_mesh(c, r, tex, 0.);
        let p = top(&still);
        assert!(
            (p - pos2(100., 50.)).length() < 1.5,
            "upright: the top of the picture is at the top, {p:?}"
        );
        let turned = label_mesh(c, r, tex, std::f32::consts::FRAC_PI_2);
        let p = top(&turned);
        assert!(
            (p - pos2(150., 100.)).length() < 1.5,
            "a quarter turn clockwise puts it on the right, {p:?}"
        );
        assert_eq!(still.texture_id, tex);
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

    #[test]
    fn groove_rings_fill_the_disc_outside_the_label() {
        let rings = grooves(100., 0.62);
        assert!(!rings.is_empty());
        assert!(rings.iter().all(|r| *r > 62. && *r < 100.), "{rings:?}");
    }
}
