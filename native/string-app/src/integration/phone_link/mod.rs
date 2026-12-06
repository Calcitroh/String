//! The phone link: String on this PC hands the person's phone the library as String shows it, over Tailscale only.
//! Off unless `set.phoneLink` is on. See DEVELOPING.md, "Phone link".
pub mod addr;
pub mod changes;
mod genres;
mod lyrics;
pub mod phones;
pub mod serve;
pub mod snapshot;
mod stats;

use crate::playback::Session;
use phones::{PhoneInfo, Phones};
use serde_json::Value;
use serve::Shared;
use snapshot::Source;
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use string_platform::errors_log::ErrorLog;

/// The phone link's own port (Navidrome's is 4533).
pub const PORT: u16 = 47533;
/// How often the Tailscale address is looked for again, or checked while listening.
const RECHECK: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq)]
pub enum LinkStatus {
    Off,
    Listening(SocketAddr),
    NoTailscale,
    Failed(String),
}

struct Running {
    server: Arc<tiny_http::Server>,
    thread: Option<JoinHandle<()>>,
    addr: SocketAddr,
}
impl Running {
    fn stop(mut self) {
        self.server.unblock();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// What the last copy of the library was made from: a change to any of it makes a new copy.
#[derive(PartialEq)]
struct Made {
    generation: u64,
    complete: bool,
    tint: Value,
    theme: Value,
    art: Value,
    shift: Value,
    loops: Value,
    lyrics_online: bool,
    translation: Option<(String, String)>,
}

pub struct PhoneLink {
    smoke: bool,
    log: Arc<ErrorLog>,
    shared: Arc<Shared>,
    /// Finds this PC's Tailscale address (tests put in their own).
    pub(crate) find: fn() -> Option<Ipv4Addr>,
    running: Option<Running>,
    status: LinkStatus,
    next_check: Instant,
    made: Option<Made>,
    /// Phones' changes were applied since String last saved for them: it saves at once rather than after the usual
    /// wait, so the phone can receive a durable acknowledgement promptly.
    pub(crate) applied: bool,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl PhoneLink {
    /// `root` is the data folder. Paired phones are read now, on or off, so Settings can list and remove them.
    pub fn new(root: &Path, smoke: bool, log: Arc<ErrorLog>) -> PhoneLink {
        let (phones, problem) = Phones::load(root);
        if let Some(problem) = problem {
            log.write("phone link", problem);
        }
        let db = if smoke {
            root.join("navidrome.db")
        } else {
            string_extras::phone::database_path()
        };
        let lyrics = if smoke {
            let base = crate::screens::lyrics::fixture_url("STRING_SMOKE_LRCLIB_PORT");
            string_lyrics::Lyrics::with_base_url(root, &base)
        } else {
            string_lyrics::Lyrics::new(root)
        };
        PhoneLink {
            smoke,
            shared: Arc::new(Shared::new(phones, db, log.clone(), lyrics)),
            log,
            find: addr::tailscale_v4,
            running: None,
            status: LinkStatus::Off,
            next_check: Instant::now(),
            made: None,
            applied: false,
        }
    }

    /// Once a frame. While `set.phoneLink` is off and nothing listens, it does nothing.
    pub fn tick(&mut self, s: &mut Session, complete: bool, ctx: &egui::Context) {
        if *s.setting("phoneLink") != true {
            self.shared.writes.store(false, std::sync::atomic::Ordering::Relaxed);
            if self.status != LinkStatus::Off {
                self.shared.inbox.lock().unwrap().clear();
                self.stop();
                self.status = LinkStatus::Off;
                self.made = None;
                *self.shared.source.lock().unwrap() = None;
                self.next_check = Instant::now();
            }
            return;
        }
        self.shared.ctx.lock().unwrap().get_or_insert_with(|| ctx.clone());
        // Changes from phones go through here, String's main loop, like a click would, so saving and the screens
        // follow as usual. Off by default.
        let writes = *s.setting("phoneChanges") == true;
        self.shared.writes.store(writes, std::sync::atomic::Ordering::Relaxed);
        let replies = serve::drain(&self.shared, s, &self.log);
        self.applied |= !replies.is_empty();
        let made = Made {
            generation: s.generation,
            complete,
            tint: s.setting("tint").clone(),
            theme: s.setting("theme").clone(),
            art: s.setting("artMono").clone(),
            shift: s.field("lyricsShift").clone(),
            loops: s.field("loops").clone(),
            lyrics_online: *s.setting("lyricsOnline") == true,
            translation: snapshot::translation(s),
        };
        if self.made.as_ref() != Some(&made) {
            let mut source = Source::from_session(s, complete);
            source.pc_name = std::env::var("COMPUTERNAME").ok().filter(|n| !n.is_empty());
            let profile = self.shared.phones.lock().unwrap().profile.clone();
            source.profile = (!profile.is_empty()).then_some(profile);
            *self.shared.source.lock().unwrap() = Some(Arc::new(source));
            self.made = Some(made);
        }
        // Answered only now: a phone asks for the library next, and gets the copy that has its changes.
        replies.send();
        stats::refresh(&self.shared, s);
        if Instant::now() < self.next_check {
            return;
        }
        self.next_check = Instant::now() + RECHECK;
        let want = if self.smoke {
            Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        } else {
            (self.find)().map(|ip| SocketAddr::from((ip, PORT)))
        };
        match (want, &self.running) {
            (None, _) => {
                self.stop();
                self.status = LinkStatus::NoTailscale;
            }
            (Some(w), Some(r)) if self.smoke || r.addr.ip() == w.ip() => {}
            (Some(w), _) => {
                self.stop();
                self.status = match tiny_http::Server::http(w) {
                    Ok(server) => {
                        let addr = server.server_addr().to_ip().unwrap_or(w);
                        let server = Arc::new(server);
                        let (s2, shared) = (server.clone(), self.shared.clone());
                        let thread = std::thread::Builder::new()
                            .name("string-phone-link".into())
                            .spawn(move || serve::run(s2, shared));
                        match thread {
                            Ok(t) => {
                                self.running = Some(Running { server, thread: Some(t), addr });
                                LinkStatus::Listening(addr)
                            }
                            Err(e) => LinkStatus::Failed(e.to_string()),
                        }
                    }
                    Err(e) => LinkStatus::Failed(e.to_string()),
                };
                if let LinkStatus::Failed(e) = &self.status {
                    self.shared.log_once("start", format!("Couldn't start on {w}: {e}"));
                }
            }
        }
    }

    fn stop(&mut self) {
        if let Some(r) = self.running.take() {
            r.stop();
        }
    }

    /// Hands the phones String's genre buttons (`genres::GenreIndex`), when the link is on.
    pub fn offer_genres(&self, index: &std::sync::Arc<crate::genres::GenreIndex>) {
        genres::offer(&self.shared, index);
    }

    pub fn status(&self) -> &LinkStatus {
        &self.status
    }

    /// A new pairing code, `XXXX-XXXX`.
    pub fn start_pairing(&self) -> String {
        self.shared.phones.lock().unwrap().new_code(now_ms())
    }

    /// The live code, when it runs out, and the text for the QR code. None unless listening with a live code.
    pub fn pairing(&self) -> Option<(String, i64, String)> {
        let LinkStatus::Listening(addr) = &self.status else {
            return None;
        };
        let (code, expires) = self.shared.phones.lock().unwrap().code(now_ms())?;
        let qr = format!(
            "string-phone://pair?h={}&p={}&c={}",
            addr.ip(),
            addr.port(),
            code.replace('-', "")
        );
        Some((code, expires, qr))
    }

    pub fn cancel_pairing(&self) {
        self.shared.phones.lock().unwrap().cancel_code();
    }

    pub fn phones(&self) -> Vec<PhoneInfo> {
        self.shared.phones.lock().unwrap().list()
    }

    /// Forgets a phone: its token stops working at once.
    pub fn remove(&self, id: &str) -> io::Result<()> {
        self.shared.phones.lock().unwrap().remove(id)
    }
}

impl Drop for PhoneLink {
    fn drop(&mut self) {
        self.stop();
        if let Err(e) = self.shared.phones.lock().unwrap().save() {
            self.log.write("phone link", format!("phone-link.json could not be saved: {e}"));
        }
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    use crate::playback::Session;
    use serde_json::{Value, json};
    use string_core::{library::Library, state::State};

    /// Two songs on one album, with `fields` put into state.json.
    pub fn session(fields: Value) -> Session {
        let library: Library = serde_json::from_value(json!({"v": 1, "tracks": [
            {"path": r"d:\music\a\b\01 one.flac", "title": "One", "artist": "Artist", "album": "Bay", "track": 1},
            {"path": r"d:\music\a\b\02 two.flac", "title": "Two", "artist": "Artist", "album": "Bay", "track": 2},
        ]}))
        .unwrap();
        let mut state = State::default();
        for (k, v) in fields.as_object().unwrap() {
            state.fields.insert(k.clone(), v.clone());
        }
        let mut s = Session::new(state, Default::default(), library);
        s.rebuild();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        io::{Read, Write},
        net::TcpStream,
        time::{Duration, Instant},
    };
    use tempfile::tempdir;

    fn get(addr: std::net::SocketAddr, path: &str) -> String {
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }
    fn link(dir: &std::path::Path, smoke: bool) -> PhoneLink {
        PhoneLink::new(dir, smoke, Arc::new(ErrorLog::new(dir)))
    }

    #[test]
    fn off_by_default() {
        let dir = tempdir().unwrap();
        let mut l = link(dir.path(), true);
        l.tick(&mut fixture::session(json!({})), true, &egui::Context::default());
        assert_eq!(l.status(), &LinkStatus::Off);
    }

    #[test]
    fn stops_listening_when_dropped() {
        let dir = tempdir().unwrap();
        let mut l = link(dir.path(), true);
        l.tick(&mut fixture::session(json!({"set": {"phoneLink": true}})), true, &egui::Context::default());
        let LinkStatus::Listening(addr) = l.status().clone() else {
            panic!("{:?}", l.status())
        };
        assert!(addr.ip().is_loopback());
        let answer = get(addr, "/v1/hello");
        assert!(answer.starts_with("HTTP/1.1 401"), "{answer}");
        drop(l);
        let start = Instant::now();
        while TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok() {
            assert!(start.elapsed() < Duration::from_secs(2), "still listening");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn a_theme_switch_remakes_the_phones_copy() {
        let dir = tempdir().unwrap();
        let mut l = link(dir.path(), true);
        let ctx = egui::Context::default();
        let mut s = fixture::session(json!({"set": {"phoneLink": true}}));
        l.tick(&mut s, true, &ctx);
        let theme = |l: &PhoneLink| l.shared.source.lock().unwrap().as_ref().map(|x| x.theme);
        assert_eq!(theme(&l), Some("string"));
        s.set_setting("theme", "forest".into());
        l.tick(&mut s, true, &ctx);
        assert_eq!(theme(&l), Some("forest"));
    }

    #[test]
    fn no_tailscale_status() {
        let dir = tempdir().unwrap();
        let mut l = link(dir.path(), false);
        l.find = || None;
        let ctx = egui::Context::default();
        l.tick(&mut fixture::session(json!({"set": {"phoneLink": true}})), true, &ctx);
        assert_eq!(l.status(), &LinkStatus::NoTailscale);
        l.tick(&mut fixture::session(json!({})), true, &ctx);
        assert_eq!(l.status(), &LinkStatus::Off);
    }

    /// The main loop applies what phones handed in, answers each, and writes what it skipped to errors.log.
    #[test]
    fn tick_applies_the_inbox_and_logs_skips() {
        let dir = tempdir().unwrap();
        let mut l = link(dir.path(), true);
        let ctx = egui::Context::default();
        let mut s = fixture::session(json!({"set": {"phoneLink": true, "phoneChanges": true}}));
        l.tick(&mut s, true, &ctx);
        assert!(l.shared.writes.load(std::sync::atomic::Ordering::Relaxed));
        assert!(!l.applied, "nothing came in yet");
        let one = r"d:\music\a\b\01 one.flac";
        let batch = serde_json::from_value(json!({"device": "phone-a", "changes": [
            {"seq": 1, "at": 100, "kind": "add", "playlist": "gone", "song": one},
            {"seq": 2, "at": 200, "kind": "like", "song": one},
        ]}))
        .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let code = l.start_pairing();
        let (_, phone) = l.shared.phones.lock().unwrap().pair(&code, "Phone", now_ms()).unwrap();
        l.shared.inbox.lock().unwrap().push((phone, batch, tx));
        l.tick(&mut s, true, &ctx);
        let out = rx.try_recv().unwrap();
        assert_eq!(out.applied, 2);
        assert_eq!(out.skipped, [(1, "That playlist is gone from String.".to_string())]);
        assert_eq!(s.field("liked")[one], 200);
        assert!(l.applied, "String schedules a save for the waiting phone");
        let log = std::fs::read_to_string(dir.path().join("errors.log")).unwrap();
        assert!(log.contains("That playlist is gone from String."), "{log}");
        let mut off = fixture::session(json!({"set": {"phoneLink": true}}));
        l.tick(&mut off, true, &ctx);
        assert!(!l.shared.writes.load(std::sync::atomic::Ordering::Relaxed), "off by default");
    }

    #[test]
    fn a_queued_batch_needs_the_switch_and_the_same_paired_phone_at_application() {
        let dir = tempdir().unwrap();
        let mut l = link(dir.path(), true);
        let ctx = egui::Context::default();
        let mut s = fixture::session(json!({"set": {"phoneLink": true, "phoneChanges": true}}));
        l.tick(&mut s, true, &ctx);
        let code = l.start_pairing();
        let (_, phone) = l.shared.phones.lock().unwrap().pair(&code, "Phone", now_ms()).unwrap();
        let queue = || {
            let batch = serde_json::from_value(json!({"device":"dev","changes":[
                {"seq":1,"at":1,"kind":"like","song":"one"}
            ]})).unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            l.shared.inbox.lock().unwrap().push((phone.clone(), batch, tx));
            rx
        };
        let off = queue();
        l.shared.writes.store(false, std::sync::atomic::Ordering::Relaxed);
        assert!(serve::drain(&l.shared, &mut s, &l.log).is_empty());
        assert!(off.try_recv().is_err());
        l.shared.writes.store(true, std::sync::atomic::Ordering::Relaxed);
        let removed = queue();
        l.remove(&phone).unwrap();
        assert!(serve::drain(&l.shared, &mut s, &l.log).is_empty());
        assert!(removed.try_recv().is_err());
        assert!(s.field("phoneApplied").is_null());
    }

    /// A phone asks for the library as soon as it hears back: the answer waits until String's copy has its changes.
    #[test]
    fn a_phone_hears_back_once_the_library_copy_has_its_changes() {
        let dir = tempdir().unwrap();
        let mut l = link(dir.path(), true);
        let ctx = egui::Context::default();
        let mut s = fixture::session(json!({"set": {"phoneLink": true, "phoneChanges": true}}));
        l.tick(&mut s, true, &ctx);
        let one = r"d:\music\a\b\01 one.flac";
        let batch = |seq: u64, kind: &str, at: i64| {
            serde_json::from_value(json!({"device": "phone-a", "changes": [
                {"seq": seq, "at": at, "kind": kind, "song": one},
            ]}))
            .unwrap()
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let code = l.start_pairing();
        let (_, phone) = l.shared.phones.lock().unwrap().pair(&code, "Phone", now_ms()).unwrap();
        l.shared.inbox.lock().unwrap().push((phone.clone(), batch(1, "like", 200), tx));
        let replies = serve::drain(&l.shared, &mut s, &l.log);
        assert!(rx.try_recv().is_err(), "answered before String's copy has the like");
        assert!(!replies.is_empty());
        replies.send();
        assert_eq!(rx.try_recv().unwrap().applied, 1);
        // Through the main loop: answered, with a new copy of the library out.
        let before = l.shared.source.lock().unwrap().clone().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        l.shared.inbox.lock().unwrap().push((phone, batch(2, "unlike", 300), tx));
        l.tick(&mut s, true, &ctx);
        assert_eq!(rx.try_recv().unwrap().applied, 2);
        let after = l.shared.source.lock().unwrap().clone().unwrap();
        assert!(!std::sync::Arc::ptr_eq(&before, &after), "String's copy wasn't made again");
    }

    #[test]
    fn pairing_text_names_the_address() {
        let dir = tempdir().unwrap();
        let mut l = link(dir.path(), true);
        assert!(l.pairing().is_none());
        l.tick(&mut fixture::session(json!({"set": {"phoneLink": true}})), true, &egui::Context::default());
        let code = l.start_pairing();
        let (shown, _, qr) = l.pairing().unwrap();
        assert_eq!(shown, code);
        let LinkStatus::Listening(addr) = l.status().clone() else { panic!() };
        assert_eq!(
            qr,
            format!("string-phone://pair?h={}&p={}&c={}", addr.ip(), addr.port(), code.replace('-', ""))
        );
        l.cancel_pairing();
        assert!(l.pairing().is_none());
    }
}
