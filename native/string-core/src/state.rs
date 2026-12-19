//! Shared state.json and its compact queue. Unowned settings and add-on records survive edits.

mod fields;
mod snapshot;
pub use fields::{FieldRevision, ProfileFields};

use crate::{Fields, queue::Queue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(from = "SavedState")]
pub struct State {
    pub v: u32,
    #[serde(default, with = "snapshot")]
    pub queue: Queue,
    #[serde(flatten)]
    pub fields: ProfileFields,
}
#[derive(Deserialize)]
struct SavedState {
    v: u32,
    #[serde(default, with = "snapshot")]
    queue: Queue,
    #[serde(flatten)]
    fields: Fields,
}
impl From<SavedState> for State {
    fn from(saved: SavedState) -> Self {
        let mut fields = defaults();
        merge_fields(&mut fields, saved.fields);
        for key in ["roots", "files"] {
            if let Some(paths) = fields[key].as_array_mut() {
                paths.retain(Value::is_string);
            }
        }
        if let Some(playlists) = fields["playlists"].as_array_mut() {
            playlists.retain(Value::is_object);
            // Reserve even later IDs before assigning replacements. Keep the first owner of a
            // duplicate ID, so existing references still address the same playlist.
            let mut reserved: HashSet<String> = playlists
                .iter()
                .filter_map(|p| p["id"].as_str().map(str::to_owned))
                .collect();
            let mut seen = HashSet::new();
            let mut serial = 0;
            for playlist in playlists {
                // A legacy row with neither field is preserved but never offered for ID-based actions.
                if (playlist.get("id").is_some() || playlist.get("name").is_some())
                    && !playlist["id"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty() && seen.insert(id.to_owned()))
                {
                    loop {
                        serial += 1;
                        let id = format!("recovered-{serial}");
                        if reserved.insert(id.clone()) {
                            playlist["id"] = id.into();
                            break;
                        }
                    }
                }
                if !playlist["items"].is_array() {
                    playlist["items"] = json!([]);
                }
                if playlist.get("name").is_some_and(|v| !v.is_string()) {
                    playlist["name"] = "".into();
                }
            }
        }
        // These optional settings use the absence of a saved value for their individual defaults.
        if let Some(settings) = fields["set"].as_object_mut() {
            settings.retain(|key, value| match key.as_str() {
                "lyricsOnline" | "phoneStats" | "look" | "translate" | "updates"
                | "iconCreditSeen" => value.is_boolean(),
                "phoneUser" | "tint" | "theme" | "trLang" | "trModel" => value.is_string(),
                _ => true,
            });
        }
        Self {
            v: saved.v,
            queue: saved.queue,
            fields: fields.into(),
        }
    }
}
// The known defaults describe the expected kinds. Preserve extension keys at every level.
fn merge_fields(base: &mut Fields, saved: Fields) {
    for (key, value) in saved {
        match base.get_mut(&key) {
            Some(Value::Object(fields)) => {
                if let Value::Object(values) = value {
                    merge_fields(fields, values);
                }
            }
            Some(default) if std::mem::discriminant(default) != std::mem::discriminant(&value) => {}
            _ => {
                base.insert(key, value);
            }
        }
    }
}
fn defaults() -> Fields {
    let Value::Object(fields) = json!({
        "roots":[],"files":[],"playlists":[],"liked":{},"plays":{},"edits":{},"hidden":{},"notDupes":{},"recent":[],
        "vol":0.8,"muted":false,"set":{"fade":0,"autoplay":true,"timeLeft":false,"artMono":true,"viz":true,
        "discord":false,"discordId":"","dcCovers":false,"dcShow":"song"},"sort":{"key":"title","dir":1},
        "albumSort":"artist","route":"home"
    }) else {
        unreachable!()
    };
    fields
}
impl Default for State {
    fn default() -> Self {
        static EMPTY: std::sync::LazyLock<ProfileFields> =
            std::sync::LazyLock::new(|| defaults().into());
        Self {
            v: 1,
            queue: Queue::default(),
            fields: EMPTY.clone(),
        }
    }
}
impl State {
    pub fn play_ids(
        &mut self,
        ids: &[impl AsRef<str>],
        at: isize,
        ctx: Value,
        lib: &crate::queue::Catalog,
        now_ms: i64,
    ) -> bool {
        if !self.queue.play_ids(ids, at, ctx.clone(), lib) {
            return false;
        }
        self.remember_context(&ctx, now_ms);
        true
    }
    pub fn commit_next(
        &mut self,
        plan: crate::queue::AdvancePlan,
        options: crate::queue::PlaybackOptions,
        lib: &crate::queue::Catalog,
        now_ms: i64,
    ) -> bool {
        let new_list = plan.starts_list();
        if !self.queue.commit_next(plan, options, lib) {
            return false;
        }
        let context = self.queue.context(None);
        if new_list && matches!(context["kind"].as_str(), Some("album" | "artist" | "pl")) {
            self.remember_context(&context.clone(), now_ms);
        }
        true
    }
    pub fn hidden(&self, id: &str) -> bool {
        match self.fields.get("hidden").and_then(|v| v.get(id)) {
            None | Some(Value::Null | Value::Bool(false)) => false,
            Some(Value::Number(n)) => n.as_f64() != Some(0.),
            Some(Value::String(s)) => !s.is_empty(),
            _ => true,
        }
    }
    /// Record a selected list, or a newly started album, artist or playlist.
    pub fn remember_context(&mut self, ctx: &Value, now_ms: i64) {
        let Some(mut entry) = ctx.as_object().cloned() else {
            return;
        };
        entry.insert("at".into(), now_ms.into());
        let recent = self.fields.get_or_insert_with("recent", || json!([]));
        if let Some(rows) = recent.as_array_mut() {
            rows.retain(|r| r.get("kind") != ctx.get("kind") || r.get("key") != ctx.get("key"));
            rows.insert(0, Value::Object(entry));
            rows.truncate(16);
        }
    }
}

