//! The phone's Genres row: the same buttons String's Home shows (`genres::GenreIndex`: each genre with enough songs,
//! biggest first), each with its songs. Made on String's main loop when the index changes, never per request; a phone
//! asks with the ETag it has and hears 304 while nothing changed.
use super::serve::{Reply, Req, Shared};
use crate::genres::GenreIndex;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{io::Write, sync::Arc};

/// The document as sent, for the index it was made from.
pub struct Made {
    index: Arc<GenreIndex>,
    etag: String,
    body: Vec<u8>,
    gzip: Vec<u8>,
}

/// Hands the server `index` when it isn't the one it already has (a pointer compare, so once a frame costs nothing).
pub fn offer(shared: &Shared, index: &Arc<GenreIndex>) {
    let mut held = shared.genres.lock().unwrap();
    if held.as_ref().is_some_and(|m| Arc::ptr_eq(&m.index, index)) {
        return;
    }
    *held = Some(Arc::new(make(index.clone())));
}

fn make(index: Arc<GenreIndex>) -> Made {
    let genres: Vec<_> = index
        .genres
        .iter()
        .map(|(name, songs)| json!({ "name": name, "songs": songs }))
        .collect();
    let body = serde_json::to_vec(&json!({ "v": 1, "genres": genres })).expect("plain JSON values");
    let etag = format!(
        "\"g{}\"",
        Sha256::digest(&body).iter().take(8).map(|b| format!("{b:02x}")).collect::<String>()
    );
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&body).expect("writing to memory");
    let gzip = gz.finish().expect("writing to memory");
    Made { index, etag, body, gzip }
}

/// `GET /v1/genres`.
pub(super) fn answer(req: &Req, shared: &Shared, now: i64) -> Reply {
    let known = req
        .token
        .as_deref()
        .and_then(|t| shared.phones.lock().unwrap().authorize(t, now));
    if known.is_none() {
        return Reply::error(401, "This phone isn't paired with String.");
    }
    let Some(made) = shared.genres.lock().unwrap().clone() else {
        return Reply::error(503, "String is still opening the library.");
    };
    if req.if_none_match.as_deref().map(|v| v.trim().trim_start_matches("W/")) == Some(made.etag.as_str()) {
        return Reply { status: 304, headers: vec![("ETag", made.etag.clone())], body: vec![] };
    }
    let mut headers = vec![("Content-Type", "application/json".to_string()), ("ETag", made.etag.clone())];
    let body = if req.gzip {
        headers.push(("Content-Encoding", "gzip".into()));
        made.gzip.clone()
    } else {
        made.body.clone()
    };
    Reply { status: 200, headers, body }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integration::phone_link::{phones::Phones, serve::route};
    use serde_json::Value;
    use string_platform::errors_log::ErrorLog;

    const NOW: i64 = 1_764_806_400_000;

    fn index(genres: &[(&str, &[&str])]) -> Arc<GenreIndex> {
        Arc::new(GenreIndex {
            genres: genres
                .iter()
                .map(|(g, ids)| (g.to_string(), ids.iter().map(|s| s.to_string()).collect()))
                .collect(),
        })
    }

    fn req(method: &str, token: Option<&str>, body: Vec<u8>, path: &str) -> Req {
        Req {
            peer: "100.64.0.9".parse().unwrap(),
            method: method.into(),
            path: path.into(),
            token: token.map(str::to_string),
            if_none_match: None,
            gzip: false,
            body,
        }
    }

    #[test]
    fn a_paired_phone_gets_the_genres_then_304_until_they_change() {
        let dir = tempfile::tempdir().unwrap();
        let (phones, _) = Phones::load(dir.path());
        let lyrics = string_lyrics::Lyrics::with_base_url(dir.path(), "http://127.0.0.1:0");
        let sh = Shared::new(phones, dir.path().join("navidrome.db"), Arc::new(ErrorLog::new(dir.path())), lyrics);
        let code = sh.phones.lock().unwrap().new_code(NOW);
        let pair = serde_json::to_vec(&json!({"code": code, "name": "iPhone"})).unwrap();
        let paired: Value = serde_json::from_slice(&route(&req("POST", None, pair, "/v1/pair"), &sh, NOW).body).unwrap();
        let token = paired["token"].as_str().unwrap().to_string();
        let mut ask = req("GET", Some(&token), vec![], "/v1/genres");
        assert_eq!(route(&ask, &sh, NOW).status, 503, "nothing offered yet");
        let first = index(&[("Rock", &["a", "b", "c", "d", "e"]), ("Jazz", &["f", "g", "h", "i", "j"])]);
        offer(&sh, &first);
        let reply = route(&ask, &sh, NOW);
        assert_eq!(reply.status, 200);
        let doc: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(doc["v"], 1);
        assert_eq!(doc["genres"][0]["name"], "Rock");
        assert_eq!(doc["genres"][1]["songs"][4], "j");
        let etag = reply.headers.iter().find(|(k, _)| *k == "ETag").unwrap().1.clone();
        ask.if_none_match = Some(etag);
        assert_eq!(route(&ask, &sh, NOW).status, 304);
        offer(&sh, &first);
        assert_eq!(route(&ask, &sh, NOW).status, 304, "the same index changes nothing");
        offer(&sh, &index(&[("Rock", &["a", "b", "c", "d", "e", "f"])]));
        assert_eq!(route(&ask, &sh, NOW).status, 200, "new genres are a new document");
        ask.gzip = true;
        ask.if_none_match = None;
        let zipped = route(&ask, &sh, NOW);
        assert!(zipped.headers.iter().any(|(k, v)| *k == "Content-Encoding" && v == "gzip"));
        assert_eq!(route(&req("GET", Some("made-up"), vec![], "/v1/genres"), &sh, NOW).status, 401);
        assert_eq!(route(&req("POST", Some(&token), vec![], "/v1/genres"), &sh, NOW).status, 405);
    }
}
