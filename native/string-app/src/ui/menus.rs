//! The song menu, the list menu, the small dialogs they open and the actions behind their entries.
//!
//! Open a menu from any screen:
//!
//! ```ignore
//! if response.secondary_clicked() {
//!     menus::track_menu(selected_ids, pointer_pos, Origin::list(list_ids, row, v.context()));
//! }
//! menus::ctx_menu(json!({"kind":"album","key":key}), pos, None);
//! ```
//!
//! `overlay` draws whatever is open once per frame, after the screens.
use crate::{
    integration::files::Files,
    model::{Ids, Models},
    playback::Session,
    playlist_tree,
    route::Route,
    theme::*,
    ui::{self, area, glyph},
    view::View,
};
use egui::{
    Align, Align2, Area, Color32, Context, Frame, Id, Key, Layout, Modifiers, Order, Painter, Pos2,
    Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui,
    epaint::Shadow,
    pos2,
    text::{CCursor, CCursorRange, LayoutJob},
    vec2,
};
use serde_json::{Value, json};
use string_core::queue::SongId;
use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};
use string_audio::Player;

/* ---------- hooks other parts fill in ---------- */

/// Work the menus hand to other parts of the app. An entry whose hook is empty is left out,
/// except Show in Explorer, which falls back to asking Windows' shell directly.
pub struct Hooks {
    /// Open the Edit info dialog for this song id.
    pub edit_info: Option<fn(&mut View<'_>, &str)>,
    /// Show this file or folder in Explorer.
    pub reveal: Option<fn(Files, &Path) -> std::io::Result<()>>,
}
static HOOKS: Mutex<Hooks> = Mutex::new(Hooks {
    edit_info: None,
    reveal: None,
});
/// `menus::hooks().edit_info = Some(open_edit_info);`
pub fn hooks() -> MutexGuard<'static, Hooks> {
    HOOKS.lock().unwrap()
}

/* ---------- state ---------- */

/// Where the songs of a song menu were picked from.
#[derive(Clone, Default)]
pub struct Origin {
    /// The list shown and the row Play starts at (the first selected row for several songs).
    pub list: Option<(Ids, usize)>,
    /// What the queue says it plays from: `{"kind","key","name"}`.
    pub ctx: Option<Value>,
    /// A playlist id and the places of the picked songs in its items, for "Remove from this playlist".
    pub playlist: Option<(String, super::songs::Selection)>,
}
impl Origin {
    /// A song picked outside any list: Play starts just these songs.
    pub fn none() -> Self {
        Self::default()
    }
    pub fn list(ids: Ids, row: usize, ctx: Value) -> Self {
        Self {
            list: Some((ids, row)),
            ctx: Some(ctx),
            playlist: None,
        }
    }
}
#[derive(Clone)]
enum Kind {
    Track {
        ids: Ids,
        origin: Origin,
    },
    List {
        ctx: Value,
        visible: Option<Ids>,
    },
    Picker {
        ids: Ids,
    },
    /// A playlist category's heading in the sidebar.
    Category {
        id: String,
    },
}
/// The list a menu shows in place of its own entries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sub {
    No,
    Playlists,
    Categories,
}
struct Menu {
    kind: Kind,
    at: Pos2,
    sub: Sub,
    rect: Rect,
    fresh: bool,
}
enum Purpose {
    NewPlaylist {
        source: Box<Kind>,
        open: bool,
        cat: Option<String>,
    },
    Rename(String),
    Delete(String),
    /// Then move this playlist into it.
    NewCategory(Option<String>),
    RenameCategory(String),
    DeleteCategory(String),
}
struct Dialog {
    title: String,
    text: String,
    value: Option<String>,
    ok: &'static str,
    danger: bool,
    purpose: Purpose,
    /// Frames left to focus the field and select its text.
    fresh: u8,
    answer: Option<bool>,
}
struct State {
    menu: Option<Menu>,
    dialog: Option<Dialog>,
    drop_demo: bool,
}
static STATE: Mutex<State> = Mutex::new(State {
    menu: None,
    dialog: None,
    drop_demo: false,
});
fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap()
}

/* ---------- opening ---------- */

fn open(kind: Kind, at: Pos2) {
    state().menu = Some(Menu {
        kind,
        at,
        sub: Sub::No,
        rect: Rect::NOTHING,
        fresh: true,
    });
}
/// The menu for one or more songs, at a screen position.
pub fn track_menu(ids: impl Into<Ids>, at: Pos2, origin: Origin) {
    let ids = ids.into();
    if !ids.is_empty() {
        open(Kind::Track { ids, origin }, at);
    }
}
/// The menu for an album, artist, playlist or other list: `ctx` is `{"kind","key"}`.
/// `visible` is the filtered list on screen, when there is one.
pub fn ctx_menu(ctx: Value, at: Pos2, visible: Option<Ids>) {
    open(Kind::List { ctx, visible }, at);
}
/// The menu of a playlist category's heading.
pub fn cat_menu(id: &str, at: Pos2) {
    open(Kind::Category { id: id.into() }, at);
}
/// Just "Add to playlist" for these songs.
pub fn playlist_picker(ids: impl Into<Ids>, at: Pos2) {
    open(Kind::Picker { ids: ids.into() }, at);
}
/// Where a right-click on this widget landed: `if let Some(at) = menu_pos(&response) { track_menu(.., at, ..) }`.
pub fn menu_pos(res: &Response) -> Option<Pos2> {
    res.secondary_clicked()
        .then(|| res.interact_pointer_pos().unwrap_or(res.rect.center()))
}
pub fn close_menu() {
    state().menu = None;
}
/// A track menu shares the table it opened on. Close it if its rows disappear or move
/// before the command, so Play cannot fall through to a different song.
pub fn list_replaced(old: &Ids, next: Option<&Ids>) {
    let mut st = state();
    if let Some(Menu {
        kind: Kind::Track { origin, .. },
        ..
    }) = &mut st.menu
        && let Some((rows, _)) = &mut origin.list
        && std::sync::Arc::ptr_eq(rows, old)
    {
        if let Some(next) = next.filter(|next| next.as_ref() == old.as_ref()) {
            *rows = next.clone();
        } else {
            st.menu = None;
        }
    }
}
pub fn is_open() -> bool {
    let s = state();
    s.menu.is_some() || s.dialog.is_some()
}
/// Ask for a name, then make the playlist with these songs; `open` also goes to its page.
pub fn new_playlist(v: &View<'_>, ids: Ids, open: bool) {
    prompt_playlist(v, Kind::Picker { ids }, open, None);
}
/// Ask for a name, then make an empty playlist in this category and go to it.
pub fn new_playlist_in(v: &View<'_>, cat: &str) {
    prompt_playlist(
        v,
        Kind::Picker {
            ids: Ids::default(),
        },
        true,
        Some(cat.into()),
    );
}
fn prompt_playlist(v: &View<'_>, source: Kind, open: bool, cat: Option<String>) {
    state().dialog = Some(Dialog {
        title: "New playlist".into(),
        text: String::new(),
        value: Some(format!("Playlist {}", v.s.models.playlists.len() + 1)),
        ok: "Create",
        danger: false,
        purpose: Purpose::NewPlaylist {
            source: Box::new(source),
            open,
            cat,
        },
        fresh: 4,
        answer: None,
    });
}
fn cat_name(v: &View<'_>, id: &str) -> Option<String> {
    v.s.models
        .playlist_cats
        .iter()
        .find(|c| c.id == id)
        .map(|c| shown_cat_name(&c.name))
}
/// A category's name as shown: "Category" while it has none.
pub fn shown_cat_name(name: &str) -> String {
    if name.trim().is_empty() {
        "Category".into()
    } else {
        name.into()
    }
}
/// Ask for a name, then make a category (and move `playlist` into it, when given).
pub fn new_category(v: &View<'_>, playlist: Option<String>) {
    state().dialog = Some(Dialog {
        title: "New category".into(),
        text: String::new(),
        value: Some(format!("Category {}", v.s.models.playlist_cats.len() + 1)),
        ok: "Create",
        danger: false,
        purpose: Purpose::NewCategory(playlist),
        fresh: 4,
        answer: None,
    });
}
pub fn rename_category(v: &View<'_>, id: &str) {
    if let Some(name) = cat_name(v, id) {
        state().dialog = Some(Dialog {
            title: "Rename category".into(),
            text: String::new(),
            value: Some(name),
            ok: "Rename",
            danger: false,
            purpose: Purpose::RenameCategory(id.into()),
            fresh: 4,
            answer: None,
        });
    }
}
pub fn delete_category(v: &View<'_>, id: &str) {
    if let Some(name) = cat_name(v, id) {
        state().dialog = Some(Dialog {
            title: "Delete category".into(),
            text: format!("Delete “{name}”? Its playlists stay, outside any category."),
            value: None,
            ok: "Delete",
            danger: true,
            purpose: Purpose::DeleteCategory(id.into()),
            fresh: 4,
            answer: None,
        });
    }
}
pub fn rename_playlist(v: &View<'_>, key: &str) {
    if let Some(p) = v.s.models.playlists.iter().find(|p| p.id == key) {
        state().dialog = Some(Dialog {
            title: "Rename playlist".into(),
            text: String::new(),
            value: Some(p.name.clone()),
            ok: "Rename",
            danger: false,
            purpose: Purpose::Rename(key.into()),
            fresh: 4,
            answer: None,
        });
    }
}
pub fn delete_playlist(v: &View<'_>, key: &str) {
    if let Some(p) = v.s.models.playlists.iter().find(|p| p.id == key) {
        state().dialog = Some(Dialog {
            title: "Delete playlist".into(),
            text: format!("Delete “{}”? The songs stay in your library.", p.name),
            value: None,
            ok: "Delete",
            danger: true,
            purpose: Purpose::Delete(key.into()),
            fresh: 4,
            answer: None,
        });
    }
}

/* ---------- words ---------- */

pub fn plural(n: usize, word: &str) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out} {word}{}", if n == 1 { "" } else { "s" })
}
/// "2 hr 5 min", "1 min 47 sec" or "22 sec".
pub fn long(seconds: f64) -> String {
    let s = seconds.max(0.).round() as u64;
    let (h, m) = (s / 3600, s % 3600 / 60);
    if h > 0 {
        format!("{h} hr {m} min")
    } else if m > 0 {
        format!("{m} min {} sec", s % 60)
    } else {
        format!("{s} sec")
    }
}