#[test]
fn save_snapshots_keep_their_queue_and_settings_across_edits() {
    use std::ptr;
    let mut active: State = serde_json::from_value(json!({
        "v": 1,
        "queue":{"items":["a","b","c"],"orig":["a","b","c"],"at":0,
                 "pos":10,"ctx":{"kind":"songs"},"future":[8]},
        "set":{"future":{"version":2}},
        "playlists":[{"id":"p","name":"Blue","items":[{"id":"a","x":1}]}]
    }))
    .unwrap();
    let original = serde_json::to_vec(&active).unwrap();
    let saved = active.clone();
    active.queue.seek(17.);
    active.queue.confirm_playing("a");
    assert!(saved.queue.history().is_empty());
    assert_eq!(active.queue.history(), &["a"]);
    assert_eq!(saved.queue.pos(), 10.);
    assert!(ptr::eq(&active.fields["set"], &saved.fields["set"]));
    active.fields["vol"] = json!(0.35);
    assert_eq!(saved.fields["vol"], json!(0.8));
    assert!(ptr::eq(
        &active.fields["playlists"],
        &saved.fields["playlists"]
    ));
    assert!(ptr::eq(active.queue.items(), saved.queue.items()));
    assert!(ptr::eq(active.queue.original(), saved.queue.original()));

    active.queue.move_before(2, 1);
    assert_eq!(active.queue.items()[1].id, "c");
    assert_eq!(saved.queue.items()[1].id, "b");
    assert!(ptr::eq(active.queue.original(), saved.queue.original()));
    active.queue.remove(2);
    assert_eq!(active.queue.original().len(), 2);
    assert_eq!(saved.queue.original().len(), 3);
    active.fields["playlists"][0]["items"][0]["x"] = 3.into();
    assert!(!ptr::eq(
        &active.fields["playlists"],
        &saved.fields["playlists"]
    ));
    assert!(ptr::eq(&active.fields["set"], &saved.fields["set"]));
    active.fields["set"]["future"]["version"] = 5.into();
    assert_eq!(serde_json::to_vec(&saved).unwrap(), original);
    let after = serde_json::to_vec(&active).unwrap();
    let restored: State = serde_json::from_slice(&after).unwrap();
    assert_eq!(restored.queue.items(), active.queue.items());
    assert_eq!(restored.queue.original(), active.queue.original());
    assert_eq!(restored.fields["set"]["future"]["version"], 5);
    assert_eq!(restored.fields["playlists"][0]["items"][0]["x"], 3);
}
