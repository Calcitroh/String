//! Answering the phone: `route` decides every reply (and is what the tests call); `run` is the `tiny_http` loop
//! around it.
use super::{
    addr::allowed,
    changes::{Batch, Outcome},
    lyrics::PhoneLyrics,
    phones::{PairError, Phones},
    snapshot::{Built, Source, build},
};
use crate::playback::Session;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    net::{IpAddr, Ipv4Addr},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use string_platform::errors_log::ErrorLog;

/// The most a pairing request may send.
const BODY_MAX: usize = 4096;
/// A song ID may be a long Windows path with escaped separators in JSON.
const LYRICS_MAX: usize = 256 * 1024;
/// The most one batch of a phone's changes may send.
const CHANGES_MAX: usize = 1024 * 1024;
/// How long Navidrome's song ids are used before they're read again.
const NAVIDROME_FRESH: Duration = Duration::from_secs(60);

pub struct Req {
    pub peer: IpAddr,
    pub method: String,
    pub path: String,
    pub token: Option<String>,
    pub if_none_match: Option<String>,
    pub gzip: bool,
    pub body: Vec<u8>,
}

pub struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}
impl Reply {
    fn empty(status: u16) -> Reply {
        Reply { status, headers: vec![], body: vec![] }
    }
    pub(super) fn json(status: u16, value: serde_json::Value) -> Reply {
        Reply {
            status,
            headers: vec![("Content-Type", "application/json".into())],
            body: value.to_string().into_bytes(),
        }
    }
    pub(super) fn error(status: u16, words: impl ToString) -> Reply {
        Reply::json(status, json!({ "error": words.to_string() }))
    }
}

struct Navidrome {
    read: Instant,
    /// Bumped whenever the ids read differ from the last ones, so a built snapshot knows it's out of date.
    stamp: u64,
    ids: Arc<HashMap<String, String>>,
}

/// What the server thread and String's window share.
pub struct Shared {
    pub phones: Mutex<Phones>,
    /// The latest copy of the library, made by `PhoneLink::tick`. None until the first one.
    pub source: Mutex<Option<Arc<Source>>>,
    lyrics: PhoneLyrics,
    built: Mutex<Option<(Arc<Source>, u64, Arc<Built>)>>,
    navidrome: Mutex<Option<Navidrome>>,
    db: PathBuf,
    root: PathBuf,
    pub version: &'static str,
    log: Arc<ErrorLog>,
    logged: Mutex<HashSet<&'static str>>,
    pub(crate) ctx: Mutex<Option<egui::Context>>,
    /// Whether String takes changes from phones (`set.phoneChanges`), set by `PhoneLink::tick`.
    pub writes: AtomicBool,
    /// Batches of changes handed to String's main loop, each with where its answer goes.
    pub inbox: Mutex<Vec<(String, Batch, mpsc::Sender<Outcome>)>>,
    /// How long a request waits for the main loop's answer.
    pub(crate) wait: Duration,
    /// The last Stats copy for phones and when it was made (`stats::refresh`, on String's main loop).
    pub stats: Mutex<Option<(Instant, Arc<Vec<u8>>)>>,
    /// A phone asked for Stats and the copy is old: the main loop makes a new one.
    pub stats_wanted: AtomicBool,
    /// Home's genre buttons for the phones, made when String's own index changes.
    pub genres: Mutex<Option<Arc<super::genres::Made>>>,
}

impl Shared {
    pub fn new(phones: Phones, db: PathBuf, log: Arc<ErrorLog>, lyrics: string_lyrics::Lyrics) -> Shared {
        Shared {
            root: phones.root().to_owned(),
            phones: Mutex::new(phones),
            source: Mutex::new(None),
            lyrics: PhoneLyrics::new(lyrics),
            built: Mutex::new(None),
            navidrome: Mutex::new(None),
            db,
            version: env!("CARGO_PKG_VERSION"),
            log,
            logged: Mutex::new(HashSet::new()),
            ctx: Mutex::new(None),
            writes: AtomicBool::new(false),
            inbox: Mutex::new(Vec::new()),
            wait: Duration::from_secs(5),
            stats: Mutex::new(None),
            stats_wanted: AtomicBool::new(false),
            genres: Mutex::new(None),
        }
    }

