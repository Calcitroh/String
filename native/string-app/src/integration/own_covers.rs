//! Covers for Discord from the person's own cover server (`string_extras::cover_server`): the JPEG String already makes
//! of the playing song's picture (for Windows' media controls) is named by its SHA-256 and sent once, on a thread of
//! its own; its address then goes to Discord. Without a server set, nothing here does anything.

use crate::model::CoverSource;
use egui::Context;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use string_extras::cover_server::{self, CoverServer, Upload, Uploaded};

/// Bumped by Settings after it changes `cover-server.json`, so the uploader reads it again.
pub static COVER_SERVER_REVISION: AtomicU64 = AtomicU64::new(0);

/// After a refusal or a failed upload, nothing is sent for this long.
const RETRY: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OwnCoverStatus {
    /// No server set.
    #[default]
    Off,
    Ready,
    Uploading,
    /// The server said no: a wrong key.
    Refused,
    /// The server couldn't be reached.
    Offline,
}

struct Job {
    server: CoverServer,
    name: String,
    jpeg: Arc<Vec<u8>>,
}
struct Done {
    address: String,
    name: String,
    upload: Upload,
}

pub struct OwnCovers {
    data: PathBuf,
    server: Option<CoverServer>,
    uploaded: Uploaded,
    /// Each picture's latest name.
    names: HashMap<Arc<CoverSource>, String>,
    /// The picture wanted last and not on the server yet: sent when the uploader is free.
    latest: Option<(String, Arc<Vec<u8>>)>,
    sending: Option<String>,
    /// When the server last refused or couldn't be reached.
    failed_at: Option<Instant>,
    pub(crate) retry_after: Duration,
    status: OwnCoverStatus,
    changed: bool,
    revision: u64,
    ctx: Context,
    worker: Option<(Sender<Job>, Receiver<Done>)>,
}