pub fn is_liked(s: &Session, id: &str) -> bool {
    match &s.field("liked")[id] {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n.as_f64() != Some(0.),
        _ => true,
    }
}
pub fn same_ctx(a: &Value, b: &Value) -> bool {
    b["kind"]
        .as_str()
        .is_some_and(|kind| is_ctx(a, kind, b["key"].as_str().unwrap_or("")))
}
pub fn is_ctx(value: &Value, kind: &str, key: &str) -> bool {
    value["kind"].as_str() == Some(kind) && value["key"].as_str().unwrap_or("") == key
}
/// The list's name as it is now (a renamed playlist shows its new name).
pub fn ctx_name(m: &Models, c: &Value) -> String {
    let key = c["key"].as_str().unwrap_or("");
    let stored = c["name"].as_str().unwrap_or("");
    let group = |groups: &[string_core::queue::Group]| {
        groups
            .iter()
            .find(|g| g.key.as_ref() == key)
            .map_or(stored, |g| &g.name)
            .to_owned()
    };
    match c["kind"].as_str() {
        Some("album") => group(&m.catalog.albums),
        Some("artist") => group(&m.catalog.artists),
        Some("pl") => m
            .playlists
            .iter()
            .find(|p| p.id == key)
            .map_or(stored, |p| &p.name)
            .to_owned(),
        Some("liked") => "Liked songs".into(),
        Some("songs") => "All songs".into(),
        Some("search") => format!("“{key}”"),
        _ => stored.into(),
    }
}
/// The page a list lives on, when it has one.
pub fn ctx_route(c: &Value) -> Option<Route> {
    let key = || c["key"].as_str().unwrap_or("");
    match c["kind"].as_str()? {
        "album" => Some(Route::Album(key().into())),
        "artist" => Some(Route::Artist(key().into())),
        "pl" => Some(Route::Playlist(key().into())),
        "liked" => Some(Route::Liked),
        "songs" => Some(Route::Songs),
        _ => None,
    }
}
fn named(m: &Models, c: &Value) -> Value {
    json!({"kind": c["kind"], "key": c["key"].as_str().unwrap_or(""), "name": ctx_name(m, c)})
}
fn title_of(m: &Models, id: &str) -> String {
    m.by_id
        .get(id)
        .map(|s| s.title.to_string())
        .unwrap_or_default()
}

/* ---------- playlists and the queue in the session ---------- */

impl Session {
    /// Queue songs by hand, next or after the others queued by hand. Returns the ones taken.
    pub fn enqueue(&mut self, p: &Player, ids: &[impl AsRef<str>], later: bool) -> Vec<String> {
        let added = self.state.queue.insert(ids, later, &self.models.catalog);
        if !added.is_empty() {
            self.queue_changed(p);
        }
        added
    }
    fn playlist_items(&mut self, key: &str) -> Option<&mut Value> {
        let pl = self
            .state
            .fields
            .get_mut("playlists")?
            .as_array_mut()?
            .iter_mut()
            .find(|p| p["id"] == key && p.is_object())?;
        if !pl["items"].is_array() {
            pl["items"] = json!([]);
        }
        Some(pl)
    }
    fn playlists_changed(&mut self) {
        self.models.refresh_playlists(&self.state);
        self.generation += 1;
        self.state_dirty = true;
    }
    /// String's copy of a picture no playlist shows any more goes once that is saved (`storage.rs`).
    fn forget_pic(&mut self, name: Option<String>) {
        let Some(name) = name else { return };
        if !crate::playlist_art::used(&self.state.fields, &name) {
            self.pics_to_forget.push(name);
        }
    }
    /// A picture of the playlist's own (`None`: its songs' covers again).
    pub fn playlist_set_pic(&mut self, key: &str, pic: Option<&str>) {
        let old = playlist_tree::set_pic(&mut self.state.fields, key, pic);
        if old.as_deref() != pic {
            self.playlists_changed();
            self.forget_pic(old);
        }
    }
    /// Move a playlist within or between categories. True when it moved.
    pub fn playlist_place(&mut self, key: &str, to: &playlist_tree::Spot) -> bool {
        let moved = playlist_tree::move_playlist(&mut self.state.fields, key, to);
        if moved {
            self.playlists_changed();
        }
        moved
    }
    pub fn category_new(&mut self, name: &str) -> String {
        let id = playlist_tree::new_cat(&mut self.state.fields, name);
        self.playlists_changed();
        id
    }
    pub fn category_rename(&mut self, id: &str, name: &str) {
        if playlist_tree::rename_cat(&mut self.state.fields, id, name) {
            self.playlists_changed();
        }
    }
    /// Fold a category shut or open it. Nothing else changes, so lists built from the playlists stay.
    pub fn category_toggle(&mut self, id: &str) {
        if let Some(closed) = playlist_tree::toggle_cat(&mut self.state.fields, id) {
            if let Some(cat) = self.models.playlist_cats.iter_mut().find(|c| c.id == id) {
                cat.closed = closed;
                self.models.playlists_changed();
            } else {
                self.models.refresh_playlists(&self.state);
            }
            self.state_dirty = true;
        }
    }
    /// Returns the deleted category's name.
    pub fn category_delete(&mut self, id: &str) -> Option<String> {
        let name = playlist_tree::delete_cat(&mut self.state.fields, id)?;
        self.playlists_changed();
        Some(name)
    }
    pub fn category_move(&mut self, id: &str, before: Option<&str>) -> bool {
        let moved = playlist_tree::move_cat(&mut self.state.fields, id, before);
        if moved {
            self.playlists_changed();
        }
        moved
    }
    /// Raw item positions survive hidden, missing and malformed entries. Borrow
    /// each path directly from the playlist while building a page or a menu.
    pub fn playlist_rows<'a>(
        &'a self,
        key: &str,
    ) -> impl Iterator<Item = (usize, &'a str, i64)> + use<'a> {
        self.field("playlists")
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["id"] == key)
            .and_then(|p| p["items"].as_array())
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, v)| {
                let id = v.as_str().or_else(|| v["id"].as_str())?;
                let at = v["at"].as_f64().unwrap_or(0.) as i64;
                Some((i, id, at))
            })
    }
    pub fn playlist_entries(&self, key: &str) -> Vec<(usize, String, i64)> {
        self.playlist_rows(key)
            .map(|(i, id, at)| (i, id.to_owned(), at))
            .collect()
    }
    pub fn new_playlist(&mut self, name: &str, ids: &[SongId]) -> String {
        let now = chrono::Local::now().timestamp_millis();
        let id = format!("{:x}", rand::random::<u64>());
        let lists = self
            .state
            .fields
            .get_or_insert_with("playlists", || json!([]));
        if !lists.is_array() {
            *lists = json!([]);
        }
        let items: Vec<_> = ids.iter().map(|id| json!({"id": id, "at": now})).collect();
        lists
            .as_array_mut()
            .unwrap()
            .push(json!({"id": id, "name": name, "items": items, "created": now, "updated": now}));
        // Outside any category: last of those, before the categories, as the sidebar shows it.
        playlist_tree::regroup(&mut self.state.fields);
        self.playlists_changed();
        id
    }
    /// Add the songs the playlist doesn't have yet. Returns those.
    pub fn playlist_add(&mut self, key: &str, ids: &[impl AsRef<str>]) -> Vec<String> {
        let now = chrono::Local::now().timestamp_millis();
        let Some(pl) = self.playlist_items(key) else {
            return vec![];
        };
        let items = pl["items"].as_array_mut().unwrap();
        let mut seen: std::collections::HashSet<&str> = items.iter()
            .filter_map(|v| v.as_str().or_else(|| v["id"].as_str())).collect();
        let fresh: Vec<_> = ids.iter().map(AsRef::as_ref).filter(|id| seen.insert(*id)).map(str::to_owned).collect();
        if fresh.is_empty() {
            return fresh;
        }
        items.extend(fresh.iter().map(|id| json!({"id": id, "at": now})));
        pl["updated"] = now.into();
        self.playlists_changed();
        fresh
    }
    pub fn playlist_rename(&mut self, key: &str, name: &str) {
        if let Some(pl) = self
            .state
            .fields
            .get_mut("playlists")
            .and_then(Value::as_array_mut)
            .and_then(|a| a.iter_mut().find(|p| p["id"] == key))
        {
            pl["name"] = name.into();
            pl["updated"] = chrono::Local::now().timestamp_millis().into();
            self.playlists_changed();
        }
    }
    /// Returns the deleted playlist's name.
    pub fn playlist_delete(&mut self, key: &str) -> Option<String> {
        let lists = self.state.fields.get_mut("playlists")?.as_array_mut()?;
        let i = lists.iter().position(|p| p["id"] == key)?;
        let gone = lists.remove(i);
        self.playlists_changed();
        self.forget_pic(gone["pic"].as_str().map(str::to_owned));
        Some(gone["name"].as_str().unwrap_or("").to_owned())
    }
    /// Take out the entries at these places in the playlist's items.
    pub fn playlist_remove(&mut self, key: &str, places: &[usize]) {
        let now = chrono::Local::now().timestamp_millis();
        let Some(pl) = self.playlist_items(key) else {
            return;
        };
        let items = pl["items"].as_array_mut().unwrap();
        let before = items.len();
        let places: std::collections::HashSet<_> = places.iter().copied().collect();
        let mut i = 0;
        items.retain(|_| {
            i += 1;
            !places.contains(&(i - 1))
        });
        if items.len() != before {
            pl["updated"] = now.into();
            self.playlists_changed();
        }
    }
    /// Move the entries at these places so they sit before the entry now at `before`.
    pub fn playlist_move(&mut self, key: &str, places: &[usize], before: usize) {
        let now = chrono::Local::now().timestamp_millis();
        let Some(pl) = self.playlist_items(key) else {
            return;
        };
        let items = pl["items"].as_array_mut().unwrap();
        let mut places: Vec<_> = places
            .iter()
            .copied()
            .filter(|&i| i < items.len())
            .collect();
        places.sort_unstable();
        places.dedup();
        if places.is_empty() {
            return;
        }
        let at = before.min(items.len()) - places.iter().filter(|&&i| i < before).count();
        let mut moving = Vec::with_capacity(places.len());
        for &i in places.iter().rev() {
            moving.push(items.remove(i));
        }
        moving.reverse();
        let at = at.min(items.len());
        items.splice(at..at, moving);
        pl["updated"] = now.into();
        self.playlists_changed();
    }
    /// The title becomes the artist and the artist the title. Returns the new pair.
    pub fn swap_names(&mut self, p: &Player, id: &str) -> Option<(String, String)> {
        if !crate::screens::dupes::can_edit(id) {
            return None;
        }
        let song = self.models.by_id.get(id)?;
        let (title, artist) = (song.artist.to_string(), song.title.to_string());
        if title.is_empty() {
            return None;
        }
        let edits = self
            .state
            .fields
            .get_or_insert_with("edits", || json!({}));
        if !edits.is_object() {
            *edits = json!({});
        }
        let entry = &mut edits[id];
        if !entry.is_object() {
            *entry = json!({});
        }
        entry["title"] = title.clone().into();
        entry["artist"] = artist.clone().into();
        entry.as_object_mut().unwrap().remove("auto");
        self.rebuild();
        self.queue_changed(p);
        Some((title, artist))
    }
}

/* ---------- actions, each with the line it says ---------- */

