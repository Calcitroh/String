//! The same saved list on Home and below every playlist.
use super::playlist::pill_btn;
use crate::{
    theme::*,
    ui::{self, area, glyph},
    view::View,
};
use egui::{Align2, Color32, Rect, Sense, StrokeKind, Ui, pos2, vec2};
use string_extras::suggest::DiscoverSuggestion;

pub fn action(
    ui: &mut Ui,
    rect: Rect,
    id: impl egui::AsIdSalt,
    label: &str,
    on: bool,
    tint: Tint,
) -> egui::Response {
    let r = ui::hit(ui, rect, id, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hot = r.hovered();
    let p = ui.painter();
    p.rect(
        rect,
        2,
        if on {
            tint.ink(0.13)
        } else if hot {
            Color32::from_white_alpha(16)
        } else {
            Color32::TRANSPARENT
        },
        (
            1.,
            if on {
                tint.ink(0.55)
            } else if hot {
                pal().hair3
            } else {
                pal().hair2
            },
        ),
        StrokeKind::Inside,
    );
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font("HUD", 10.),
        if hot || on {
            pal().text
        } else {
            pal().secondary
        },
    );
    r
}

pub fn button(
    ui: &mut Ui,
    v: &mut View<'_>,
    rect: Rect,
    track: &DiscoverSuggestion,
    key: &str,
    hi: Tint,
) {
    let saved = &mut v.platform.suggestions.saved;
    let index = saved.find(track);
    let label = if index.is_some() {
        "SAVED"
    } else {
        "SAVE FOR LATER"
    };
    let response = action(ui, rect, ("save-later", key), label, index.is_some(), hi);
    if response
        .on_hover_text(if index.is_some() {
            "Remove from Saved for Later"
        } else {
            "Save across all playlists"
        })
        .clicked()
    {
        let result = match index {
            Some(i) => saved.remove(i),
            None => saved.save(track),
        };
        let message = match (result, index) {
            (Err(_), _) => "Couldn't update Saved for Later",
            (Ok(_), Some(_)) => "Removed from Saved for Later",
            (Ok(_), None) => "Saved for later",
        };
        v.views.toast.set(message.to_owned());
    }
}

pub fn home(ui: &mut Ui, v: &mut View<'_>) {
    let saved = &v.platform.suggestions.saved;
    let n = saved.items().len();
    if n == 0 && !saved.unreadable() {
        return;
    }
    let id = ui.scope_id().with("saved on home");
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let label = format!("{}  SAVED FOR LATER  ·  {n}", if open { "▾" } else { "▸" });
    if pill_btn(ui, &label, open, v.tint).clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    if open {
        ui.add_space(8.);
        show(ui, v, None, ui.available_width(), v.tint);
    }
    ui.add_space(12.);
}

