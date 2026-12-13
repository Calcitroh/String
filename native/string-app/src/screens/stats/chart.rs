use super::{Snapshot, duration};
use crate::{
    theme::*,
    ui::{area, library_motion::Wave},
};
use egui::{Align2, Color32, CornerRadius, Rect, Sense, Ui, pos2, vec2};
use string_core::stats::PeriodKind;

fn column(plot: Rect, pos: egui::Pos2, count: usize) -> Option<usize> {
    if count == 0 || !plot.is_positive() || !plot.contains(pos) {
        return None;
    }
    Some((((pos.x - plot.left()) / plot.width() * count as f32) as usize).min(count - 1))
}

fn scale(max: f64) -> (f64, f64, bool) {
    let mins = max < 5400.;
    let steps: &[f64] = if mins {
        &[60., 120., 300., 600., 900., 1800.]
    } else {
        &[
            3600., 7200., 10800., 21600., 43200., 86400., 172800., 432000., 864000.,
        ]
    };
    let step = steps
        .iter()
        .copied()
        .find(|s| max / s <= 4.)
        .unwrap_or_else(|| (max / 4. / 86400.).ceil() * 86400.);
    (step, step.max((max / step).ceil() * step), mins)
}
pub(super) fn bars(ui: &mut Ui, s: &Snapshot, tint: Tint, wave: Wave) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 230.), Sense::hover());
    if !ui.is_rect_visible(r) {
        return;
    }
    let plot = Rect::from_min_max(r.min + vec2(52., 24.), r.max - vec2(10., 28.));
    let max = s.buckets.iter().map(|b| b.seconds).fold(0., f64::max);
    let (step, top, mins) = scale(max);
    let y = |secs| plot.bottom() - (secs / top) as f32 * plot.height();
    let p = ui.painter();
    for tick in 0..=(top / step).round() as usize {
        let val = tick as f64 * step;
        let y = y(val);
        let label = if tick == 0 {
            "0".into()
        } else if mins {
            format!("{}m", val / 60.)
        } else {
            format!("{}h", val / 3600.)
        };
        p.hline(
            plot.x_range(),
            y,
            (1., if tick == 0 { pal().hair3 } else { pal().hair }),
        );
        p.text(
            pos2(plot.left() - 10., y),
            Align2::RIGHT_CENTER,
            label,
            font("Mono", 10.5),
            pal().muted,
        );
    }
    let slot = plot.width() / s.buckets.len().max(1) as f32;
    let width = (slot * 0.62).min(24.);
    // One hit area even for years of listening. The column stays full height throughout the rise.
    let hover = ui.interact(plot, ui.scope_id().with("time plot"), Sense::hover());
    let hovered = hover
        .hover_pos()
        .and_then(|pos| column(plot, pos, s.buckets.len()));
    if let Some(i) = hovered {
        let bucket = &s.buckets[i];
        let hit = area(
            plot.left() + i as f32 * slot,
            plot.top(),
            slot,
            plot.height(),
        );
        p.rect_filled(hit, 0, Color32::from_white_alpha(5));
        hover.on_hover_ui_at_pointer(|ui| {
            ui.label(mono(&bucket.long, 11.).color(pal().muted));
            ui.strong(duration(bucket.seconds, false));
        });
    }
    let mut peak = false;
    let mut label_end = f32::NEG_INFINITY;
    for (i, bucket) in s.buckets.iter().enumerate() {
        let x = plot.left() + (i as f32 + 0.5) * slot;
        let hot = hovered == Some(i);
        let label = &bucket.label;
        let seconds = bucket.seconds;
        let current = s.current == Some(i);
        let progress = wave.at(i, s.buckets.len());
        let h = (plot.bottom() - y(seconds)) * progress;
        if h >= 0.5 {
            let b = area(x - width / 2., plot.bottom() - h, width, h);
            let rad = 4u8.min((width * 0.5).min(h) as u8);
            let corners = CornerRadius {
                nw: rad,
                ne: rad,
                sw: 0,
                se: 0,
            };
            // Keep the light close to the edges on dense plots. One halo per bar,
            // scaled down as the bar begins to rise so the baseline stays dark.
            let halo = if current { 20.0_f32 } else { 17.0_f32 };
            let blur = halo.min(1.35 * (slot - width));
            let light = if current { 0.5 } else { 0.37 };
            crate::ui::glow(
                p,
                b,
                f32::from(rad),
                blur,
                tint.ink(light * (h / 8.).min(1.)),
            );
            let strength = if current {
                1.
            } else if hot {
                0.97
            } else {
                0.9
            };
            p.rect_filled(b, corners, tint.ink(strength));
            if seconds == max && !peak {
                peak = true;
                let value = p.layout_no_wrap(duration(max, true), font("Mono", 11.), pal().text);
                let left = (x - value.size().x * 0.5)
                    .clamp(r.left(), (r.right() - value.size().x).max(r.left()));
                let mut peak_label = p.clone();
                peak_label.multiply_opacity(((progress - 0.65) / 0.35).clamp(0., 1.));
                peak_label.galley(pos2(left, b.top() - 5. - value.size().y), value, pal().text);
            }
        }
        // Keep the year breaks legible when several years share a narrow plot.
        if label.is_empty() {
            continue;
        }
        let half = 3.2 * label.len() as f32;
        let center = x.min(r.right() - half);
        if s.kind == PeriodKind::All {
            if center - half < label_end
                || (label.len() == 1
                    && (slot < 14.
                        || (slot < 26.
                            && s.buckets
                                .get(i + 1)
                                .is_some_and(|next| next.label.len() > 1))))
            {
                continue;
            }
            label_end = center + half + 3.;
        }
        p.text(
            pos2(center, r.bottom() - 6.),
            Align2::CENTER_BOTTOM,
            label,
            font("Mono", 10.5),
            if current {
                pal().secondary
            } else {
                pal().muted
            },
        );
    }
}
pub(super) fn table(ui: &mut Ui, s: &Snapshot) {
    let unit = match s.kind {
        PeriodKind::Day => "HOUR",
        PeriodKind::Year | PeriodKind::All => "MONTH",
        _ => "DAY",
    };
    let mut row = |a: &str, b: &str, header: bool, current: bool| {
        let (r, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), if header { 30. } else { 36. }),
            Sense::hover(),
        );
        if !ui.is_rect_visible(r) {
            return;
        }
        let p = ui.painter();
        if !header && ui.rect_contains_pointer(r) {
            p.rect_filled(r, 0, pal().hair);
        }
        let ink = if header {
            pal().muted
        } else if current {
            pal().text
        } else {
            pal().secondary
        };
        let f = if header {
            font("HUD", 11.)
        } else {
            font("Mono", 12.5)
        };
        p.text(
            pos2(r.left() + 10., r.center().y),
            Align2::LEFT_CENTER,
            a,
            f.clone(),
            ink,
        );
        p.text(
            pos2(r.left() + r.width() * 0.65, r.center().y),
            Align2::LEFT_CENTER,
            b,
            f,
            ink,
        );
        p.hline(
            r.x_range(),
            r.bottom(),
            (1., if header { pal().hair2 } else { pal().hair }),
        );
    };
    row(unit, "LISTENED", true, false);
    for (i, b) in s.buckets.iter().enumerate() {
        row(
            &b.long,
            &duration(b.seconds, false),
            false,
            s.current == Some(i),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chart_pointer_uses_whole_columns_including_the_last_pixel() {
        let plot = area(17., 24., 360., 178.);
        assert_eq!(column(plot, plot.left_top(), 36), Some(0));
        assert_eq!(column(plot, pos2(27., 99.), 36), Some(1));
        assert_eq!(column(plot, plot.right_bottom(), 36), Some(35));
        assert_eq!(column(plot, plot.center(), 1), Some(0));
        assert_eq!(column(plot, plot.center(), 0), None);
        assert_eq!(column(plot, pos2(20., 23.), 36), None);
    }
}