pub fn play_next(v: &mut View<'_>, ids: &[SongId]) {
    v.s.enqueue(v.player, ids, false);
    v.views.toast.set(if let [id] = ids {
        format!("{} plays next", title_of(&v.s.models, id))
    } else {
        format!("{} play next", plural(ids.len(), "song"))
    });
}
/// Add to the queue and say what was really added.
pub fn queue_tracks(v: &mut View<'_>, ids: &[SongId]) {
    let added = v.s.enqueue(v.player, ids, true);
    let name = match &added[..] {
        [] => return,
        [id] => title_of(&v.s.models, id),
        _ => String::new(),
    };
    v.views.toast.set(format!(
        "{} added to the queue",
        if name.is_empty() {
            plural(added.len(), "song")
        } else {
            name
        }
    ));
}
/// Move a playlist into a category (`None`: out of every category), last in it, and say so.
pub fn move_to_category(v: &mut View<'_>, key: &str, cat: Option<String>) {
    let to = playlist_tree::Spot { cat, before: None };
    let name =
        v.s.models
            .playlists
            .iter()
            .find(|p| p.id == key)
            .map(|p| p.name.clone());
    if v.s.playlist_place(key, &to)
        && let Some(name) = name
    {
        let into = to
            .cat
            .as_deref()
            .and_then(|c| cat_name(v, c))
            .map_or_else(|| "out of its category".to_owned(), |c| format!("to {c}"));
        v.views.toast.set(format!("Moved {name} {into}"));
    }
}
pub fn add_to_playlist(v: &mut View<'_>, key: &str, ids: &[SongId]) {
    let Some(name) =
        v.s.models
            .playlists
            .iter()
            .find(|p| p.id == key)
            .map(|p| p.name.clone())
    else {
        return;
    };
    let fresh = v.s.playlist_add(key, ids);
    v.views.toast.set(match &fresh[..] {
        [] => format!("Already in {name}"),
        [id] => format!("{} added to {name}", title_of(&v.s.models, id)),
        _ => format!("{} added to {name}", plural(fresh.len(), "song")),
    });
}
pub fn toggle_like(v: &mut View<'_>, ids: &[SongId]) {
    let on = !ids.iter().all(|id| is_liked(v.s, id));
    v.s.toggle_like(ids);
    v.views.toast.set(if on {
        format!("Added to Liked ({})", ids.len())
    } else {
        "Removed from Liked".into()
    });
}
/// The big play button of a list: pause or resume when it is what plays, else start it.
pub fn play_ctx(v: &mut View<'_>, ctx: &Value, visible: Option<&Ids>) {
    if visible.is_none() && same_ctx(v.s.state.queue.context(None), ctx) && v.s.current().is_some()
    {
        v.s.toggle(v.player);
        return;
    }
    let ids = visible
        .cloned()
        .unwrap_or_else(|| v.s.models.context_ids(ctx));
    if ids.is_empty() {
        v.views.toast.set("Nothing to play there yet");
        return;
    }
    let at = if v.s.state.queue.shuffled() { -1 } else { 0 };
    let ctx = named(&v.s.models, ctx);
    v.s.play_ids(v.player, &ids, at, ctx);
}
pub fn shuffle_ctx(v: &mut View<'_>, ctx: &Value, visible: Option<&Ids>) {
    let ids = visible
        .cloned()
        .unwrap_or_else(|| v.s.models.context_ids(ctx));
    if ids.is_empty() {
        return;
    }
    if !v.s.state.queue.shuffled() {
        v.shuffle();
    }
    let ctx = named(&v.s.models, ctx);
    v.s.play_ids(v.player, &ids, -1, ctx);
}
fn reveal(ctx: &Context, v: &View<'_>, path: PathBuf) {
    let hook = hooks().reveal;
    if hook.is_none() && v.force_mute {
        return;
    }
    let files = v.platform.files();
    crate::services::fire(ctx, move |_| {
        if let Some(show) = hook {
            return show(files, &path);
        }
        // Windows' own way to open a folder with a file selected: no command line to quote.
        string_platform::files::reveal(&path)
    });
}

/* ---------- the menu ---------- */