    /// Writes to errors.log once per kind of problem in this run, not once per request.
    pub(crate) fn log_once(&self, kind: &'static str, what: impl std::fmt::Display) {
        if self.logged.lock().unwrap().insert(kind) {
            self.log.write("phone link", what);
        }
    }

    fn navidrome_ids(&self) -> (u64, Arc<HashMap<String, String>>) {
        let mut slot = self.navidrome.lock().unwrap();
        if let Some(n) = slot.as_ref().filter(|n| n.read.elapsed() < NAVIDROME_FRESH) {
            return (n.stamp, n.ids.clone());
        }
        let ids = match string_extras::phone::navidrome_media_ids(&self.db) {
            Ok(ids) => ids,
            Err(e) => {
                self.log_once("navidrome", format!("Navidrome's song list could not be read: {e}"));
                slot.as_ref().map(|n| (*n.ids).clone()).unwrap_or_default()
            }
        };
        let stamp = match slot.as_ref() {
            Some(n) if *n.ids == ids => n.stamp,
            Some(n) => n.stamp + 1,
            None => 0,
        };
        let ids = Arc::new(ids);
        *slot = Some(Navidrome { read: Instant::now(), stamp, ids: ids.clone() });
        (stamp, ids)
    }

    /// The snapshot of the latest copy of the library, built once per copy and per Navidrome list.
    fn snapshot(&self) -> Option<Arc<Built>> {
        let source = self.source.lock().unwrap().clone()?;
        let (stamp, ids) = self.navidrome_ids();
        let mut built = self.built.lock().unwrap();
        if let Some((s, st, b)) = built.as_ref()
            && Arc::ptr_eq(s, &source)
            && *st == stamp
        {
            return Some(b.clone());
        }
        let b = Arc::new(build(&source, &ids));
        *built = Some((source, stamp, b.clone()));
        Some(b)
    }
}

/// The reply to one request. Anyone outside Tailscale gets 403 and nothing else.
pub fn route(req: &Req, shared: &Shared, now: i64) -> Reply {
    if !allowed(req.peer) {
        return Reply::empty(403);
    }
    let path = req.path.split('?').next().unwrap_or_default();
    match path {
        "/v1/pair" if req.method != "POST" => Reply::empty(405),
        "/v1/pair" => pair(req, shared, now),
        "/v1/changes" if req.method != "POST" => Reply::empty(405),
        "/v1/changes" => changes(req, shared, now),
        "/v1/lyrics" if req.method != "POST" => Reply::empty(405),
        "/v1/lyrics" => {
            let phone = req.token.as_deref().and_then(|t| shared.phones.lock().unwrap().authorize(t, now));
            if phone.is_none() {
                return Reply::error(401, "This phone isn't paired with String.");
            }
            if req.body.len() > LYRICS_MAX {
                return Reply::empty(413);
            }
            let Some(source) = shared.source.lock().unwrap().clone() else {
                return Reply::error(503, "String is still opening the library.");
            };
            shared.lyrics.answer(source, &req.body)
        }
        "/v1/stats" if req.method != "GET" => Reply::empty(405),
        "/v1/stats" => super::stats::answer(req, shared, now),
        "/v1/genres" if req.method != "GET" => Reply::empty(405),
        "/v1/genres" => super::genres::answer(req, shared, now),
        "/v1/hello" | "/v1/snapshot" if req.method != "GET" => Reply::empty(405),
        "/v1/hello" | "/v1/snapshot" => {
            let known = req
                .token
                .as_deref()
                .and_then(|t| shared.phones.lock().unwrap().authorize(t, now));
            if known.is_none() {
                return Reply::error(401, "This phone isn't paired with String.");
            }
            let Some(built) = shared.snapshot() else {
                return Reply::error(503, "String is still opening the library.");
            };
            let etag = format!("\"{}\"", built.version);
            if path == "/v1/hello" {
                let complete = shared.source.lock().unwrap().as_ref().is_some_and(|s| s.complete());
                return Reply::json(
                    200,
                    json!({ "api": 1, "string": shared.version, "version": built.version, "complete": complete }),
                );
            }
            if req.if_none_match.as_deref().map(|v| v.trim().trim_start_matches("W/")) == Some(etag.as_str()) {
                return Reply { status: 304, headers: vec![("ETag", etag)], body: vec![] };
            }
            let mut headers = vec![("Content-Type", "application/json".to_string()), ("ETag", etag)];
            let body = if req.gzip {
                headers.push(("Content-Encoding", "gzip".into()));
                built.gzip.clone()
            } else {
                built.body.clone()
            };
            Reply { status: 200, headers, body }
        }
        _ => Reply::empty(404),
    }
}

