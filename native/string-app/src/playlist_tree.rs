//! Playlist categories and the order playlists are shown in: playlists outside any category first, then each
//! category with its own, as in the sidebar.
//!
//! In state.json, `playlistCats` lists the categories in order (`{"id", "name", "closed"}`), a playlist names its
//! category with `cat`, and a playlist's own picture is `pic`: a file name in `<data>\playlist-pictures\`
//! (`playlist_art`). Within a category, playlists keep their order in `playlists`; every change here writes that
//! list back in the order shown, so it reads the same as the sidebar. A `cat` naming no category counts as none.
use crate::model::Ids;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const CATS: &str = "playlistCats";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cat {
    pub id: String,
    pub name: String,
    /// Folded shut in the sidebar.
    pub closed: bool,
}
/// Where a moved playlist goes: into this category (`None`: none), before this playlist of it (`None`: last).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    pub cat: Option<String>,
    pub before: Option<String>,
}

/// The categories in order, each id once.
pub fn cats(fields: &Map<String, Value>) -> Vec<Cat> {
    let mut seen = HashSet::new();
    fields
        .get(CATS)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let id = c["id"].as_str().filter(|id| !id.is_empty())?;
            seen.insert(id).then(|| Cat {
                id: id.to_owned(),
                name: c["name"].as_str().unwrap_or("").to_owned(),
                closed: c["closed"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}
/// The place of a playlist's group in the list: 0 outside any category, 1 + the category's place.
pub fn rank(cats: &[Cat], playlist: &Value) -> usize {
    playlist["cat"]
        .as_str()
        .and_then(|c| cats.iter().position(|x| x.id == c))
        .map_or(0, |i| i + 1)
}
fn playlists(fields: &mut Map<String, Value>) -> Option<&mut Vec<Value>> {
    fields.get_mut("playlists")?.as_array_mut()
}
fn cat_list(fields: &mut Map<String, Value>) -> &mut Vec<Value> {
    let list = fields.entry(CATS).or_insert_with(|| json!([]));
    if !list.is_array() {
        *list = json!([]);
    }
    list.as_array_mut().unwrap()
}
/// What the order is now, to tell whether a change changed anything.
fn layout(fields: &Map<String, Value>) -> Vec<(Value, Value)> {
    fields
        .get("playlists")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|p| (p["id"].clone(), p["cat"].clone()))
        .chain(
            fields
                .get(CATS)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|c| (c["id"].clone(), Value::Null)),
        )
        .collect()
}
/// Put `playlists` in the order shown, keeping each group's own order.
pub fn regroup(fields: &mut Map<String, Value>) {
    let cats = cats(fields);
    if let Some(list) = playlists(fields) {
        list.sort_by_key(|p| rank(&cats, p));
    }
}

pub fn new_cat(fields: &mut Map<String, Value>, name: &str) -> String {
    let taken: HashSet<String> = cats(fields).into_iter().map(|c| c.id).collect();
    let id = loop {
        let id = format!("c{:x}", rand::random::<u64>());
        if !taken.contains(&id) {
            break id;
        }
    };
    cat_list(fields).push(json!({"id": id, "name": name, "closed": false}));
    id
}
fn cat_mut<'a>(fields: &'a mut Map<String, Value>, id: &str) -> Option<&'a mut Value> {
    cat_list(fields)
        .iter_mut()
        .find(|c| c["id"].as_str() == Some(id))
}
pub fn rename_cat(fields: &mut Map<String, Value>, id: &str, name: &str) -> bool {
    cat_mut(fields, id).is_some_and(|c| {
        let changed = c["name"].as_str() != Some(name);
        c["name"] = name.into();
        changed
    })
}
/// Fold a category shut or open it. Returns whether it's shut now.
pub fn toggle_cat(fields: &mut Map<String, Value>, id: &str) -> Option<bool> {
    let c = cat_mut(fields, id)?;
    let closed = !c["closed"].as_bool().unwrap_or(false);
    c["closed"] = closed.into();
    Some(closed)
}
/// Remove a category. Its playlists stay, last among those outside any category. Returns its name.
pub fn delete_cat(fields: &mut Map<String, Value>, id: &str) -> Option<String> {
    let list = cat_list(fields);
    let i = list.iter().position(|c| c["id"].as_str() == Some(id))?;
    let name = list[i]["name"].as_str().unwrap_or("").to_owned();
    list.retain(|c| c["id"].as_str() != Some(id));
    let cats = cats(fields);
    if let Some(list) = playlists(fields) {
        // Taken out and put back after the others outside, in their order.
        let (freed, mut rest): (Vec<Value>, Vec<Value>) = std::mem::take(list)
            .into_iter()
            .partition(|p| p["cat"].as_str() == Some(id));
        rest.sort_by_key(|p| rank(&cats, p));
        let at = rest
            .iter()
            .position(|p| rank(&cats, p) > 0)
            .unwrap_or(rest.len());
        let freed = freed.into_iter().map(|mut p| {
            p.as_object_mut().map(|o| o.remove("cat"));
            p
        });
        rest.splice(at..at, freed);
        *list = rest;
    }
    Some(name)
}
/// Move a category so it sits before `before` (`None`: last). True when the order changed.
pub fn move_cat(fields: &mut Map<String, Value>, id: &str, before: Option<&str>) -> bool {
    let old = layout(fields);
    let list = cat_list(fields);
    let Some(i) = list.iter().position(|c| c["id"].as_str() == Some(id)) else {
        return false;
    };
    if before == Some(id) {
        return false;
    }
    let moving = list.remove(i);
    let at = before
        .and_then(|b| list.iter().position(|c| c["id"].as_str() == Some(b)))
        .unwrap_or(list.len());
    list.insert(at, moving);
    regroup(fields);
    layout(fields) != old
}
/// Move a playlist to `to`. True when anything changed.
pub fn move_playlist(fields: &mut Map<String, Value>, id: &str, to: &Spot) -> bool {
    let cats = cats(fields);
    let target = to
        .cat
        .as_deref()
        .filter(|c| cats.iter().any(|x| x.id == *c));
    if to.cat.is_some() && target.is_none() {
        return false;
    }
    // Dropped just above or below itself: it stays where it is.
    if to.before.as_deref() == Some(id) {
        return false;
    }
    let old = layout(fields);
    regroup(fields);
    let Some(list) = playlists(fields) else {
        return false;
    };
    let Some(i) = list.iter().position(|p| p["id"].as_str() == Some(id)) else {
        return false;
    };
    let mut moving = list.remove(i);
    match target {
        Some(c) => moving["cat"] = c.into(),
        None => {
            moving.as_object_mut().map(|o| o.remove("cat"));
        }
    }
    let group = rank(&cats, &moving);
    let before = to
        .before
        .as_deref()
        .and_then(|b| list.iter().position(|p| p["id"].as_str() == Some(b)))
        .filter(|&b| rank(&cats, &list[b]) == group);
    // Without a playlist to go before: last in its group.
    let at = before.unwrap_or_else(|| {
        list.iter()
            .position(|p| rank(&cats, p) > group)
            .unwrap_or(list.len())
    });
    list.insert(at, moving);
    layout(fields) != old
}
/// Give a playlist its own picture (`None`: back to its songs' covers). Returns the picture it had.
pub fn set_pic(fields: &mut Map<String, Value>, id: &str, pic: Option<&str>) -> Option<String> {
    let p = playlists(fields)?
        .iter_mut()
        .find(|p| p["id"].as_str() == Some(id))?;
    let old = p["pic"].as_str().map(str::to_owned);
    match pic {
        Some(name) => p["pic"] = name.into(),
        None => {
            p.as_object_mut().map(|o| o.remove("pic"));
        }
    }
    old
}

