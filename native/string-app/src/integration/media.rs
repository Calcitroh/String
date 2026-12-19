use crate::integration::own_covers::OwnCovers;
use crate::services::{Discord as DiscordInfo, DiscordStatus};
use crate::{
    model::{CoverSource, Song},
    playback::Session,
    screens::library::has_image,
    ui::covers::source_image,
};
use egui::Context;
use std::sync::Mutex;
use std::{
    io::{self, Cursor},
    path::Path,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use string_audio::Status;
use string_platform::presence::{Event, Sent};
use string_platform::{
    errors_log::ErrorLog,
    media,
    presence::{Display, NowPlaying, Options, Presence},
    taskbar::ThumbButtons,
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};

type Artwork = Arc<CoverSource>;
struct Covers {
    tx: mpsc::Sender<Artwork>,
    rx: mpsc::Receiver<(Artwork, Vec<u8>)>,
}
impl Covers {
    fn new(ctx: &Context) -> Self {
        let (tx, jobs) = mpsc::channel::<Artwork>();
        let (done, rx) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
            while let Ok(first) = jobs.recv() {
                let source = jobs.try_iter().last().unwrap_or(first);
                let bytes = source_image(&source, 420).thumbnail(420, 420).into_rgb8();
                let mut jpeg = Cursor::new(Vec::new());
                if bytes.write_to(&mut jpeg, image::ImageFormat::Jpeg).is_ok() {
                    if done.send((source, jpeg.into_inner())).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            }
            if initialized {
                unsafe { RoUninitialize() };
            }
        });
        Self { tx, rx }
    }
}

#[derive(Default)]
struct Discord {
    id: Option<String>,
    presence: Option<Presence>,
    status: Arc<Mutex<DiscordInfo>>,
    covers: bool,
    display: Display,
}
impl Discord {
    fn configure(&mut self, s: &Session, root: &Path, ctx: &Context) -> bool {
        let id = s
            .setting("discord")
            .as_bool()
            .unwrap_or(false)
            .then(|| s.setting("discordId").as_str().unwrap_or("").trim());
        let covers = s.setting("dcCovers").as_bool().unwrap_or(false);
        let display = Display::from_setting(s.setting("dcShow").as_str().unwrap_or("song"));
        let changed = self.id.as_deref() != id;
        if changed {
            self.presence.take();
            self.id = id.map(str::to_owned);
            *self.status.lock().unwrap() = DiscordInfo::default();
            if let Some(id) = id {
                let info = self.status.clone();
                info.lock().unwrap().status = DiscordStatus::Starting;
                let ctx = ctx.clone();
                match Presence::start(Options::new(id, root), move |event| {
                    let mut d = info.lock().unwrap();
                    match event {
                        Event::Waiting => {
                            d.status = DiscordStatus::Waiting;
                            d.showing.clear();
                        }
                        Event::Connected(user) => {
                            d.status = DiscordStatus::Connected;
                            d.user = user;
                            d.error.clear();
                        }
                        Event::Sent(Sent::Playing(title)) => d.showing = title,
                        Event::Sent(Sent::Clear) => d.showing.clear(),
                        Event::Warning(msg) => d.error = msg,
                        Event::Refused(msg) => {
                            d.status = DiscordStatus::Refused;
                            d.error = msg;
                            d.showing.clear();
                        }
                    }
                    ctx.request_repaint();
                }) {
                    Ok(p) => {
                        if !p.is_running() {
                            self.status.lock().unwrap().status = DiscordStatus::Stopped;
                        }
                        self.presence = Some(p);
                    }
                    Err(_) => {
                        self.status.lock().unwrap().status = if id.is_empty() {
                            DiscordStatus::NoId
                        } else {
                            DiscordStatus::BadId
                        }
                    }
                }
            }
        }
        let republish = changed || self.display != display || self.covers != covers;
        self.display = display;
        self.covers = covers;
        republish
    }
    fn publish(
        &self,
        song: Option<&Song>,
        playing: bool,
        pos: Duration,
        length: Duration,
        own: &OwnCovers,
    ) {
        if let Some(p) = &self.presence {
            p.set(song.filter(|_| playing).map(|s| {
                let mut now = NowPlaying::playing(&s.title, &s.artist, &s.album, pos, length);
                if length.is_zero() {
                    now.ends_at = 0;
                }
                (now.cover, now.covers) = discord_cover(
                    own.configured(),
                    has_image(&s.cover),
                    own.address(&s.cover),
                    self.covers,
                );
                now.display = self.display;
                now
            }));
        }
    }
}