fn pair(req: &Req, shared: &Shared, now: i64) -> Reply {
    if req.body.len() > BODY_MAX {
        return Reply::empty(413);
    }
    #[derive(serde::Deserialize)]
    struct Ask {
        code: String,
        #[serde(default)]
        name: String,
    }
    let Ok(ask) = serde_json::from_slice::<Ask>(&req.body) else {
        return Reply::error(400, "Send the code as {\"code\": \"...\", \"name\": \"...\"}.");
    };
    let paired = shared.phones.lock().unwrap().pair(&ask.code, &ask.name, now);
    match paired {
        Ok((token, phone)) => {
            if let Some(ctx) = shared.ctx.lock().unwrap().as_ref() {
                ctx.request_repaint();
            }
            let profile = shared.phones.lock().unwrap().profile.clone();
            Reply::json(200, json!({ "token": token, "phone": phone, "profile": profile }))
        }
        Err(e @ PairError::NotSaved(_)) => {
            shared.log_once("pair", &e);
            Reply::error(500, e)
        }
        Err(e) => Reply::error(403, e),
    }
}

/// A phone's changes: handed to String's main loop, which applies them and answers; waiting while
/// `set.phoneChanges` is off.
fn changes(req: &Req, shared: &Shared, now: i64) -> Reply {
    let known = req
        .token
        .as_deref()
        .and_then(|t| shared.phones.lock().unwrap().authorize(t, now));
    let Some(phone) = known else {
        return Reply::error(401, "This phone isn't paired with String.");
    };
    if req.body.len() > CHANGES_MAX {
        return Reply::empty(413);
    }
    let Ok(batch) = serde_json::from_slice::<Batch>(&req.body) else {
        return Reply::error(400, "Send the changes as {\"device\": \"...\", \"changes\": [...]}.");
    };
    if !shared.writes.load(Ordering::Relaxed) {
        return Reply::json(200, json!({ "applied": 0, "waiting": true, "skipped": [] }));
    }
    let (tx, rx) = mpsc::channel();
    let device = batch.device.clone();
    let last = batch.changes.iter().map(|c| c.seq).max().unwrap_or(0);
    shared.inbox.lock().unwrap().push((phone, batch, tx));
    if let Some(ctx) = shared.ctx.lock().unwrap().as_ref() {
        ctx.request_repaint();
    }
    match rx.recv_timeout(shared.wait) {
        Ok(out) => {
            // The window schedules these writes independently. A busy writer or a refused save leaves
            // the batch on the phone, including across a PC restart between the two replacements.
            let applied = out.applied.min(last);
            if !await_saved(&shared.root, &device, applied, shared.wait) {
                return Reply::error(503, "String hasn't saved these changes yet.");
            }
            let skipped: Vec<_> = out.skipped.iter().map(|(seq, why)| json!({ "seq": seq, "why": why })).collect();
            Reply::json(200, json!({ "applied": applied, "waiting": false, "skipped": skipped }))
        }
        // The batch stays in the inbox and is applied when String gets to it; the phone sends it again and is
        // told it was dealt with.
        Err(_) => Reply::error(503, "String is busy. The phone will try again."),
    }
}

