use super::demo::{Demo, HANDLE};
use crate::{
    theme::{font, hud, mono, pal, white},
    ui,
};
use egui::{Align, Frame, Layout, Margin, RichText, Sense, TextureHandle, Ui, vec2};
use serde_json::Value;

pub fn avatar(ui: &mut Ui, photo: Option<&TextureHandle>, size: f32) {
    if let Some(photo) = photo {
        ui.add(egui::Image::new((photo.id(), vec2(size, size))).corner_radius(3));
    } else {
        let (bounds, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
        ui.painter().rect_filled(bounds, 3., pal().bg);
        ui::logo_disc::paint(
            ui.ctx(),
            ui.painter(),
            bounds.center(),
            size * 0.31,
            0.,
            pal().hair2,
        );
    }
}

pub fn hero(
    ui: &mut Ui,
    name: &str,
    caption: &str,
    photo: Option<&TextureHandle>,
    total: Option<u64>,
) {
    Frame::new()
        .fill(pal().bg2)
        .stroke((1., pal().hair2))
        .inner_margin(Margin::same(20))
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            let inline_total = width >= 600. && total.is_some();
            let square = if width >= 600. { 136. } else { 82. };
            let total_width = if inline_total { 162. } else { 0. };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.;
                avatar(ui, photo, square);
                let identity_width =
                    (width - square - total_width - if inline_total { 48. } else { 16. }).max(65.);
                ui.allocate_ui_with_layout(
                    vec2(identity_width, square),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(identity_width);
                        ui.add_space(if square > 100. { 21. } else { 8. });
                        ui.label(hud(caption, 10.).color(pal().muted));
                        ui.add(
                            egui::Label::new(
                                RichText::new(name)
                                    .font(font("Bold", if square > 100. { 48. } else { 29. }))
                                    .color(pal().text),
                            )
                            .wrap(),
                        );
                    },
                );
                if let Some(total) = total.filter(|_| inline_total) {
                    ui.separator();
                    ui.allocate_ui_with_layout(
                        vec2(total_width, square),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.add_space(36.);
                            total_value(ui, total, 35.);
                        },
                    );
                }
            });
            if let Some(total) = total.filter(|_| !inline_total) {
                ui.separator();
                total_value(ui, total, 27.);
            }
        });
}

fn total_value(ui: &mut Ui, total: u64, size: f32) {
    ui.label(
        RichText::new(duration(total))
            .font(font("Bold", size))
            .color(pal().text),
    );
    ui.label(hud("TOTAL LISTENING TIME", 9.).color(pal().muted));
}

fn duration(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, mins) => format!("{mins} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, mins) => format!("{hours} h {mins} min"),
    }
}

fn heading(ui: &mut Ui, title: &str, caption: &str) {
    ui.add_space(18.);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(title)
                .font(font("Bold", 19.))
                .color(pal().text),
        );
        if !caption.is_empty() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(hud(caption, 9.).color(pal().muted));
            });
        }
    });
    ui.separator();
}

const MEASURE_RESERVE: f32 = 93.;

fn axis(ui: &mut Ui, max: u64) {
    let width = ui.available_width();
    let (bounds, _) = ui.allocate_exact_size(vec2(width, 22.), Sense::hover());
    let start = if width >= 620. {
        width * 0.43 + ui.spacing().item_spacing.x
    } else {
        0.
    };
    let x0 = bounds.left() + start;
    let x1 = bounds.right() - MEASURE_RESERVE;
    for (x, align, value) in [
        (x0, egui::Align2::LEFT_CENTER, 0),
        ((x0 + x1) / 2., egui::Align2::CENTER_CENTER, max / 2),
        (x1, egui::Align2::RIGHT_CENTER, max),
    ] {
        if align == egui::Align2::CENTER_CENTER && value == 0 {
            continue;
        }
        ui.painter().text(
            egui::pos2(x, bounds.center().y),
            align,
            duration(value),
            font("Mono", 10.),
            pal().muted,
        );
    }
}

fn track_bar(ui: &mut Ui, minutes: u64, max: u64) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.), Sense::hover());
    let bar = egui::Rect::from_center_size(row.center(), vec2(row.width(), 7.));
    let painter = ui.painter();
    painter.rect_filled(bar, 2., pal().raised);
    if max > 0 && minutes > 0 {
        let ink = egui::Rect::from_min_size(
            bar.min,
            vec2(
                (bar.width() * minutes as f32 / max as f32).min(bar.width()),
                bar.height(),
            ),
        );
        ui::glow(painter, ink, 2., 20., white(0.10));
        ui::glow(painter, ink, 2., 10., white(0.28));
        painter.rect_filled(ink, 2., egui::Color32::from_gray(193));
    }
}

