//! Each case prepares a view, waits for its dependencies, then checks the rendered frame.
use crate::{
    route::Route,
    screens::library_smoke as lib,
    ui::{covers::Size, menus::smoke as lists},
    view::{Overlay, View},
};
use crossbeam_channel::{Receiver, bounded};
use egui::Context;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::FILETIME,
    System::Threading::{GetCurrentProcess, GetProcessTimes},
};
pub struct Case {
    pub name: &'static str,
    pub prepare: fn(&mut View<'_>),
    pub ready: fn(&mut View<'_>) -> bool,
}
static OUT: OnceLock<PathBuf> = OnceLock::new();
/// The self-test's `--out` folder, for a case that writes files of its own.
pub fn out() -> Option<&'static Path> {
    OUT.get().map(PathBuf::as_path)
}
static FAILED: Mutex<Option<String>> = Mutex::new(None);
/// Fails the case being waited for with `why`: for a case whose own work went wrong, which waiting can't mend.
pub fn fail(why: String) {
    *FAILED.lock().unwrap_or_else(PoisonError::into_inner) = Some(why);
}
pub(crate) fn take_failure() -> Option<String> {
    FAILED.lock().unwrap_or_else(PoisonError::into_inner).take()
}
fn library(v: &mut View<'_>) {
    v.go(Route::Home);
    v.go(Route::Songs);
    v.views.history.back();
    v.views.history.forward();
    v.route_changed();
}
fn library_ready(v: &mut View<'_>) -> bool {
    if !v.scan.running()
        && v.scan.completed > 0
        && v.s.models.songs.is_empty()
        && v.views.history.current != Route::Home
    {
        v.go(Route::Home);
        return false;
    }
    (v.views.history.current == Route::Songs
        || (v.views.history.current == Route::Home && v.s.models.songs.is_empty()))
        && !v.scan.running()
        && v.scan.completed > 0
        && v.s.models.songs.iter().take(14).all(|id| {
            v.covers
                .get_row(&v.s.models.by_id[id].cover, 38., v.mono.then_some(v.tint))
                .is_some()
        })
}
fn bookmarks(v: &mut View<'_>, saved: bool) {
    lists::reset(v);
    v.views.queue = false;
    lists::playlist(v);
    if let Route::Playlist(key) = &v.views.history.current {
        v.platform.suggestions.demo_bookmarks(key, v.s, saved);
    }
}
fn record(v: &mut View<'_>) {
    v.platform.suggestions.saved_demo = None;
    lists::reset(v);
    let ids = v.s.models.songs.clone();
    v.s.play_ids(
        v.player,
        &ids,
        0,
        serde_json::json!({"kind":"songs","key":"","name":"All songs"}),
    );
    v.views.overlay = Some(Overlay::Record);
}
fn record_ready(v: &mut View<'_>) -> bool {
    v.st.playing
        && v.st.position > 0.15
        && v.s.current().is_some_and(|s| {
            v.covers
                .get(&s.cover, Size::Large, v.mono.then_some(v.tint))
                .is_some()
        })
}
/// The screens measured after Now Playing when `STRING_SMOKE_MEASURE_SCREENS` is set, while a song plays: each is
/// redrawn on every frame then, so this shows what a frame costs there.
const SCREENS: &[(&str, fn(&mut View<'_>))] = &[
    ("songs", |v| v.go(Route::Songs)),
    ("liked", |v| v.go(Route::Liked)),
    ("albums", |v| v.go(Route::Albums)),
    ("home", |v| v.go(Route::Home)),
    ("stats", |v| {
        v.s.set_field("statsKind", "all".into());
        v.s.set_field("statsTable", false.into());
        v.go(Route::Stats);
    }),
    ("queue-recent", |v| {
        v.go(Route::Songs);
        crate::ui::queue_drawer::set_tab(true);
        v.views.queue = true;
    }),
];
fn measured_screens() -> usize {
    if std::env::var_os("STRING_SMOKE_MEASURE_SCREENS").is_some() {
        SCREENS.len()
    } else {
        0
    }
}
pub const CASES: &[Case] = &[
    Case {
        name: "01-songs",
        prepare: library,
        ready: library_ready,
    },
    crate::integration::smoke::HOST,
    crate::platform::live_checks::TRANSPORT,
    crate::integration::helpers::smoke::SIDEBAR,
    lib::HOME,
    lib::ALBUMS,
    lib::SHELVES,
    lib::SHELF,
    lib::ARTISTS,
    lib::ALBUM,
    lib::ARTIST,
    lib::LIKED,
    lib::SEARCH,
    lib::SEARCH_GROUPS,
    lib::HOME_PLAYING,
    crate::ui::credit::smoke::SHOWN,
    crate::ui::credit::smoke::CLOSED,
    Case {
        name: "40-edit-info",
        prepare: crate::ui::edit_info::smoke::prepare,
        ready: crate::ui::edit_info::smoke::ready,
    },
    Case {
        name: "41-settings",
        prepare: crate::screens::settings::smoke::open,
        ready: crate::screens::settings::smoke::ready,
    },
    Case {
        name: "profile-offline",
        prepare: |v| v.go(Route::Profile),
        ready: |v| {
            v.views.history.current == Route::Profile
                && v.views.account.worker.is_none()
                && v.views.account.me.is_null()
                && crate::screens::profile::smoke::settled(v)
        },
    },
    Case {
        name: "42-settings-updates",
        prepare: crate::screens::settings::smoke::updates,
        ready: crate::screens::settings::smoke::updates_ready,
    },
    Case {
        name: "42b-settings-cover-server",
        prepare: crate::screens::settings::smoke::cover_server,
        ready: crate::screens::settings::smoke::cover_server_ready,
    },
    Case {
        name: "42c-home-genres",
        prepare: crate::ui::genre_row::smoke::seed,
        ready: crate::ui::genre_row::smoke::drawn,
    },
    Case {
        name: "42d-home-genre-play",
        prepare: crate::ui::genre_row::smoke::click,
        ready: crate::ui::genre_row::smoke::playing,
    },
    Case {
        name: "52-recap-opening",
        prepare: crate::screens::recap::smoke::seed,
        ready: crate::screens::recap::smoke::opening,
    },
    Case {
        name: "52a-recap-hours",
        prepare: crate::screens::recap::smoke::stay,
        ready: crate::screens::recap::smoke::hours,
    },
    Case {
        name: "52b-recap-switch",
        prepare: crate::screens::recap::smoke::forward,
        ready: crate::screens::recap::smoke::switching,
    },
    Case {
        name: "53-recap-artist",
        prepare: crate::screens::recap::smoke::stay,
        ready: crate::screens::recap::smoke::artist,
    },
    Case {
        name: "54-recap-five",
        prepare: crate::screens::recap::smoke::forward,
        ready: crate::screens::recap::smoke::five,
    },
    Case {
        name: "55-recap-when",
        prepare: crate::screens::recap::smoke::forward,
        ready: crate::screens::recap::smoke::when,
    },
    Case {
        name: "56-recap-find",
        prepare: crate::screens::recap::smoke::forward,
        ready: crate::screens::recap::smoke::after_when,
    },
    Case {
        name: "57-recap-summary",
        prepare: crate::screens::recap::smoke::leave_to_summary,
        ready: crate::screens::recap::smoke::summary,
    },
    Case {
        name: "57b-recap-save",
        prepare: crate::screens::recap::smoke::save,
        ready: crate::screens::recap::smoke::saved,
    },
    Case {
        name: "58-recap-closed",
        prepare: crate::screens::recap::smoke::leave,
        ready: crate::screens::recap::smoke::closed,
    },
    Case {
        name: "59-home-recap-card",
        prepare: crate::screens::recap::smoke::home_card,
        ready: crate::screens::recap::smoke::home_card_shown,
    },
    Case {
        name: "59b-home-recap-card-gone",
        prepare: crate::screens::recap::smoke::home_card_dismiss,
        ready: crate::screens::recap::smoke::home_card_gone,
    },
    Case {
        name: "43-duplicates",
        prepare: crate::screens::dupes::smoke::open,
        ready: crate::screens::dupes::smoke::settled,
    },
    Case {
        name: "44-duplicates-ask",
        prepare: crate::screens::dupes::smoke::ask,
        ready: crate::screens::dupes::smoke::asking,
    },
    Case {
        name: "45-duplicates-hidden",
        prepare: crate::screens::dupes::smoke::hide,
        ready: crate::screens::dupes::smoke::settled,
    },
    Case {
        name: "46-duplicates-back",
        prepare: crate::screens::dupes::smoke::back,
        ready: crate::screens::dupes::smoke::settled,
    },
    Case {
        name: "47-look",
        prepare: crate::screens::settings::smoke::look,
        ready: crate::screens::settings::smoke::look_ready,
    },
    Case {
        name: "60-themes",
        prepare: crate::screens::settings::smoke::look,
        ready: crate::screens::settings::smoke::look_ready,
    },
    Case {
        name: "61-forest-settings",
        prepare: themes::settings,
        ready: themes::settings_ready,
    },
    Case {
        name: "62-forest-home",
        prepare: themes::home,
        ready: themes::home_ready,
    },
    Case {
        name: "63-forest-songs",
        prepare: themes::songs,
        ready: themes::songs_ready,
    },
    Case {
        name: "64-forest-album",
        prepare: themes::album,
        ready: themes::album_ready,
    },
    Case {
        name: "65-forest-queue",
        prepare: themes::queue,
        ready: themes::queue_ready,
    },
    Case {
        name: "66-forest-now-playing",
        prepare: themes::now_playing,
        ready: themes::now_playing_ready,
    },
    Case {
        name: "67-theme-again",
        prepare: themes::again,
        ready: themes::again_ready,
    },
    Case {
        name: "queue-drawer",
        prepare: lists::queue,
        ready: lists::queue_ready,
    },
    Case {
        name: "queue-recent",
        prepare: lists::recent,
        ready: lists::recent_ready,
    },
    Case {
        name: "menu-track",
        prepare: lists::menu,
        ready: lists::menu_ready,
    },
    Case {
        name: "playlist-page",
        prepare: lists::playlist,
        ready: lists::playlist_ready,
    },
    Case {
        name: "playlist-drop",
        prepare: lists::dropping,
        ready: lists::playlist_ready,
    },
    Case {
        name: "menu-playlist",
        prepare: lists::list_menu,
        ready: lists::menu_ready,
    },
    Case {
        name: "dialog-delete-playlist",
        prepare: lists::dialog,
        ready: lists::dialog_ready,
    },
    Case {
        name: "dialog-new-playlist",
        prepare: lists::naming,
        ready: lists::dialog_ready,
    },
    Case {
        name: "playlist-filter-menu",
        prepare: lists::filtered,
        ready: lists::menu_ready,
    },
    Case {
        name: "menu-add-to-playlist",
        prepare: lists::picker,
        ready: lists::menu_ready,
    },
    Case {
        name: "playlist-categories",
        prepare: lists::categories,
        ready: lists::ready,
    },
    Case {
        name: "menu-playlist-category",
        prepare: lists::category_menu,
        ready: lists::menu_ready,
    },
    Case {
        name: "playlist-picture",
        prepare: lists::picture,
        ready: lists::picture_ready,
    },
    Case {
        name: "dropzone",
        prepare: lists::dropzone,
        ready: lists::ready,
    },
    crate::screens::stats::smoke::SPOTIFY,
    crate::screens::stats::smoke::EXPANDED,
    Case {
        name: "discover-save",
        prepare: |v| bookmarks(v, false),
        ready: lists::playlist_ready,
    },
    Case {
        name: "saved-for-later",
        prepare: |v| bookmarks(v, true),
        ready: lists::playlist_ready,
    },
    Case {
        name: "isolator-room",
        prepare: |v| {
            record(v);
            v.views.toast = Default::default();
            v.go(Route::Isolator);
        },
        ready: |v| {
            v.st.playing
                && v.st.position > 0.35
                && v.s.bar_song(v.st).is_some()
                && !v.views.isolator.busy()
        },
    },
    Case {
        name: "isolator-splitting",
        prepare: |v| v.views.isolator.smoke_progress(v.force_mute),
        ready: |v| v.views.isolator.busy(),
    },
    Case {
        name: "isolator-compact",
        prepare: |v| {
            v.views.isolator.smoke_mix(v.force_mute);
        },
        ready: |v| v.views.isolator.badge() == "ON",
    },
    Case {
        name: "02-now-playing",
        prepare: |v| {
            v.player.set_stems(None);
            v.views.isolator = Default::default();
            record(v);
        },
        ready: record_ready,
    },
];
fn cpu() -> Result<u64, String> {
    let [mut c, mut e, mut k, mut u] = [FILETIME::default(); 4];
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) }
        .map_err(|e| e.to_string())?;
    let ticks = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    Ok(ticks(k) + ticks(u))
}
enum Step {
    Resume(f64),
    Prepare,
    Ready,
    Readback(Receiver<Result<(), String>>),
    LibraryInput,
    /// Before measuring screen `n` (0: Now Playing, then `SCREENS`).
    Warm(usize),
    Measure(Instant, u64, u64, usize),
    Advance(String),
    Pause,
}
pub struct Smoke {
    cases: Vec<&'static Case>,
    out: PathBuf,
    index: usize,
    step: Step,
    since: Instant,
    frames: u64,
    probe: crate::screens::library_input::Probe,
    checks: Vec<String>,
    perf: Value,
    ended: bool,
    skipped: Vec<String>,
}
impl Smoke {
    pub fn new(out: PathBuf) -> Self {
        let _ = OUT.set(out.clone());
        let mut cases: Vec<_> = CASES.iter().collect();
        if std::env::var_os("STRING_SMOKE_LRCLIB_PORT").is_some()
            && std::env::var_os("STRING_SMOKE_OLLAMA_PORT").is_some()
        {
            cases.splice(
                1..1,
                crate::screens::lyrics::smoke::CASES
                    .iter()
                    .chain(crate::screens::stats::smoke::CASES),
            );
        }
        if std::env::var_os("STRING_SMOKE_PROFILE_PREVIEW").is_some() {
            cases.extend(crate::screens::profile::smoke::CASES.iter());
        }
        Self {
            cases,
            out,
            index: 0,
            step: Step::Prepare,
            since: Instant::now(),
            frames: 0,
            probe: Default::default(),
            checks: vec![],
            perf: Value::Null,
            ended: false,
            skipped: vec![],
        }
    }
    pub fn expect_resume(&mut self, pos: f64) {
        self.step(Step::Resume(pos));
    }
    fn step(&mut self, step: Step) {
        self.step = step;
        self.since = Instant::now();
    }
    pub fn tick(&mut self, ctx: &Context, v: &mut View<'_>) -> Result<bool, String> {
        if self.ended {
            return Ok(true);
        }
        if self.frames == 0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1384., 841.)));
        }
        self.frames += 1;
        if self.since.elapsed() > Duration::from_secs(14) {
            if matches!(self.step, Step::LibraryInput) {
                return Err(format!(
                    "Timed out in library interaction step {}",
                    self.probe.step()
                ));
            }
            return Err(format!(
                "Timed out waiting for smoke case {}. Playback requires a decodable song in the test profile.",
                self.index + 1
            ));
        }
        match &self.step {
            Step::Resume(pos) => {
                if v.st.playing {
                    return Err("Restored playback started without input".into());
                }
                if v.st.key.is_some() && (v.st.position - pos).abs() < 0.10 {
                    self.checks
                        .push("restored saved track paused at its position".into());
                    self.step(Step::Prepare);
                }
            }
            Step::Prepare => {
                if lib::skip(self.cases[self.index].name, v) {
                    self.skipped.push(format!(
                        "{} requires a tagged album.",
                        self.cases[self.index].name
                    ));
                    self.index += 1;
                    return Ok(false);
                }
                match self.cases[self.index].name {
                    "isolator-splitting" => ctx.send_viewport_cmd(
                        egui::ViewportCommand::InnerSize(egui::vec2(820., 520.)),
                    ),
                    "02-now-playing" => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                        egui::vec2(1384., 841.),
                    )),
                    _ => {}
                }
                (self.cases[self.index].prepare)(v);
                self.step(Step::Ready);
            }
            Step::Ready => {
                let c = self.cases[self.index];
                let ready = (c.ready)(v);
                if let Some(why) = take_failure() {
                    return Err(format!("Smoke case {} failed: {why}", c.name));
                }
                if ready && self.since.elapsed() > Duration::from_millis(150) {
                    let name = if v.s.models.songs.is_empty() {
                        "02-welcome"
                    } else {
                        c.name
                    };
                    let path = self.out.join(format!("{name}.png"));
                    let (tx, rx) = bounded(1);
                    let ctx2 = ctx.clone();
                    ctx.request_screenshot(move |im| {
                        let result = image::save_buffer(
                            &path,
                            bytemuck::cast_slice(&im.pixels),
                            im.width() as u32,
                            im.height() as u32,
                            image::ColorType::Rgba8,
                        )
                        .map_err(|e| e.to_string());
                        let _ = tx.send(result);
                        ctx2.request_repaint();
                    });
                    self.step(Step::Readback(rx));
                }
            }
            Step::Readback(rx) => {
                if let Ok(result) = rx.try_recv() {
                    result?;
                    self.checks.push(
                        if v.s.models.songs.is_empty() {
                            "02-welcome"
                        } else {
                            self.cases[self.index].name
                        }
                        .into(),
                    );
                    self.index += 1;
                    if v.s.models.songs.is_empty() {
                        self.skipped
                            .push("Playback and performance require a library song.".into());
                        self.ended = true;
                        return Ok(true);
                    }
                    if self.cases[self.index - 1].name == lib::HOME_PLAYING.name {
                        self.step(Step::LibraryInput);
                    } else if self.index == self.cases.len() {
                        self.step(Step::Warm(0));
                    } else {
                        self.step(Step::Prepare);
                    }
                }
            }
            Step::LibraryInput => {
                if self.probe.tick(ctx, v)? {
                    self.checks.push(
                        "persistent filter input, song sort, album sort and search Enter".into(),
                    );
                    if !v.s.models.catalog.albums.is_empty() {
                        self.checks.push("hover card play, pause and resume".into());
                    }
                    self.step(Step::Prepare);
                }
            }
            Step::Warm(screen) => {
                if self.since.elapsed() > Duration::from_millis(600) {
                    let screen = *screen;
                    self.step(Step::Measure(Instant::now(), cpu()?, self.frames, screen));
                }
            }
            Step::Measure(start, ticks, frames, screen) => {
                let secs = start.elapsed().as_secs_f64();
                if secs >= 2. {
                    if !v.st.playing {
                        return Err("Playback stopped during measurement".into());
                    }
                    let screen = *screen;
                    let measured = json!({"wall_seconds":secs,"ui_frames":self.frames-*frames,"ui_frames_per_second":(self.frames-*frames)as f64/secs,"cpu_percent_one_core":(cpu()?-*ticks)as f64*0.00001/secs});
                    if screen == 0 {
                        self.perf = measured;
                        self.perf["muted"] = v.force_mute.into();
                        self.perf["off_screen"] = true.into();
                    } else {
                        self.perf["screens"][SCREENS[screen - 1].0] = measured;
                    }
                    if screen < measured_screens() {
                        (SCREENS[screen].1)(v);
                        self.step(Step::Warm(screen + 1));
                    } else if let (Some(next), Some(dur)) =
                        (v.s.state.queue.upcoming().first(), v.st.duration)
                    {
                        let id = next.id.to_string();
                        v.platform
                            .smoke_seek(Duration::from_secs_f64((dur - 0.85).max(0.)));
                        self.step(Step::Advance(id));
                    } else {
                        v.platform.smoke_play_pause();
                        self.step(Step::Pause);
                    }
                }
            }
            Step::Advance(expected) => {
                if v.st.playing
                    && v.st.position > 0.1
                    && v.s.state.queue.current() == Some(expected.as_str())
                    && v.s.state.queue.history().first() == Some(expected)
                {
                    self.checks
                        .push("native seek, automatic queue advance and confirmed history".into());
                    v.platform.smoke_play_pause();
                    self.step(Step::Pause);
                }
            }
            Step::Pause => {
                if !v.st.playing && v.st.position > 0. {
                    self.checks
                        .push("taskbar command paused with saved position".into());
                    self.ended = true;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
    pub fn report(&self, error: Option<&str>) -> std::io::Result<()> {
        fs::write(
            self.out.join("results.json"),
            serde_json::to_vec_pretty(
                &json!({"passed":error.is_none(),"error":error,"checks":self.checks,"skipped":self.skipped,"performance":self.perf}),
            )?,
        )
    }
}

/// Forest across the app (Settings, Home, Songs, an album, the queue, Now Playing), then the theme the profile had,
/// with Forest's pictures let go when that theme has none.
mod themes {
    use super::{lib, lists, record, record_ready};
    use crate::{
        screens::settings,
        theme::{look, themes},
        view::View,
    };
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };

    /// The theme the profile had before the first Forest case.
    static BEFORE: Mutex<Option<String>> = Mutex::new(None);
    /// When the case's view was prepared, so pages have risen and pictures faded in before the screenshot.
    static AT: Mutex<Option<Instant>> = Mutex::new(None);

    fn forest(v: &mut View<'_>) {
        BEFORE
            .lock()
            .unwrap()
            .get_or_insert_with(|| v.s.setting("theme").as_str().unwrap_or("string").to_owned());
        settings::pick_theme(v, "forest");
        *AT.lock().unwrap() = Some(Instant::now());
    }
    /// Forest is drawn: its colours, and its logo and photo on screen unless the person's look draws those.
    fn forest_on(v: &mut View<'_>) -> bool {
        let look_on = v.s.setting("look").as_bool().unwrap_or(true);
        themes::current().id == "forest"
            && look::theme_pictures() == 2
            && look::settled(look_on)
            && AT
                .lock()
                .unwrap()
                .is_some_and(|t| t.elapsed() > Duration::from_millis(900))
    }

    pub fn settings(v: &mut View<'_>) {
        forest(v);
        settings::smoke::look(v);
    }
    pub fn settings_ready(v: &mut View<'_>) -> bool {
        forest_on(v) && settings::smoke::look_ready(v)
    }
    pub fn home(v: &mut View<'_>) {
        forest(v);
        (lib::HOME.prepare)(v);
    }
    pub fn home_ready(v: &mut View<'_>) -> bool {
        forest_on(v) && (lib::HOME.ready)(v)
    }
    pub fn songs(v: &mut View<'_>) {
        forest(v);
        super::library(v);
    }
    pub fn songs_ready(v: &mut View<'_>) -> bool {
        forest_on(v) && super::library_ready(v)
    }
    pub fn album(v: &mut View<'_>) {
        forest(v);
        (lib::ALBUM.prepare)(v);
    }
    pub fn album_ready(v: &mut View<'_>) -> bool {
        forest_on(v) && (lib::ALBUM.ready)(v)
    }
    pub fn queue(v: &mut View<'_>) {
        forest(v);
        lists::queue(v);
    }
    pub fn queue_ready(v: &mut View<'_>) -> bool {
        forest_on(v) && lists::queue_ready(v)
    }
    pub fn now_playing(v: &mut View<'_>) {
        forest(v);
        lists::reset(v);
        record(v);
    }
    pub fn now_playing_ready(v: &mut View<'_>) -> bool {
        forest_on(v) && record_ready(v)
    }
    /// Back to the profile's theme, on Songs with a song's menu open.
    pub fn again(v: &mut View<'_>) {
        let before = BEFORE
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| "string".into());
        settings::pick_theme(v, &before);
        v.views.overlay = None;
        lists::menu(v);
        *AT.lock().unwrap() = Some(Instant::now());
    }
    pub fn again_ready(v: &mut View<'_>) -> bool {
        let before = BEFORE
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| "string".into());
        let theme = themes::by_id(Some(&before));
        let pictures = if theme.look.is_some() { 2 } else { 0 };
        themes::current().id == theme.id
            && look::theme_pictures() == pictures
            && AT
                .lock()
                .unwrap()
                .is_some_and(|t| t.elapsed() > Duration::from_millis(900))
            && lists::menu_ready(v)
    }
}
