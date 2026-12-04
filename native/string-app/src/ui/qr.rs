//! A QR code for a phone to scan: dark modules on a muted grey ground, never white (String stays dark).
use crate::theme::themes::pal;
use egui::{Rect, Response, Sense, Ui, Vec2, vec2};

/// Draws `text` as a QR code in a `size`-point square, with the standard quiet zone of four modules.
pub fn qr(ui: &mut Ui, text: &str, size: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let Ok(code) = qrcode::QrCode::new(text.as_bytes()) else {
        return response;
    };
    let n = code.width();
    let quiet = 4;
    let total = (n + 2 * quiet) as f32;
    // whole pixels per module, so no module blurs into its neighbour
    let ppp = ui.ctx().pixels_per_point();
    let cell = ((size * ppp / total).floor() / ppp).max(1. / ppp);
    let side = cell * total;
    let origin = (rect.center() - Vec2::splat(side / 2.)) * ppp;
    let origin = egui::pos2(origin.x.round(), origin.y.round()) / ppp;
    let painter = ui.painter_at(rect);
    painter.rect_filled(Rect::from_min_size(origin, Vec2::splat(side)), 3., pal().muted);
    for y in 0..n {
        for x in 0..n {
            if code[(x, y)] == qrcode::Color::Dark {
                let at = origin + vec2((x + quiet) as f32 * cell, (y + quiet) as f32 * cell);
                painter.rect_filled(Rect::from_min_size(at, Vec2::splat(cell)), 0., pal().bg);
            }
        }
    }
    response
}