/// Check the two sequence marks on this request's worker. Ignore the rest of each document.
fn await_saved(root: &std::path::Path, device: &str, seq: u64, wait: Duration) -> bool {
    #[derive(serde::Deserialize)]
    struct Marks {
        #[serde(default, rename = "phoneApplied")]
        state: HashMap<String, u64>,
        #[serde(default, rename = "phoneHeard")]
        heard: HashMap<String, u64>,
    }
    let mut remaining = vec![(root.join("state.json"), true), (root.join("listening.json"), false)];
    let start = Instant::now();
    let mut delay = Duration::from_millis(40);
    loop {
        remaining.retain(|(path, state)| {
            let mark = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<Marks>(&bytes).ok());
            !mark.is_some_and(|doc| {
                let marks = if *state { doc.state } else { doc.heard };
                marks.get(device).is_some_and(|n| *n >= seq)
            })
        });
        if remaining.is_empty() || seq == 0 { return true; }
        if start.elapsed() >= wait { return false; }
        thread::sleep(delay.min(wait.saturating_sub(start.elapsed())));
        delay = (delay * 2).min(Duration::from_secs(1));
    }
}

/// Answers for the phones whose changes were applied, held back until String's copy of the library has them: a
/// phone asks for that copy as soon as it hears back.
#[must_use]
pub(crate) struct Replies(Vec<(mpsc::Sender<Outcome>, Outcome)>);

impl Replies {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn send(self) {
        for (answer, out) in self.0 {
            // The phone may have stopped waiting; it is told next time.
            let _ = answer.send(out);
        }
    }
}

/// Applies the batches phones handed in; String's main loop calls it once a frame, and sends the replies once its
/// copy of the library is out.
pub(crate) fn drain(shared: &Shared, s: &mut Session, log: &ErrorLog) -> Replies {
    let batches = std::mem::take(&mut *shared.inbox.lock().unwrap());
    let mut replies = Vec::with_capacity(batches.len());
    for (phone, batch, answer) in batches {
        if !shared.writes.load(Ordering::Relaxed) || !shared.phones.lock().unwrap().contains(&phone) {
            continue;
        }
        let out = super::changes::apply(s, &batch);
        for (seq, why) in &out.skipped {
            log.write("phone link", format!("A change from a phone (number {seq}) was skipped: {why}"));
        }
        replies.push((answer, out));
    }
    Replies(replies)
}

/// Serves until `server.unblock()`. Each request gets a thread of its own, so a phone that stalls mid-download
/// never holds up another, or String closing.
pub fn run(server: Arc<tiny_http::Server>, shared: Arc<Shared>) {
    for request in server.incoming_requests() {
        let worker = shared.clone();
        let spawned = thread::Builder::new()
            .name("string-phone-link-request".into())
            .spawn(move || answer(request, &worker));
        if let Err(e) = spawned {
            shared.log_once("thread", format!("A request could not be answered: {e}"));
        }
    }
}