fn measured_row(ui: &mut Ui, title: &str, detail: &str, minutes: u64, max: u64) {
    ui.add_space(6.);
    let width = ui.available_width();
    let label_width = if width >= 620. { width * 0.43 } else { width };
    let label = |ui: &mut Ui| {
        ui.set_width(label_width);
        ui.add(egui::Label::new(RichText::new(title).strong().color(pal().text)).wrap());
        if !detail.is_empty() {
            ui.label(RichText::new(detail).size(12.).color(pal().muted));
        }
    };
    let measure = |ui: &mut Ui| {
        ui.horizontal(|ui| {
            let track_width = (ui.available_width() - MEASURE_RESERVE).max(24.);
            ui.allocate_ui(vec2(track_width, 18.), |ui| {
                ui.set_width(track_width);
                track_bar(ui, minutes, max);
            });
            ui.label(mono(&duration(minutes), 11.).color(pal().secondary));
        });
    };
    if width >= 620. {
        ui.horizontal_centered(|ui| {
            ui.allocate_ui_with_layout(vec2(label_width, 30.), Layout::top_down(Align::Min), label);
            measure(ui);
        });
    } else {
        label(ui);
        measure(ui);
    }
    ui.add_space(4.);
    ui.separator();
}

pub fn demo(ui: &mut Ui, demo: &Demo) {
    let total = demo.tracks.iter().map(|track| track.minutes).sum();
    hero(
        ui,
        HANDLE,
        "DEMO PROFILE",
        demo.picture.as_ref(),
        Some(total),
    );
    heading(ui, "Most-played songs", "LISTENING TIME");
    let maximum = demo
        .tracks
        .iter()
        .map(|track| track.minutes)
        .max()
        .unwrap_or(0);
    axis(ui, maximum);
    for track in &demo.tracks {
        measured_row(ui, &track.title, &track.detail, track.minutes, maximum);
    }
}

pub fn statistics(ui: &mut Ui, summary: &Value) {
    if summary.get("total").is_none()
        && ["periods", "songs", "artists", "albums", "library"]
            .iter()
            .all(|field| summary.get(field).is_none())
    {
        ui.add_space(20.);
        ui.label(RichText::new("No listening statistics shared.").color(pal().muted));
        return;
    }
    if let Some(periods) = summary["periods"]
        .as_array()
        .filter(|values| values.len() == 3)
    {
        heading(ui, "Listening by period", "LISTENING TIME");
        let max = periods.iter().filter_map(Value::as_u64).max().unwrap_or(0);
        if max > 0 {
            axis(ui, max);
        }
        for (label, minutes) in ["This week", "This month", "This year"]
            .into_iter()
            .zip(periods)
        {
            if let Some(minutes) = minutes.as_u64() {
                measured_row(ui, label, "", minutes, max);
            }
        }
    }
    for (field, label) in [
        ("songs", "Most-played songs"),
        ("artists", "Favorite artists"),
        ("albums", "Favorite albums"),
    ] {
        if let Some(rows) = summary[field].as_array() {
            heading(ui, label, "BY LISTENING TIME");
            if rows.is_empty() {
                ui.label(RichText::new("No entries yet.").color(pal().muted));
            }
            for (index, row) in rows.iter().enumerate() {
                if let Some(title) = row[0].as_str() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(mono(&format!("{:02}", index + 1), 11.).color(pal().muted));
                        ui.label(RichText::new(title).strong());
                        if let Some(detail) = row[1].as_str() {
                            ui.label(RichText::new(detail).size(12.).color(pal().muted));
                        }
                    });
                    ui.separator();
                }
            }
        }
    }
    if let Some(library) = summary["library"]
        .as_array()
        .filter(|values| values.len() == 3)
    {
        heading(ui, "Library", "");
        ui.horizontal_wrapped(|ui| {
            for (label, count) in ["songs", "albums", "artists"].into_iter().zip(library) {
                if let Some(count) = count.as_u64() {
                    ui.label(RichText::new(format!("{count} {label}")).color(pal().secondary));
                }
            }
        });
    }
}