#[derive(Clone)]
enum Cmd {
    Play,
    Shuffle,
    PlayNext,
    Queue,
    Picker,
    Back,
    NewPlaylist,
    AddTo(String),
    Like,
    RemoveFromPlaylist,
    Go(Route),
    EditInfo(String),
    Swap(String),
    Reveal(PathBuf),
    Rename(String),
    Delete(String),
    Categories,
    MoveTo(String, Option<String>),
    NewCategoryFor(String),
    Picture(String),
    NoPicture(String),
    NewPlaylistIn(String),
    RenameCategory(String),
    DeleteCategory(String),
    Fold(String),
}
enum Entry {
    Head(String),
    Sep,
    Item {
        label: String,
        icon: &'static str,
        key: &'static str,
        cmd: Cmd,
    },
}
impl Entry {
    fn height(&self) -> f32 {
        match self {
            Self::Head(_) => 26.,
            Self::Sep => 11.,
            Self::Item { .. } => 34.,
        }
    }
}
fn item(label: &str, icon: &'static str, cmd: Cmd) -> Entry {
    Entry::Item {
        label: label.into(),
        icon,
        key: "",
        cmd,
    }
}
fn picker(v: &View<'_>, out: &mut Vec<Entry>) {
    out.push(item("New playlist…", "plus", Cmd::NewPlaylist));
    let mut lists: Vec<_> =
        v.s.field("playlists")
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                Some((
                    p["updated"].as_f64().unwrap_or(0.) as i64,
                    p["id"].as_str()?,
                    p["name"].as_str()?,
                ))
            })
            .collect();
    if !lists.is_empty() {
        out.push(Entry::Sep);
    }
    lists.sort_by_key(|l| Reverse(l.0));
    for (_, id, name) in lists {
        out.push(item(name, "list", Cmd::AddTo(id.into())));
    }
}
fn list_ids(v: &View<'_>, ctx: &Value, visible: &Option<Ids>) -> Ids {
    visible
        .clone()
        .unwrap_or_else(|| v.s.models.context_ids(ctx))
}
/// "Move to category": none, each category, a new one. The one it's in is ticked.
fn cat_picker(v: &View<'_>, playlist: &str, out: &mut Vec<Entry>) {
    let now =
        v.s.models
            .playlists
            .iter()
            .find(|p| p.id == playlist)
            .and_then(|p| p.cat);
    let mark = |on: bool| if on { "check" } else { "list" };
    out.push(item(
        "No category",
        mark(now.is_none()),
        Cmd::MoveTo(playlist.into(), None),
    ));
    for (i, c) in v.s.models.playlist_cats.iter().enumerate() {
        out.push(item(
            &shown_cat_name(&c.name),
            mark(now == Some(i)),
            Cmd::MoveTo(playlist.into(), Some(c.id.clone())),
        ));
    }
    out.push(Entry::Sep);
    out.push(item(
        "New category…",
        "plus",
        Cmd::NewCategoryFor(playlist.into()),
    ));
}
fn entries(v: &View<'_>, m: &Menu) -> Vec<Entry> {
    let mut out = vec![];
    if m.sub != Sub::No {
        out.push(item("Back", "back", Cmd::Back));
        out.push(Entry::Sep);
        match (&m.kind, m.sub) {
            (Kind::List { ctx, .. }, Sub::Categories) => {
                cat_picker(v, ctx["key"].as_str().unwrap_or(""), &mut out);
            }
            _ => picker(v, &mut out),
        }
        return out;
    }
    let sub = Entry::Item {
        label: "Add to playlist".into(),
        icon: "plus",
        key: "›",
        cmd: Cmd::Picker,
    };
    match &m.kind {
        Kind::Picker { .. } => {
            out.push(Entry::Head("Add to playlist".into()));
            picker(v, &mut out);
        }
        Kind::Track { ids, origin } => {
            let one = ids.len() == 1;
            let song = v.s.models.by_id.get(&ids[0]).filter(|_| one);
            out.push(Entry::Head(song.map_or_else(
                || plural(ids.len(), "song"),
                |s| s.title.to_string(),
            )));
            out.push(item("Play", "playf", Cmd::Play));
            out.push(item("Play next", "playnext", Cmd::PlayNext));
            out.push(item("Add to queue", "queue", Cmd::Queue));
            out.push(Entry::Sep);
            out.push(sub);
            out.push(Entry::Item {
                label: if ids.iter().all(|id| is_liked(v.s, id)) {
                    "Remove from Liked"
                } else {
                    "Add to Liked"
                }
                .into(),
                icon: "heart",
                key: "L",
                cmd: Cmd::Like,
            });
            if origin.playlist.is_some() {
                out.push(item(
                    "Remove from this playlist",
                    "trash",
                    Cmd::RemoveFromPlaylist,
                ));
            }
            if let Some(s) = song {
                out.push(Entry::Sep);
                if !s.album_key.is_empty() {
                    out.push(item(
                        "Go to album",
                        "disc",
                        Cmd::Go(Route::Album(s.album_key.clone())),
                    ));
                }
                if !s.artist.is_empty() {
                    out.push(item(
                        "Go to artist",
                        "user",
                        Cmd::Go(Route::Artist(s.artist_key.clone())),
                    ));
                }
                if hooks().edit_info.is_some() {
                    out.push(item("Edit info", "pencil", Cmd::EditInfo(s.id.as_str().to_owned())));
                }
                if !s.artist.is_empty() {
                    out.push(item(
                        "Swap title and artist",
                        "swap",
                        Cmd::Swap(s.id.as_str().to_owned()),
                    ));
                }
                out.push(item(
                    "Show in Explorer",
                    "folder",
                    Cmd::Reveal(s.path.as_ref().into()),
                ));
            }
        }
        Kind::List { ctx, visible } => {
            out.push(Entry::Head(ctx_name(&v.s.models, ctx)));
            out.push(item("Play", "playf", Cmd::Play));
            out.push(item("Shuffle", "shuffle", Cmd::Shuffle));
            out.push(item("Play next", "playnext", Cmd::PlayNext));
            out.push(item("Add to queue", "queue", Cmd::Queue));
            out.push(Entry::Sep);
            out.push(sub);
            let key = ctx["key"].as_str().unwrap_or("");
            if ctx["kind"] == "pl"
                && let Some(pl) = v.s.models.playlists.iter().find(|p| p.id == key)
            {
                out.push(Entry::Sep);
                out.push(item("Rename", "pencil", Cmd::Rename(key.into())));
                out.push(Entry::Item {
                    label: "Move to category".into(),
                    icon: "folder",
                    key: "›",
                    cmd: Cmd::Categories,
                });
                if crate::services::get().pickers() {
                    out.push(item("Choose a picture…", "image", Cmd::Picture(key.into())));
                }
                if pl.pic.is_some() {
                    out.push(item("Remove picture", "x", Cmd::NoPicture(key.into())));
                }
                out.push(Entry::Sep);
                out.push(item("Delete playlist", "trash", Cmd::Delete(key.into())));
            }
            if matches!(ctx["kind"].as_str(), Some("album" | "artist"))
                && let Some(dir) = list_ids(v, ctx, visible)
                    .first()
                    .and_then(|id| v.s.models.by_id.get(id))
                    .and_then(|s| Path::new(&*s.path).parent())
            {
                out.push(Entry::Sep);
                out.push(item("Show in Explorer", "folder", Cmd::Reveal(dir.into())));
            }
        }
        Kind::Category { id } => {
            let Some((i, c)) =
                v.s.models
                    .playlist_cats
                    .iter()
                    .enumerate()
                    .find(|(_, c)| &c.id == id)
            else {
                return out;
            };
            out.push(Entry::Head(shown_cat_name(&c.name)));
            out.push(item(
                "New playlist here",
                "plus",
                Cmd::NewPlaylistIn(id.clone()),
            ));
            let has = v.s.models.playlists.iter().any(|p| p.cat == Some(i));
            if has {
                out.push(item(
                    if c.closed {
                        "Open category"
                    } else {
                        "Fold category"
                    },
                    if c.closed { "expand" } else { "down" },
                    Cmd::Fold(id.clone()),
                ));
            }
            out.push(Entry::Sep);
            out.push(item(
                "Rename category",
                "pencil",
                Cmd::RenameCategory(id.clone()),
            ));
            out.push(item(
                "Delete category",
                "trash",
                Cmd::DeleteCategory(id.clone()),
            ));
        }
    }
    out
}
impl Kind {
    fn ids(&self, v: &View<'_>) -> Ids {
        match self {
            Self::Track { ids, .. } | Self::Picker { ids } => ids.clone(),
            Self::List { ctx, visible } => list_ids(v, ctx, visible),
            Self::Category { .. } => Ids::default(),
        }
    }
}
fn run(ui_ctx: &Context, v: &mut View<'_>, kind: Kind, cmd: Cmd) {
    match cmd {
        Cmd::Play => match &kind {
            Kind::List { ctx, visible } => play_ctx(v, ctx, visible.as_ref()),
            Kind::Track { ids, origin } => {
                let ctx = origin
                    .ctx
                    .as_ref()
                    .map_or(Value::Null, |c| named(&v.s.models, c));
                if let Some((list, row)) = &origin.list
                    && let Some(id) = list.get(*row)
                {
                    if v.s.state.queue.current() == Some(id.as_str())
                        && same_ctx(v.s.state.queue.context(None), &ctx)
                    {
                        v.s.toggle(v.player);
                    } else {
                        v.s.play_ids(v.player, list, *row as isize, ctx);
                    }
                } else {
                    v.s.play_ids(v.player, ids, 0, ctx);
                }
            }
            Kind::Picker { .. } | Kind::Category { .. } => {}
        },
        Cmd::Shuffle => {
            if let Kind::List { ctx, visible } = &kind {
                shuffle_ctx(v, ctx, visible.as_ref());
            }
        }
        Cmd::PlayNext => {
            let ids = kind.ids(v);
            if !ids.is_empty() {
                play_next(v, &ids);
            }
        }
        Cmd::Queue => queue_tracks(v, &kind.ids(v)),
        Cmd::NewPlaylist => prompt_playlist(v, kind, false, None),
        Cmd::AddTo(key) => add_to_playlist(v, &key, &kind.ids(v)),
        Cmd::Like => toggle_like(v, &kind.ids(v)),
        Cmd::RemoveFromPlaylist => {
            if let Kind::Track { origin, .. } = kind
                && let Some((key, mut picked)) = origin.playlist
            {
                let places = picked.playlist_places(&v.s.playlist_entries(&key));
                v.s.playlist_remove(&key, &places);
                v.views.selection = Default::default();
            }
        }
        Cmd::Go(route) => v.go(route),
        Cmd::EditInfo(id) => {
            let hook = hooks().edit_info;
            if let Some(f) = hook {
                f(v, &id);
            }
        }
        Cmd::Swap(id) => {
            if let Some((title, artist)) = v.s.swap_names(v.player, &id) {
                v.views.toast.set(format!("Now “{title}” by {artist}"));
            }
        }
        Cmd::Reveal(path) => reveal(ui_ctx, v, path),
        Cmd::Rename(key) => rename_playlist(v, &key),
        Cmd::Delete(key) => delete_playlist(v, &key),
        Cmd::MoveTo(key, cat) => move_to_category(v, &key, cat),
        Cmd::NewCategoryFor(key) => new_category(v, Some(key)),
        Cmd::Picture(key) => crate::playlist_art::choose(ui_ctx, v, &key),
        Cmd::NoPicture(key) => crate::playlist_art::remove(v, &key),
        Cmd::NewPlaylistIn(cat) => new_playlist_in(v, &cat),
        Cmd::RenameCategory(id) => rename_category(v, &id),
        Cmd::DeleteCategory(id) => delete_category(v, &id),
        Cmd::Fold(id) => v.s.category_toggle(&id),
        Cmd::Picker | Cmd::Categories | Cmd::Back => {}
    }
}
fn show_menu(ctx: &Context, v: &mut View<'_>) {
    let Some(mut menu) = state().menu.take() else {
        return;
    };
    let pressed_outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !menu.rect.contains(p))
    });
    let left = ctx.input(|i| {
        i.raw
            .events
            .iter()
            .any(|e| matches!(e, egui::Event::WindowFocused(false)))
    });
    if (pressed_outside && !menu.fresh) || left {
        return;
    }
    menu.fresh = false;
    let list = entries(v, &menu);
    let measure = ctx.layer_painter(egui::LayerId::background());
    let text_w = |t: &str, f: egui::FontId| {
        super::labels::unwrapped(&measure, t, f, pal().text)
            .size()
            .x
    };
    let wide = list
        .iter()
        .map(|e| match e {
            Entry::Item { label, key, .. } => {
                62. + text_w(label, font("UI", 13.)) + if key.is_empty() { 0. } else { 34. }
            }
            _ => 0.,
        })
        .fold(220_f32, f32::max)
        .min(320.);
    let screen = ctx.content_rect();
    let inner_h = list
        .iter()
        .map(Entry::height)
        .sum::<f32>()
        .min(screen.height() - 26.);
    let size = vec2(wide, inner_h + 14.);
    let min = pos2(
        menu.at.x.min(screen.right() - size.x - 6.).max(6.),
        menu.at.y.min(screen.bottom() - size.y - 6.).max(6.),
    );
    menu.rect = Rect::from_min_size(min, size);
    let hi = v.tint;
    let mut picked = None;
    Area::new(Id::unique("string menu"))
        .order(Order::Tooltip)
        .fixed_pos(min)
        .show(ctx, |ui| {
            Frame::new()
                .fill(tone(Color32::from_rgb(8, 8, 10)))
                .stroke((1., edge_or(pal().hair3)))
                .inner_margin(6)
                .shadow(Shadow {
                    offset: [0, 18],
                    blur: 48,
                    spread: 0,
                    color: Color32::from_black_alpha(170),
                })
                .show(ui, |ui| {
                    ui.set_width(wide - 14.);
                    ui.spacing_mut().item_spacing = vec2(0., 0.);
                    // Always this menu's own height: the area keeps the size of the menu shown before, which
                    // would cut a taller one short.
                    egui::ScrollArea::vertical()
                        .max_height(inner_h)
                        .min_scrolled_height(inner_h)
                        .show(ui, |ui| {
                            for (i, e) in list.iter().enumerate() {
                                let w = ui.available_width();
                                let (r, res) =
                                    ui.allocate_exact_size(vec2(w, e.height()), Sense::click());
                                let p = ui.painter();
                                match e {
                                    Entry::Head(text) => {
                                        caps(
                                            &p.with_clip_rect(r),
                                            r.left_center() + vec2(12., 0.),
                                            Align2::LEFT_CENTER,
                                            text,
                                            "HUD",
                                            10.,
                                            0.18,
                                            pal().faint,
                                        );
                                    }
                                    Entry::Sep => {
                                        p.hline(
                                            r.x_range().shrink(6.),
                                            r.center().y,
                                            (1., pal().hair2),
                                        );
                                    }
                                    Entry::Item {
                                        label, icon, key, ..
                                    } => {
                                        let hot = res.hovered();
                                        if hot {
                                            p.rect_filled(r, 0, hi.ink(0.1));
                                        }
                                        glyph::draw(
                                            p,
                                            area(r.left() + 12., r.center().y - 7.5, 15., 15.),
                                            icon,
                                            pal().muted,
                                        );
                                        let end =
                                            r.right() - if key.is_empty() { 12. } else { 40. };
                                        ui::label(
                                            p,
                                            Rect::from_min_max(
                                                pos2(r.left() + 38., r.top()),
                                                pos2(end, r.bottom()),
                                            ),
                                            label,
                                            "UI",
                                            13.,
                                            if hot { pal().text } else { pal().secondary },
                                        );
                                        if !key.is_empty() {
                                            p.text(
                                                r.right_center() - vec2(12., 0.),
                                                Align2::RIGHT_CENTER,
                                                key,
                                                font("Mono", if *key == "›" { 13. } else { 10.5 }),
                                                pal().faint,
                                            );
                                        }
                                        if res.clicked() {
                                            picked = Some(i);
                                        }
                                    }
                                }
                            }
                        });
                });
        });
    let cmd = picked.and_then(|i| match &list[i] {
        Entry::Item { cmd, .. } => Some(cmd.clone()),
        _ => None,
    });
    match cmd {
        Some(Cmd::Picker) => menu.sub = Sub::Playlists,
        Some(Cmd::Categories) => menu.sub = Sub::Categories,
        Some(Cmd::Back) => menu.sub = Sub::No,
        Some(cmd) => {
            run(ctx, v, menu.kind, cmd);
            return;
        }
        None => {}
    }
    let mut s = state();
    if s.menu.is_none() {
        s.menu = Some(menu);
    }
}

