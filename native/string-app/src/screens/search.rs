use super::{
    cards,
    library::{self, Index, count, section},
};
use crate::{
    model::{Ids, norm},
    ui::songs::Columns,
    view::View,
};
use egui::{Id, Ui};
use serde_json::json;
struct Results {
    catalog: u64,
    lists: u64,
    context: serde_json::Value,
    meta: String,
    normalized: String,
    tracks: Ids,
    albums: Vec<usize>,
    artists: Vec<usize>,
    playlists: Vec<usize>,
}
fn results(ui: &Ui, v: &View<'_>, index: &Index) -> std::sync::Arc<Results> {
    results_for(ui, v.s, index, v.views.query.trim())
}

fn results_for(
    ui: &Ui,
    s: &crate::playback::Session,
    index: &Index,
    query: &str,
) -> std::sync::Arc<Results> {
    // The index keeps library insertion order across album sorts. Search
    // ranks tracks independently of the Songs page and of likes.
    let slot = Id::unique("library search");
    let catalog = s.models.catalog_revision;
    let lists = s.models.playlist_content_revision;
    let old = ui
        .data(|d| d.get_temp::<std::sync::Arc<Results>>(slot))
        .filter(|r| r.catalog == catalog);
    if let Some(r) = &old
        && r.lists == lists
        && r.context["key"] == query
    {
        return r.clone();
    }
    let normalized = norm(query);
    let terms: Vec<_> = normalized.split_whitespace().collect();
    // Every term in the previous query must still match if we extended it.
    // Compare after normalization. An empty normalized query returns no
    // tracks, so it is never a starting point for a longer search.
    let prefix = old
        .as_ref()
        .filter(|r| !r.normalized.is_empty() && normalized.starts_with(&r.normalized));
    let (tracks, albums, artists) = if let Some(r) = &old
        && r.normalized == normalized
    {
        (r.tracks.clone(), r.albums.clone(), r.artists.clone())
    } else {
        let tracks = s
            .models
            .search_terms(&normalized, &terms, prefix.map(|r| &r.tracks));
        let albums = matching(&index.albums, prefix.map(|r| r.albums.as_slice()), |a| {
            album_match(a, &terms)
        });
        let artists = matching(&index.artists, prefix.map(|r| r.artists.as_slice()), |a| {
            matches!(&a.card.target, cards::Target::Page(crate::route::Route::Artist(key))
                if !key.is_empty() && terms.iter().all(|&term| key.contains(term)))
        });
        (tracks, albums, artists)
    };
    let playlists = matching(
        &index.playlists,
        prefix
            .filter(|r| r.lists == lists)
            .map(|r| r.playlists.as_slice()),
        |p| {
            let name = norm(&p.title);
            terms.iter().all(|&term| name.contains(term))
        },
    );
    let meta =
        if tracks.is_empty() && albums.is_empty() && artists.is_empty() && playlists.is_empty() {
            "Nothing matches".into()
        } else if tracks.is_empty() && albums.is_empty() && artists.is_empty() {
            count(playlists.len(), "playlist")
        } else {
            let mut details = format!(
                "{} · {} · {}",
                count(tracks.len(), "song"),
                count(albums.len(), "album"),
                count(artists.len(), "artist")
            );
            if !playlists.is_empty() {
                details.push_str(" · ");
                details.push_str(&count(playlists.len(), "playlist"));
            }
            details
        };
    let result = std::sync::Arc::new(Results {
        catalog,
        lists,
        context: context(query),
        meta,
        normalized,
        tracks,
        albums,
        artists,
        playlists,
    });
    ui.data_mut(|d| d.insert_temp(slot, result.clone()));
    result
}

