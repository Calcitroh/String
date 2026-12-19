use egui::{Color32, Painter, Rect, Shape, Stroke, pos2};
use rustc_hash::FxHashMap;
use serde::Deserialize;
use std::sync::LazyLock;
#[derive(Deserialize)]
struct Path {
    points: Vec<[f32; 2]>,
    closed: bool,
    fill: bool,
    width: f32,
}
static GLYPHS: LazyLock<FxHashMap<String, Vec<Path>>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("glyphs.json")).expect("packaged HUD paths")
});
/// Flattened 24-unit HUD outlines; the destination is in logical points.
pub fn draw(p: &Painter, rect: Rect, name: &str, ink: Color32) {
    let scale = rect.size().min_elem() / 24.;
    let o = rect.center() - egui::Vec2::splat(12. * scale);
    let at = |[x, y]: [f32; 2]| pos2(o.x + x * scale, o.y + y * scale);
    for path in GLYPHS.get(name).unwrap_or_else(|| &GLYPHS["box"]) {
        if path.points.len() < 2 {
            continue;
        }
        let stroke = Stroke::new(path.width * scale, ink);
        // most strokes are one segment or a dot: drawn without collecting their points first
        if let [a, b] = path.points[..]
            && !path.fill
            && !path.closed
        {
            let (a, b) = (at(a), at(b));
            if a.distance(b) < 0.1 {
                p.circle_filled(a, stroke.width * 0.5, ink);
            } else {
                p.line_segment([a, b], stroke);
            }
            continue;
        }
        let points: Vec<_> = path.points.iter().map(|&q| at(q)).collect();
        if path.fill {
            p.add(Shape::convex_polygon(points, ink, Stroke::NONE));
        } else if path.closed {
            p.add(Shape::closed_line(points, stroke));
        } else {
            p.add(Shape::line(points, stroke));
        }
    }
}
