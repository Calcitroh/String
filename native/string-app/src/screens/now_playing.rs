use crate::{
    theme::*,
    ui::{self, area, child, covers::Size},
    view::{Overlay, View},
};
use egui::{Align, Layout, Rect, RichText, Ui, pos2, vec2};

fn metadata(album: &str, year: u32, pos: f64, duration: f64, format: &str) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(album.len() + format.len() + 36);
    if !album.is_empty() {
        text.push_str(album);
        text.push_str(" · ");
    }
    if year > 0 {
        write!(text, "{year} · ").unwrap();
    }
    append_time(&mut text, pos);
    text.push_str(" / ");
    append_time(&mut text, duration);
    if !format.is_empty() {
        text.push_str(" · ");
        text.push_str(format);
    }
    text
}

#[test]
fn one_buffer_preserves_the_album_line_when_fields_are_missing_or_times_are_long() {
    for album in ["", "River · 川"] {
        for year in [0, 2024] {
            for format in ["", "FLAC"] {
                for pos in [0., -1., 59.99, 60., 23_456., f64::INFINITY, f64::NAN] {
                    let old_time = |s: f64| {
                        let s = s.max(0.) as u64;
                        format!("{}:{:02}", s / 60, s % 60)
                    };
                    let mut fields = vec![];
                    if !album.is_empty() {
                        fields.push(album.to_owned());
                    }
                    if year != 0 {
                        fields.push(year.to_string());
                    }
                    fields.push(format!("{} / {}", old_time(pos), old_time(3602.)));
                    if !format.is_empty() {
                        fields.push(format.to_owned());
                    }
                    assert_eq!(
                        metadata(album, year, pos, 3602., format),
                        fields.join(" · ")
                    );
                }
            }
        }
    }
}

pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    let r = ui.max_rect();
    let t = v.tint;
    let current = v.s.current();
    let art = current.and_then(|s| v.covers.get(&s.cover, Size::Large, v.mono.then_some(t)));
    let p = ui.painter().clone();
    // A fully opaque background covers this whole panel. Keep its underlay
    // for translucent art, fades, and fractional pixel edges.
    let covered = art.as_ref().is_some_and(|a| a.ambient_opaque)
        && p.opacity() == 1.
        && [r.left(), r.top(), r.right(), r.bottom()]
            .into_iter()
            .all(|edge| (edge * p.pixels_per_point()).fract() == 0.);
    if !covered {
        p.rect_filled(r, 0, pal().bg);
    }
    if let Some(bg) = art.as_ref().and_then(|a| a.ambient.as_ref()) {
        ui::image(&p, r, bg);
    }
    let grid = egui::Color32::from_white_alpha(4);
    for i in 0..=(r.width() / 32.) as usize {
        p.vline(r.left() + i as f32 * 32., r.y_range(), (0.6, grid));
    }
    for i in 0..=(r.height() / 32.) as usize {
        p.hline(r.x_range(), r.top() + i as f32 * 32., (0.6, grid));
    }
    let lyrics = v.views.overlay == Some(Overlay::Lyrics);
    let motion = ui::library_motion::Motion::current(ui.ctx());
    let arrival = motion.wave(ui.ctx(), ui.scope_id().with("record entrance"));
    let tab = motion.wave(ui.ctx(), ui.scope_id().with(("now playing", lyrics)));
    // Only the disc travels. The lyrics, tabs and their click targets use the final layout immediately.
    let slide = motion
        .marker(
            ui.ctx(),
            ui.scope_id().with("record position"),
            vec2(f32::from(lyrics), 0.),
        )
        .x;
    let record_split = r.left() + r.width() * 0.54;
    let lyric_split = r.left() + 86. + (r.width() - 142.) * 0.36;
    let split = if lyrics { lyric_split } else { record_split };
    let center = |split: f32, dy: f32| pos2((split + r.left() + 24.) / 2., r.center().y + dy);
    let c = center(split, if lyrics { 14. } else { 0. });
    let disc = center(egui::lerp(record_split..=lyric_split, slide), 14. * slide);
    let record_radius = (record_split - r.left() - 100.).min((r.height() + BAR) * 0.64) * 0.35;
    let lyric_radius = (lyric_split - r.left() - 86.).min((r.height() + BAR) * 0.50) * 0.35;
    let radius = egui::lerp(record_radius..=lyric_radius, slide).max(35.);
    let mut p = p;
    p.multiply_opacity(arrival.at(0, 1));
    if let Some(tex) = art.as_ref().map(|a| &a.cover) {
        v.viz.paint(&p, disc, radius, tex.id());
    } else {
        p.circle(disc, radius, pal().panel2, (1., pal().hair2));
        p.circle_filled(disc, radius * 0.12, pal().bg);
    }
    let mut controls = child(
        ui,
        area(r.right() - 213., r.top() + 14., 207., 33.),
        "np tabs",
    );
    controls.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.;
        // the same dark segmented switch as the Library page's, its chosen side lit with a soft glow
        let current = if lyrics { "lyrics" } else { "record" };
        match crate::ui::panel::seg(
            ui,
            &[("record", "Record"), ("lyrics", "Lyrics")],
            current,
            t,
        ) {
            Some("record") => v.views.overlay = Some(Overlay::Record),
            Some("lyrics") => v.views.overlay = Some(Overlay::Lyrics),
            _ => {}
        }
        let (b, _) = ui.allocate_exact_size(vec2(30., 26.), egui::Sense::hover());
        if ui::icon_btn(ui, b, "down", "Close Now Playing", false, t).clicked() {
            v.views.overlay = None;
        }
    });
    let Some(song) = current else {
        let mut info = child(
            ui,
            area(split, c.y - 40., r.right() - split - 25., 120.),
            "empty record",
        );
        info.heading("Nothing playing");
        return;
    };
    let width = (r.right() - split - 46.).max(140.);
    let top = if lyrics {
        r.top() + 68.
    } else {
        (c.y - 174.).max(r.top() + 49.)
    };
    let mut info = child(
        ui,
        area(split, top, width, r.bottom() - top - 12.),
        "record info",
    );
    info.multiply_opacity(tab.at(0, 1));
    if lyrics {
        super::lyrics::show(&mut info, v);
        return;
    }
    let context = v.s.state.queue.context(None)["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("Library");
    info.label(hud(&format!("PLAYING FROM {}", context.to_uppercase()), 11.).color(t.ink(0.9)));
    info.add_space(2.);
    info.add(
        egui::Label::new(
            RichText::new(song.title.as_ref()).font(font("Bold", (width * 0.092).clamp(30., 54.))),
        )
        .wrap(),
    );
    info.label(
        RichText::new(song.artist_name())
            .font(font("UI", 18.))
            .color(pal().secondary),
    );
    info.add_space(2.);
    let meta = metadata(
        &song.album,
        song.year,
        v.st.position,
        v.st.duration.unwrap_or(song.duration),
        &song.format,
    );
    info.label(
        RichText::new(meta)
            .font(font("Mono", 12.))
            .color(pal().muted),
    );
    info.add_space(13.);
    let song_id = song.id.clone();
    info.horizontal(|ui| {
        for (icon, help, on) in [
            (
                "heart",
                "Like song",
                !v.s.field("liked")[song_id.as_str()].is_null(),
            ),
            ("plus", "Add to playlist", false),
            ("queue", "Open queue", v.views.queue),
            ("more", "Song actions", false),
        ] {
            let (r, _) = ui.allocate_exact_size(vec2(31., 32.), egui::Sense::hover());
            let resp = if icon == "heart" {
                ui::like_btn(ui, r, help, on, t)
            } else {
                ui::icon_btn(ui, r, icon, help, on, t)
            };
            match icon {
                "heart" if resp.clicked() => v.like_current(),
                "queue" if resp.clicked() => v.views.queue = !v.views.queue,
                "plus" => {
                    egui::Popup::menu(&resp).show(|ui| {
                        if ui.button("New playlist").clicked() {
                            v.views.adding_playlist = true;
                            ui.close();
                        }
                        let mut add = None;
                        for p in &v.s.models.playlists {
                            if ui.button(&p.name).clicked() {
                                add = Some(p.id.clone());
                                ui.close();
                            }
                        }
                        if let Some(p) = add {
                            v.s.playlist_add(&p, std::slice::from_ref(&song_id));
                        }
                    });
                }
                "more" if resp.clicked() => {
                    ui::menus::track_menu(
                        vec![song_id.clone()],
                        resp.rect.left_bottom(),
                        ui::menus::Origin::none(),
                    );
                }
                _ => {}
            }
        }
    });
    info.add_space(15.);
    info.separator();
    info.add_space(5.);
    info.label(hud("UP NEXT", 12.));
    let mut jump = None;
    let first = v.s.state.queue.at().map_or(0, |i| i + 1);
    for (i, item) in v.s.state.queue.upcoming().iter().take(2).enumerate() {
        if let Some(next) = v.s.models.by_id.get(&item.id) {
            let (row, resp) = info.allocate_exact_size(vec2(width, 39.), egui::Sense::click());
            let cover = Rect::from_min_size(row.min, vec2(36., 36.));
            ui::sleeve(
                info.painter(),
                cover,
                v.covers
                    .get_row(&next.cover, cover.width(), v.mono.then_some(t)),
            );
            let x = row.left() + 47.;
            ui::label(
                info.painter(),
                area(x, row.top(), width - 48., 19.),
                &next.title,
                "Strong",
                14.,
                pal().text,
            );
            ui::label(
                info.painter(),
                area(x, row.top() + 19., width - 48., 15.),
                next.artist_name(),
                "UI",
                12.,
                pal().muted,
            );
            if resp.clicked() {
                jump = Some(first + i);
            }
        }
    }
    if let Some(i) = jump {
        v.jump(i);
    }
    if v.s.state.queue.upcoming().is_empty() {
        info.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.label(RichText::new("Queue is empty").color(pal().muted))
        });
    }
}