/// The playing song's own picture goes to the cover server only while it is shared on Discord and playing.
fn uploads_cover(sharing: bool, playing: bool, has_picture: bool) -> bool {
    sharing && playing && has_picture
}

/// Discord's picture for a song: with the person's own cover server set and a picture to send, that picture's address
/// once it's there (and Apple's search never asked); otherwise the Apple switch decides, as before.
fn discord_cover(
    own_server: bool,
    has_picture: bool,
    own_address: Option<String>,
    apple: bool,
) -> (String, bool) {
    if own_server && has_picture {
        (own_address.unwrap_or_default(), false)
    } else {
        (String::new(), apple)
    }
}

struct Clock {
    at: Instant,
    st: Status,
    seek: u64,
}
impl Clock {
    fn changed(&self, st: Status, seek: u64, at: Instant) -> bool {
        let expected = self.st.position
            + if self.st.playing {
                (at - self.at).as_secs_f64()
            } else {
                0.
            };
        self.seek != seek
            || self.st.key != st.key
            || self.st.duration != st.duration
            || self.st.playing != st.playing
            || (st.position - expected).abs() > 0.30
    }
}
fn secs(seconds: f64) -> Duration {
    Duration::try_from_secs_f64(seconds).unwrap_or_default()
}

#[derive(Default)]
pub struct Transport {
    // The model generation also changes on tag and cover edits.
    current: Option<(String, u64)>,
    clock: Option<Clock>,
    covers: Option<Covers>,
    discord: Discord,
    own: Option<OwnCovers>,
    /// The playing song's picture as a JPEG, once made.
    jpeg: Option<(Artwork, Vec<u8>)>,
    /// The picture last handed to the uploader (so it is handed over once).
    wanted: Option<Artwork>,
}

impl Transport {
    pub fn discord_status(&self) -> Arc<Mutex<DiscordInfo>> {
        self.discord.status.clone()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        s: &Session,
        st: Status,
        media: Option<&media::MediaControls>,
        taskbar: Option<&ThumbButtons>,
        root: &Path,
        log: &ErrorLog,
        ctx: &Context,
    ) {
        // The recap's previews play a song the queue doesn't hold: Windows and Discord keep showing the queue's song as
        // they last did, rather than its name with the preview's sound, time and covers, until the queue plays again.
        if s.previewing() {
            return;
        }
        let report = |r: io::Result<()>| {
            if let Err(e) = r {
                log.write("media controls", e);
            }
        };
        let song = s.current();
        let metadata_changed = self.current.as_ref().map(|(id, g)| (id.as_str(), *g))
            != song.map(|song| (song.id.as_str(), s.generation));
        let at = Instant::now();
        let moved = self
            .clock
            .as_ref()
            .is_none_or(|c| c.changed(st, s.seek_revision, at));
        let refresh = self
            .clock
            .as_ref()
            .is_none_or(|c| st.playing && at - c.at >= Duration::from_secs(5));
        let length = secs(
            st.duration
                .or_else(|| song.map(|s| s.duration))
                .unwrap_or_default(),
        );
        let pos = if self
            .clock
            .as_ref()
            .is_some_and(|c| c.seek != s.seek_revision && c.st.key == st.key)
        {
            secs(s.seek_position)
        } else {
            secs(st.position)
        };
        if let Some(tb) = taskbar
            && tb.playing() != st.playing
        {
            tb.set_playing(st.playing);
        }
        let own = self
            .own
            .get_or_insert_with(|| OwnCovers::new(root.to_path_buf(), ctx.clone()));
        let was_configured = own.configured();
        let server_changed = own.follow_settings();
        if metadata_changed || server_changed {
            self.wanted = None;
        }
        if metadata_changed {
            self.jpeg = None;
        }
        let jpegs = media.is_some() || own.configured();
        if let Some(media) = media
            && metadata_changed
        {
            match song {
                Some(song) => report(describe(media, song, None)),
                None => report(media.clear()),
            }
        }
        if let Some(song) = song
            && jpegs
            && (metadata_changed || (own.configured() && !was_configured && self.jpeg.is_none()))
        {
            let covers = self.covers.get_or_insert_with(|| Covers::new(ctx));
            let _ = covers.tx.send(song.cover.clone());
        }
        if let Some(covers) = &self.covers {
            for (source, bytes) in covers.rx.try_iter() {
                if let Some(song) = song.filter(|s| *s.cover == *source) {
                    if let Some(media) = media {
                        report(describe(media, song, Some(&bytes)));
                    }
                    self.jpeg = Some((source, bytes));
                }
            }
        }
        // the playing song's picture goes up only while it is shared on Discord, playing, and its own
        let sharing = s.setting("discord").as_bool().unwrap_or(false)
            && !s
                .setting("discordId")
                .as_str()
                .unwrap_or("")
                .trim()
                .is_empty();
        if let (Some(song), Some((source, bytes))) = (song, &self.jpeg)
            && *song.cover == **source
            && uploads_cover(sharing, st.playing, has_image(&song.cover))
        {
            if self.wanted.as_ref() != Some(source) {
                own.want(source.clone(), bytes.clone());
                self.wanted = Some(source.clone());
            }
        } else {
            // a picture waiting for a retry never goes up once sharing is off or the music stopped
            self.wanted = None;
            own.withdraw();
        }
        let own_changed = own.poll();
        {
            let mut info = self.discord.status.lock().unwrap();
            if info.own_covers != own.status() {
                info.own_covers = own.status();
                ctx.request_repaint();
            }
        }
        if let Some(media) = media
            && song.is_some()
            && (metadata_changed || moved || refresh)
        {
            report(media.set_playing(st.playing));
            report(media.set_timeline(pos, length));
        }
        let settings_changed = self.discord.configure(s, root, ctx);
        if metadata_changed || moved || settings_changed || own_changed {
            self.discord.publish(song, st.playing, pos, length, own);
        }
        if metadata_changed {
            self.current = song.map(|sng| (sng.id.as_str().to_owned(), s.generation));
        }
        if metadata_changed || moved || refresh {
            self.clock = Some(Clock {
                at,
                st,
                seek: s.seek_revision,
            });
        }
    }
}