/* ---------- the dialog ---------- */

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Ghost,
    Primary,
    Danger,
}
fn dialog_btn(ui: &mut Ui, text: &str, look: Look, hi: Tint) -> Response {
    let ink = Color32::from_rgb(5, 5, 6);
    let mut job = LayoutJob::simple_singleline(text.to_uppercase(), font("HUD", 11.5), pal().text);
    job.sections[0].format.extra_letter_spacing = 1.6;
    let galley = ui.painter().layout_job(job);
    let (r, res) = ui.allocate_exact_size(vec2(galley.size().x + 34., 36.), Sense::click());
    let p = ui.painter();
    let hot = res.hovered() || res.has_focus();
    let color = match look {
        Look::Ghost => {
            if hot {
                p.rect(
                    r,
                    0,
                    Color32::from_white_alpha(10),
                    (1., pal().hair2),
                    StrokeKind::Inside,
                );
            }
            if hot { pal().text } else { pal().muted }
        }
        Look::Primary => {
            let (a, b) = (r.min, r.max);
            p.add(Shape::convex_polygon(
                vec![
                    pos2(a.x + 8., a.y),
                    pos2(b.x, a.y),
                    pos2(b.x, b.y - 8.),
                    pos2(b.x - 8., b.y),
                    pos2(a.x, b.y),
                    pos2(a.x, a.y + 8.),
                ],
                if hot { Color32::WHITE } else { hi.ink(1.) },
                Stroke::NONE,
            ));
            ink
        }
        Look::Danger => {
            if hot {
                p.rect_filled(r, 0, Color32::WHITE);
                ink
            } else {
                let stripes = p.with_clip_rect(r);
                let mut x = r.left() - r.height();
                while x < r.right() {
                    stripes.line_segment(
                        [pos2(x, r.bottom()), pos2(x + r.height(), r.top())],
                        (4.2, Color32::from_white_alpha(18)),
                    );
                    x += 17.;
                }
                p.rect_stroke(
                    r,
                    0,
                    (1., Color32::from_white_alpha(128)),
                    StrokeKind::Inside,
                );
                pal().text
            }
        }
    };
    p.galley_with_override_text_color(
        Align2::CENTER_CENTER
            .anchor_size(r.center(), galley.size())
            .min,
        galley,
        color,
    );
    res
}
fn show_dialog(ctx: &Context, v: &mut View<'_>) {
    let Some(mut d) = state().dialog.take() else {
        return;
    };
    let hi = v.tint;
    let width = 412_f32.min(ctx.content_rect().width() * 0.92 - 48.);
    let mut answer = d.answer.take();
    let modal = egui::Modal::new(Id::unique("string ask"))
        .backdrop_color(Color32::from_black_alpha(158))
        .frame(
            Frame::new()
                .fill(tone(Color32::from_rgb(8, 8, 10)))
                .stroke((1., edge_or(pal().hair3)))
                .inner_margin(egui::Margin::symmetric(24, 22))
                .shadow(Shadow {
                    offset: [0, 24],
                    blur: 70,
                    spread: 0,
                    color: Color32::from_black_alpha(178),
                }),
        )
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = vec2(8., 0.);
            let (r, _) = ui.allocate_exact_size(vec2(width, 13.), Sense::hover());
            caps(
                ui.painter(),
                r.left_center(),
                Align2::LEFT_CENTER,
                &d.title,
                "HUD",
                13.,
                0.24,
                hi.ink(1.),
            );
            ui.add_space(16.);
            if let Some(value) = &mut d.value {
                let (r, _) = ui.allocate_exact_size(vec2(width, 40.), Sense::hover());
                let id = Id::unique("string ask field");
                let focused = ui.memory(|m| m.has_focus(id));
                ui.painter().rect(
                    r,
                    0,
                    Color32::from_black_alpha(128),
                    (1., if focused { hi.ink(0.6) } else { pal().hair2 }),
                    StrokeKind::Inside,
                );
                let field = ui.put(
                    r.shrink2(vec2(12., 6.)),
                    egui::TextEdit::singleline(value)
                        .id(id)
                        .font(font("UI", 13.5))
                        .char_limit(120)
                        .desired_width(f32::INFINITY)
                        .frame(Frame::NONE)
                        // `put` hands the box the whole field's height: keep the line in its middle.
                        .align(Align2::LEFT_CENTER),
                );
                if d.fresh > 0 {
                    d.fresh -= 1;
                    field.request_focus();
                    if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
                        st.cursor.set_char_range(Some(CCursorRange::two(
                            CCursor::new(0),
                            CCursor::new(value.chars().count()),
                        )));
                        egui::TextEdit::store_state(ui.ctx(), id, st);
                        d.fresh = 0;
                    }
                    ui.ctx().request_repaint();
                }
            } else {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&d.text)
                            .font(font("UI", 13.5))
                            .color(pal().secondary),
                    )
                    .wrap(),
                );
            }
            ui.add_space(20.);
            ui.allocate_ui_with_layout(
                vec2(width, 36.),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 10.;
                    let look = if d.danger {
                        Look::Danger
                    } else {
                        Look::Primary
                    };
                    if dialog_btn(ui, d.ok, look, hi).clicked() {
                        answer = Some(true);
                    }
                    if dialog_btn(ui, "Cancel", Look::Ghost, hi).clicked() {
                        answer = Some(false);
                    }
                },
            );
        });
    if answer.is_none() && modal.should_close() {
        answer = Some(false);
    }
    match answer {
        None => {
            let mut s = state();
            if s.dialog.is_none() {
                s.dialog = Some(d);
            }
        }
        Some(false) => {}
        Some(true) => {
            let text = d.value.as_deref().unwrap_or("").trim().to_owned();
            match d.purpose {
                _ if d.value.is_some() && text.is_empty() => {}
                Purpose::NewPlaylist { source, open, cat } => {
                    let ids = source.ids(v);
                    let id = v.s.new_playlist(&text, &ids);
                    if let Some(cat) = cat {
                        let to = playlist_tree::Spot {
                            cat: Some(cat),
                            before: None,
                        };
                        v.s.playlist_place(&id, &to);
                    }
                    if !ids.is_empty() {
                        v.views
                            .toast
                            .set(format!("{} added to {text}", plural(ids.len(), "song")));
                    }
                    if open {
                        v.go(Route::Playlist(id));
                    }
                }
                Purpose::Rename(key) => v.s.playlist_rename(&key, &text),
                Purpose::NewCategory(playlist) => {
                    let cat = v.s.category_new(&text);
                    if let Some(key) = playlist {
                        move_to_category(v, &key, Some(cat));
                    }
                }
                Purpose::RenameCategory(id) => v.s.category_rename(&id, &text),
                Purpose::DeleteCategory(id) => {
                    if let Some(name) = v.s.category_delete(&id) {
                        v.views
                            .toast
                            .set(format!("Deleted {}", shown_cat_name(&name)));
                    }
                }
                Purpose::Delete(key) => {
                    if let Some(name) = v.s.playlist_delete(&key) {
                        v.views.toast.set(format!("Deleted {name}"));
                        if v.views.history.current == Route::Playlist(key) {
                            v.go(Route::Home);
                        }
                    }
                }
            }
        }
    }
}

/* ---------- drawing helpers shared with the drawer and the playlist page ---------- */

/// Upper-case HUD lettering with wide spacing (`em` of the size). Returns where it was drawn.
#[allow(clippy::too_many_arguments)]
pub fn caps(
    p: &Painter,
    pos: Pos2,
    anchor: Align2,
    text: &str,
    face: &str,
    size: f32,
    em: f32,
    color: Color32,
) -> Rect {
    let mut job = LayoutJob::simple_singleline(text.to_uppercase(), font(face, size), color);
    job.sections[0].format.extra_letter_spacing = size * em;
    let galley = p.layout_job(job);
    let rect = anchor.anchor_size(pos, galley.size());
    p.galley(rect.min, galley, color);
    rect
}
/// The dashed note shown where a list is empty. Returns the height used.
pub fn empty_note(ui: &mut Ui, text: &str) -> f32 {
    let w = ui.available_width();
    let mut job = LayoutJob::simple(
        text.to_uppercase(),
        font("Mono", 11.),
        pal().faint,
        (w - 36.).max(40.),
    );
    job.halign = Align::Center;
    job.sections[0].format.extra_letter_spacing = 0.9;
    job.sections[0].format.line_height = Some(17.6);
    let galley = ui.painter().layout_job(job);
    let h = galley.size().y + 36.;
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter();
    let c = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    p.extend(Shape::dashed_line(&c, (1., pal().hair2), 4., 3.));
    p.galley(pos2(r.center().x, r.top() + 18.), galley, pal().faint);
    h
}
/// The four little level bars beside the song that plays.
pub fn eq_bars(p: &Painter, r: Rect, playing: bool, time: f64, hi: Tint) {
    let base = pos2(r.center().x - 9., r.center().y + 7.);
    for (i, (period, shift)) in [(1., 0.), (0.8, 0.3), (1.15, 0.6), (0.9, 0.15)]
        .into_iter()
        .enumerate()
    {
        let phase = if playing {
            time / period + shift
        } else {
            shift
        };
        let level = 0.25 + 0.75 * (0.5 - 0.5 * (phase * std::f64::consts::TAU).cos()) as f32;
        let x = base.x + i as f32 * 5.;
        p.rect_filled(
            Rect::from_min_max(pos2(x, base.y - 14. * level), pos2(x + 3., base.y)),
            0,
            hi.ink(1.),
        );
    }
}

/* ---------- once per frame ---------- */

/// Called first in the key handling: true while a dialog or a menu has the keyboard.
pub fn takes_keys(ctx: &Context) -> bool {
    let mut s = state();
    if let Some(d) = &mut s.dialog {
        // On a focused button Enter is that button's click (Cancel cancels), so it's left for the button.
        let on_button = ctx
            .memory(|m| m.focused())
            .is_some_and(|f| f != Id::unique("string ask field"));
        // Taken here so the page underneath never sees the key.
        ctx.input_mut(|i| {
            if !on_button && i.consume_key(Modifiers::NONE, Key::Enter) {
                d.answer = Some(true);
            } else if i.consume_key(Modifiers::NONE, Key::Escape) {
                d.answer = Some(false);
            }
        });
        return true;
    }
    if s.menu.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        s.menu = None;
        return true;
    }
    false
}
/// The drop zone while files are dragged over the window, and dropped files sent off to be sorted (see
/// `spotify::Drops`); `App::logic` takes in where they went.
fn drops(
    ctx: &Context,
    hi: Tint,
    adds: &crate::add_work::Input,
    sorter: &mut crate::integration::spotify::Drops,
    on_stats: bool,
    toast: &mut ui::Toast,
) {
    sorter.attach(ctx);
    let (hovering, dropped) = ctx.input(|i| {
        (
            !i.raw.hovered_files.is_empty(),
            i.raw
                .dropped_files
                .iter()
                .map(|d| d.path().to_owned())
                .collect::<Vec<_>>(),
        )
    });
    if hovering || state().drop_demo {
        let r = ctx.content_rect().shrink(10.);
        let p = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("dropzone")));
        // Lighter on Stats, where the Spotify panel lights up underneath.
        let wash = if on_stats { 120 } else { 184 };
        p.rect_filled(r, 0, Color32::from_black_alpha(wash));
        let c = [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
            r.left_top(),
        ];
        p.extend(Shape::dashed_line(&c, (1., hi.ink(0.7)), 5., 4.));
        caps(
            &p,
            r.center(),
            Align2::CENTER_CENTER,
            if on_stats {
                "Drop a Spotify export, or folders and songs to add them"
            } else {
                "Drop folders or songs to add them"
            },
            "HUD",
            14.,
            0.3,
            hi.ink(1.),
        );
    }
    if !dropped.is_empty() && !sorter.send(dropped, on_stats, adds) {
        toast.set("String could not take more songs.");
    }
}
/// The label that follows the pointer while songs are dragged.
pub fn ghost(ctx: &Context, at: Pos2, text: String, hi: Tint) {
    let p = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("drag ghost")));
    let galley = p.layout_no_wrap(text, font("Strong", 12.), Color32::WHITE);
    let r = Rect::from_min_size(at + vec2(12., 14.), galley.size() + vec2(24., 16.));
    p.rect(r, 0, Color32::BLACK, (1., hi.ink(0.6)), StrokeKind::Inside);
    p.galley(r.min + vec2(12., 8.), galley, Color32::WHITE);
}
pub fn drag_text(m: &Models, ids: &[SongId]) -> String {
    match ids {
        [id] => title_of(m, id),
        _ => plural(ids.len(), "song"),
    }
}
fn drag_ghost(ctx: &Context, v: &View<'_>) {
    if let Some(ids) = egui::DragAndDrop::payload::<Ids>(ctx)
        && let Some(at) = ctx.pointer_latest_pos()
    {
        ghost(ctx, at, drag_text(&v.s.models, &ids), v.tint);
        ctx.request_repaint();
    }
}
/// Draw the open menu and dialog, the drag label and the file drop zone. Call after the screens.
pub fn overlay(ui: &mut Ui, v: &mut View<'_>) {
    let ctx = ui.ctx().clone();
    if std::mem::take(&mut v.views.adding_playlist) {
        // The Now Playing "+" asks for a playlist holding the current song.
        let ids =
            v.s.state
                .queue
                .current()
                .filter(|_| v.views.overlay.is_some())
                .map(SongId::from)
                .into_iter()
                .collect();
        new_playlist(v, ids, false);
    }
    let on_stats = v.views.history.current == Route::Stats && v.views.overlay.is_none();
    drops(
        &ctx,
        v.tint,
        v.adds,
        &mut v.views.drops,
        on_stats,
        &mut v.views.toast,
    );
    drag_ghost(&ctx, v);
    show_menu(&ctx, v);
    show_dialog(&ctx, v);
}