/// One line of the sidebar's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// A playlist, by its place in `Models::playlists`.
    Playlist(usize),
    /// A category's heading, by its place in `Models::playlist_cats`.
    Cat(usize),
    /// An open category without playlists: room to drop one.
    Empty(usize),
}
/// The sidebar's lines. A folded category still shows the playlist `keep` names (the one open or playing).
pub fn lines(playlists: &[crate::model::Playlist], cats: &[Cat], keep: &[&str]) -> Vec<Line> {
    let mut out: Vec<Line> = playlists
        .iter()
        .enumerate()
        .filter(|(_, p)| p.cat.is_none())
        .map(|(i, _)| Line::Playlist(i))
        .collect();
    for (c, cat) in cats.iter().enumerate() {
        out.push(Line::Cat(c));
        let mine: Vec<_> = playlists
            .iter()
            .enumerate()
            .filter(|(_, p)| p.cat == Some(c))
            .collect();
        if mine.is_empty() {
            if !cat.closed {
                out.push(Line::Empty(c));
            }
            continue;
        }
        out.extend(
            mine.into_iter()
                .filter(|(_, p)| !cat.closed || keep.contains(&p.id.as_str()))
                .map(|(i, _)| Line::Playlist(i)),
        );
    }
    out
}
/// The songs of every playlist in a category, in order, each once.
pub fn cat_songs(playlists: &[crate::model::Playlist], cat: usize) -> Ids {
    let mut seen = HashSet::new();
    playlists
        .iter()
        .filter(|p| p.cat == Some(cat))
        .flat_map(|p| p.ids.iter())
        .filter(|id| seen.insert(id.as_str()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }
    fn order(f: &Map<String, Value>) -> Vec<String> {
        f["playlists"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let id = p["id"].as_str().unwrap_or("?");
                match p["cat"].as_str() {
                    Some(c) => format!("{c}/{id}"),
                    None => id.to_owned(),
                }
            })
            .collect()
    }
    fn sample() -> Map<String, Value> {
        fields(json!({
            "playlists": [
                {"id":"a","name":"A","items":[]},
                {"id":"m1","name":"M1","items":[],"cat":"moods"},
                {"id":"b","name":"B","items":[]},
                {"id":"g1","name":"G1","items":[],"cat":"gym"},
                {"id":"m2","name":"M2","items":[],"cat":"moods"},
                {"id":"lost","name":"Lost","items":[],"cat":"no-such-cat"}
            ],
            "playlistCats": [
                {"id":"moods","name":"Moods"},
                {"id":"gym","name":"Gym","closed":true},
                {"id":"moods","name":"Copy"},
                "junk"
            ]
        }))
    }

    #[test]
    fn categories_read_each_id_once_and_a_lost_category_counts_as_none() {
        let f = sample();
        let c = cats(&f);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].name.as_str(), c[0].closed), ("Moods", false));
        assert!(c[1].closed);
        let lost = &f["playlists"][5];
        assert_eq!(rank(&c, lost), 0);
    }

    #[test]
    fn moving_within_a_category_and_into_another() {
        let mut f = sample();
        let to = Spot {
            cat: Some("moods".into()),
            before: Some("m1".into()),
        };
        assert!(move_playlist(&mut f, "m2", &to));
        assert_eq!(
            order(&f),
            ["a", "b", "no-such-cat/lost", "moods/m2", "moods/m1", "gym/g1"]
        );
        // Last in Gym.
        let to = Spot {
            cat: Some("gym".into()),
            before: None,
        };
        assert!(move_playlist(&mut f, "a", &to));
        assert_eq!(
            order(&f),
            [
                "b",
                "no-such-cat/lost",
                "moods/m2",
                "moods/m1",
                "gym/g1",
                "gym/a"
            ]
        );
        // Out of every category, first.
        let to = Spot {
            cat: None,
            before: Some("b".into()),
        };
        assert!(move_playlist(&mut f, "g1", &to));
        assert_eq!(
            order(&f),
            ["g1", "b", "no-such-cat/lost", "moods/m2", "moods/m1", "gym/a"]
        );
    }

    #[test]
    fn a_move_to_where_it_already_is_changes_nothing() {
        let mut f = fields(json!({"playlists":[
            {"id":"a","name":"A","items":[]},{"id":"b","name":"B","items":[]}
        ]}));
        let stay = Spot {
            cat: None,
            before: Some("b".into()),
        };
        assert!(!move_playlist(&mut f, "a", &stay));
        let onto_itself = Spot {
            cat: None,
            before: Some("b".into()),
        };
        assert!(!move_playlist(&mut f, "b", &onto_itself));
        assert!(!move_playlist(
            &mut f,
            "a",
            &Spot {
                cat: Some("missing".into()),
                before: None
            }
        ));
        assert_eq!(order(&f), ["a", "b"]);
    }

    #[test]
    fn a_playlist_dropped_over_itself_in_the_middle_stays() {
        let mut f = fields(json!({"playlists":[
            {"id":"a","name":"A","items":[]},{"id":"b","name":"B","items":[]},{"id":"c","name":"C","items":[]}
        ]}));
        let itself = Spot {
            cat: None,
            before: Some("b".into()),
        };
        assert!(!move_playlist(&mut f, "b", &itself));
        assert_eq!(order(&f), ["a", "b", "c"]);
    }

    #[test]
    fn a_before_in_another_group_means_last_in_the_target() {
        let mut f = sample();
        let to = Spot {
            cat: Some("gym".into()),
            before: Some("m1".into()),
        };
        assert!(move_playlist(&mut f, "b", &to));
        assert_eq!(
            order(&f),
            [
                "a",
                "no-such-cat/lost",
                "moods/m1",
                "moods/m2",
                "gym/g1",
                "gym/b"
            ]
        );
    }

    #[test]
    fn categories_move_and_take_their_playlists_along() {
        let mut f = sample();
        assert!(move_cat(&mut f, "gym", Some("moods")));
        assert_eq!(cats(&f)[0].id, "gym");
        assert_eq!(
            order(&f),
            ["a", "b", "no-such-cat/lost", "gym/g1", "moods/m1", "moods/m2"]
        );
        assert!(!move_cat(&mut f, "gym", Some("moods")));
        assert!(move_cat(&mut f, "gym", None));
        assert_eq!(cats(&f)[1].id, "gym");
    }

    #[test]
    fn deleting_a_category_keeps_its_playlists_last_outside() {
        let mut f = sample();
        assert_eq!(delete_cat(&mut f, "moods").as_deref(), Some("Moods"));
        // A broken copy with the same id goes too.
        assert_eq!(cats(&f).len(), 1);
        assert_eq!(order(&f), ["a", "b", "no-such-cat/lost", "m1", "m2", "gym/g1"]);
        assert!(delete_cat(&mut f, "moods").is_none());
    }

    #[test]
    fn new_rename_fold_and_pictures() {
        let mut f = fields(json!({"playlists":[{"id":"a","name":"A","items":[]}]}));
        let id = new_cat(&mut f, "Late");
        assert!(id.starts_with('c'));
        assert!(rename_cat(&mut f, &id, "Later"));
        assert!(!rename_cat(&mut f, &id, "Later"));
        assert_eq!(toggle_cat(&mut f, &id), Some(true));
        assert_eq!(toggle_cat(&mut f, &id), Some(false));
        assert_eq!(cats(&f)[0].name, "Later");
        assert_eq!(set_pic(&mut f, "a", Some("a-1.png")), None);
        assert_eq!(set_pic(&mut f, "a", None).as_deref(), Some("a-1.png"));
        assert!(f["playlists"][0].get("pic").is_none());
        assert_eq!(set_pic(&mut f, "gone", Some("x.png")), None);
    }
}
