use crate::playback::Session;
use serde_json::{Map, Value, json};

// Older releases saved a single request. Keep it until its owner next signs in.
fn requests(s: &Session) -> Map<String, Value> {
    let stored = s.field("profileRemoval");
    if let Some(id) = stored["id"].as_str() {
        return Map::from_iter([(id.to_owned(), stored.clone())]);
    }
    stored.as_object().cloned().unwrap_or_default()
}

pub(super) fn pending<'a>(s: &'a Session, id: &str) -> &'a Value {
    let stored = s.field("profileRemoval");
    if stored["id"].as_str() == Some(id) {
        stored
    } else {
        &stored[id]
    }
}

pub(super) fn remember(s: &mut Session, id: &str, removed: &[&str], private: bool) {
    let mut all = requests(s);
    let old = all.get(id);
    let mut fields = old
        .and_then(|v| v["fields"].as_array())
        .cloned()
        .unwrap_or_default();
    for field in removed {
        if !fields.iter().any(|item| item.as_str() == Some(*field)) {
            fields.push(Value::from(*field));
        }
    }
    let private = private || old.is_some_and(|v| v["private"] == true);
    all.insert(id.to_owned(), json!({"fields":fields,"private":private}));
    s.set_field("profileRemoval", Value::Object(all));
}

pub(super) fn acknowledge(s: &mut Session, profile: &Value) {
    let Some(id) = profile["id"].as_str() else {
        return;
    };
    let request = pending(s, id);
    let Some(removed) = request["fields"].as_array() else {
        return;
    };
    let Some(shared) = profile["fields"].as_array() else {
        return;
    };
    let Some(summary) = profile["summary"].as_object() else {
        return;
    };
    if request["private"] == true && profile["public"] != false
        || removed
            .iter()
            .any(|f| shared.contains(f) || f.as_str().is_some_and(|k| summary.contains_key(k)))
    {
        return;
    }
    forget(s, id);
}

pub(super) fn forget(s: &mut Session, id: &str) {
    let mut all = requests(s);
    if all.remove(id).is_some() {
        s.set_field(
            "profileRemoval",
            if all.is_empty() {
                Value::Null
            } else {
                Value::Object(all)
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_and_account_switch_preserve_unconfirmed_removals() {
        let mut s = Session::new(Default::default(), Default::default(), Default::default());
        s.set_field(
            "profileRemoval",
            json!({"id":"first","private":false,"fields":["songs"]}),
        );
        remember(&mut s, "second", &["total"], true);
        remember(&mut s, "first", &["artists"], false);
        let mut profile = json!({"id":"first","public":true,"fields":["songs"],"summary":{}});
        acknowledge(&mut s, &profile);
        assert_eq!(pending(&s, "first")["fields"], json!(["songs", "artists"]));
        profile["fields"] = json!([]);
        profile["summary"] = json!({"songs":[]});
        acknowledge(&mut s, &profile);
        assert!(!pending(&s, "first").is_null());
        profile["summary"] = json!({});
        acknowledge(&mut s, &profile);
        assert!(pending(&s, "first").is_null());
        profile["id"] = json!("second");
        acknowledge(&mut s, &profile);
        assert!(!pending(&s, "second").is_null());
        profile["public"] = json!(false);
        acknowledge(&mut s, &profile);
        assert!(s.field("profileRemoval").is_null());
    }
}
