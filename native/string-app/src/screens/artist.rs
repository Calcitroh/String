use super::{
    cards,
    detail::{self, Hero},
    library::{self, Index, count, section},
};
use crate::{model::Ids, ui::songs::Columns, view::View};
use egui::{Id, Ui};
use std::cmp::Reverse;
pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    let index = Index::get(ui, v);
    let Some((row, ids)) = detail::group(ui, v, |route| {
        index.artists.iter().position(|a| a.card.is(route))
    }) else {
        library::note(ui, "That artist isn't in the library any more");
        return;
    };
    let a = &index.artists[row];
    let mut meta = count(ids.len(), "song");
    if !a.albums.is_empty() {
        meta.push_str(&format!(" · {}", count(a.albums.len(), "album")));
    }
    let plays = v.s.field("plays");
    let rank_key = Id::unique((
        &v.views.history.current,
        v.s.models.catalog_revision,
        v.s.plays_revision,
    ));
    let popular = library::cached(ui, "artist popular tracks", rank_key, || {
        let mut result = library::First::new(5);
        for id in ids.iter() {
            result.offer(Reverse(plays[id.as_str()][0].as_u64().unwrap_or(0)), id);
        }
        result.values().cloned().collect::<Ids>()
    });
    let heading = if popular
        .first()
        .is_some_and(|id| plays[id.as_str()][0].as_u64().unwrap_or(0) > 0)
    {
        "Popular"
    } else {
        "Songs"
    };
    egui::ScrollArea::vertical().show(ui, |ui| {
        detail::hero(
            ui,
            v,
            Hero {
                label: "Artist",
                title: &a.card.title,
                meta: &meta,
                artist: None,
                art: &a.card.art,
                round: true,
            },
        );
        detail::actions(ui, v, &ids, true, None);
        section(ui, heading, None, v);
        ui.push_id("popular tracks", |ui| {
            std::mem::swap(
                &mut v.views.artist_popular_selection,
                &mut v.views.selection,
            );
            super::track_rows(ui, v, &popular, None, Columns::Popular);
            std::mem::swap(
                &mut v.views.artist_popular_selection,
                &mut v.views.selection,
            );
        });
        if !a.albums.is_empty() {
            section(ui, "Albums", None, v);
            cards::grid(
                ui,
                v,
                a.albums.iter().map(|&i| &index.albums[i].card),
                false,
            );
        }
        if ids.len() > 5 {
            section(ui, "All songs", None, v);
            super::track_rows(ui, v, &ids, None, Columns::Plain);
        }
    });
}