/* ---------- smoke cases ---------- */

#[cfg(test)]
mod drop_tests;

pub mod smoke {
    use super::*;
    use crate::ui::covers::Size;
    fn covers_ready(v: &mut View<'_>) -> bool {
        // Only the covers a screen can show at once: the cache rightly keeps far fewer than a big library.
        let ids = v.s.models.songs.clone();
        let song_size = v.covers.row_size(38.);
        let queue_size = v.covers.row_size(36.);
        let tint = v.mono.then_some(v.tint);
        ids.iter().take(24).all(|id| {
            let cover = &v.s.models.by_id[id].cover;
            v.covers.get(cover, song_size, tint).is_some()
                && (!v.views.queue
                    || queue_size == song_size
                    || v.covers.get(cover, queue_size, tint).is_some())
        })
    }
    /// Two playlists, a liked song and a queue with two songs added by hand.
    fn seed(v: &mut View<'_>) {
        let songs = v.s.models.songs.clone();
        if songs.is_empty() || !v.s.models.playlists.is_empty() {
            return;
        }
        let pick = |n: usize| songs[n % songs.len()].clone();
        v.s.new_playlist("Smoke mix", &[pick(5), pick(0), pick(2), pick(6)]);
        let many: Vec<_> = songs.iter().take(7).cloned().collect();
        v.s.new_playlist("Long drive", &many);
        v.s.new_playlist("Empty for now", &[]);
        v.s.toggle_like(&[pick(5)]);
    }
    fn first_list(v: &View<'_>) -> Option<String> {
        v.s.models.playlists.first().map(|p| p.id.clone())
    }
    pub fn queue(v: &mut View<'_>) {
        *state() = State {
            menu: None,
            dialog: None,
            drop_demo: false,
        };
        seed(v);
        v.go(Route::Songs);
        let songs = v.s.models.songs.clone();
        if songs.is_empty() {
            return;
        }
        v.s.play_ids(
            v.player,
            &songs,
            1,
            json!({"kind":"songs","key":"","name":"All songs"}),
        );
        v.s.state.queue.clear_manual();
        v.s.enqueue(v.player, &[songs[0].clone()], true);
        v.s.enqueue(v.player, &[songs[songs.len() - 1].clone()], true);
        crate::ui::queue_drawer::set_tab(false);
        v.views.queue = true;
    }
    pub fn recent(v: &mut View<'_>) {
        crate::ui::queue_drawer::set_tab(true);
        v.views.queue = true;
    }
    pub fn menu(v: &mut View<'_>) {
        crate::ui::queue_drawer::set_tab(false);
        v.go(Route::Songs);
        let ids = v.s.models.songs.clone();
        if let Some(id) = ids.get(2) {
            v.views.selection.choose(2, false, false);
            track_menu(
                vec![id.clone()],
                pos2(566., 300.),
                Origin::list(ids.clone(), 2, v.context()),
            );
        }
    }
    pub fn playlist(v: &mut View<'_>) {
        close_menu();
        if let Some(id) = first_list(v) {
            v.go(Route::Playlist(id));
            v.views.selection.choose(1, false, false);
        }
    }
    pub fn dropping(v: &mut View<'_>) {
        let picked: Ids =
            v.s.models
                .playlists
                .first()
                .map(|p| p.ids.iter().skip(1).take(2).cloned().collect())
                .unwrap_or_default();
        if let Some(id) = v.s.models.playlists.get(1).map(|p| p.id.clone()) {
            crate::ui::side_playlists::demo_drop(Some((id, picked)));
        }
        v.views.selection.indices.extend([1, 2]);
    }
    pub fn list_menu(v: &mut View<'_>) {
        crate::ui::side_playlists::demo_drop(None);
        if let Some(id) = first_list(v) {
            ctx_menu(json!({"kind":"pl","key":id}), pos2(60., 380.), None);
        }
    }
    pub fn dialog(v: &mut View<'_>) {
        close_menu();
        if let Some(id) = first_list(v) {
            delete_playlist(v, &id);
        }
    }
    /// The New playlist dialog, its name ready to type over.
    pub fn naming(v: &mut View<'_>) {
        close_menu();
        prompt_playlist(
            v,
            Kind::Picker {
                ids: Ids::default(),
            },
            false,
            None,
        );
    }
    /// The playlist filtered to two songs, with the menu for both.
    pub fn filtered(v: &mut View<'_>) {
        state().dialog = None;
        let Some(id) = first_list(v) else {
            return;
        };
        // Filter by a word from the playlist's own first song, so any test library works.
        let entries = v.s.playlist_entries(&id);
        let word = entries
            .iter()
            .find_map(|e| v.s.models.by_id.get(&e.1))
            .and_then(|s| s.title.split_whitespace().last().map(str::to_lowercase))
            .unwrap_or_else(|| "song".into());
        v.views.filter = word.clone();
        let shown: Vec<_> = entries
            .into_iter()
            .filter(|e| {
                v.s.models
                    .by_id
                    .get(&e.1)
                    .is_some_and(|s| s.title.to_lowercase().contains(&word))
            })
            .collect();
        let ids: Ids = shown.iter().map(|e| e.1.as_str().into()).collect();
        let mut selection = crate::ui::songs::Selection::default();
        selection.bind(&ids, Some(&shown.iter().map(|e| e.2).collect()));
        selection.indices.extend(0..ids.len());
        track_menu(
            ids.clone(),
            pos2(700., 500.),
            Origin {
                list: Some((ids, 0)),
                ctx: Some(json!({"kind":"pl","key":id})),
                playlist: Some((id, selection)),
            },
        );
    }
    pub fn picker(v: &mut View<'_>) {
        v.views.filter.clear();
        let ids = v.s.models.songs.clone();
        playlist_picker(ids, pos2(700., 420.));
    }
    /// Two categories: one open with two playlists in it, one folded.
    pub fn categories(v: &mut View<'_>) {
        reset(v);
        if v.s.models.playlist_cats.is_empty() {
            let songs = v.s.models.songs.clone();
            for (name, skip) in [("Long drive", 0), ("Slow ones", 3)] {
                if v.s.models.playlists.len() < 3 {
                    let some: Vec<_> = songs.iter().skip(skip).take(4).cloned().collect();
                    v.s.new_playlist(name, &some);
                }
            }
            let ids: Vec<String> = v.s.models.playlists.iter().map(|p| p.id.clone()).collect();
            let open = v.s.category_new("Late night");
            for id in ids.iter().skip(1).take(2) {
                let to = playlist_tree::Spot {
                    cat: Some(open.clone()),
                    before: None,
                };
                v.s.playlist_place(id, &to);
            }
            let folded = v.s.category_new("Gym");
            let made = v.s.new_playlist("Warm up", &[]);
            let to = playlist_tree::Spot {
                cat: Some(folded.clone()),
                before: None,
            };
            v.s.playlist_place(&made, &to);
            v.s.category_toggle(&folded);
        }
        v.go(Route::Songs);
    }
    pub fn category_menu(v: &mut View<'_>) {
        if let Some(c) = v.s.models.playlist_cats.first() {
            cat_menu(&c.id, pos2(60., 460.));
        }
    }
    /// The first playlist with a picture of its own (made here: wider than tall, so only its middle shows).
    pub fn picture(v: &mut View<'_>) {
        close_menu();
        let Some(id) = first_list(v) else {
            return;
        };
        if v.s.models.playlists[0].pic.is_none()
            && let Some(dir) = crate::playlist_art::dir()
        {
            let from = v.platform.root().join("smoke-playlist-picture.png");
            let picture = image::RgbImage::from_fn(900, 600, |x, y| {
                let (dx, dy) = (x as f32 - 450., y as f32 - 300.);
                let ring = ((dx.hypot(dy) / 18.).sin() * 0.5 + 0.5) * 150.;
                let fade = 1. - (dx.abs() / 450.).min(1.) * 0.6;
                image::Rgb([(ring * fade) as u8 + 20; 3])
            });
            match picture
                .save(&from)
                .map_err(|e| e.to_string())
                .and_then(|()| crate::playlist_art::import(&dir, &id, &from))
            {
                Ok(name) => crate::playlist_art::apply(v, &id, &name),
                Err(e) => v
                    .platform
                    .log
                    .write("smoke", format!("playlist picture: {e}")),
            }
        }
        v.go(Route::Playlist(id));
    }
    pub fn picture_ready(v: &mut View<'_>) -> bool {
        let tint = v.mono.then_some(v.tint);
        let pic = v.s.models.playlists.first().and_then(|p| p.pic.clone());
        playlist_ready(v)
            && pic.is_some_and(|c| {
                v.covers.get(&c, Size::Medium, tint).is_some()
                    && v.covers.playlist_light(&c, tint, false).is_some()
                    && v.covers.get(&c, v.covers.row_size(32.), tint).is_some()
            })
    }
    pub fn dropzone(v: &mut View<'_>) {
        let mut s = state();
        s.menu = None;
        s.dialog = None;
        s.drop_demo = true;
        drop(s);
        v.go(Route::Songs);
    }
    /// Leave nothing open for the cases that follow.
    pub fn reset(_: &mut View<'_>) {
        let mut s = state();
        s.menu = None;
        s.dialog = None;
        s.drop_demo = false;
    }
    pub fn ready(v: &mut View<'_>) -> bool {
        !v.scan.running() && v.scan.completed > 0 && covers_ready(v)
    }
    pub fn queue_ready(v: &mut View<'_>) -> bool {
        ready(v)
            && v.views.queue
            && crate::ui::queue_drawer::fully_open()
            && v.st.playing
            && v.st.position > 0.3
            && v.s.state.queue.upcoming().iter().any(|x| x.manual)
    }
    pub fn recent_ready(v: &mut View<'_>) -> bool {
        ready(v) && v.views.queue && crate::ui::queue_drawer::fully_open()
    }
    pub fn menu_ready(v: &mut View<'_>) -> bool {
        ready(v) && state().menu.is_some()
    }
    pub fn playlist_ready(v: &mut View<'_>) -> bool {
        let Route::Playlist(key) = v.views.history.current.clone() else {
            return false;
        };
        let ids = v.s.models.context_ids(&json!({"kind":"pl","key":key}));
        let tint = v.mono.then_some(v.tint);
        let pic =
            v.s.models
                .playlists
                .iter()
                .find(|p| p.id == key)
                .and_then(|p| p.pic.clone());
        let lead = pic.or_else(|| {
            crate::ui::side_playlists::cover_picks(&v.s.models, &ids)
                .into_iter()
                .next()
        });
        ready(v)
            && lead.is_none_or(|c| {
                v.covers.get(&c, Size::Medium, tint).is_some()
                    && v.covers.playlist_light(&c, tint, false).is_some()
            })
    }
    pub fn dialog_ready(v: &mut View<'_>) -> bool {
        ready(v) && state().dialog.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use string_core::{library::Library, state::State, stats::Listening};
    fn with_menu(test: impl FnOnce(&Context, &mut View<'_>)) {
        // The open menu and the pictures' folder are shared by the whole process: one test at a time.
        let _turn = crate::playlist_art::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *state() = super::State {
            menu: None,
            dialog: None,
            drop_demo: false,
        };
        use crate::{Args, platform::Platform};
        use std::sync::Arc;
        use string_platform::{
            errors_log::ErrorLog,
            instance::{self, Claim, Names},
        };

        let dir = tempfile::tempdir().unwrap();
        let args = Args {
            root: dir.path().into(),
            explicit: true,
            smoke: Some(dir.path().into()),
            quit: false,
            add: None,
            playlist: None,
        };
        crate::playlist_art::set_root(dir.path());
        let names = Names::custom(&format!("StringMenuTest{:x}", rand::random::<u64>()));
        let Claim::First(instance) = instance::claim_quietly(&names).unwrap() else {
            panic!()
        };
        let ctx = Context::default();
        crate::theme::install(&ctx);
        let lib = serde_json::from_value(json!({"v":1,"tracks":[
            {"path":"a.wav","title":"One","artist":"Band","album":"Mix"},
            {"path":"b.wav","title":"Two","artist":"Band","album":"Mix"}
        ]}))
        .unwrap();
        let shared = Arc::new(Mutex::new(Session::new(
            State::default(),
            Listening::default(),
            lib,
        )));
        let player = crate::playback::open(&shared, &ctx, true);
        let adds = crate::add_work::Adds::new().unwrap();
        test(
            &ctx,
            &mut View {
                adds: &adds.input,
                platform: &mut Platform::new(instance, &args, Arc::new(ErrorLog::new(dir.path()))),
                s: &mut shared.lock().unwrap(),
                player: &player,
                st: Default::default(),
                views: &mut Default::default(),
                covers: &mut ui::covers::CoverCache::new(&ctx),
                viz: &Default::default(),
                scan: &mut Default::default(),
                tint: Tint::Mono,
                mono: true,
                force_mute: true,
            },
        );
    }

    fn click_detail_more(ctx: &Context, v: &mut View<'_>) -> Kind {
        let ids = v.s.models.context_ids(&v.context());
        let mut frame = |events| {
            let mut more = Pos2::ZERO;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    crate::screens::detail::actions(ui, v, &ids, true, None);
                    more = ctx
                        .read_response(ui.scope_id().with("More"))
                        .unwrap()
                        .rect
                        .center();
                },
            );
            more
        };
        let pos = frame(vec![]);
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        state().menu.take().expect("More opened the list menu").kind
    }