pub fn show(ui: &mut Ui, v: &mut View<'_>, playlist: Option<(&str, &str)>, width: f32, hi: Tint) {
    let saved = &mut v.platform.suggestions.saved;
    if saved.unreadable() {
        ui.label(
            mono(
                "Couldn’t read Saved for Later. Your file was left untouched.",
                11.5,
            )
            .color(pal().secondary),
        );
        return;
    }
    if saved.items().is_empty() {
        ui.label(
            mono(
                "Choose Save for Later in Discover New to keep a song here.",
                11.5,
            )
            .color(pal().muted),
        );
        return;
    }
    saved.refresh(v.s);
    let mut remove = None;
    let mut add = None;
    let mut open = None;
    let acquired = (0..saved.items().len())
        .filter(|&i| saved.matched(i).is_some())
        .count();
    let summary = format!(
        "All playlists  ·  {} waiting  ·  {acquired} acquired",
        saved.items().len() - acquired
    );
    ui.label(mono(&summary, 11.5).color(pal().muted));
    ui.add_space(6.);
    let narrow = width < 460.;
    let height = if narrow { 84. } else { 54. };
    let (body, _) = ui.allocate_exact_size(
        vec2(width, height * saved.items().len() as f32),
        Sense::hover(),
    );
    let clip = ui.clip_rect();
    let first = ((clip.top() - body.top()) / height).floor().max(0.) as usize;
    let end =
        (((clip.bottom() - body.top()) / height).ceil().max(0.) as usize).min(saved.items().len());
    for i in first..end {
        let item = &saved.items()[i];
        let song = saved.matched(i).and_then(|id| v.s.models.by_id.get(id));
        let row = area(body.left(), body.top() + i as f32 * height, width, height);
        let p = ui.painter().clone();
        if ui.rect_contains_pointer(row) {
            p.rect_filled(row, 2, Color32::from_white_alpha(9));
        }
        let cy = row.top() + 26.;
        let art = area(row.left() + 7., cy - 18., 36., 36.);
        let local = song.and_then(|s| v.covers.get_row(&s.cover, 36., v.mono.then_some(hi)));
        if local.is_some() {
            ui::sleeve(&p, art, local)
        } else {
            ui::sleeve(&p, art, None);
            glyph::draw(&p, art.shrink(10.), "music", pal().muted);
        }
        let x = art.right() + 11.;
        let ay = if narrow { row.top() + 65. } else { cy };
        let right = row.right() - 10.;
        let room = (right - x - if narrow { 0. } else { 250. }).max(0.);
        ui::label(
            &p,
            area(x, cy - 18., room, 18.),
            &item.title,
            "Strong",
            13.,
            pal().text,
        );
        let by = if item.album.is_empty() {
            item.artist.clone()
        } else {
            format!("{}  ·  {}", item.artist, item.album)
        };
        ui::label(
            &p,
            area(x, cy + 1., room, 17.),
            &by,
            "Mono",
            11.,
            pal().muted,
        );
        let status = if song.is_some() {
            "ACQUIRED"
        } else {
            "WAITING"
        };
        let color = if song.is_some() {
            hi.ink(0.96)
        } else {
            pal().muted
        };
        p.text(
            pos2(right - 168., ay),
            Align2::RIGHT_CENTER,
            status,
            font("HUD", 10.),
            color,
        );
        if let (Some(track), Some((key, _))) = (song, playlist) {
            let present =
                v.s.models
                    .playlists
                    .iter()
                    .find(|pl| pl.id == key)
                    .is_some_and(|pl| pl.ids.contains(&track.id));
            let rect = area(right - 159., ay - 13., 59., 26.);
            if present {
                p.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "ADDED",
                    font("HUD", 10.),
                    pal().muted,
                );
            } else if action(ui, rect, ("later-add", i), "+ ADD", false, hi)
                .on_hover_text("Add to this playlist")
                .clicked()
            {
                add = Some(track.id.clone());
            }
        }
        if let Some(link) = links_menu(
            ui,
            area(right - 94., ay - 13., 62., 26.),
            ("later-links", i),
            &item.artist,
            &item.title,
            &item.link,
            hi,
            &mut v.views.toast,
        ) {
            open = Some(link);
        }
        let dis = area(right - 26., ay - 13., 26., 26.);
        let remove_button = ui::hit(ui, dis, ("forget", i), "Remove from Saved for Later");
        glyph::draw(
            &p,
            dis.shrink(6.),
            "x",
            if remove_button.hovered() {
                pal().text
            } else {
                pal().muted
            },
        );
        if remove_button
            .on_hover_text("Remove from Saved for Later")
            .clicked()
        {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        let msg = if saved.remove(i).is_ok() {
            "Removed from Saved for Later"
        } else {
            "Couldn't update Saved for Later"
        };
        v.views.toast.set(msg.to_owned());
    }
    if let (Some(id), Some((key, name))) = (add, playlist) {
        if !v.s.playlist_add(key, std::slice::from_ref(&id)).is_empty() {
            v.platform.suggestions.accept_library(key, &id);
            v.views.toast.set(format!("Added to {name}"));
        }
    }
    if let Some(link) = open {
        crate::services::fire(ui.ctx(), move |s| s.open_link(&link));
    }
}