fn matching<T>(items: &[T], earlier: Option<&[usize]>, matches: impl Fn(&T) -> bool) -> Vec<usize> {
    if let Some(rows) = earlier.filter(|rows| rows.len() < items.len() / 2) {
        rows.iter()
            .copied()
            .filter(|&i| matches(&items[i]))
            .collect()
    } else {
        items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| matches(item).then_some(i))
            .collect()
    }
}
fn album_match(a: &library::Album, terms: &[&str]) -> bool {
    // Catalog keys start with the normalized album title. Individual
    // query terms contain no spaces, so they cannot cross the separator
    // in "title artist". Never match a folder name from the key's suffix.
    if let cards::Target::Page(crate::route::Route::Album(key)) = &a.card.target
        && let Some((name, suffix)) = key.split_once('\u{1}')
        && !suffix.contains('\u{1}')
        && !a.card.title.contains('\u{1}')
    {
        // Compilations and missing credits display a label that can
        // differ from the credited artist's navigation key.
        let artist = match a.artist.as_ref() {
            "Various artists" => "various artists",
            "Unknown artist" => "unknown artist",
            _ => &a.artist_key,
        };
        return terms
            .iter()
            .all(|&term| name.contains(term) || artist.contains(term));
    }
    // A tag itself can contain the separator.
    let text = norm(&format!("{} {}", a.card.title, a.artist));
    terms.iter().all(|&term| text.contains(term))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{playback::Session, route::Route};
    use std::sync::Arc;

    fn same_results(ui: &Ui, s: &Session, index: &Index, query: &str) {
        let result = results_for(ui, s, index, query);
        let q = norm(query);
        let matches = |text: &str| {
            let text = norm(text);
            q.split_whitespace().all(|term| text.contains(term))
        };
        let albums: Vec<_> = index
            .albums
            .iter()
            .enumerate()
            .filter_map(|(i, a)| matches(&format!("{} {}", a.card.title, a.artist)).then_some(i))
            .collect();
        let artists: Vec<_> = index
            .artists
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                (!a.card.is(&Route::Artist("".into())) && matches(&a.card.title)).then_some(i)
            })
            .collect();
        let lists: Vec<_> = index
            .playlists
            .iter()
            .enumerate()
            .filter_map(|(i, p)| matches(&p.title).then_some(i))
            .collect();
        assert_eq!(result.albums, albums, "album query {query:?}");
        assert_eq!(result.artists, artists, "artist query {query:?}");
        assert_eq!(result.playlists, lists, "playlist query {query:?}");
        assert_eq!(
            result.tracks,
            s.models.search(query),
            "track query {query:?}"
        );
    }

    #[test]
    fn narrowing_reranks_without_losing_copies_or_new_matches_after_edits() {
        let mut lib = string_core::library::Library::default();
        for i in 0..500 {
            let title = match i {
                4 | 5 => "Late echo",
                6 => "Echo sonata",
                7 => "Echo",
                _ => "Dawn",
            };
            lib.tracks.push(
                serde_json::from_value(json!({
                    "path": format!("test/{}.mp3", if i == 5 {4} else {i}),
                    "title": title,
                    "album": format!("Album {i}"),
                    "artist": if i == 9 { "Echo" } else { "Trio" },
                }))
                .unwrap(),
            );
        }
        let mut s = Session::new(Default::default(), Default::default(), lib);
        let id = s.models.songs[0].clone();
        let list = s.new_playlist("Trio", std::slice::from_ref(&id));
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let index = Index::for_session(ui, &s);
            for q in [
                "\u{301}",
                "ec",
                "éC",
                "echo",
                "echo ",
                "echo t",
                "Echo trio",
                "Echo tri",
                "echo",
                "echo b",
                "echo bye",
                "echo by",
                "late",
                "late e",
                "late ec",
                "album 4",
                "album 45",
                "album 451",
                "trio",
                "trio x",
                "echo",
            ] {
                same_results(ui, &s, &index, q);
            }
            let before = results_for(ui, &s, &index, "echo");
            assert_eq!(before.tracks.len(), 5);
            assert_eq!(s.models.by_id[&before.tracks[0]].title.as_ref(), "Echo");
            assert!(before.playlists.is_empty());
            s.playlist_rename(&list, "Echo trio");
            let index = Index::for_session(ui, &s);
            let after = results_for(ui, &s, &index, "echo");
            assert!(Arc::ptr_eq(&before.tracks, &after.tracks));
            assert_eq!(after.playlists.len(), 1);
            assert!(after.meta.ends_with(" · 1 playlist"), "{}", after.meta);
            same_results(ui, &s, &index, "echo trio");
            s.library.tracks[0].tags.title = "Echo Trio Extra".into();
            s.rebuild();
            let index = Index::for_session(ui, &s);
            same_results(ui, &s, &index, "echo trio extra");
            assert_eq!(
                results_for(ui, &s, &index, "echo trio extra").tracks.len(),
                1
            );
        });
    }

    #[test]
    fn card_search_matches_joined_names_and_excludes_folders_for_all_edits() {
        let mut lib = string_core::library::Library::default();
        let records = [
            "Gold",
            "  SÛR  Σ",
            "Gold\u{1}Split",
            "Album１２",
            "ΟΔΟΣ",
            "∑",
            "Á\u{301}",
            "漢字",
            "first \n edition",
        ];
        let credits = [
            "Trio",
            "DJ É",
            "",
            "ΣΣ",
            "Various artists",
            "A\u{1}C",
            "Unknown artist",
            "РУСЬ",
            "  ",
            "指揮者",
        ];
        for i in 0..650 {
            let artist = credits[i % credits.len()];
            let album = records[(i / 4) % records.len()];
            let owner = if i % 11 == 0 {
                credits[(i + 3) % credits.len()]
            } else {
                ""
            };
            let path = format!("folder-only-{}/{}.mp3", i / 4, i);
            lib.tracks.push(
                serde_json::from_value(json!({
                    "path":path, "title": if i % 3 == 0 {album} else {"Own title"},
                    "artist":artist, "album":album, "albumArtist":owner,
                }))
                .unwrap(),
            );
        }
        let mut s = Session::new(Default::default(), Default::default(), lib);
        let id = s.models.songs[0].clone();
        let list = s.new_playlist("Gold lineup", std::slice::from_ref(&id));
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let index = Index::for_session(ui, &s);
            for q in records.into_iter().chain(credits).chain([
                "f",
                "fi",
                "fir",
                "first",
                "first edition",
                "first",
                "fi",
                "指揮",
                "Σ",
                "σ",
                "ς",
                "Various",
                "various gold",
                "GÓLD É",
                "DJ gold",
                "\u{301}",
                "\u{1}",
                "12",
                "folder-only",
                "漢字 trio",
                "missing",
                "A\tC",
                "artist",
                "album",
                "lineup",
                "album unknown",
                "gold",
            ]) {
                same_results(ui, &s, &index, q);
            }
            let before = results_for(ui, &s, &index, "gold");
            s.toggle_like(std::slice::from_ref(&id));
            s.models.sort_albums(&s.state);
            s.models.sort_songs(&s.state);
            let sorted = Index::for_session(ui, &s);
            assert!(Arc::ptr_eq(&before, &results_for(ui, &s, &sorted, "gold")));
            same_results(ui, &s, &sorted, "gold");
            s.playlist_rename(&list, "Different");
            let renamed = Index::for_session(ui, &s);
            same_results(ui, &s, &renamed, "gold");
            assert!(results_for(ui, &s, &renamed, "gold").playlists.is_empty());
            let only_list = results_for(ui, &s, &renamed, "different");
            assert_eq!(only_list.meta, "1 playlist");
            s.library.tracks[0].tags.album = "Changed".into();
            s.rebuild();
            let edited = Index::for_session(ui, &s);
            same_results(ui, &s, &edited, "gold");
            same_results(ui, &s, &edited, "changed");
        });
    }
}
fn context(q: &str) -> serde_json::Value {
    json!({"kind":"search","key":q,"name":format!("“{q}”")})
}
pub fn enter(ui: &Ui, v: &mut View<'_>) {
    if !v.views.query.trim().is_empty() {
        let r = results(ui, v, &Index::get(ui, v));
        if !r.tracks.is_empty() {
            v.s.play_ids(v.player, &r.tracks, 0, r.context.clone());
        }
    }
}
pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    if v.views.query.trim().is_empty() {
        library::heading(
            ui,
            "Search",
            "Type above to find songs, albums, artists and playlists",
        );
        return;
    }
    let index = Index::get(ui, v);
    let r = results(ui, v, &index);
    egui::ScrollArea::vertical().show(ui, |ui| {
        library::heading(ui, r.context["name"].as_str().unwrap_or_default(), &r.meta);
        cards::row(
            ui,
            v,
            "Artists",
            r.artists.iter().take(14).map(|&i| &index.artists[i].card),
            None,
            None,
        );
        cards::row(
            ui,
            v,
            "Albums",
            r.albums.iter().take(14).map(|&i| &index.albums[i].card),
            None,
            None,
        );
        cards::row(
            ui,
            v,
            "Playlists",
            r.playlists.iter().map(|&i| &index.playlists[i]),
            None,
            None,
        );
        if !r.tracks.is_empty() {
            section(ui, "Songs", None, v);
            super::track_rows(ui, v, &r.tracks, Some(&r.context), Columns::Plain);
        }
    });
}
