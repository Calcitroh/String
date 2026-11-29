//! A theme's card in Settings → Themes: a small String drawn in the theme's own colours (its sidebar and page
//! buttons, the page with its picture, a panel, the player bar), with its name and who made it below.
use crate::{
    theme::{
        Tint, look, pal,
        themes::{Fill, Nav, Theme},
        white,
    },
    ui::{self, area},
};
use egui::{Align2, Color32, Rect, Response, StrokeKind, Ui, pos2, vec2};

/// The card's picture.
const PIC: [f32; 2] = [140., 90.];
/// The card with its name and byline.
pub const SIZE: [f32; 2] = [140., 90. + 38.];

/// One card; `on` while it's the theme in use, `tint` the tint picked now (for a theme without its own).
pub fn card(ui: &mut Ui, t: &'static Theme, on: bool, tint: Tint) -> Response {
    let (r, _) = ui.allocate_exact_size(vec2(SIZE[0], SIZE[1]), egui::Sense::hover());
    let res = ui::hit(ui, r, ("theme card", t.id), t.name);
    let p = ui.painter_at(r.expand(1.));
    let c = &t.pal;
    let ink = t.tint.map_or(tint, Tint::Theme);
    let pic = Rect::from_min_size(r.min, vec2(PIC[0], PIC[1]));
    // the page: the theme's picture behind it, else its page colour
    match look::thumb(ui.ctx(), t) {
        Some(id) => {
            p.image(
                id,
                pic,
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        None => {
            p.rect_filled(pic, 0, c.bg);
        }
    }
    let bar = Rect::from_min_max(pos2(pic.left(), pic.bottom() - 13.), pic.max);
    // a panel on the page with two lines of text
    let panel = Rect::from_min_max(
        pos2(pic.left() + 44., pic.top() + 12.),
        pos2(pic.right() - 10., pic.top() + 40.),
    );
    p.rect(
        panel,
        0,
        c.panel,
        (1., t.edge.unwrap_or(c.hair2)),
        StrokeKind::Inside,
    );
    let line = |x: f32, y: f32, w: f32, color: Color32| {
        p.rect_filled(Rect::from_min_size(pos2(x, y), vec2(w, 2.)), 1, color);
    };
    line(panel.left() + 7., panel.top() + 9., 46., c.text);
    line(panel.left() + 7., panel.top() + 17., 30., c.muted);
    // the sidebar, its edge and three page buttons, the first open
    let side = Rect::from_min_max(pic.min, pos2(pic.left() + 34., bar.top()));
    match t.side {
        Fill::Own => {
            p.rect_filled(side, 0, c.deep);
            ui::gradient(
                &p,
                side.with_max_y(side.top() + 30.),
                white(0.02),
                Color32::TRANSPARENT,
                false,
            );
        }
        Fill::Stops(stops) => ui::stops(&p, side, stops),
    }
    p.vline(
        side.right() - 0.5,
        side.y_range(),
        (1., t.side_line.unwrap_or(c.hair)),
    );
    for i in 0..3 {
        let b = Rect::from_min_size(
            pos2(side.left() + 4., side.top() + 18. + i as f32 * 12.),
            vec2(26., 10.),
        );
        let open = i == 0;
        match t.nav {
            Nav::Glow => {
                if open {
                    ui::gradient(&p, b, ink.ink(0.2), Color32::TRANSPARENT, true);
                    p.rect_filled(
                        Rect::from_min_size(b.min + vec2(0., 2.), vec2(1.5, b.height() - 4.)),
                        0,
                        ink.ink(1.),
                    );
                }
                line(
                    b.left() + 5.,
                    b.center().y - 1.,
                    14.,
                    if open { ink.ink(1.) } else { c.muted },
                );
            }
            Nav::Boxed {
                fill,
                open: lit,
                edge,
                ..
            } => {
                p.rect(
                    b,
                    1,
                    if open { lit } else { fill },
                    (1., edge),
                    StrokeKind::Inside,
                );
                line(
                    b.left() + 5.,
                    b.center().y - 1.,
                    13.,
                    if open { ink.ink(1.) } else { c.text },
                );
            }
        }
    }
    // the player bar with its seek line
    match t.bar {
        Fill::Own => {
            p.rect_filled(bar, 0, c.deep);
        }
        Fill::Stops(stops) => ui::stops(&p, bar, stops),
    }
    p.hline(
        bar.x_range(),
        bar.top(),
        (1., t.bar_line.unwrap_or(c.hair2)),
    );
    line(bar.center().x - 24., bar.center().y - 1., 30., ink.ink(0.9));
    line(bar.center().x + 6., bar.center().y - 1., 18., c.hair3);
    // the card's edge: lit in the tint while it's the theme in use
    let edge = if on {
        ink.ink(0.9)
    } else if res.hovered() {
        white(0.3)
    } else {
        pal().hair3
    };
    p.rect_stroke(pic, 0, (1., edge), StrokeKind::Outside);
    // its name, who made it, and IN USE
    let name_at = area(r.left(), pic.bottom() + 8., r.width(), 16.);
    ui::spaced(
        &p,
        name_at,
        &t.name.to_uppercase(),
        "HUD",
        11.5,
        1.84,
        if on || res.hovered() {
            pal().text
        } else {
            pal().secondary
        },
        Align2::LEFT_CENTER,
    );
    if on {
        ui::spaced(
            &p,
            name_at,
            "IN USE",
            "HUD",
            9.5,
            1.5,
            ink.ink(1.),
            Align2::RIGHT_CENTER,
        );
    }
    if let Some(by) = t.by {
        ui::label(
            &p,
            area(r.left(), pic.bottom() + 24., r.width(), 14.),
            &format!("by {by}"),
            "Mono",
            10.5,
            pal().faint,
        );
    }
    if res.hovered() && !on {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    res
}