impl OwnCovers {
    fn start(ctx: Context) -> Option<(Sender<Job>, Receiver<Done>)> {
        let (tx, jobs) = mpsc::channel::<Job>();
        let (done, rx) = mpsc::channel();
        thread::Builder::new()
            .name("string-own-covers".into())
            .spawn(move || {
                for job in jobs {
                    let upload = cover_server::upload(&job.server, &job.jpeg);
                    let message = Done {
                        address: job.server.address,
                        name: job.name,
                        upload,
                    };
                    if done.send(message).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .ok()?;
        Some((tx, rx))
    }

    pub fn new(data: PathBuf, ctx: Context) -> Self {
        let mut own = Self {
            uploaded: Uploaded::load(&data),
            data,
            server: None,
            names: HashMap::new(),
            latest: None,
            sending: None,
            failed_at: None,
            retry_after: RETRY,
            status: OwnCoverStatus::Off,
            changed: false,
            revision: COVER_SERVER_REVISION.load(Ordering::Relaxed),
            ctx,
            worker: None,
        };
        own.reload();
        own.changed = false;
        own
    }

    pub fn configured(&self) -> bool {
        self.server.is_some()
    }

    /// Read `cover-server.json` again (Settings changed it); true when the server or key changed.
    pub fn reload(&mut self) -> bool {
        let server = cover_server::load(&self.data);
        let changed = server != self.server;
        if changed {
            self.failed_at = None;
            self.status = if server.is_some() {
                OwnCoverStatus::Ready
            } else {
                OwnCoverStatus::Off
            };
            self.server = server;
            self.changed = true;
        }
        changed
    }

    /// `reload` when Settings said the file changed since the last look; true when the server or key changed.
    pub fn follow_settings(&mut self) -> bool {
        let now = COVER_SERVER_REVISION.load(Ordering::Relaxed);
        if now == self.revision {
            return false;
        }
        self.revision = now;
        self.reload()
    }

    /// The JPEG of a song's picture: known at once if it's on the server, else kept as the one to send next (sent
    /// now unless one is on its way, or the server said no or couldn't be reached less than `retry_after` ago).
    pub fn want(&mut self, source: Arc<CoverSource>, jpeg: Vec<u8>) {
        let Some(server) = &self.server else {
            return;
        };
        let name = cover_server::picture_name(&jpeg);
        self.names.insert(source, name.clone());
        if self.uploaded.contains(&server.address, &name) {
            self.changed = true;
            self.latest = None;
            return;
        }
        self.latest = Some((name, Arc::new(jpeg)));
        self.send_latest();
    }

    /// Forget the picture waiting to be sent (sharing was turned off, or the music paused): nothing goes up until a
    /// picture is wanted again. One already on its way can't be called back.
    pub fn withdraw(&mut self) {
        self.latest = None;
    }

    fn send_latest(&mut self) {
        let (Some(server), Some((name, jpeg))) = (&self.server, &self.latest) else {
            return;
        };
        if self.sending.is_some()
            || self
                .failed_at
                .is_some_and(|t| t.elapsed() < self.retry_after)
        {
            return;
        }
        if self.uploaded.contains(&server.address, name) {
            self.latest = None;
            self.changed = true;
            return;
        }
        let job = Job {
            server: server.clone(),
            name: name.clone(),
            jpeg: jpeg.clone(),
        };
        if self.worker.is_none() {
            self.worker = Self::start(self.ctx.clone());
        }
        if self.worker.as_ref().is_some_and(|(tx, _)| tx.send(job).is_ok()) {
            self.sending = Some(name.clone());
            self.status = OwnCoverStatus::Uploading;
        } else {
            self.worker = None;
            self.status = OwnCoverStatus::Offline;
            self.failed_at = Some(Instant::now());
        }
    }

    /// The address of this picture on the server, once it is there.
    pub fn address(&self, source: &CoverSource) -> Option<String> {
        let server = self.server.as_ref()?;
        let name = self.names.get(source)?;
        self.uploaded
            .contains(&server.address, name)
            .then(|| cover_server::address_of(server, name))
    }

    /// Take in finished uploads; true when an address became known (Discord should hear it).
    pub fn poll(&mut self) -> bool {
        while let Some(done) = self.worker.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) {
            self.sending = None;
            let current = self
                .server
                .as_ref()
                .is_some_and(|s| s.address == done.address);
            match done.upload {
                Upload::Stored(_) => {
                    self.uploaded.insert(&done.address, &done.name);
                    if self.latest.as_ref().is_some_and(|(n, _)| *n == done.name) {
                        self.latest = None;
                    }
                    if let Err(e) = self.uploaded.save(&self.data) {
                        eprintln!("own covers: {e}");
                    }
                    if current {
                        self.status = OwnCoverStatus::Ready;
                        self.changed = true;
                    }
                }
                Upload::Refused(_) if current => {
                    self.status = OwnCoverStatus::Refused;
                    self.failed_at = Some(Instant::now());
                }
                Upload::Failed(_) if current => {
                    self.status = OwnCoverStatus::Offline;
                    self.failed_at = Some(Instant::now());
                }
                _ => {}
            }
        }
        self.send_latest();
        std::mem::take(&mut self.changed)
    }

    pub fn status(&self) -> OwnCoverStatus {
        self.status
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        path::Path,
        sync::atomic::AtomicUsize,
        thread,
        time::Instant,
    };
    use string_extras::cover_server::{self, CoverServer, Uploaded};

    struct Fake {
        base: String,
        puts: Arc<AtomicUsize>,
    }
    /// A cover server on loopback answering every request with `status`, counting the uploads.
    fn fake(status: u16) -> Fake {
        fake_slow(status, Duration::ZERO)
    }
    /// The same, waiting `delay` before each answer.
    fn fake_slow(status: u16, delay: Duration) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let puts = Arc::new(AtomicUsize::new(0));
        let count = puts.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let mut reader = BufReader::new(stream);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    if reader.read_line(&mut head).unwrap_or(0) == 0 {
                        break;
                    }
                }
                let length = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                if head.starts_with("PUT ") {
                    count.fetch_add(1, Ordering::SeqCst);
                }
                thread::sleep(delay);
                let answer = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = reader.get_mut().write_all(answer.as_bytes());
            }
        });
        Fake { base, puts }
    }
    fn set_server(dir: &Path, address: &str) {
        cover_server::save(
            dir,
            Some(&CoverServer {
                address: address.into(),
                key: "k".into(),
            }),
        )
        .unwrap();
    }
    fn source(seed: &str) -> Arc<CoverSource> {
        Arc::new(CoverSource {
            seed: seed.into(),
            fallback: format!("{seed}.png").into(),
            ..Default::default()
        })
    }
    /// Polls until an address becomes known (true) or 5 s pass.
    fn settle(own: &mut OwnCovers) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if own.poll() {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }
    fn wait_for(own: &mut OwnCovers, status: OwnCoverStatus) {
        let end = Instant::now() + Duration::from_secs(5);
        while own.status() != status {
            own.poll();
            assert!(Instant::now() < end, "still {:?}", own.status());
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn upload_once_then_known() {
        let f = fake(201);
        let dir = tempfile::tempdir().unwrap();
        let address = format!("{}/p", f.base);
        set_server(dir.path(), &address);
        let mut own = OwnCovers::new(dir.path().into(), Context::default());
        assert!(own.configured());
        assert_eq!(own.status(), OwnCoverStatus::Ready);
        let s = source("a");
        let jpeg = b"\xFF\xD8\xFFone".to_vec();
        assert_eq!(own.address(&s), None);
        own.want(s.clone(), jpeg.clone());
        assert!(settle(&mut own));
        let name = cover_server::picture_name(&jpeg);
        assert_eq!(own.address(&s), Some(format!("{address}/{name}")));
        assert_eq!(own.status(), OwnCoverStatus::Ready);
        own.want(s.clone(), jpeg.clone());
        assert!(own.poll(), "a picture already sent is known at once");
        assert_eq!(f.puts.load(Ordering::SeqCst), 1);
        assert!(Uploaded::load(dir.path()).contains(&address, &name));
        let mut again = OwnCovers::new(dir.path().into(), Context::default());
        again.want(s.clone(), jpeg);
        assert!(again.poll(), "remembered after a restart");
        assert_eq!(again.address(&s), Some(format!("{address}/{name}")));
        assert_eq!(f.puts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn refused_server_is_not_hammered() {
        let f = fake(401);
        let dir = tempfile::tempdir().unwrap();
        set_server(dir.path(), &f.base);
        let mut own = OwnCovers::new(dir.path().into(), Context::default());
        own.want(source("a"), b"\xFF\xD8\xFF0".to_vec());
        wait_for(&mut own, OwnCoverStatus::Refused);
        for i in 1..10 {
            own.want(source(&i.to_string()), format!("\u{FF}{i}").into_bytes());
        }
        thread::sleep(Duration::from_millis(300));
        own.poll();
        assert_eq!(f.puts.load(Ordering::SeqCst), 1);
        assert_eq!(own.status(), OwnCoverStatus::Refused);
        assert_eq!(own.address(&source("a")), None);
    }

    #[test]
    fn failed_upload_retries_after_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        set_server(dir.path(), "http://127.0.0.1:9");
        let mut own = OwnCovers::new(dir.path().into(), Context::default());
        let (s, jpeg) = (source("a"), b"\xFF\xD8\xFFx".to_vec());
        own.want(s.clone(), jpeg.clone());
        wait_for(&mut own, OwnCoverStatus::Offline);
        own.want(s.clone(), jpeg.clone());
        assert_eq!(
            own.status(),
            OwnCoverStatus::Offline,
            "not again straight away"
        );
        own.retry_after = Duration::from_millis(300);
        thread::sleep(Duration::from_millis(350));
        own.want(s, jpeg);
        assert_eq!(
            own.status(),
            OwnCoverStatus::Uploading,
            "tried again after the wait"
        );
        wait_for(&mut own, OwnCoverStatus::Offline);
    }

    #[test]
    fn new_picture_gets_its_own_name() {
        let f = fake(201);
        let dir = tempfile::tempdir().unwrap();
        set_server(dir.path(), &f.base);
        let mut own = OwnCovers::new(dir.path().into(), Context::default());
        let s = source("a");
        own.want(s.clone(), b"\xFF\xD8\xFFold".to_vec());
        assert!(settle(&mut own));
        let first = own.address(&s).unwrap();
        own.want(s.clone(), b"\xFF\xD8\xFFnew".to_vec());
        assert_eq!(
            own.address(&s),
            None,
            "the old picture's address isn't used for the new one"
        );
        assert!(settle(&mut own));
        let second = own.address(&s).unwrap();
        assert_ne!(first, second);
        assert_eq!(f.puts.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_cover_wanted_during_an_upload_goes_up_after_it() {
        let f = fake_slow(201, Duration::from_millis(300));
        let dir = tempfile::tempdir().unwrap();
        set_server(dir.path(), &f.base);
        let mut own = OwnCovers::new(dir.path().into(), Context::default());
        let (a, b) = (source("a"), source("b"));
        own.want(a.clone(), b"\xFF\xD8\xFFa".to_vec());
        own.want(b.clone(), b"\xFF\xD8\xFFb".to_vec());
        let end = Instant::now() + Duration::from_secs(5);
        while own.address(&b).is_none() {
            own.poll();
            assert!(Instant::now() < end, "b never went up: {:?}", own.status());
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(f.puts.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_current_cover_is_retried_when_the_server_is_back() {
        let dir = tempfile::tempdir().unwrap();
        set_server(dir.path(), "http://127.0.0.1:9");
        let mut own = OwnCovers::new(dir.path().into(), Context::default());
        let s = source("a");
        own.want(s.clone(), b"\xFF\xD8\xFFx".to_vec());
        wait_for(&mut own, OwnCoverStatus::Offline);
        // the person fixes the address; the same song keeps playing, nothing new is wanted
        let f = fake(201);
        set_server(dir.path(), &f.base);
        COVER_SERVER_REVISION.fetch_add(1, Ordering::Relaxed);
        assert!(own.follow_settings(), "a new server is a change");
        assert!(!own.follow_settings(), "nothing new the second time");
        let end = Instant::now() + Duration::from_secs(5);
        while own.address(&s).is_none() {
            own.poll();
            assert!(Instant::now() < end, "the playing cover never reached the new server");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(own.address(&s).unwrap().starts_with(&f.base));
        assert_eq!(f.puts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_withdrawn_cover_is_not_retried() {
        let f = fake(503);
        let dir = tempfile::tempdir().unwrap();
        set_server(dir.path(), &f.base);
        let mut own = OwnCovers::new(dir.path().into(), Context::default());
        own.retry_after = Duration::from_millis(50);
        own.want(source("a"), b"\xFF\xD8\xFFa".to_vec());
        wait_for(&mut own, OwnCoverStatus::Offline);
        assert_eq!(f.puts.load(Ordering::SeqCst), 1);
        // sharing is turned off while the picture waits for its retry
        own.withdraw();
        let end = Instant::now() + Duration::from_millis(400);
        while Instant::now() < end {
            own.poll();
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(f.puts.load(Ordering::SeqCst), 1, "sent after sharing stopped");
    }

    #[test]
    fn without_a_server_nothing_is_sent() {
        let dir = tempfile::tempdir().unwrap();
        let mut own = OwnCovers::new(dir.path().into(), Context::default());
        assert!(!own.configured());
        own.want(source("a"), b"\xFF\xD8\xFF".to_vec());
        assert!(!own.poll());
        assert_eq!(own.status(), OwnCoverStatus::Off);
        assert_eq!(own.address(&source("a")), None);
    }

    #[test]
    fn reload_follows_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let mut own = OwnCovers::new(dir.path().into(), Context::default());
        assert!(!own.configured());
        set_server(dir.path(), "https://x.test/p");
        own.reload();
        assert!(own.configured());
        assert_eq!(own.status(), OwnCoverStatus::Ready);
        cover_server::save(dir.path(), None).unwrap();
        own.reload();
        assert!(!own.configured());
        assert_eq!(own.status(), OwnCoverStatus::Off);
    }
}