/// Catalog searches use the title and artist. Direct links only open MusicBrainz recordings.
pub fn quick_links(artist: &str, title: &str, direct_link: &str) -> Vec<(&'static str, String)> {
    let query = format!("{} {}", artist.trim(), title.trim())
        .trim()
        .to_string();
    let mut out = Vec::new();
    let push_search = |out: &mut Vec<(&'static str, String)>,
                       label: &'static str,
                       base: &str,
                       params: &[(&str, &str)]| {
        if let Ok(u) = url::Url::parse_with_params(base, params) {
            out.push((label, u.into()));
        }
    };
    if !query.is_empty() {
        push_search(
            &mut out,
            "Bandcamp",
            "https://bandcamp.com/search",
            &[("q", &query)],
        );
        push_search(
            &mut out,
            "Qobuz",
            "https://www.qobuz.com/us-en/search",
            &[("q", &query)],
        );
        push_search(
            &mut out,
            "7digital",
            "https://us.7digital.com/search",
            &[("q", &query)],
        );
        push_search(
            &mut out,
            "Discogs",
            "https://www.discogs.com/search/",
            &[("q", &query), ("type", "all")],
        );
        push_search(
            &mut out,
            "Apple Music",
            "https://music.apple.com/search",
            &[("term", &query)],
        );
    }
    if let Some(id) = direct_link.strip_prefix("https://musicbrainz.org/recording/")
        && string_extras::genres::musicbrainz::recording_id(id)
    {
        out.push(("MusicBrainz", direct_link.to_owned()));
    }
    out
}

/// Compact `LINKS ▾` button with a monochrome dropdown of store/catalog links + Copy Artist - Title.
/// Returns a URL to open in the browser when one is clicked.
#[allow(clippy::too_many_arguments)]
pub fn links_menu(
    ui: &mut Ui,
    rect: Rect,
    id: impl egui::AsIdSalt,
    artist: &str,
    title: &str,
    direct_link: &str,
    hi: Tint,
    toast: &mut crate::ui::Toast,
) -> Option<String> {
    let btn = action(ui, rect, id, "LINKS ▾", false, hi)
        .on_hover_text("Open on Bandcamp, Qobuz, 7digital, Discogs, Apple Music, or MusicBrainz");
    let mut chosen = None;
    let copy_text = if artist.trim().is_empty() {
        title.trim().to_string()
    } else {
        format!("{} - {}", artist.trim(), title.trim())
    };
    egui::Popup::menu(&btn).show(|ui| {
        ui.set_min_width(170.);
        for (label, url) in quick_links(artist, title, direct_link) {
            let text = if label == "MusicBrainz" {
                "Open on MusicBrainz".to_string()
            } else {
                format!("Search on {label}")
            };
            if ui
                .button(
                    egui::RichText::new(text)
                        .font(font("UI", 12.5))
                        .color(pal().text),
                )
                .clicked()
            {
                chosen = Some(url);
                ui.close();
            }
        }
        ui.separator();
        if ui
            .button(
                egui::RichText::new("Copy “Artist - Title”")
                    .font(font("UI", 12.5))
                    .color(pal().secondary),
            )
            .clicked()
        {
            ui.ctx().copy_text(copy_text.clone());
            toast.set(format!("Copied: {copy_text}"));
            ui.close();
        }
    });
    chosen
}

#[test]
fn quick_links_encode_queries_safely() {
    let links = quick_links(
        "Band & Co",
        "Song + 100%",
        "https://musicbrainz.org/recording/01234567-1234-1234-1234-0123456789ab",
    );
    assert_eq!(links.len(), 6);
    for invalid in [
        "https://example.invalid",
        "https://musicbrainz.org/recording/../other",
    ] {
        assert_eq!(quick_links("Band", "Song", invalid).len(), 5);
    }
    assert!(links.iter().all(|(_, u)| u.starts_with("https://")));
    let bc = &links.iter().find(|(k, _)| *k == "Bandcamp").unwrap().1;
    assert!(bc.contains("Band+%26+Co+Song+%2B+100%25") || bc.contains("Band%20%26%20Co"));
    assert_eq!(
        links.iter().find(|(k, _)| *k == "MusicBrainz").unwrap().1,
        "https://musicbrainz.org/recording/01234567-1234-1234-1234-0123456789ab"
    );
}