fn answer(mut request: tiny_http::Request, shared: &Shared) {
    let peer = request.remote_addr().map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |a| a.ip());
    let header = |name: &'static str| {
        request
            .headers()
            .iter()
            .find(|h| h.field.equiv(name))
            .map(|h| h.value.as_str().to_string())
    };
    let token = header("Authorization").and_then(|v| v.strip_prefix("Bearer ").map(|t| t.trim().to_string()));
    let if_none_match = header("If-None-Match");
    let gzip = header("Accept-Encoding").is_some_and(|v| v.contains("gzip"));
    let most = match request.url().split('?').next() {
        Some("/v1/changes") => CHANGES_MAX,
        Some("/v1/lyrics") => LYRICS_MAX,
        _ => BODY_MAX,
    };
    let mut body = vec![];
    if allowed(peer) {
        let _ = request.as_reader().take(most as u64 + 1).read_to_end(&mut body);
    }
    let req = Req {
        peer,
        method: request.method().as_str().to_string(),
        path: request.url().to_string(),
        token,
        if_none_match,
        gzip,
        body,
    };
    let reply = route(&req, shared, chrono::Utc::now().timestamp_millis());
    let mut response = tiny_http::Response::from_data(reply.body).with_status_code(reply.status);
    for (k, v) in reply.headers {
        if let Ok(h) = tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            response.add_header(h);
        }
    }
    let _ = request.respond(response);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integration::phone_link::{fixture, phones::Phones, snapshot::Source};
    use serde_json::{Value, json};
    use std::{io::Read, path::Path, sync::Arc};
    use string_platform::errors_log::ErrorLog;
    use tempfile::tempdir;

    const NOW: i64 = 1_764_806_400_000;

    fn shared(dir: &Path) -> Shared {
        let (phones, _) = Phones::load(dir);
        let lyrics = string_lyrics::Lyrics::with_base_url(dir, "http://127.0.0.1:0");
        let shared = Shared::new(phones, dir.join("navidrome.db"), Arc::new(ErrorLog::new(dir)), lyrics);
        let s = fixture::session(json!({}));
        *shared.source.lock().unwrap() = Some(Arc::new(Source::from_session(&s, true)));
        shared
    }
    fn req(method: &str, path: &str, token: Option<&str>) -> Req {
        Req {
            peer: "100.64.0.9".parse().unwrap(),
            method: method.into(),
            path: path.into(),
            token: token.map(str::to_string),
            if_none_match: None,
            gzip: false,
            body: vec![],
        }
    }
    fn paired(shared: &Shared) -> String {
        let code = shared.phones.lock().unwrap().new_code(NOW);
        let mut r = req("POST", "/v1/pair", None);
        r.body = serde_json::to_vec(&json!({"code": code, "name": "iPhone"})).unwrap();
        let reply = route(&r, shared, NOW);
        assert_eq!(reply.status, 200, "{}", String::from_utf8_lossy(&reply.body));
        let v: Value = serde_json::from_slice(&reply.body).unwrap();
        assert!(v["phone"].as_str().unwrap().starts_with("p-"));
        v["token"].as_str().unwrap().to_string()
    }
    fn header<'a>(reply: &'a Reply, name: &str) -> Option<&'a str> {
        reply
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn refuses_outside_addresses() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let token = paired(&sh);
        let mut r = req("GET", "/v1/snapshot", Some(&token));
        r.peer = "192.168.1.20".parse().unwrap();
        let reply = route(&r, &sh, NOW);
        assert_eq!(reply.status, 403);
        assert!(reply.body.is_empty());
        let mut r = req("POST", "/v1/pair", None);
        r.peer = "10.0.0.5".parse().unwrap();
        assert_eq!(route(&r, &sh, NOW).status, 403);
    }

    #[test]
    fn needs_a_token() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        paired(&sh);
        assert_eq!(route(&req("GET", "/v1/snapshot", None), &sh, NOW).status, 401);
        assert_eq!(route(&req("GET", "/v1/snapshot", Some("made-up")), &sh, NOW).status, 401);
        assert_eq!(route(&req("GET", "/v1/hello", None), &sh, NOW).status, 401);
        let mut request = req("POST", "/v1/lyrics", Some("made-up"));
        assert_eq!(route(&request, &sh, NOW).status, 401);
        request.token = Some(paired(&sh));
        assert_eq!(route(&request, &sh, NOW).status, 400);
        request.body = serde_json::to_vec(&json!({"song":"unknown","localOnly":false})).unwrap();
        assert_eq!(route(&request, &sh, NOW).status, 404);
        request.peer = "10.0.0.5".parse().unwrap();
        assert_eq!(route(&request, &sh, NOW).status, 403);
    }

    #[test]
    fn pair_then_snapshot() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let token = paired(&sh);
        let hello = route(&req("GET", "/v1/hello", Some(&token)), &sh, NOW);
        assert_eq!(hello.status, 200);
        let hello: Value = serde_json::from_slice(&hello.body).unwrap();
        assert_eq!(hello["api"], 1);
        assert_eq!(hello["string"], env!("CARGO_PKG_VERSION"));
        assert_eq!(hello["complete"], true);
        let version = hello["version"].as_str().unwrap().to_string();
        let snap = route(&req("GET", "/v1/snapshot", Some(&token)), &sh, NOW);
        assert_eq!(snap.status, 200);
        assert_eq!(header(&snap, "ETag"), Some(format!("\"{version}\"").as_str()));
        assert_eq!(header(&snap, "Content-Type"), Some("application/json"));
        assert_eq!(header(&snap, "Content-Encoding"), None);
        let doc: Value = serde_json::from_slice(&snap.body).unwrap();
        assert_eq!(doc["songs"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn same_version_is_304() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let token = paired(&sh);
        let snap = route(&req("GET", "/v1/snapshot", Some(&token)), &sh, NOW);
        let mut again = req("GET", "/v1/snapshot", Some(&token));
        again.if_none_match = header(&snap, "ETag").map(str::to_string);
        let reply = route(&again, &sh, NOW);
        assert_eq!(reply.status, 304);
        assert!(reply.body.is_empty());
        again.if_none_match = Some("\"0000000000000000\"".into());
        assert_eq!(route(&again, &sh, NOW).status, 200);
    }

    #[test]
    fn gzip_when_asked() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let token = paired(&sh);
        let plain = route(&req("GET", "/v1/snapshot", Some(&token)), &sh, NOW);
        let mut r = req("GET", "/v1/snapshot", Some(&token));
        r.gzip = true;
        let zipped = route(&r, &sh, NOW);
        assert_eq!(header(&zipped, "Content-Encoding"), Some("gzip"));
        let mut body = vec![];
        flate2::read::GzDecoder::new(&zipped.body[..]).read_to_end(&mut body).unwrap();
        assert_eq!(body, plain.body);
    }

    #[test]
    fn wrong_route_and_method() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let token = paired(&sh);
        assert_eq!(route(&req("GET", "/v2/x", Some(&token)), &sh, NOW).status, 404);
        assert_eq!(route(&req("POST", "/v1/snapshot", Some(&token)), &sh, NOW).status, 405);
        assert_eq!(route(&req("GET", "/v1/pair", None), &sh, NOW).status, 405);
        assert_eq!(route(&req("GET", "/v1/snapshot?x=1", Some(&token)), &sh, NOW).status, 200);
    }

    #[test]
    fn pairing_refusals_say_why() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let mut r = req("POST", "/v1/pair", None);
        r.body = serde_json::to_vec(&json!({"code": "AAAA-AAAA", "name": "x"})).unwrap();
        let reply = route(&r, &sh, NOW);
        assert_eq!(reply.status, 403);
        let v: Value = serde_json::from_slice(&reply.body).unwrap();
        assert!(v["error"].as_str().unwrap().contains("Pair a phone"));
        r.body = b"not json".to_vec();
        assert_eq!(route(&r, &sh, NOW).status, 400);
        r.body = vec![b' '; 5000];
        assert_eq!(route(&r, &sh, NOW).status, 413);
    }

    #[test]
    fn no_copy_of_the_library_yet_is_503() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let token = paired(&sh);
        *sh.source.lock().unwrap() = None;
        assert_eq!(route(&req("GET", "/v1/snapshot", Some(&token)), &sh, NOW).status, 503);
    }

    #[test]
    fn answers_over_a_real_socket() {
        let dir = tempdir().unwrap();
        let sh = Arc::new(shared(dir.path()));
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let (s, w) = (server.clone(), sh.clone());
        thread::spawn(move || run(s, w));
        let code = sh.phones.lock().unwrap().new_code(chrono::Utc::now().timestamp_millis());
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(5)))
            .build()
            .into();
        let mut paired = agent
            .post(format!("{base}/v1/pair"))
            .send_json(json!({"code": code, "name": "Socket phone"}))
            .unwrap();
        let v: Value = paired.body_mut().read_json().unwrap();
        let token = v["token"].as_str().unwrap().to_string();
        let mut first = agent
            .get(format!("{base}/v1/snapshot"))
            .header("Authorization", format!("Bearer {token}"))
            .call()
            .unwrap();
        assert_eq!(first.status().as_u16(), 200);
        let etag = first.headers().get("ETag").unwrap().to_str().unwrap().to_string();
        let doc: Value = first.body_mut().read_json().unwrap();
        assert_eq!(doc["songs"].as_array().unwrap().len(), 2);
        let second = agent
            .get(format!("{base}/v1/snapshot"))
            .header("Authorization", format!("Bearer {token}"))
            .header("If-None-Match", &etag)
            .call()
            .unwrap();
        assert_eq!(second.status().as_u16(), 304);
        server.unblock();
    }

    const ONE: &str = r"d:\music\a\b\01 one.flac";

    fn post_changes(token: &str, changes: Value) -> Req {
        let mut r = req("POST", "/v1/changes", Some(token));
        r.body = serde_json::to_vec(&json!({"device": "phone-a", "changes": changes})).unwrap();
        r
    }
    fn likes() -> Value {
        json!([
            {"seq": 1, "at": 100, "kind": "like", "song": ONE},
            {"seq": 2, "at": 200, "kind": "unlike", "song": r"d:\music\a\b\02 two.flac"},
        ])
    }
    /// Answers `ask` on a thread of its own while this one plays String's main loop with `s`.
    fn answered(sh: &Arc<Shared>, s: &mut Session, ask: Req, dir: &Path) -> Reply {
        let worker = sh.clone();
        let asking = thread::spawn(move || route(&ask, &worker, NOW));
        let log = ErrorLog::new(dir);
        let start = Instant::now();
        while !asking.is_finished() {
            let replies = drain(sh, s, &log);
            if !replies.is_empty() { save_documents(dir, s); }
            replies.send();
            assert!(start.elapsed() < Duration::from_secs(10), "no answer");
            thread::sleep(Duration::from_millis(5));
        }
        asking.join().unwrap()
    }
    fn save_documents(dir: &Path, s: &Session) {
        std::fs::write(dir.join("state.json"), serde_json::to_vec(&s.state).unwrap()).unwrap();
        std::fs::write(dir.join("listening.json"), serde_json::to_vec(&s.listening).unwrap()).unwrap();
    }

    #[test]
    fn a_partial_save_does_not_acknowledge_the_batch() {
        let dir = tempdir().unwrap();
        let file = |name: &str, body: &str| std::fs::write(dir.path().join(name), body).unwrap();
        file("state.json", r#"{"phoneApplied":{"device":2}}"#);
        file("listening.json", r#"{"phoneHeard":{"device":1}}"#);
        assert!(!await_saved(dir.path(), "device", 2, Duration::ZERO));
        file("listening.json", r#"{"phoneHeard":{"device":2}}"#);
        assert!(await_saved(dir.path(), "device", 2, Duration::ZERO));
    }

    fn reply_json(reply: &Reply) -> Value {
        serde_json::from_slice(&reply.body).unwrap()
    }

    #[test]
    fn changes_need_a_token() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        paired(&sh);
        let mut r = post_changes("made-up", likes());
        assert_eq!(route(&r, &sh, NOW).status, 401);
        r.token = None;
        assert_eq!(route(&r, &sh, NOW).status, 401);
    }

    #[test]
    fn changes_are_post_only() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let token = paired(&sh);
        assert_eq!(route(&req("GET", "/v1/changes", Some(&token)), &sh, NOW).status, 405);
    }

    #[test]
    fn changes_over_a_mebibyte_are_413() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let token = paired(&sh);
        let mut r = req("POST", "/v1/changes", Some(&token));
        r.body = vec![b' '; 1024 * 1024 + 1];
        assert_eq!(route(&r, &sh, NOW).status, 413);
    }

    #[test]
    fn unreadable_changes_are_400() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let token = paired(&sh);
        let mut r = req("POST", "/v1/changes", Some(&token));
        r.body = b"not json".to_vec();
        assert_eq!(route(&r, &sh, NOW).status, 400);
        let r = post_changes(&token, json!([{"seq": 1, "at": 1, "kind": "rename", "playlist": "p"}]));
        assert_eq!(route(&r, &sh, NOW).status, 400);
    }

    #[test]
    fn changes_wait_while_the_switch_is_off() {
        let dir = tempdir().unwrap();
        let sh = shared(dir.path());
        let token = paired(&sh);
        let reply = route(&post_changes(&token, likes()), &sh, NOW);
        assert_eq!(reply.status, 200);
        assert_eq!(reply_json(&reply), json!({"applied": 0, "waiting": true, "skipped": []}));
        assert!(sh.inbox.lock().unwrap().is_empty(), "nothing is handed on");
    }

    #[test]
    fn changes_are_applied_by_the_main_loop() {
        let dir = tempdir().unwrap();
        let sh = Arc::new(shared(dir.path()));
        sh.writes.store(true, Ordering::Relaxed);
        let token = paired(&sh);
        let mut s = fixture::session(json!({}));
        let reply = answered(&sh, &mut s, post_changes(&token, likes()), dir.path());
        assert_eq!(reply.status, 200);
        assert_eq!(reply_json(&reply), json!({"applied": 2, "waiting": false, "skipped": []}));
        assert_eq!(s.field("liked")[ONE], 100);
        let gone = post_changes(&token, json!([{"seq": 3, "at": 300, "kind": "add", "playlist": "gone", "song": ONE}]));
        let reply = answered(&sh, &mut s, gone, dir.path());
        let why = "That playlist is gone from String.";
        assert_eq!(reply_json(&reply), json!({"applied": 3, "waiting": false, "skipped": [{"seq": 3, "why": why}]}));
    }

    #[test]
    fn a_silent_main_loop_is_503() {
        let dir = tempdir().unwrap();
        let mut sh = shared(dir.path());
        sh.wait = Duration::from_millis(100);
        sh.writes.store(true, Ordering::Relaxed);
        let token = paired(&sh);
        assert_eq!(route(&post_changes(&token, likes()), &sh, NOW).status, 503);
    }

    /// Weeks of listening come in parts far bigger than a pairing request: the socket takes all of one.
    #[test]
    fn big_changes_over_a_real_socket() {
        let dir = tempdir().unwrap();
        let sh = Arc::new(shared(dir.path()));
        sh.writes.store(true, Ordering::Relaxed);
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let base = format!("http://{}", server.server_addr().to_ip().unwrap());
        let (srv, w) = (server.clone(), sh.clone());
        thread::spawn(move || run(srv, w));
        let code = sh.phones.lock().unwrap().new_code(chrono::Utc::now().timestamp_millis());
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .build()
            .into();
        let v: Value = agent
            .post(format!("{base}/v1/pair"))
            .send_json(json!({"code": code, "name": "Socket phone"}))
            .unwrap()
            .body_mut()
            .read_json()
            .unwrap();
        let token = v["token"].as_str().unwrap().to_string();
        let heard: Vec<Value> = (1..=500)
            .map(|seq| {
                json!({"seq": seq, "at": NOW + seq * 1000, "kind": "heard", "song": ONE,
                    "title": "One, a long name for a song so the batch is big", "artist": "Artist",
                    "seconds": 1.0, "counted": false})
            })
            .collect();
        let body = json!({"device": "phone-a", "changes": heard});
        assert!(body.to_string().len() > 50_000);
        let asking = thread::spawn(move || {
            let mut answer = agent
                .post(format!("{base}/v1/changes"))
                .header("Authorization", format!("Bearer {token}"))
                .send_json(body)
                .unwrap();
            (answer.status().as_u16(), answer.body_mut().read_json::<Value>().unwrap())
        });
        let mut s = fixture::session(json!({}));
        let log = ErrorLog::new(dir.path());
        let start = Instant::now();
        while !asking.is_finished() {
            let replies = drain(&sh, &mut s, &log);
            if !replies.is_empty() { save_documents(dir.path(), &s); }
            replies.send();
            assert!(start.elapsed() < Duration::from_secs(15), "no answer");
            thread::sleep(Duration::from_millis(5));
        }
        let (status, answer) = asking.join().unwrap();
        assert_eq!(status, 200, "{answer}");
        assert_eq!(answer["applied"], 500);
        server.unblock();
    }
}