    #[test]
    fn detail_menu_adds_the_live_album_and_artist_after_a_scan() {
        with_menu(|ctx, v| {
            let song = v.s.models.by_id["a.wav"].clone();
            v.go(Route::Album(song.album_key.clone()));
            let album = click_detail_more(ctx, v);
            let album_ctx = v.context();
            let ids = v.s.models.context_ids(&album_ctx);
            assert!(
                v.s.state
                    .queue
                    .play_ids(&ids, 1, album_ctx, &v.s.models.catalog)
            );
            run(ctx, v, album.clone(), Cmd::Play);
            let playing = v.s.state.queue.current().unwrap().to_owned();
            v.go(Route::Artist(song.artist_key.clone()));
            let artist = click_detail_more(ctx, v);
            v.views.filter = "One".into();
            let filtered = click_detail_more(ctx, v);
            run(ctx, v, album.clone(), Cmd::NewPlaylist);
            v.s.library.tracks.retain(|t| &*t.path != "b.wav");
            v.s.rebuild();
            state().dialog.as_mut().unwrap().answer = Some(true);
            let _ = ctx.run_ui(Default::default(), |_| show_dialog(ctx, v));
            let mut contents = vec![order(v.s, &v.s.models.playlists[0].id)];
            for kind in [album, artist] {
                let key = v.s.new_playlist("After scan", &[]);
                run(ctx, v, kind, Cmd::AddTo(key.clone()));
                contents.push(order(v.s, &key));
            }
            assert_eq!(contents, ["a.wav", "a.wav", "a.wav"]);
            assert_eq!(playing, ids[1].as_str(), "Play resumes the current song");
            assert!(
                matches!(filtered, Kind::List { visible: Some(ids), .. } if ids.as_ref() == ["a.wav"])
            );
        });
    }

    #[test]
    fn explorer_menu_runs_the_reveal_hook_off_the_ui_thread() {
        use std::{sync::mpsc, thread, time::Duration};
        static RESULT: Mutex<Option<mpsc::Sender<(PathBuf, thread::ThreadId)>>> = Mutex::new(None);
        with_menu(|ctx, v| {
            let (tx, rx) = mpsc::channel();
            *RESULT.lock().unwrap() = Some(tx);
            let old = hooks().reveal.replace(|_, path| {
                RESULT
                    .lock()
                    .unwrap()
                    .take()
                    .unwrap()
                    .send((path.into(), thread::current().id()))
                    .unwrap();
                Ok(())
            });
            let path = PathBuf::from("music");
            run(
                ctx,
                v,
                Kind::List {
                    ctx: json!({"kind":"artist"}),
                    visible: None,
                },
                Cmd::Reveal(path.clone()),
            );
            let result = rx.recv_timeout(Duration::from_secs(5));
            hooks().reveal = old;
            let (seen, worker) = result.unwrap();
            assert_eq!(seen, path);
            assert_ne!(worker, thread::current().id());
        });
    }

