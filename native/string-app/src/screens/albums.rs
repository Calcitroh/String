use super::{
    cards::{self, Card, Target},
    home,
    library::{self, Index, count},
    shelves::{self, Row},
};
use crate::{
    route::Route,
    theme::*,
    ui::{self, area},
    view::View,
};
use egui::{Rect, Ui};
use serde_json::Value;
use std::collections::HashMap;

pub(super) fn set_sort(v: &mut View<'_>, mode: Value) {
    v.s.set_field("albumSort", mode);
    v.s.models.sort_albums(&v.s.state);
    v.s.generation += 1;
    v.s.queue_changed(v.player);
}

const SORTS: [(&str, &str, f32); 4] = [
    ("artist", "ARTIST", 60.),
    ("name", "A–Z", 43.),
    ("recent", "RECENT", 64.),
    ("year", "YEAR", 50.),
];
const SORT_W: f32 = 227.;
const VIEWS: [(&str, &str, f32); 2] = [("shelves", "SHELVES", 72.), ("all", "EVERYTHING", 92.)];
const VIEW_W: f32 = 172.;

/// Boxed choices in `bar`, the selected one lit; returns the key of the one clicked.
fn segment(
    ui: &mut Ui,
    bar: Rect,
    salt: &str,
    items: &[(&'static str, &str, f32)],
    selected: &str,
) -> Option<&'static str> {
    ui.painter()
        .rect_stroke(bar, 0, (1., pal().hair2), egui::StrokeKind::Inside);
    let mut x = bar.left() + 4.;
    let mut clicked = None;
    for &(key, name, width) in items {
        let rect = area(x, bar.top() + 3., width, 24.);
        let resp = ui::hit(ui, rect, (salt, key), name);
        let on = selected == key;
        if on || resp.hovered() {
            ui.painter().rect(
                rect,
                0,
                pal().raised,
                (1., edge_or(pal().hair3)),
                egui::StrokeKind::Inside,
            );
        }
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            name,
            font("HUD", 11.),
            if on { pal().text } else { pal().muted },
        );
        if resp.clicked() {
            clicked = Some(key);
        }
        x += width;
    }
    clicked
}

fn sort_mode(v: &View<'_>) -> String {
    v.s.field("albumSort")
        .as_str()
        .unwrap_or("artist")
        .to_owned()
}

/// The sort bar at the right of a title bar.
fn sort_bar(ui: &mut Ui, v: &mut View<'_>, right: f32, top: f32) {
    let mode = sort_mode(v);
    if let Some(key) = segment(
        ui,
        area(right - SORT_W, top, SORT_W, 30.),
        "albums sort",
        &SORTS,
        &mode,
    ) {
        set_sort(v, key.into());
    }
}

pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    if home::empty(ui, v) {
        return;
    }
    let index = Index::get(ui, v);
    let shelves_on = v.s.field("albumView").as_str() != Some("all");
    let order = &index.album_order;
    egui::ScrollArea::vertical().show(ui, |ui| {
        let detail = if shelves_on {
            let singles =
                v.s.models
                    .catalog
                    .albums
                    .iter()
                    .filter(|g| g.ids.len() == 1)
                    .count();
            format!(
                "{} · {}",
                count(order.len() - singles, "album"),
                count(singles, "single")
            )
        } else {
            count(order.len(), "album")
        };
        let controls = if shelves_on {
            VIEW_W
        } else {
            SORT_W + 10. + VIEW_W
        };
        let r = library::title_bar(ui, 30., "Albums", &detail, controls + 9.);
        let mut right = r.right();
        if !shelves_on {
            // The sort bar keeps its place at the right edge.
            sort_bar(ui, v, right, r.top());
            right -= SORT_W + 10.;
        }
        let view = if shelves_on { "shelves" } else { "all" };
        if let Some(key) = segment(
            ui,
            area(right - VIEW_W, r.top(), VIEW_W, 30.),
            "albums view",
            &VIEWS,
            view,
        ) && key != view
        {
            v.s.set_field("albumView", key.into());
        }
        ui.add_space(15.);
        if shelves_on {
            shelves::show(ui, v, &index);
            return;
        }
        if order.is_empty() {
            library::note(ui, "No albums: songs with an album tag show up here");
        }
        cards::grid(ui, v, order.iter().map(|&i| &index.albums[i].card), false);
    });
}

/// One shelf in full: its albums in the page's album order, captioned as on the shelf, with the sort bar.
pub fn show_shelf(ui: &mut Ui, v: &mut View<'_>) {
    let Route::Shelf(key) = &v.views.history.current else {
        return;
    };
    let Some(row) = Row::from_key(key) else {
        library::note(ui, "That shelf isn't there");
        return;
    };
    let index = Index::get(ui, v);
    let rows = shelves::rows(ui, v, &index);
    let shelf = rows.iter().find(|r| r.row == row);
    let by_route: HashMap<&Route, &Card> = shelf
        .into_iter()
        .flat_map(|s| &s.cards)
        .filter_map(|c| match &c.target {
            Target::Page(r) => Some((r, c)),
            _ => None,
        })
        .collect();
    let cards: Vec<&Card> = index
        .album_order
        .iter()
        .filter_map(|&i| match &index.albums[i].card.target {
            Target::Page(r) => by_route.get(r).copied(),
            _ => None,
        })
        .collect();
    egui::ScrollArea::vertical().show(ui, |ui| {
        let r = library::title_bar(
            ui,
            30.,
            row.title(),
            &count(cards.len(), "album"),
            SORT_W + 9.,
        );
        sort_bar(ui, v, r.right(), r.top());
        ui.add_space(15.);
        if cards.is_empty() {
            library::note(ui, "Nothing on this shelf right now");
        }
        cards::grid(ui, v, cards, false);
    });
}
