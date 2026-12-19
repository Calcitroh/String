use crate::{route::Route, smoke::Case, ui::covers::Size, view::View};
use serde_json::json;
fn covers(v: &mut View<'_>, size: Size) -> bool {
    v.s.models.songs.iter().take(14).all(|id| {
        v.covers
            .get(&v.s.models.by_id[id].cover, size, v.mono.then_some(v.tint))
            .is_some()
    })
}
pub const HOME: Case = Case {
    name: "03-home",
    prepare: |v| v.go(Route::Home),
    ready: |v| v.views.history.current == Route::Home && covers(v, Size::Medium),
};
pub const ALBUMS: Case = Case {
    name: "05-albums",
    prepare: |v| {
        v.s.set_field("albumView", json!("all"));
        v.go(Route::Albums)
    },
    ready: |v| v.views.history.current == Route::Albums && covers(v, Size::Medium),
};
/// One shelf in full (Most played albums), with the sort bar.
pub const SHELF: Case = Case {
    name: "05c-shelf",
    prepare: |v| v.go(Route::Shelf("played".into())),
    ready: |v| matches!(v.views.history.current, Route::Shelf(_)) && covers(v, Size::Medium),
};
/// Albums' Shelves, once the Spotify history is in (Gathering dust counts it) and each row's first covers are drawn.
pub const SHELVES: Case = Case {
    name: "05b-shelves",
    prepare: |v| {
        v.s.set_field("albumView", json!("shelves"));
        v.go(Route::Albums)
    },
    ready: |v| {
        if v.views.history.current != Route::Albums || v.s.spotify_loading() {
            return false;
        }
        use crate::screens::shelves::{Heard, Shelves};
        let m = &v.s.models;
        let shelves = Shelves::build(
            m,
            &Heard::of(&v.s.listening, v.s.spotify_view()),
            chrono::Local::now().date_naive(),
        );
        let firsts: Vec<_> = shelves
            .rows
            .iter()
            .flat_map(|r| r.keys.iter().take(8))
            .filter_map(|k| m.catalog.albums.iter().find(|g| g.key.as_ref() == k))
            .filter_map(|g| g.ids.first())
            .map(|id| m.by_id[id].cover.clone())
            .collect();
        firsts.iter().all(|c| {
            v.covers
                .get(c, Size::Medium, v.mono.then_some(v.tint))
                .is_some()
        })
    },
};
pub const ARTISTS: Case = Case {
    name: "06-artists",
    prepare: |v| v.go(Route::Artists),
    ready: |v| v.views.history.current == Route::Artists && covers(v, Size::Medium),
};
fn album(v: &mut View<'_>) {
    if let Some(a) = v.s.models.catalog.albums.iter().max_by_key(|a| a.ids.len()) {
        v.go(Route::Album(a.key.clone()));
    }
}
fn hero_ready(v: &mut View<'_>) -> bool {
    let ids = v.s.models.context_ids(&v.context());
    let Some(id) = ids.first() else {
        return false;
    };
    v.covers
        .get(
            &v.s.models.by_id[id].cover,
            Size::Large,
            v.mono.then_some(v.tint),
        )
        .is_some()
        && covers(v, v.covers.row_size(38.))
}
pub const ALBUM: Case = Case {
    name: "07-album",
    prepare: album,
    ready: hero_ready,
};
pub const ARTIST: Case = Case {
    name: "07b-artist",
    prepare: |v| {
        if let Some(a) =
            v.s.models
                .catalog
                .artists
                .iter()
                .filter(|a| !a.key.is_empty())
                .max_by_key(|a| a.ids.len())
        {
            v.go(Route::Artist(a.key.clone()));
        } else {
            v.go(Route::Artist(Default::default()));
        }
    },
    ready: hero_ready,
};
pub const LIKED: Case = Case {
    name: "12-liked",
    prepare: |v| {
        if v.s.models.liked.is_empty()
            && let Some(id) = v.s.models.songs.first().cloned()
        {
            v.s.toggle_like(&[id]);
        }
        v.go(Route::Liked);
    },
    ready: |v| {
        v.views.history.current == Route::Liked
            && !v.s.models.liked.is_empty()
            && covers(v, v.covers.row_size(38.))
    },
};
pub const SEARCH: Case = Case {
    name: "13-search",
    prepare: |v| {
        let id =
            v.s.models
                .songs
                .iter()
                .find(|id| v.s.models.by_id[*id].title.contains("Orbit"))
                .or_else(|| v.s.models.songs.first())
                .unwrap();
        let title = &v.s.models.by_id[id].title;
        v.views.query = title
            .split_whitespace()
            .next_back()
            .unwrap_or(title)
            .to_lowercase();
        v.go(Route::Search);
    },
    ready: |v| !v.s.models.search(&v.views.query).is_empty(),
};
pub const SEARCH_GROUPS: Case = Case {
    name: "13b-search-groups",
    prepare: |v| {
        v.views.query =
            v.s.models
                .catalog
                .artists
                .iter()
                .filter(|a| !a.key.is_empty())
                .max_by_key(|a| a.ids.len())
                .map(|a| a.name.to_string())
                .unwrap_or_else(|| v.views.query.clone());
        v.go(Route::Search);
    },
    ready: |v| !v.s.models.search(&v.views.query).is_empty() && covers(v, Size::Medium),
};
pub const HOME_PLAYING: Case = Case {
    name: "26-home-playing",
    prepare: |v| {
        v.views.query.clear();
        let records = &v.s.models.catalog.albums;
        let (ids, ctx) = if let Some(a) = records.iter().max_by_key(|a| a.ids.len()) {
            (
                a.ids.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
                json!({"kind":"album","key":a.key,"name":a.name}),
            )
        } else {
            (
                v.s.models.songs.iter().map(ToString::to_string).collect(),
                json!({"kind":"songs","key":"","name":"All songs"}),
            )
        };
        let now = chrono::Local::now().timestamp_millis();
        let mut plays = v.s.field("plays").clone();
        for (i, id) in ids.iter().take(3).enumerate() {
            plays[id] = json!([3 - i, now - i as i64 * 1000]);
        }
        v.s.set_field("plays", plays);
        if v.s.models.playlists.is_empty() {
            v.s.add_playlist("Smoke mix".into(), &ids[..1]);
        }
        v.s.play_ids(v.player, &ids, 0, ctx);
        v.go(Route::Home);
    },
    ready: |v| v.st.playing && v.st.position > 0.15 && covers(v, Size::Medium),
};
pub fn skip(name: &str, v: &View<'_>) -> bool {
    name == ALBUM.name && v.s.models.catalog.albums.is_empty()
}
