//! Home's "Genres" row: a dark button per genre with enough songs (`genres::MIN_SONGS`), biggest first; a click plays
//! that genre shuffled. The 30 biggest show, "More genres" shows the rest.
use crate::{screens::library, theme::*, view::View};
use egui::{Align2, CursorIcon, Sense, Stroke, StrokeKind, Ui, vec2};
use serde_json::json;

/// Genres shown before "More genres".
pub const SHOWN: usize = 30;

/// Play a genre's songs shuffled, as its button does.
pub fn play(v: &mut View<'_>, genre: &str) {
    let index = v
        .platform
        .genres
        .index_with_audio(v.s, Some(&v.platform.audio_brain.store));
    let Some((_, ids)) = index.genres.iter().find(|(g, _)| g == genre) else {
        return;
    };
    let ctx = json!({"kind": "genre", "key": genre, "name": genre});
    library::play(v, ids, ctx, true, false);
}

pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    let index = v
        .platform
        .genres
        .index_with_audio(v.s, Some(&v.platform.audio_brain.store));
    if index.genres.is_empty() {
        return;
    }
    library::section(ui, "Genres", None, v);
    let more_id = ui.scope_id().with("genres: more");
    let more: bool = ui.data(|d| d.get_temp(more_id)).unwrap_or(false);
    let shown = if more {
        index.genres.len()
    } else {
        index.genres.len().min(SHOWN)
    };
    let tint = v.tint;
    let mut picked = None;
    ui.add_space(4.);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8., 8.);
        for (genre, ids) in index.genres.iter().take(shown) {
            if chip(ui, genre, &ids.len().to_string(), tint).clicked() {
                picked = Some(genre.clone());
            }
        }
        if index.genres.len() > SHOWN {
            let label = if more { "Fewer genres" } else { "More genres" };
            if ui
                .link(mono(label, 11.).color(pal().faint))
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                ui.data_mut(|d| d.insert_temp(more_id, !more));
            }
        }
    });
    DRAWN.store(shown > 0, std::sync::atomic::Ordering::Relaxed);
    if let Some(genre) = picked {
        play(v, &genre);
    }
}

/// A dark button: the genre, and its song count fainter beside it.
fn chip(ui: &mut Ui, name: &str, count: &str, tint: Tint) -> egui::Response {
    let painter = ui.painter();
    let name_g = super::labels::unwrapped(painter, name, font("UI", 13.), pal().text);
    let count_g = super::labels::unwrapped(painter, count, font("Mono", 10.5), pal().faint);
    let size = vec2(14. + name_g.size().x + 8. + count_g.size().x + 14., 32.);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let hot = response.hovered();
    let p = ui.painter();
    p.rect(
        rect,
        3,
        if hot { tint.ink(0.07) } else { pal().panel2 },
        Stroke::new(1., if hot { tint.ink(0.35) } else { pal().hair2 }),
        StrokeKind::Inside,
    );
    let y = rect.center().y;
    p.galley(
        egui::pos2(rect.left() + 14., y - name_g.size().y / 2.),
        name_g.clone(),
        pal().text,
    );
    p.text(
        egui::pos2(rect.right() - 14., y),
        Align2::RIGHT_CENTER,
        count,
        font("Mono", 10.5),
        pal().faint,
    );
    response
}

/// Set when the row drew its buttons this frame (the self-test looks).
static DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub mod smoke {
    use super::*;
    use crate::route::Route;
    use std::sync::atomic::Ordering;

    /// Every song gets two genres in Edit info (which wins over the files' own tags), so both have enough songs for
    /// a button.
    pub fn seed(v: &mut View<'_>) {
        crate::ui::edit_info::close();
        v.go(Route::Home);
        let ids: Vec<String> = v.s.models.songs.iter().map(ToString::to_string).collect();
        for id in ids {
            let mut info = string_extras::edit::saved_info(&v.s.state, &id);
            info.genre = "Rock; Anime".into();
            string_extras::edit::edit_info(&mut v.s.state, &id, &info);
        }
        v.s.rebuild();
        v.s.state_dirty = true;
        DRAWN.store(false, Ordering::Relaxed);
    }
    pub fn drawn(v: &mut View<'_>) -> bool {
        v.views.history.current == Route::Home && DRAWN.load(Ordering::Relaxed)
    }
    pub fn click(v: &mut View<'_>) {
        let first = v
            .platform
            .genres
            .index(v.s)
            .genres
            .first()
            .map(|(g, _)| g.clone());
        match first {
            Some(genre) => play(v, &genre),
            None => crate::smoke::fail("no genre button to press".into()),
        }
    }
    pub fn playing(v: &mut View<'_>) -> bool {
        let ctx = v.s.state.queue.context(None);
        if ctx["kind"] != "genre" {
            crate::smoke::fail(format!("the genre didn't play: {ctx}"));
        } else if !v.s.state.queue.shuffled() {
            crate::smoke::fail("the genre didn't play shuffled".into());
        }
        true
    }
}