fn describe(media: &media::MediaControls, s: &Song, cover: Option<&[u8]>) -> io::Result<()> {
    media.set_song(&media::Song {
        title: &s.title,
        artist: &s.artist,
        album: &s.album,
        cover,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uploads_only_while_sharing_a_song_with_a_picture() {
        assert!(uploads_cover(true, true, true));
        assert!(!uploads_cover(false, true, true), "Discord sharing off");
        assert!(!uploads_cover(true, false, true), "paused");
        assert!(!uploads_cover(true, true, false), "no picture of its own");
    }
    #[test]
    fn song_without_picture_uses_lookup_rules() {
        let own = Some("https://own.test/a.jpg".to_string());
        // a server set and a song with a picture: its own cover, Apple never asked (not even while it uploads)
        assert_eq!(
            discord_cover(true, true, own.clone(), true),
            ("https://own.test/a.jpg".into(), false)
        );
        assert_eq!(
            discord_cover(true, true, None, true),
            (String::new(), false)
        );
        // a server set but no picture: the Apple switch decides, as before
        assert_eq!(
            discord_cover(true, false, None, true),
            (String::new(), true)
        );
        assert_eq!(
            discord_cover(true, false, None, false),
            (String::new(), false)
        );
        // no server: exactly as before
        assert_eq!(
            discord_cover(false, true, None, true),
            (String::new(), true)
        );
        assert_eq!(
            discord_cover(false, true, own, false),
            (String::new(), false)
        );
    }
    #[test]
    fn pause_seek_repeat_and_track_change_republish_the_clock() {
        let at = Instant::now();
        let st = Status {
            key: Some(1),
            position: 2.,
            duration: Some(80.),
            playing: true,
            ..Default::default()
        };
        let clock = Clock { at, st, seek: 0 };
        assert!(!clock.changed(
            Status { position: 3., ..st },
            0,
            at + Duration::from_secs(1)
        ));
        assert!(clock.changed(st, 1, at));
        assert!(clock.changed(
            Status {
                playing: false,
                ..st
            },
            0,
            at
        ));
        assert!(clock.changed(Status { position: 0., ..st }, 0, at));
        assert!(clock.changed(Status { key: Some(2), ..st }, 0, at));
    }
}