    /// One frame of the sidebar's playlists, in a 260 x 800 sidebar, with these input events.
    fn sidebar(ctx: &Context, v: &mut View<'_>, events: Vec<egui::Event>) {
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 900.))),
                ..Default::default()
            },
            |ui| {
                let r = Rect::from_min_max(pos2(0., 0.), pos2(260., 800.));
                crate::ui::side_playlists::show(ui, v, r);
            },
        );
    }
    fn press(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }
    /// Press at `from`, move to `to` in steps, let go.
    fn drag(ctx: &Context, v: &mut View<'_>, from: Pos2, to: Pos2) {
        sidebar(ctx, v, vec![]);
        sidebar(ctx, v, vec![egui::Event::PointerMoved(from)]);
        sidebar(ctx, v, vec![press(from, true)]);
        for k in 1..=8 {
            let at = from.lerp(to, k as f32 / 8.);
            sidebar(ctx, v, vec![egui::Event::PointerMoved(at)]);
        }
        sidebar(ctx, v, vec![press(to, false)]);
        sidebar(ctx, v, vec![]);
    }
    fn click(ctx: &Context, v: &mut View<'_>, at: Pos2) {
        sidebar(ctx, v, vec![]);
        sidebar(ctx, v, vec![egui::Event::PointerMoved(at)]);
        sidebar(ctx, v, vec![press(at, true)]);
        sidebar(ctx, v, vec![press(at, false)]);
        sidebar(ctx, v, vec![]);
    }
    /// The middle of each line of the sidebar's list, top to bottom, with how far it reaches up and down.
    fn rows(v: &View<'_>) -> Vec<(f32, f32)> {
        use crate::{
            playlist_tree::Line,
            ui::side_playlists::{CAT_H, PLAYLIST_H},
        };
        let keep = [];
        let mut y = 34.;
        crate::playlist_tree::lines(&v.s.models.playlists, &v.s.models.playlist_cats, &keep)
            .into_iter()
            .map(|l| {
                let h = if matches!(l, Line::Playlist(_)) {
                    PLAYLIST_H
                } else {
                    CAT_H
                };
                let middle = y + h / 2.;
                y += h + if matches!(l, Line::Playlist(_)) {
                    1.
                } else {
                    0.
                };
                (middle, h / 2.)
            })
            .collect()
    }
    fn shown(v: &View<'_>) -> Vec<String> {
        let m = &v.s.models;
        m.playlists
            .iter()
            .map(|p| match p.cat {
                Some(c) => format!("{}/{}", m.playlist_cats[c].name, p.name),
                None => p.name.clone(),
            })
            .collect()
    }

    #[test]
    fn playlists_and_categories_move_by_dragging_in_the_sidebar() {
        with_menu(|ctx, v| {
            for name in ["A", "B", "C"] {
                v.s.new_playlist(name, &[]);
            }
            let x = 130.;
            // C above A.
            let r = rows(v);
            drag(ctx, v, pos2(x, r[2].0), pos2(x, r[0].0 - r[0].1 + 6.));
            assert_eq!(shown(v), ["C", "A", "B"]);
            // A category, and A dropped onto its heading.
            v.s.category_new("Moods");
            let r = rows(v);
            assert_eq!(
                r.len(),
                5,
                "three playlists, the heading and its empty line"
            );
            drag(ctx, v, pos2(x, r[1].0), pos2(x, r[3].0 + 6.));
            assert_eq!(shown(v), ["C", "B", "Moods/A"]);
            // B below A, inside Moods.
            let r = rows(v);
            drag(ctx, v, pos2(x, r[1].0), pos2(x, r[3].0 + r[3].1 - 4.));
            assert_eq!(shown(v), ["C", "Moods/A", "Moods/B"]);
            // A second category dragged above Moods takes nothing with it; Moods keeps its playlists.
            v.s.category_new("Gym");
            let r = rows(v);
            assert_eq!(r.len(), 6);
            drag(ctx, v, pos2(x, r[4].0), pos2(x, r[1].0 - r[1].1 + 2.));
            let cats: Vec<_> =
                v.s.models
                    .playlist_cats
                    .iter()
                    .map(|c| c.name.clone())
                    .collect();
            assert_eq!(cats, ["Gym", "Moods"]);
            assert_eq!(shown(v), ["C", "Moods/A", "Moods/B"]);
            // B back out (C, Gym, its empty line, Moods, A, B), onto the top edge of Gym's heading: last outside
            // any category.
            let r = rows(v);
            drag(ctx, v, pos2(x, r[5].0), pos2(x, r[1].0 - r[1].1 + 2.));
            assert_eq!(shown(v), ["C", "B", "Moods/A"]);
            // A click on a heading folds it; the saved file follows the sidebar's order.
            let r = rows(v);
            click(ctx, v, pos2(x, r[4].0));
            assert!(v.s.models.playlist_cats[1].closed, "Moods folded");
            assert_eq!(
                rows(v).len(),
                5,
                "C, B, Gym and its empty line, Moods without A"
            );
            let saved: Vec<_> =
                v.s.field("playlists")
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| p["name"].as_str().unwrap().to_owned())
                    .collect();
            assert_eq!(saved, ["C", "B", "A"]);
            assert!(state().menu.is_none() && state().dialog.is_none());
        });
    }

    #[test]
    fn category_dialogs_and_the_move_menu() {
        with_menu(|ctx, v| {
            let key = v.s.new_playlist("Late", &[]);
            // From the playlist's menu: Move to category, New category…
            run(
                ctx,
                v,
                Kind::List {
                    ctx: json!({"kind":"pl","key":key}),
                    visible: None,
                },
                Cmd::NewCategoryFor(key.clone()),
            );
            state().dialog.as_mut().unwrap().value = Some("Night".into());
            state().dialog.as_mut().unwrap().answer = Some(true);
            let _ = ctx.run_ui(Default::default(), |_| show_dialog(ctx, v));
            assert_eq!(shown(v), ["Night/Late"]);
            let cat = v.s.models.playlist_cats[0].id.clone();
            // A new playlist made from the heading goes into it.
            new_playlist_in(v, &cat);
            state().dialog.as_mut().unwrap().value = Some("Later".into());
            state().dialog.as_mut().unwrap().answer = Some(true);
            let _ = ctx.run_ui(Default::default(), |_| show_dialog(ctx, v));
            assert_eq!(shown(v), ["Night/Late", "Night/Later"]);
            assert_eq!(
                v.views.history.current,
                Route::Playlist(v.s.models.playlists[1].id.clone())
            );
            // Out again through the menu, then the category deleted: its playlists stay.
            run(
                ctx,
                v,
                Kind::Category { id: cat.clone() },
                Cmd::MoveTo(key.clone(), None),
            );
            assert_eq!(shown(v), ["Late", "Night/Later"]);
            delete_category(v, &cat);
            state().dialog.as_mut().unwrap().answer = Some(true);
            let _ = ctx.run_ui(Default::default(), |_| show_dialog(ctx, v));
            assert_eq!(shown(v), ["Late", "Later"]);
            assert!(v.s.models.playlist_cats.is_empty());
        });
    }

    #[test]
    fn a_chosen_picture_shows_and_goes_with_its_playlist() {
        with_menu(|_, v| {
            let dir = crate::playlist_art::dir().expect("the test's data folder");
            let key = v.s.new_playlist("Pictured", &[]);
            let from = dir.parent().unwrap().join("pick.png");
            image::RgbImage::from_pixel(8, 8, image::Rgb([90, 90, 90]))
                .save(&from)
                .unwrap();
            let name = crate::playlist_art::import(&dir, &key, &from).unwrap();
            crate::playlist_art::apply(v, &key, &name);
            let pic = v.s.models.playlists[0].pic.clone().expect("a picture");
            assert_eq!(std::path::Path::new(pic.file()), dir.join(&name));
            // A new picture replaces the old one: its file goes once that is saved (`storage.rs`).
            let second = crate::playlist_art::import(&dir, &key, &from).unwrap();
            crate::playlist_art::apply(v, &key, &second);
            assert!(dir.join(&name).exists() && dir.join(&second).exists());
            assert_eq!(v.s.pics_to_forget, [name.clone()]);
            // Removing it, or deleting the playlist, does the same.
            crate::playlist_art::remove(v, &key);
            assert!(v.s.models.playlists[0].pic.is_none());
            let third = crate::playlist_art::import(&dir, &key, &from).unwrap();
            crate::playlist_art::apply(v, &key, &third);
            v.s.playlist_delete(&key);
            assert_eq!(v.s.pics_to_forget, [name, second, third]);
            // A picture another playlist shows (spelled otherwise: one file to Windows) is kept.
            let a = v.s.new_playlist("A", &[]);
            let b = v.s.new_playlist("B", &[]);
            let shared = crate::playlist_art::import(&dir, &a, &from).unwrap();
            crate::playlist_art::apply(v, &a, &shared);
            crate::playlist_art::apply(v, &b, &shared.to_uppercase());
            v.s.pics_to_forget.clear();
            crate::playlist_art::remove(v, &a);
            assert!(v.s.pics_to_forget.is_empty());
            assert!(from.exists(), "the picture chosen stays where it was");
        });
    }

    #[test]
    fn a_new_playlist_outside_any_category_is_saved_before_the_categories() {
        with_menu(|_, v| {
            let a = v.s.new_playlist("A", &[]);
            let cat = v.s.category_new("Gym");
            v.s.playlist_place(
                &a,
                &playlist_tree::Spot {
                    cat: Some(cat),
                    before: None,
                },
            );
            let b = v.s.new_playlist("B", &[]);
            let order = |v: &View<'_>| -> Vec<String> {
                v.s.field("playlists").as_array().unwrap().iter()
                    .map(|p| p["name"].as_str().unwrap().to_owned())
                    .collect()
            };
            assert_eq!(order(v), ["B", "A"]);
            assert_ne!(a, b);
            // A playlist a helper makes (`--add --playlist`) too.
            v.s.add_playlist("C".into(), &[]);
            assert_eq!(order(v), ["B", "C", "A"]);
        });
    }

    #[test]
    fn a_tall_menu_after_a_short_one_shows_every_entry() {
        with_menu(|ctx, v| {
            let frames = |v: &mut View<'_>| {
                for _ in 0..4 {
                    let _ = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 900.))),
                            ..Default::default()
                        },
                        |_| show_menu(ctx, v),
                    );
                }
                let layer = egui::LayerId::new(Order::Tooltip, Id::unique("string menu"));
                ctx.memory(|m| m.area_rect(layer.id)).unwrap().height()
            };
            // The picker with no playlists yet: a short menu.
            playlist_picker(
                vec![SongId::from("a.wav")],
                pos2(100., 100.),
            );
            let short = frames(v);
            let one = vec![SongId::from("a.wav")];
            track_menu(
                one.clone(),
                pos2(100., 100.),
                Origin::list(one.into(), 0, json!({})),
            );
            let menu = state().menu.take().unwrap();
            let full: f32 = entries(v, &menu).iter().map(Entry::height).sum::<f32>() + 14.;
            state().menu = Some(menu);
            let tall = frames(v);
            assert!(short < 150., "{short}");
            assert!(
                (tall - full).abs() < 2.,
                "the song menu is {tall} tall, its entries need {full}"
            );
        });
    }

    fn order(s: &Session, key: &str) -> String {
        s.playlist_entries(key)
            .iter()
            .map(|e| e.1.as_str())
            .collect()
    }
    #[test]
    fn playlists_add_once_move_remove_rename_and_delete() {
        let mut s = Session::new(State::default(), Listening::default(), Library::default());
        let ids: Ids = "abcde".chars().map(String::from).map(Into::into).collect();
        let key = s.new_playlist("Mix", &ids);
        assert_eq!(s.playlist_add(&key, &["c", "f", "f"]), ["f"]);
        assert_eq!(order(&s, &key), "abcdef");
        // b and d go before f; then a goes to the end; then e to the front.
        s.playlist_move(&key, &[1, 3], 5);
        assert_eq!(order(&s, &key), "acebdf");
        s.playlist_move(&key, &[0], 99);
        assert_eq!(order(&s, &key), "cebdfa");
        s.playlist_move(&key, &[1], 0);
        assert_eq!(order(&s, &key), "ecbdfa");
        s.playlist_remove(&key, &[0, 5, 9]);
        assert_eq!(order(&s, &key), "cbdf");
        s.playlist_rename(&key, "Late");
        assert_eq!(s.field("playlists")[0]["name"], "Late");
        assert_eq!(s.playlist_delete(&key).as_deref(), Some("Late"));
        assert!(s.playlist_entries(&key).is_empty() && s.state_dirty);
        assert!(s.playlist_add(&key, &ids).is_empty());
    }
    #[test]
    fn old_playlists_with_bare_ids_still_read_and_grow() {
        let mut s = Session::new(State::default(), Listening::default(), Library::default());
        s.set_field(
            "playlists",
            json!([{"id":"p","name":"Old","items":["a",{"id":"b","at":5}]}]),
        );
        assert_eq!(s.playlist_add("p", &["a", "c"]), ["c"]);
        assert_eq!(order(&s, "p"), "abc");
        assert_eq!(s.playlist_entries("p")[1].2, 5);
    }
    #[test]
    fn words_match_the_page() {
        assert_eq!(plural(1, "song"), "1 song");
        assert_eq!(plural(12345, "song"), "12,345 songs");
        assert_eq!(long(22.4), "22 sec");
        assert_eq!(long(107.), "1 min 47 sec");
        assert_eq!(long(7500.), "2 hr 5 min");
        use crate::ui::row_dates::Detail;
        assert_eq!(&*Detail::Playlist(0).text(0), "");
        assert_eq!(
            &*Detail::Playlist(chrono::Local::now().timestamp_millis()).text(0),
            "Today"
        );
        let c = json!({"kind":"search","key":"sun"});
        assert_eq!(ctx_name(&Models::default(), &c), "“sun”");
        assert!(ctx_route(&c).is_none());
        assert_eq!(
            ctx_route(&json!({"kind":"pl","key":"x"})),
            Some(Route::Playlist("x".into()))
        );
        assert!(same_ctx(
            &json!({"kind":"liked"}),
            &json!({"kind":"liked","key":""})
        ));
        assert!(!same_ctx(&Value::Null, &Value::Null));
    }
}
