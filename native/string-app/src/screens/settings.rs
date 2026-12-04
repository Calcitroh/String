//! The Library page: music folders, playback, look, Discord, updates and the library's numbers.
use crate::{
    route::Route,
    services::{self, Discord, DiscordStatus, Event, Task, UpdateInfo, UpdateProgress},
    theme::*,
    ui::{
        self,
        panel::{self, Btn, Kind},
    },
    view::View,
};
use chrono::TimeZone;
use crossbeam_channel::{Receiver, unbounded};
use egui::{Align, Context, Frame, Label, Layout, Margin, RichText, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use string_core::library::{Library, saved_path};

const SONGS: &str =
    "Songs|*.mp3;*.flac;*.m4a;*.m4b;*.aac;*.ogg;*.oga;*.opus;*.wav;*.weba;*.webm|All files|*.*";
const AUDIO: &[&str] = &[
    "mp3", "flac", "m4a", "m4b", "aac", "ogg", "oga", "opus", "wav", "weba", "webm",
];
type Answer<T> = Task<Result<T, String>>;
#[derive(Default)]
pub struct Updates {
    pub info: Option<UpdateInfo>,
    pub msg: String,
    pub busy: bool,
    pub(crate) checking: Option<Answer<UpdateInfo>>,
    pub(crate) daily: crate::integration::update_check::Daily,
    install: Option<(Answer<bool>, Receiver<UpdateProgress>)>,
    started: Option<Instant>,
    ask: bool,
}
#[derive(Default)]
pub struct State {
    pub updates: Updates,
    picking: Option<(bool, Answer<Vec<PathBuf>>)>,
    models: Option<Result<Vec<String>, String>>,
    models_task: Option<Answer<Vec<String>>>,
    discord_id: Option<String>,
    id_due: Option<Instant>,
    /// Your own cover server's boxes while they're edited, and what Save last said.
    cover_address: Option<String>,
    cover_key: Option<String>,
    cover_note: Option<&'static str>,
    /// `cover-server.json` as last read: the revision it was read at, when, and what it held.
    cover_saved: Option<(u64, Instant, Option<string_extras::cover_server::CoverServer>)>,
    /// The Last.fm key box while it's edited, saved once the typing pauses.
    lfm_key: Option<String>,
    lfm_due: Option<Instant>,
    pub how_open: Option<bool>,
    /// Reveal this panel in whichever row the current window width gives it.
    reveal_panel: Option<usize>,
    smoke_language_menu: Option<bool>,
    smoke_menu_opened: Option<Instant>,
    /// Scroll the Look part of Playback to the top for this many frames (the rows settle their heights meanwhile).
    pub reveal_look: u8,
    numbers: Option<(u64, Numbers)>,
    /// Settings → Phone drew its pairing QR code (for the self-test).
    phone_qr_drawn: bool,
    /// The phone the person pressed Remove on, as (id, name), until they answer.
    phone_remove: Option<(String, String)>,
    phone_note: Option<String>,
}
#[derive(Default)]
struct Numbers {
    roots: Vec<usize>,
    artists: usize,
    formats: String,
}
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
pub fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap()
}
/// 12,345 the way the page has always written it.
pub fn num(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
pub fn plural(n: usize, word: &str) -> String {
    format!("{} {word}{}", num(n as u64), if n == 1 { "" } else { "s" })
}
fn long(seconds: f64) -> String {
    let s = seconds.round().max(0.) as u64;
    let (h, m) = (s / 3600, s % 3600 / 60);
    if h > 0 {
        format!("{h} hr {m} min")
    } else if m > 0 {
        format!("{m} min {} sec", s % 60)
    } else {
        format!("{s} sec")
    }
}
fn folder_prefix(path: &str) -> String {
    format!("{}\\", path.to_lowercase().trim_end_matches(['\\', '/']))
}
fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(str::to_owned))
        .collect()
}
/// Change one setting and tell whoever follows it.
fn set(v: &mut View<'_>, key: &str, value: Value) {
    v.s.set_setting(key, value);
    services::get().event(Event::Setting(key));
}
/// New music folders: a parent replaces its subfolders, and a folder already covered is skipped.
pub fn add_roots(v: &mut View<'_>, list: &[PathBuf]) {
    if let Some(message) = add_roots_to(v.s, v.scan, list) {
        v.views.toast.set(message);
    }
}
/// Songs added one by one.
pub fn add_songs(v: &mut View<'_>, list: &[PathBuf]) {
    if let Some(message) = add_songs_to(v.s, v.scan, list) {
        v.views.toast.set(message);
    }
}
/// The pickers' folder rules, for the pickers and for drops (applied after the add worker checked the paths):
/// returns what to tell the person.
pub(crate) fn add_roots_to(
    s: &mut crate::playback::Session,
    scan: &mut crate::scan::Scanner,
    list: &[PathBuf],
) -> Option<String> {
    if list.is_empty() {
        return None;
    }
    let mut roots = strings(s.field("roots"));
    let existing = roots.len();
    roots.extend(list.iter().map(|p| saved_path(p).into_owned()));
    // Consider parents first. A parent that is itself covered cannot cover a deeper
    // request beyond the scanner's depth limit. Keep the original order in the profile.
    let mut by_path: Vec<_> = roots
        .iter()
        .enumerate()
        .map(|(i, p)| (p.trim_end_matches(['\\', '/']).to_lowercase(), i))
        .collect();
    by_path.sort_unstable();
    let mut selected = HashMap::new();
    let mut keep = vec![false; roots.len()];
    let mut added = 0;
    for (key, i) in &by_path {
        let new = *i >= existing;
        // Only a newly selected parent replaces an existing selection.
        if !Library::scan_ancestors(key)
            .any(|p| selected.get(p).is_some_and(|&parent_new| new || parent_new))
        {
            selected.insert(key.as_str(), new);
            keep[*i] = true;
            added += usize::from(new);
        }
    }
    if added == 0 {
        return Some("Already in your library".to_owned());
    }
    let retained: Vec<_> = roots
        .into_iter()
        .zip(keep)
        .filter_map(|(root, keep)| keep.then_some(root))
        .collect();
    s.set_field("roots", retained.into());
    scan.requested = true;
    Some(if added == 1 {
        "Folder added: reading its songs".to_owned()
    } else {
        format!("{added} folders added: reading their songs")
    })
}
/// The pickers' song rules (songs only, each once, none already in the library): returns what to tell the person.
pub(crate) fn add_songs_to(
    s: &mut crate::playback::Session,
    scan: &mut crate::scan::Scanner,
    list: &[PathBuf],
) -> Option<String> {
    if list.is_empty() {
        return None;
    }
    let mut files = strings(s.field("files"));
    let before = files.len();
    let mut seen: HashSet<_> = files.iter().map(|f| f.to_lowercase()).collect();
    let roots: HashSet<_> = strings(s.field("roots"))
        .iter()
        .map(|p| p.trim_end_matches(['\\', '/']).to_lowercase())
        .collect();
    for p in list.iter().filter(|p| is_song_path(p)) {
        let p = saved_path(p).into_owned();
        let id = p.to_lowercase();
        let indexed_under_root = s.models.by_id.contains_key(&id)
            && id.rsplit_once('\\').is_some_and(|(folder, name)| {
                !name.contains('/') && Library::scan_ancestors(folder).any(|p| roots.contains(p))
            });
        if !indexed_under_root && seen.insert(id) {
            files.push(p);
        }
    }
    let fresh = files.len() - before;
    if fresh == 0 {
        return Some("Those are already in your library".to_owned());
    }
    s.set_field("files", files.into());
    scan.requested = true;
    Some(format!("{} added", plural(fresh, "song")))
}

pub(crate) fn is_song_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| AUDIO.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}
impl State {
    fn numbers(&mut self, v: &View<'_>) -> &Numbers {
        let roots = strings(v.s.field("roots"));
        if self
            .numbers
            .as_ref()
            .is_none_or(|(g, n)| *g != v.s.generation || n.roots.len() != roots.len())
        {
            let prefixes: Vec<_> = roots.iter().map(|r| folder_prefix(r)).collect();
            let mut counts = vec![0; roots.len()];
            for t in &v.s.library.tracks {
                let id = t.id();
                for (n, p) in counts.iter_mut().zip(&prefixes) {
                    *n += usize::from(id.starts_with(p));
                }
            }
            let mut formats: HashMap<&str, usize> = HashMap::new();
            for id in v.s.models.songs.iter() {
                let f = v.s.models.by_id[id].format.as_str();
                *formats
                    .entry(if f.is_empty() { "?" } else { f })
                    .or_default() += 1;
            }
            let mut formats: Vec<_> = formats.into_iter().collect();
            formats.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
            let formats = formats
                .iter()
                .map(|(k, n)| format!("{k} {n}"))
                .collect::<Vec<_>>()
                .join(" · ");
            let artists =
                v.s.models
                    .catalog
                    .artists
                    .iter()
                    .filter(|a| !a.key.is_empty())
                    .count();
            self.numbers = Some((
                v.s.generation,
                Numbers {
                    roots: counts,
                    artists,
                    formats,
                },
            ));
        }
        &self.numbers.as_ref().unwrap().1
    }
    /// Take in what the worker threads answered.
    fn poll(&mut self, ctx: &Context, v: &mut View<'_>) {
        if let Some((folders, task)) = &self.picking
            && let Some(answer) = task.poll()
        {
            let folders = *folders;
            self.picking = None;
            match answer {
                Ok(list) if folders => add_roots(v, &list),
                Ok(list) => add_songs(v, &list),
                Err(e) => v.views.toast.set(e),
            }
        }
        if let Some(answer) = self.models_task.as_ref().and_then(Task::poll) {
            self.models_task = None;
            self.models = Some(answer);
        }
        let u = &mut self.updates;
        // Until a check has answered, what is known can still change (the app may connect its updater late).
        if u.checking.is_none() && !u.busy && u.info.as_ref().is_none_or(|i| i.latest.is_empty()) {
            u.info = Some(services::get().update_info());
        }
        if let Some((task, progress)) = &u.install {
            for step in progress.try_iter() {
                u.msg = match step {
                    UpdateProgress::Receiving { got, total } => format!(
                        "Downloading {}%",
                        (got as f64 / total.max(1) as f64 * 100.).round().min(100.)
                    ),
                    UpdateProgress::Verifying => "Checking the download…".into(),
                };
            }
            if let Some(answer) = task.poll() {
                u.install = None;
                match answer {
                    Ok(true) => {
                        u.msg = "Installing: String closes and opens again in a moment".into();
                        u.started = Some(Instant::now());
                        ctx.request_repaint_after(Duration::from_secs(91));
                    }
                    Ok(false) => {
                        u.busy = false;
                        u.msg = "Downloaded and checked".into();
                    }
                    Err(e) => {
                        u.busy = false;
                        u.msg = format!("Not installed: {e}");
                        v.views.toast.set(u.msg.clone());
                    }
                }
            }
        }
        // Still here a while later: the installer gave up, so the person can try again.
        if u.busy
            && u.started
                .is_some_and(|t| t.elapsed() > Duration::from_secs(90))
        {
            u.busy = false;
            u.started = None;
            u.msg = "The update didn’t finish. If its window said String was still open, click Install again.".into();
        }
    }
}
impl Updates {
    pub fn check(&mut self, ctx: &Context) {
        if self.checking.is_none() && !self.busy {
            self.msg.clear();
            self.checking = Some(Task::run(ctx, |s| {
                s.update_check().map_err(|e| e.to_string())
            }));
        }
    }
    fn install(&mut self, ctx: &Context) {
        let Some(version) = self
            .info
            .as_ref()
            .filter(|i| i.newer)
            .map(|i| i.latest.clone())
        else {
            return;
        };
        let (tx, rx) = unbounded();
        self.busy = true;
        self.msg = "Downloading…".into();
        let wake = ctx.clone();
        self.install = Some((
            Task::run(ctx, move |s| {
                s.update_install(&version, &mut |step| {
                    let _ = tx.send(step);
                    wake.request_repaint();
                })
                .map_err(|e| e.to_string())
            }),
            rx,
        ));
    }
}
pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    let mut st = state();
    let st = &mut *st;
    st.poll(ui.ctx(), v);
    if st.updates.ask {
        let latest = st
            .updates
            .info
            .as_ref()
            .map_or(String::new(), |i| i.latest.clone());
        if let Some(yes) = panel::ask(
            ui.ctx(),
            &format!("Install String {latest}?"),
            "String downloads it, checks it, then closes and opens again, updated. Your library, playlists and settings stay as they are.",
            "Install",
            false,
            v.tint,
        ) {
            st.updates.ask = false;
            if yes {
                st.updates.install(ui.ctx());
            }
        }
    }
    let panels: [fn(&mut Ui, &mut View<'_>, &mut State); 8] =
        [folders, playback, themes, discord, phone, genres, updates, numbers];
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            super::library::heading(ui, "Library", "Folders, playback and themes");
            ui.add_space(18.);
            let w = ui.available_width() - 9.;
            let cols = (((w + 18.) / 338.) as usize).clamp(1, panels.len());
            let cw = ((w - 18. * (cols - 1) as f32) / cols as f32).floor();
            for (i, row) in panels.chunks(cols).enumerate() {
                let id = ui.scope_id().with(("row height", cols, i));
                let even: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.);
                let mut tallest = 0.0_f32;
                let whole = ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.;
                    for draw in row {
                        ui.allocate_ui_with_layout(
                            vec2(cw, 0.),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(cw);
                                let (_, natural) = panel::panel(ui, even, |ui| draw(ui, v, st));
                                tallest = tallest.max(natural);
                            },
                        );
                    }
                });
                if st.reveal_panel.is_some_and(|n| n / cols == i) && even > 0. {
                    st.reveal_panel = None;
                    ui.scroll_to_rect_animation(
                        whole.response.rect,
                        Some(Align::Min),
                        egui::style::ScrollAnimation::none(),
                    );
                }
                if tallest != even {
                    ui.data_mut(|d| d.insert_temp(id, tallest));
                    ui.ctx().request_repaint();
                }
                ui.add_space(18.);
            }
            ui.add_space(12.);
        });
}
fn small_icon(ui: &mut Ui, v: &View<'_>, name: &str, title: &str) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(30., 30.), Sense::hover());
    ui::icon_btn(ui, r, name, title, false, v.tint).clicked()
}
fn folders(ui: &mut Ui, v: &mut View<'_>, st: &mut State) {
    let tint = v.tint;
    let svc = services::get();
    panel::panel_h(ui, "Music folders", "read in place, never changed", tint);
    let roots = strings(v.s.field("roots"));
    let counts = st.numbers(v).roots.clone();
    let mut remove = None;
    if roots.is_empty() {
        panel::empty_note(ui, "No folders yet");
    }
    for (i, root) in roots.iter().enumerate() {
        if i > 0 {
            ui.add_space(6.);
        }
        ui.push_id(i, |ui| {
            Frame::new()
                .fill(panel::black(0.3))
                .stroke((1., pal().hair))
                .inner_margin(Margin::symmetric(10, 9))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_width(ui.available_width());
                        let (r, _) = ui.allocate_exact_size(vec2(16., 30.), Sense::hover());
                        ui::glyph::draw(
                            ui.painter(),
                            egui::Rect::from_center_size(r.center(), vec2(16., 16.)),
                            "folder",
                            tint.ink(1.),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.;
                            if small_icon(ui, v, "x", "Stop using this folder") {
                                remove = Some(root.clone());
                            }
                            if small_icon(ui, v, "external", "Show in Explorer") {
                                let path = PathBuf::from(root);
                                services::fire(ui.ctx(), move |s| s.reveal(&path));
                            }
                            ui.add_space(4.);
                            ui.label(
                                mono(&plural(counts.get(i).copied().unwrap_or(0), "song"), 10.5)
                                    .color(pal().faint),
                            );
                            ui.add_space(4.);
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(Label::new(mono(root, 12.).color(pal().secondary)).wrap());
                            });
                        });
                    });
                });
        });
    }
    ui.add_space(14.);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 10.;
        if svc.pickers() {
            if Btn::new("Add folder", tint)
                .icon("plus")
                .kind(Kind::Primary)
                .sm()
                .enabled(st.picking.is_none())
                .show(ui)
                .clicked()
            {
                st.picking = Some((
                    true,
                    Task::run(ui.ctx(), |s| {
                        s.pick_folders("Choose folders with your songs")
                            .map_err(|e| e.to_string())
                    }),
                ));
            }
        } else {
            let w = ui.available_width();
            let typed = panel::field(
                ui,
                &mut v.views.root_input,
                "A music folder's or a song's path",
                "Mono",
                w,
            );
            let enter = typed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let add = Btn::new("Add folder", tint)
                .icon("plus")
                .kind(Kind::Primary)
                .sm()
                .show(ui)
                .clicked();
            if (add || enter) && !v.views.root_input.trim().is_empty() {
                let path = PathBuf::from(
                    std::mem::take(&mut v.views.root_input)
                        .trim()
                        .trim_matches('"'),
                );
                if path.is_dir() {
                    add_roots(v, &[path]);
                } else if path.is_file() {
                    add_songs(v, &[path]);
                } else {
                    v.views.toast.set("This path does not exist.");
                }
            }
        }
        if Btn::new("Rescan", tint)
            .icon("reload")
            .sm()
            .show(ui)
            .clicked()
        {
            v.scan.requested = true;
            v.views.toast.set("Checking your folders");
        }
    });
    if let Some(status) = v.scan.status() {
        ui.add_space(2.);
        ui.label(mono(&status, 10.5).color(pal().faint));
    }
    if !svc.pickers() {
        ui.add_space(2.);
        ui.label(mono("Or drop folders and songs into the window.", 10.5).color(pal().faint));
    }
    if let Some(root) = remove {
        let left: Vec<_> = roots.into_iter().filter(|r| *r != root).collect();
        v.s.set_field("roots", left.into());
        v.scan.requested = true;
    }
    ui.add_space(22.);
    let files = v.s.field("files").as_array().map_or(0, Vec::len);
    panel::panel_h(
        ui,
        "Single songs",
        &format!("{} added one by one", plural(files, "song")),
        tint,
    );
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.;
        if svc.pickers()
            && Btn::new("Add songs", tint)
                .icon("music")
                .sm()
                .enabled(st.picking.is_none())
                .show(ui)
                .clicked()
        {
            st.picking = Some((
                false,
                Task::run(ui.ctx(), |s| {
                    s.pick_files("Choose songs", SONGS, None, true)
                        .map_err(|e| e.to_string())
                }),
            ));
        }
        if files > 0
            && Btn::new("Forget them", tint)
                .kind(Kind::Ghost)
                .sm()
                .show(ui)
                .clicked()
        {
            v.s.set_field("files", json!([]));
            v.scan.requested = true;
        }
    });
    if !svc.pickers() && files == 0 {
        ui.label(mono("A song's path goes in the box above too.", 10.5).color(pal().faint));
    }
    // Native helpers occupy the library extension slot between Single songs and Duplicates.
    let mut launch = None;
    for helper in v.platform.helpers.list() {
        ui.add_space(22.);
        panel::panel_h(ui, &helper.name, "", tint);
        if Btn::new(&helper.title, tint)
            .icon(&helper.glyph)
            .sm()
            .show(ui)
            .clicked()
        {
            launch = Some((helper.id.clone(), helper.name.clone()));
        }
    }
    if let Some((id, name)) = launch {
        use crate::integration::helpers::Started;
        match v.platform.helpers.start(&id) {
            Ok(Started::Started) => v.views.toast.set(format!("Starting {name}…")),
            Ok(Started::AlreadyOpen(true)) => {}
            Ok(Started::AlreadyOpen(false)) => {
                v.views.toast.set(format!("{name} is already open."))
            }
            Ok(Started::SelfTest) => v.views.toast.set("Helpers don’t start in a self-test."),
            Err(e) => {
                v.platform.log.write("add-ons", format!("{id}: {e}"));
                v.views.toast.set(format!("{name} couldn’t start: {e}"));
            }
        }
    }
    ui.add_space(22.);
    panel::panel_h(ui, "Duplicates", "the same song twice", tint);
    if Btn::new("Find duplicates", tint)
        .icon("search")
        .sm()
        .show(ui)
        .clicked()
    {
        v.go(Route::Dupes);
    }
    super::dupes::hidden_note(ui, v);
}
fn playback(ui: &mut Ui, v: &mut View<'_>, st: &mut State) {
    let tint = v.tint;
    panel::panel_h(ui, "Playback", "", tint);
    let mut fade =
        v.s.setting("fade")
            .as_f64()
            .unwrap_or(0.)
            .clamp(0., 12.)
            .round() as u32;
    let changed = panel::row(ui, "Crossfade between songs", |ui| {
        let text = if fade == 0 {
            "Off".into()
        } else {
            format!("{fade} s")
        };
        ui.label(mono(&text, 12.).color(pal().muted));
        let width = (ui.available_width() - 110.).clamp(60., 160.);
        let slider = ui
            .scope(|ui| {
                ui.spacing_mut().slider_width = width;
                ui.spacing_mut().interact_size.y = 19.;
                ui.set_opacity(0.);
                ui.add(
                    egui::Slider::new(&mut fade, 0..=12)
                        .step_by(1.)
                        .show_value(false),
                )
            })
            .inner;
        let rect = slider.rect;
        let rail = egui::Rect::from_center_size(rect.center(), vec2(rect.width(), 8.));
        let p = ui.painter();
        p.rect(
            rail,
            4,
            egui::Color32::from_gray(61),
            (1., pal().muted),
            egui::StrokeKind::Inside,
        );
        let range = rect.x_range().shrink(rect.height() / 2.5);
        let x = egui::lerp(range, fade as f32 / 12.);
        p.rect_filled(rail.with_max_x(x), 4, tint.ink(1.));
        p.circle_filled(
            egui::pos2(x, rail.center().y),
            7.5,
            if slider.hovered() || slider.has_focus() {
                egui::Color32::WHITE
            } else {
                tint.ink(1.)
            },
        );
        slider.changed()
    });
    if changed {
        v.player.set_crossfade(fade as f64);
        v.s.set_setting("fade", json!(fade));
    }
    panel::note(ui, "Off plays songs back to back with no gap.");
    let mut autoplay = v.s.setting("autoplay").as_bool().unwrap_or(true);
    if panel::switch(ui, "Autoplay when a list ends", &mut autoplay, tint) {
        v.s.set_setting("autoplay", autoplay.into());
        v.s.queue_changed(v.player);
    }
    panel::note(
        ui,
        "Skips to the next album or songs from your library instead of pausing.",
    );
    let mut online = v.s.setting("lyricsOnline").as_bool().unwrap_or(false);
    if panel::switch(ui, "Find lyrics online (LRCLIB)", &mut online, tint) {
        set(v, "lyricsOnline", online.into());
    }
    let lang =
        v.s.setting("trLang")
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("English")
            .to_owned();
    let langs: Vec<_> = string_lyrics::LANGUAGES
        .iter()
        .map(|&lang| (lang, lang))
        .collect();
    let (language_field, pick) = panel::row(ui, "Translate lyrics into", |ui| {
        panel::select::show(ui, "Translate lyrics into", &lang, &langs, tint)
    });
    if let Some(open) = st.smoke_language_menu.take() {
        let popup = egui::Popup::default_response_id(&language_field);
        if open {
            if !ui.clip_rect().contains_rect(language_field.rect) {
                language_field.scroll_to_me(Some(Align::Center));
            }
            egui::Popup::open_id(ui.ctx(), popup);
            st.smoke_menu_opened = Some(Instant::now());
        } else {
            egui::Popup::close_id(ui.ctx(), popup);
            st.smoke_menu_opened = None;
        }
    }
    if let Some(lang) = pick {
        set(v, "trLang", lang.into());
    }
    let model = v.s.setting("trModel").as_str().unwrap_or("");
    let best = match &st.models {
        Some(Ok(list)) => format!(
            "Best downloaded ({})",
            string_lyrics::pick_model(list).unwrap_or("none yet")
        ),
        Some(Err(e)) => format!("Ollama: {e}"),
        None if model.is_empty() => "Best downloaded (automatic)".into(),
        None => "Best downloaded".into(),
    };
    let mut models = vec![("", best.as_str())];
    if let Some(Ok(list)) = &st.models {
        models.extend(list.iter().map(|m| (m.as_str(), m.as_str())));
    }
    if !model.is_empty() && !models.iter().any(|(m, _)| *m == model) {
        models.push((model, model));
    }
    let (field, pick) = panel::row(ui, "Translation model", |ui| {
        panel::select::show(ui, "Translation model", model, &models, tint)
    });
    // Ask only on interaction. Reopening can discover newly downloaded models or retry a failed read.
    if (field.gained_focus() || field.clicked()) && st.models_task.is_none() {
        st.models_task = Some(Task::run(ui.ctx(), |s| {
            s.translation_models().map_err(|e| e.to_string())
        }));
    }
    if let Some(model) = pick.map(str::to_owned) {
        set(v, "trModel", model.into());
    }
    panel::note(
        ui,
        "Translations run on this PC with Ollama: lyrics never leave your computer. Bigger models translate better and take longer.",
    );
    panel::note(
        ui,
        "For songs without lyrics of their own: sends the title, artist, album and length to lrclib.net, a free open lyrics library.",
    );
}
/// Settings → Themes: the themes as cards, the tint (for a theme without its own), cover art, the spectrum, and the
/// person's own look.css on top.
fn themes(ui: &mut Ui, v: &mut View<'_>, st: &mut State) {
    let tint = v.tint;
    if st.reveal_look > 0 {
        st.reveal_look -= 1;
        ui.scroll_to_cursor(Some(Align::Min));
    }
    panel::panel_h(ui, "Themes", "how String looks", tint);
    // a card for each theme: click one to use it
    let current = themes::current();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12., 12.);
        for t in themes::ALL {
            let on = t.id == current.id;
            if crate::ui::theme_card::card(ui, t, on, tint).clicked() && !on {
                pick_theme(v, t.id);
            }
        }
    });
    ui.add_space(16.);
    let now = v.s.setting("tint").as_str().unwrap_or("mono").to_owned();
    // the person's look.css can set its own tint: shown beside String's three while it's the one drawn
    let custom = matches!(tint, Tint::Custom(_));
    let tints: &[(&str, &str)] = if custom {
        &[
            ("mono", "Mono"),
            ("arc", "Arc"),
            ("ember", "Ember"),
            ("look", "Look"),
        ]
    } else {
        &[("mono", "Mono"), ("arc", "Arc"), ("ember", "Ember")]
    };
    if current.tint.is_none() {
        let picked = panel::segment_row(
            ui,
            "Tint",
            tints,
            if custom {
                "look"
            } else if matches!(now.as_str(), "arc" | "ember") {
                &now
            } else {
                "mono"
            },
            tint,
        );
        if let Some(k) = picked
            && k != "look"
        {
            v.s.set_setting("tint", k.into());
        }
        if custom {
            panel::note(
                ui,
                "Your look.css sets the tint while “Use my look.css” is on.",
            );
        }
    }
    let picked = panel::segment_row(
        ui,
        "Cover art",
        &[("mono", "Tinted"), ("colour", "Colour")],
        if v.mono { "mono" } else { "colour" },
        tint,
    );
    if let Some(k) = picked {
        v.s.set_setting("artMono", (k == "mono").into());
    }
    let mut viz = v.s.setting("viz").as_bool().unwrap_or(true);
    if panel::switch(ui, "Spectrum in the player bar", &mut viz, tint) {
        v.s.set_setting("viz", viz.into());
    }
    // your own look: <data>\look\look.css, the same file and setting as 1.x (see theme::look)
    let open = panel::row(ui, "Your own look", |ui| {
        Btn::new("Open folder", tint).icon("folder").sm().show(ui)
    });
    if open.clicked() {
        match crate::theme::look::open_folder() {
            Ok((css, made)) => {
                if made {
                    v.views
                        .toast
                        .set("Your look folder is ready: look.css has examples to start from");
                }
                services::fire(ui.ctx(), move |s| s.reveal(&css));
            }
            Err(e) => v.views.toast.set(e.to_string()),
        }
    }
    let mut look = v.s.setting("look").as_bool().unwrap_or(true);
    if panel::switch(ui, "Use my look.css", &mut look, tint) {
        v.s.set_setting("look", look.into());
    }
    panel::note(
        ui,
        "A look.css in your look folder, with pictures beside it, can change the tint, the logo and the picture behind the pages, on top of the theme. Updates never touch it, and String shows each saved change straight away. The first time, the folder gets a look.css full of examples. Its colours and fonts work in String 1.x only, for now.",
    );
}
/// Use the theme saved as `id` (see `theme::themes`): the next frame draws with it.
pub fn pick_theme(v: &mut View<'_>, id: &str) {
    set(v, "theme", id.into());
}
fn valid_id(id: &str) -> bool {
    (15..=22).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}
/// Settings → Phone: lets the person's phone reach String over Tailscale, pairs it, and lists paired phones.
fn phone(ui: &mut Ui, v: &mut View<'_>, st: &mut State) {
    use crate::integration::phone_link::{LinkStatus, PORT};
    let tint = v.tint;
    panel::panel_h(ui, "Phone", "String on your iPhone", tint);
    let mut on = v.s.setting("phoneLink").as_bool().unwrap_or(false);
    if panel::switch(ui, "Let my phone connect", &mut on, tint) {
        set(v, "phoneLink", on.into());
    }
    let link = &v.platform.phone_link;
    let status = link.status().clone();
    let line = match &status {
        _ if !on => "Off. Your phone keeps playing what it already has.".to_string(),
        LinkStatus::Off => "Starting…".into(),
        LinkStatus::Listening(a) => {
            format!("On at {a}. Only your own devices on Tailscale can reach it.")
        }
        LinkStatus::NoTailscale => {
            "Tailscale isn't running on this PC, so your phone can't reach String.".into()
        }
        LinkStatus::Failed(e) => format!("Couldn't start: {e}"),
    };
    panel::note(ui, &line);
    if on {
        let mut writes = v.s.setting("phoneChanges").as_bool().unwrap_or(false);
        if panel::switch(ui, "Take likes, playlists and listening from the phone", &mut writes, tint) {
            set(v, "phoneChanges", writes.into());
        }
        if !writes {
            panel::note(ui, "Off: the phone keeps its changes until this is on.");
        }
    }
    let link = &v.platform.phone_link;
    if let (true, LinkStatus::Listening(addr)) = (on, &status) {
        Frame::new()
            .inner_margin(Margin::symmetric(10, 0))
            .show(ui, |ui| match link.pairing() {
                None => {
                    if panel::Btn::new("Pair a phone", tint).sm().show(ui).clicked() {
                        link.start_pairing();
                    }
                }
                Some((code, expires, text)) => {
                    ui.horizontal_top(|ui| {
                        ui::qr::qr(ui, &text, 220.);
                        st.phone_qr_drawn = true;
                        ui.add_space(16.);
                        ui.vertical(|ui| {
                            panel::lbl(ui, "Pairing code");
                            ui.add_space(6.);
                            ui.label(RichText::new(&code).font(font("Mono", 26.)).color(pal().text));
                            ui.add_space(8.);
                            ui.add(
                                Label::new(panel::body(&format!(
                                    "Scan it with your iPhone's Camera, or type {} and port {} with the code in String on the phone.",
                                    addr.ip(),
                                    addr.port()
                                )))
                                .wrap(),
                            );
                            ui.add_space(6.);
                            let left = expires - chrono::Utc::now().timestamp_millis();
                            let minutes = (left + 59_999) / 60_000;
                            ui.label(
                                RichText::new(if minutes > 1 {
                                    format!("Good for {minutes} more minutes")
                                } else {
                                    "Good for less than a minute more".to_string()
                                })
                                .font(font("Mono", 11.))
                                .color(pal().faint),
                            );
                            ui.add_space(10.);
                            if panel::Btn::new("Cancel", tint).sm().show(ui).clicked() {
                                link.cancel_pairing();
                            }
                        });
                    });
                    // the countdown, and the code going away when it runs out
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
            });
        ui.add_space(12.);
    }
    let phones = link.phones();
    if !phones.is_empty() {
        Frame::new()
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                panel::lbl(ui, "Paired phones");
                ui.add_space(6.);
                let when = |ms: i64, pattern: &str| {
                    chrono::Local
                        .timestamp_millis_opt(ms)
                        .single()
                        .map_or_else(String::new, |t| t.format(pattern).to_string())
                };
                for p in &phones {
                    // The button first, from the right, so a long name or date wraps beside it instead of pushing
                    // it out of the panel (as Folders does).
                    ui.horizontal(|ui| {
                        ui.set_width(ui.available_width());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if panel::Btn::new("Remove", tint).sm().show(ui).clicked() {
                                st.phone_remove = Some((p.id.clone(), p.name.clone()));
                            }
                            ui.add_space(8.);
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                ui.add(Label::new(panel::body(&p.name).color(pal().text)).wrap());
                                let seen = if p.seen > 0 {
                                    format!("Last seen {}", when(p.seen, "%-d %b, %H:%M"))
                                } else {
                                    "Not seen yet".into()
                                };
                                ui.add(
                                    Label::new(
                                        RichText::new(format!("Paired {} · {seen}", when(p.paired, "%-d %b %Y")))
                                            .font(font("Mono", 11.))
                                            .color(pal().faint),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                    });
                    ui.add_space(6.);
                }
            });
    }
    if let Some(note) = &st.phone_note {
        panel::note(ui, note);
    }
    if on {
        panel::note(
            ui,
            &format!("Windows Firewall has to let Tailscale devices reach port {PORT}, as it does for Navidrome."),
        );
    }
    if let Some((id, name)) = st.phone_remove.clone()
        && let Some(yes) = panel::ask(
            ui.ctx(),
            &format!("Remove {name}?"),
            "It can't sync until you pair it again.",
            "Remove",
            true,
            tint,
        )
    {
        st.phone_remove = None;
        st.phone_note = match (yes, yes.then(|| link.remove(&id))) {
            (true, Some(Err(e))) => Some(format!("Couldn't remove it: {e}")),
            _ => None,
        };
    }
}

fn discord(ui: &mut Ui, v: &mut View<'_>, st: &mut State) {
    let tint = v.tint;
    panel::panel_h(ui, "Discord", "“Listening to” on your profile", tint);
    let mut on = v.s.setting("discord").as_bool().unwrap_or(false);
    if panel::switch(ui, "Show what I'm playing on Discord", &mut on, tint) {
        set(v, "discord", on.into());
    }
    let saved = v.s.setting("discordId").as_str().unwrap_or("").to_owned();
    Frame::new()
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            panel::lbl(ui, "Application ID");
            ui.add_space(7.);
            let w = ui.available_width();
            let text = st.discord_id.get_or_insert_with(|| saved.clone());
            if panel::field(
                ui,
                text,
                "a long number from Discord's developer site",
                "Mono",
                w,
            )
            .changed()
            {
                // A whole ID is saved at once; anything else waits until the typing pauses.
                let whole = valid_id(&text.split_whitespace().collect::<String>());
                let wait = if whole || text.trim().is_empty() {
                    0
                } else {
                    500
                };
                st.id_due = Some(Instant::now() + Duration::from_millis(wait));
                ui.ctx()
                    .request_repaint_after(Duration::from_millis(wait + 20));
            }
        });
    let shows = v.s.setting("dcShow").as_str().unwrap_or("song").to_owned();
    let picked = panel::segment_row(
        ui,
        "Your status line shows",
        &[("song", "Song"), ("artist", "Artist"), ("app", "App name")],
        if matches!(shows.as_str(), "artist" | "app") {
            &shows
        } else {
            "song"
        },
        tint,
    );
    if let Some(k) = picked {
        set(v, "dcShow", k.into());
    }
    let mut covers = v.s.setting("dcCovers").as_bool().unwrap_or(false);
    if panel::switch(ui, "Covers from Apple's iTunes search", &mut covers, tint) {
        set(v, "dcCovers", covers.into());
    }
    let fine = |ui: &mut Ui, text: &str| {
        Frame::new()
            .inner_margin(Margin {
                left: 10,
                right: 10,
                top: 2,
                bottom: 12,
            })
            .show(ui, |ui| {
                ui.add(
                    Label::new(mono(text, 11.).line_height(Some(17.)).color(pal().faint)).wrap(),
                );
            });
    };
    fine(
        ui,
        "Discord only shows pictures that are on the web. With your own cover server (below), each song's own cover goes there, the picture only, and Discord shows it. Otherwise, with this switch on, the song and artist name go to Apple's iTunes search to find the cover, then to Deezer's if Apple has none.",
    );
    own_cover_server(ui, v, st);
    fine(
        ui,
        "A server you run: String's source has one in tools\\cover-server. Anyone with an address can see that one picture; nothing is listed.",
    );
    let d = services::get().discord().unwrap_or_else(|| Discord {
        status: if !on {
            DiscordStatus::Off
        } else if saved.is_empty() {
            DiscordStatus::NoId
        } else if !valid_id(&saved) {
            DiscordStatus::BadId
        } else {
            DiscordStatus::Starting
        },
        ..Default::default()
    });
    let text = match d.status {
        DiscordStatus::Off => "Off".to_owned(),
        DiscordStatus::NoId => "Paste your application ID to start".into(),
        DiscordStatus::BadId => {
            "That doesn't look like an application ID: it's a long number".into()
        }
        DiscordStatus::Starting => "Starting…".into(),
        DiscordStatus::Waiting => "Waiting for Discord to open on this PC".into(),
        DiscordStatus::Connected if d.showing.is_empty() => {
            format!("Connected as {} · nothing showing while paused", d.user)
        }
        DiscordStatus::Connected => {
            format!("Connected as {} · showing “{}”", d.user, d.showing)
        }
        DiscordStatus::Refused => {
            "Discord doesn't know that application ID: check it on the developer site".into()
        }
        DiscordStatus::Stopped => "The helper stopped: trying again shortly".into(),
        DiscordStatus::Error => format!("Couldn't start the helper: {}", d.error),
    };
    Frame::new()
        .outer_margin(Margin::symmetric(10, 2))
        .inner_margin(Margin::symmetric(12, 10))
        .fill(panel::black(0.35))
        .stroke((1., pal().hair2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(9., 16.), Sense::hover());
                let dot = match d.status {
                    DiscordStatus::Connected => tint.ink(1.),
                    DiscordStatus::Waiting | DiscordStatus::Starting => tint.ink(0.45),
                    _ => pal().ghost,
                };
                ui.painter().circle_filled(r.center(), 3.5, dot);
                ui.add(Label::new(mono(&text, 12.).color(pal().secondary)).wrap());
            });
            if !d.error.is_empty()
                && !matches!(d.status, DiscordStatus::Error | DiscordStatus::Refused)
            {
                ui.add(Label::new(mono(&d.error, 11.).color(pal().faint)).wrap());
            }
        });
    ui.add_space(6.);
    let open = st.how_open.get_or_insert(saved.is_empty());
    let head = panel::line(
        ui,
        &format!(
            "{} GETTING AN APPLICATION ID (ONCE)",
            if *open { "▾" } else { "▸" }
        ),
        "HUD",
        10.5,
        0.16,
    );
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::click());
    ui.painter().galley(
        egui::pos2(r.left() + 10., r.center().y - head.size().y * 0.5),
        head,
        if resp.hovered() {
            pal().text
        } else {
            pal().muted
        },
    );
    if resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        *open = !*open;
    }
    if !*open {
        return;
    }
    let plain = |s: &str| {
        RichText::new(s)
            .font(font("UI", 12.5))
            .line_height(Some(20.))
            .color(pal().secondary)
    };
    let bold = |s: &str| {
        RichText::new(s)
            .font(font("Strong", 12.5))
            .line_height(Some(20.))
            .color(pal().text)
    };
    let step = |ui: &mut Ui, n: usize, parts: &mut dyn FnMut(&mut Ui)| {
        ui.horizontal_top(|ui| {
            ui.add_space(12.);
            ui.label(plain(&format!("{n}.")));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(0., 3.);
                parts(ui);
            });
        });
        ui.add_space(6.);
    };
    step(ui, 1, &mut |ui| {
        ui.label(plain("Open "));
        let link = ui.add(
            Label::new(plain("Discord's developer site").underline())
                .selectable(false)
                .sense(Sense::click()),
        );
        if link
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            services::fire(ui.ctx(), |s| {
                s.open_link("https://discord.com/developers/applications")
            });
        }
        ui.label(plain(" and sign in with your Discord account."));
    });
    step(ui, 2, &mut |ui| {
        ui.label(plain("Press "));
        ui.label(bold("New Application"));
        ui.label(plain(
            ". Its name is what shows after “Listening to” on your profile, so call it ",
        ));
        ui.label(bold("String"));
        ui.label(plain(
            " (or anything you like). You can give it an icon there too.",
        ));
    });
    step(ui, 3, &mut |ui| {
        ui.label(plain("On its "));
        ui.label(bold("General Information"));
        ui.label(plain(" page, copy the "));
        ui.label(bold("Application ID"));
        ui.label(plain(", paste it above and turn the switch on."));
    });
    step(ui, 4, &mut |ui| {
        ui.label(plain("In Discord, "));
        ui.label(bold("Settings → Activity Privacy"));
        ui.label(plain(": sharing your activity has to be on."));
    });
    fine(
        ui,
        "Discord has to be open on this PC (the app, not the website). Your status clears when you pause or close String.",
    );
}
fn updates(ui: &mut Ui, v: &mut View<'_>, st: &mut State) {
    let tint = v.tint;
    let u = &mut st.updates;
    let Some(info) = u.info.clone() else { return };
    panel::panel_h(ui, "Updates", &format!("String {}", info.current), tint);
    if !info.installed {
        panel::note(
            ui,
            "This copy of String was built from its source code, so it doesn’t update itself: build it again for a newer one.",
        );
    } else if !info.published {
        panel::note(ui, "This copy of String has nowhere to get updates from.");
    } else {
        let mut daily = v.s.setting("updates").as_bool().unwrap_or(true);
        if panel::switch(ui, "Check for updates once a day", &mut daily, tint) {
            set(v, "updates", daily.into());
        }
        if info.newer {
            Frame::new()
                .outer_margin(Margin::symmetric(0, 4))
                .inner_margin(Margin::symmetric(14, 12))
                .fill(panel::white(0.02))
                .stroke((1., pal().hair2))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let head = panel::line(
                        ui,
                        &format!("STRING {} IS OUT", info.latest.to_uppercase()),
                        "HUD",
                        12.,
                        0.12,
                    );
                    let (r, _) = ui.allocate_exact_size(head.size(), Sense::hover());
                    ui.painter().galley(r.min, head, pal().text);
                    if !info.notes.is_empty() {
                        ui.add_space(4.);
                        egui::ScrollArea::vertical()
                            .id_salt("release notes")
                            .max_height(160.)
                            .show(ui, |ui| {
                                ui.add(
                                    Label::new(
                                        RichText::new(&info.notes)
                                            .font(font("UI", 12.))
                                            .color(pal().muted),
                                    )
                                    .wrap(),
                                );
                            });
                    }
                    ui.add_space(6.);
                    let label = if u.busy {
                        u.msg.clone()
                    } else {
                        format!("Install {}", info.latest)
                    };
                    if Btn::new(&label, tint)
                        .icon("down")
                        .kind(Kind::Primary)
                        .sm()
                        .enabled(!u.busy)
                        .show(ui)
                        .clicked()
                    {
                        u.ask = true;
                    }
                });
        }
        ui.add_space(4.);
        ui.horizontal(|ui| {
            let checking = u.checking.is_some();
            if Btn::new(if checking { "Checking…" } else { "Check now" }, tint)
                .icon("reload")
                .sm()
                .enabled(!checking && !u.busy)
                .show(ui)
                .clicked()
            {
                u.check(ui.ctx());
            }
            if !info.latest.is_empty() && !info.newer {
                ui.label(mono("UP TO DATE", 10.5).color(pal().faint));
            }
        });
        ui.add_space(4.);
        panel::note(
            ui,
            "Checking asks GitHub, where String is published, for its newest release: nothing about you or your music goes with it. Updates are signed, so String only installs ones from its publisher.",
        );
    }
    if !u.msg.is_empty() && !u.busy {
        panel::note(ui, &u.msg);
    }
}
fn numbers(ui: &mut Ui, v: &mut View<'_>, st: &mut State) {
    panel::panel_h(ui, "Numbers", "", v.tint);
    let n = st.numbers(v);
    let (artists, formats) = (n.artists, n.formats.clone());
    let plays: u64 =
        v.s.field("plays")
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, p)| p[0].as_u64().unwrap_or(0))
            .sum();
    let liked = v.s.field("liked").as_object().map_or(0, |m| m.len());
    let checked =
        v.s.library
            .saved
            .and_then(|ms| chrono::Local.timestamp_millis_opt(ms).single())
            .map_or(String::new(), |t| {
                format!("checked {}", t.format("%-I:%M %p"))
            });
    let cells = [
        (
            "Songs",
            num(v.s.models.songs.len() as u64),
            long(v.s.models.duration),
            25.,
        ),
        (
            "Albums",
            num(v.s.models.catalog.albums.len() as u64),
            plural(artists, "artist"),
            25.,
        ),
        ("Plays", num(plays), plural(liked, "liked song"), 25.),
        (
            "Formats",
            if formats.is_empty() {
                "–".into()
            } else {
                formats
            },
            checked,
            15.,
        ),
    ];
    let w = ui.available_width();
    let cols = (((w + 10.) / 130.) as usize).clamp(1, 4);
    let cw = ((w - 10. * (cols - 1) as f32) / cols as f32).floor();
    for (i, row) in cells.chunks(cols).enumerate() {
        if i > 0 {
            ui.add_space(10.);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            for (label, value, sub, size) in row {
                panel::kpi(ui, cw, label, value, sub, *size);
            }
        });
    }
    ui.add_space(16.);
    ui.add(
        Label::new(
            mono(
                "Keys: Space play/pause · Ctrl+←/→ previous/next · ←/→ seek · Ctrl+↑/↓ volume · M mute · S shuffle · R repeat · L like · Q queue · F now playing · Y lyrics · [ ] loop start/end · \\ stop the loop · / search",
                10.5,
            )
            .line_height(Some(16.8)).color(pal().faint),
        )
        .wrap(),
    );
}
/// Settings → Genres: the Last.fm key and switch for the genre shuffle on Home, and how far the lookups are.
fn genres(ui: &mut Ui, v: &mut View<'_>, st: &mut State) {
    use crate::integration::genre_lookup::GenreStatus;
    let tint = v.tint;
    panel::panel_h(ui, "Genres", "Shuffle by genre on Home", tint);
    let saved = v.s.setting("lfmKey").as_str().unwrap_or("").to_owned();
    Frame::new()
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            panel::lbl(ui, "Last.fm API key");
            ui.add_space(7.);
            let w = ui.available_width();
            let text = st.lfm_key.get_or_insert_with(|| saved.clone());
            if panel::secret_field(ui, text, "from last.fm/api/account/create", "Mono", w).changed()
            {
                st.lfm_due = Some(Instant::now() + Duration::from_millis(600));
                ui.ctx().request_repaint_after(Duration::from_millis(620));
            }
        });
    let mut on = v.s.setting("lfmGenres").as_bool().unwrap_or(false);
    if panel::switch(ui, "Look up genres on Last.fm", &mut on, tint) {
        set(v, "lfmGenres", on.into());
    }
    let status = match v.platform.genres.status() {
        GenreStatus::Off => None,
        GenreStatus::Looking { done, total } => Some(format!("Genres: {done} of {total} songs")),
        GenreStatus::Done { total } => Some(format!(
            "{} with genres",
            super::library::count(total, "song")
        )),
        GenreStatus::BadKey => Some("Last.fm says that key is wrong".into()),
        GenreStatus::Offline => Some("Waiting for the internet".into()),
    };
    if let Some(line) = status {
        Frame::new()
            .inner_margin(Margin::symmetric(10, 2))
            .show(ui, |ui| {
                ui.add(Label::new(mono(&line, 11.).color(pal().secondary)).wrap());
            });
    }
    Frame::new()
        .inner_margin(Margin {
            left: 10,
            right: 10,
            top: 2,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.add(
                Label::new(
                    mono(
                        "Your songs' own genre tags come first. For the rest, the artist and song name go to Last.fm to ask for its tags; nothing else. Set a song's genre yourself in Edit info.",
                        11.,
                    )
                    .line_height(Some(17.))
                    .color(pal().faint),
                )
                .wrap(),
            );
        });
}

/// Keep the cover server typed in Settings (both boxes trimmed), and tell the uploads to read it again.
pub(crate) fn save_cover_server(root: &Path, address: &str, key: &str) -> Result<(), &'static str> {
    let (address, key) = (address.trim().trim_end_matches('/'), key.trim());
    if address.is_empty() || key.is_empty() {
        return Err("Fill in both the address and the key");
    }
    if !string_extras::cover_server::allowed(address) {
        return Err(if address.contains(['?', '#', '@']) {
            "Discord shows the address to everyone: leave out names, passwords and ?… parts"
        } else {
            "That address has to start with https://"
        });
    }
    let server = string_extras::cover_server::CoverServer {
        address: address.into(),
        key: key.into(),
    };
    string_extras::cover_server::save(root, Some(&server))
        .map_err(|_| "Couldn't save it: is the data folder writable?")?;
    crate::integration::own_covers::COVER_SERVER_REVISION
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}
/// The key to save with `address`: the one typed, else the saved one, but only for the same address. The key box starts
/// empty, so a server moved to a new address never gets the old server's key without the person typing it.
fn cover_key_for(
    saved: Option<&string_extras::cover_server::CoverServer>,
    address: &str,
    typed: &str,
) -> Result<String, &'static str> {
    if !typed.trim().is_empty() {
        return Ok(typed.into());
    }
    match saved {
        Some(s) if s.address == address.trim().trim_end_matches('/') => Ok(s.key.clone()),
        Some(_) => Err("Type the upload key for the new address"),
        None => Ok(String::new()),
    }
}
pub(crate) fn remove_cover_server(root: &Path) -> Result<(), &'static str> {
    string_extras::cover_server::save(root, None)
        .map_err(|_| "Couldn't remove it: is cover-server.json in use?")?;
    crate::integration::own_covers::COVER_SERVER_REVISION
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}
/// The Last.fm key typed in Settings, once the typing has paused (handed over once).
fn due_key(st: &mut State, now: Instant) -> Option<String> {
    if !st.lfm_due.is_some_and(|due| now >= due) {
        return None;
    }
    st.lfm_due = None;
    Some(st.lfm_key.as_deref().unwrap_or("").trim().to_string())
}
fn due_discord_id(st: &mut State, now: Instant) -> Option<String> {
    if !st.id_due.is_some_and(|due| now >= due) {
        return None;
    }
    st.id_due = None;
    Some(st.discord_id.as_deref().unwrap_or("").split_whitespace().collect())
}
/// Every frame, wherever the person is: a key or Discord ID typed in Settings is saved even if they left the page
/// straight away.
pub fn flush_pending(v: &mut View<'_>) {
    let (key, id) = {
        let mut st = state();
        let now = Instant::now();
        (due_key(&mut st, now), due_discord_id(&mut st, now))
    };
    if let Some(key) = key {
        set(v, "lfmKey", key.into());
    }
    if let Some(id) = id {
        set(v, "discordId", id.into());
    }
}
/// Settings → Discord: the address and key of the person's own cover server, Save and Remove, and how uploads go.
fn own_cover_server(ui: &mut Ui, v: &mut View<'_>, st: &mut State) {
    use crate::integration::own_covers::OwnCoverStatus;
    let tint = v.tint;
    let root = v.platform.root().to_path_buf();
    // read again when Settings changed it, or a second on (it may have been edited by hand), not every frame
    let revision = crate::integration::own_covers::COVER_SERVER_REVISION
        .load(std::sync::atomic::Ordering::Relaxed);
    if st
        .cover_saved
        .as_ref()
        .is_none_or(|(r, at, _)| *r != revision || at.elapsed() > Duration::from_secs(1))
    {
        let saved = string_extras::cover_server::load(&root);
        st.cover_saved = Some((revision, Instant::now(), saved));
    }
    let saved = st.cover_saved.as_ref().and_then(|(_, _, s)| s.clone());
    Frame::new()
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            panel::lbl(ui, "Your own cover server");
            ui.add_space(7.);
            let w = ui.available_width();
            let address = st.cover_address.get_or_insert_with(|| {
                saved
                    .as_ref()
                    .map(|s| s.address.clone())
                    .unwrap_or_default()
            });
            panel::field(
                ui,
                address,
                "https://… where your cover server answers",
                "Mono",
                w,
            );
            ui.add_space(6.);
            // never filled in from the saved server: the saved key stays with the saved address
            let key = st.cover_key.get_or_insert_with(String::new);
            let hint = if saved.is_some() {
                "saved: type a new key to change it"
            } else {
                "the upload key you gave it"
            };
            panel::secret_field(ui, key, hint, "Mono", w);
            ui.add_space(8.);
            ui.horizontal(|ui| {
                if panel::Btn::new("Save", tint).sm().show(ui).clicked() {
                    let a = st.cover_address.clone().unwrap_or_default();
                    let typed = st.cover_key.clone().unwrap_or_default();
                    st.cover_note = cover_key_for(saved.as_ref(), &a, &typed)
                        .and_then(|k| save_cover_server(&root, &a, &k))
                        .err();
                    if st.cover_note.is_none() {
                        st.cover_address = None;
                        st.cover_key = None;
                    }
                }
                if saved.is_some() && panel::Btn::new("Remove", tint).sm().show(ui).clicked() {
                    st.cover_note = remove_cover_server(&root).err();
                    if st.cover_note.is_none() {
                        st.cover_address = None;
                        st.cover_key = None;
                    }
                }
            });
            let status = services::get().discord().map(|d| d.own_covers);
            let line = st.cover_note.or(match (saved.is_some(), status) {
                (false, _) => None,
                (true, Some(OwnCoverStatus::Uploading)) => Some("Sending a cover…"),
                (true, Some(OwnCoverStatus::Refused)) => Some("Your server said no: check the key"),
                (true, Some(OwnCoverStatus::Offline)) => {
                    Some("Can't reach your server; String tries again later")
                }
                (true, _) => Some("Covers go to your server"),
            });
            if let Some(line) = line {
                ui.add_space(6.);
                ui.add(Label::new(mono(line, 11.).color(pal().secondary)).wrap());
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use string_extras::cover_server;
    /// The self-test's phone leaves the snapshot's size and how long it took, to compare libraries by.
    #[test]
    fn the_phone_check_writes_the_snapshot_size() {
        let dir = std::env::temp_dir().join(format!("string-phone-numbers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let body = serde_json::to_vec(&vec![serde_json::json!({"title": "Tidewater"}); 50]).unwrap();
        smoke::phone_numbers(&dir, 50, &body, 12);
        let n: Value = serde_json::from_slice(&std::fs::read(dir.join("phone-snapshot.json")).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(n["songs"], 50);
        assert_eq!(n["bytes"], body.len());
        let gzip = n["gzipBytes"].as_u64().unwrap();
        assert!(gzip > 0 && gzip < body.len() as u64, "{gzip} of {}", body.len());
        assert_eq!(n["fetchMs"], 12);
    }
    /// The cover-server tests watch one process-wide counter: one at a time.
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    #[test]
    fn a_pending_key_is_handed_over_once_due() {
        let mut st = State {
            lfm_key: Some(" key ".into()),
            lfm_due: Some(Instant::now() + Duration::from_secs(60)),
            ..Default::default()
        };
        assert_eq!(due_key(&mut st, Instant::now()), None, "still typing");
        st.lfm_due = Some(Instant::now() - Duration::from_millis(1));
        assert_eq!(due_key(&mut st, Instant::now()), Some("key".into()));
        assert_eq!(due_key(&mut st, Instant::now()), None, "once");
    }
    #[test]
    fn a_pending_discord_id_is_handed_over_once_due() {
        let mut st = State {
            discord_id: Some(" 12 34 ".into()),
            id_due: Some(Instant::now() + Duration::from_secs(60)),
            ..Default::default()
        };
        assert_eq!(due_discord_id(&mut st, Instant::now()), None, "still typing");
        st.id_due = Some(Instant::now() - Duration::from_millis(1));
        assert_eq!(due_discord_id(&mut st, Instant::now()), Some("1234".into()));
        assert_eq!(due_discord_id(&mut st, Instant::now()), None, "once");
    }
    #[test]
    fn a_failed_remove_says_so() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("cover-server.json")).unwrap();
        let before = crate::integration::own_covers::COVER_SERVER_REVISION
            .load(std::sync::atomic::Ordering::Relaxed);
        assert!(remove_cover_server(dir.path()).is_err());
        assert_eq!(
            crate::integration::own_covers::COVER_SERVER_REVISION
                .load(std::sync::atomic::Ordering::Relaxed),
            before
        );
    }
    #[test]
    fn save_rejects_a_plain_http_address() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let before = crate::integration::own_covers::COVER_SERVER_REVISION
            .load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            save_cover_server(dir.path(), "http://x.test/p", "k"),
            Err("That address has to start with https://")
        );
        assert_eq!(
            save_cover_server(dir.path(), "https://x.test/p", "  "),
            Err("Fill in both the address and the key")
        );
        assert!(cover_server::load(dir.path()).is_none());
        assert_eq!(
            crate::integration::own_covers::COVER_SERVER_REVISION
                .load(std::sync::atomic::Ordering::Relaxed),
            before,
            "nothing saved, nothing to reload"
        );
    }
    #[test]
    fn save_keeps_a_good_server_and_remove_takes_it_away() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let before = crate::integration::own_covers::COVER_SERVER_REVISION
            .load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            save_cover_server(dir.path(), " https://x.test/p/ ", " k "),
            Ok(())
        );
        let s = cover_server::load(dir.path()).unwrap();
        assert_eq!(
            (s.address.as_str(), s.key.as_str()),
            ("https://x.test/p", "k")
        );
        assert!(
            crate::integration::own_covers::COVER_SERVER_REVISION
                .load(std::sync::atomic::Ordering::Relaxed)
                > before
        );
        assert_eq!(remove_cover_server(dir.path()), Ok(()));
        assert!(cover_server::load(dir.path()).is_none());
    }
    #[test]
    fn a_new_address_never_takes_the_saved_key() {
        let saved = cover_server::CoverServer {
            address: "https://old.test/covers".into(),
            key: "old-key".into(),
        };
        assert_eq!(
            cover_key_for(Some(&saved), " https://old.test/covers/ ", ""),
            Ok("old-key".into())
        );
        assert_eq!(
            cover_key_for(Some(&saved), "https://new.test/covers", "  "),
            Err("Type the upload key for the new address")
        );
        assert_eq!(
            cover_key_for(Some(&saved), "https://new.test/covers", "new"),
            Ok("new".into())
        );
        assert_eq!(cover_key_for(None, "https://new.test/covers", ""), Ok(String::new()));
    }
    #[test]
    fn save_refuses_an_address_that_would_publish_a_secret() {
        let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        for address in [
            "https://me:secret@x.test/p",
            "https://x.test/p?token=secret",
            "https://x.test/p#secret",
        ] {
            assert!(save_cover_server(dir.path(), address, "k").unwrap_err().contains("everyone"));
            assert!(!cover_server::allowed(address), "{address}");
        }
        assert!(cover_server::load(dir.path()).is_none());
    }
    #[test]
    fn numbers_read_the_way_the_page_writes_them() {
        assert_eq!(num(0), "0");
        assert_eq!(num(999), "999");
        assert_eq!(num(1000), "1,000");
        assert_eq!(num(12345678), "12,345,678");
        assert_eq!(plural(1, "song"), "1 song");
        assert_eq!(plural(2400, "song"), "2,400 songs");
        assert_eq!(long(9.4), "9 sec");
        assert_eq!(long(131.), "2 min 11 sec");
        assert_eq!(long(7260.), "2 hr 1 min");
    }
    #[test]
    fn a_folder_only_covers_what_is_inside_it() {
        let p = folder_prefix("C:\\Music\\");
        assert!("c:\\music\\a.mp3".starts_with(&p));
        assert!(!"c:\\music two\\a.mp3".starts_with(&p));
    }
    #[test]
    fn an_application_id_is_a_long_number() {
        assert!(valid_id("123456789012345678"));
        assert!(!valid_id("12345"));
        assert!(!valid_id("12345678901234567x"));
    }
}
/// Smoke cases for this page.
pub mod smoke {
    use super::*;
    pub fn open(v: &mut View<'_>) {
        crate::ui::edit_info::close();
        v.go(Route::Settings);
        state().smoke_language_menu = Some(true);
    }
    pub fn ready(v: &mut View<'_>) -> bool {
        v.views.history.current == Route::Settings
            && state()
                .smoke_menu_opened
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(450))
    }
    /// The Updates panel offering a release, and Numbers beside it.
    pub fn updates(v: &mut View<'_>) {
        v.go(Route::Settings);
        let mut st = state();
        st.updates.info = Some(UpdateInfo {
            current: env!("CARGO_PKG_VERSION").into(),
            installed: true,
            published: true,
            latest: "9.9.9".into(),
            notes: "Sample notes for a release".into(),
            newer: true,
        });
        st.how_open = Some(false);
        st.smoke_language_menu = Some(false);
        st.reveal_panel = Some(6);
    }
    pub fn updates_ready(_: &mut View<'_>) -> bool {
        state().reveal_panel.is_none()
    }
    /// Your own cover server saved through Settings (a loopback address: nothing is ever sent in a self-test).
    pub fn cover_server(v: &mut View<'_>) {
        tidy();
        v.go(Route::Settings);
        let root = v.platform.root().to_path_buf();
        let mut st = state();
        st.cover_note = save_cover_server(&root, " http://127.0.0.1:9/covers/ ", "smoke-key").err();
        st.cover_address = None;
        st.cover_key = None;
        st.how_open = Some(false);
        st.reveal_panel = Some(3);
    }
    pub fn cover_server_ready(v: &mut View<'_>) -> bool {
        let saved = string_extras::cover_server::load(v.platform.root());
        let st = state();
        if let Some(why) = st.cover_note {
            crate::smoke::fail(format!("the cover server wasn't saved: {why}"));
        } else if saved.as_ref().map(|s| (s.address.as_str(), s.key.as_str()))
            != Some(("http://127.0.0.1:9/covers", "smoke-key"))
        {
            crate::smoke::fail(format!("cover-server.json holds {saved:?}"));
        }
        st.reveal_panel.is_none()
    }
    /// Settings → Phone switched on. In a self-test the link listens on 127.0.0.1 only; pairing starts once it does.
    pub fn phone(v: &mut View<'_>) {
        tidy();
        v.go(Route::Settings);
        set(v, "phoneLink", true.into());
        let mut st = state();
        st.phone_qr_drawn = false;
        st.how_open = Some(false);
        st.reveal_panel = Some(4);
    }
    pub fn phone_ready(v: &mut View<'_>) -> bool {
        use crate::integration::phone_link::LinkStatus;
        let link = &v.platform.phone_link;
        match link.status() {
            LinkStatus::Listening(a) if a.ip().is_loopback() => {}
            LinkStatus::Listening(a) => {
                crate::smoke::fail(format!("the phone link listens on {a}, not on this PC only"));
                return false;
            }
            LinkStatus::Failed(e) => {
                crate::smoke::fail(format!("the phone link didn't start: {e}"));
                return false;
            }
            _ => return false,
        }
        if link.pairing().is_none() {
            link.start_pairing();
            return false;
        }
        let st = state();
        st.reveal_panel.is_none() && st.phone_qr_drawn
    }
    struct PhoneCheck {
        first: u16,
        second: u16,
        songs: usize,
    }
    static PHONE_CHECK: Mutex<Option<Result<PhoneCheck, String>>> = Mutex::new(None);
    /// Where the self-test phone is, and since when, so a stall names its step instead of timing out unexplained.
    static PHONE_STAGE: Mutex<Option<(&'static str, Instant)>> = Mutex::new(None);
    fn stage(what: &'static str) {
        *PHONE_STAGE.lock().unwrap() = Some((what, Instant::now()));
    }
    /// A phone pairs over loopback with the code on screen, then fetches the snapshot twice: unchanged the second time.
    pub fn phone_snapshot(v: &mut View<'_>) {
        *PHONE_CHECK.lock().unwrap() = None;
        stage("starting");
        use crate::integration::phone_link::LinkStatus;
        let (Some((code, _, _)), LinkStatus::Listening(addr)) =
            (v.platform.phone_link.pairing(), v.platform.phone_link.status().clone())
        else {
            crate::smoke::fail("there's no pairing code to use".into());
            return;
        };
        std::thread::spawn(move || {
            let result = phone_check(&format!("http://{addr}"), &code);
            *PHONE_CHECK.lock().unwrap() = Some(result);
        });
    }
    fn phone_check(base: &str, code: &str) -> Result<PhoneCheck, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(5)))
            .build()
            .into();
        let e = |what: &'static str| move |e: ureq::Error| format!("{what}: {e}");
        stage("pairing");
        let mut paired = agent
            .post(format!("{base}/v1/pair"))
            .send_json(serde_json::json!({"code": code, "name": "Self-test phone"}))
            .map_err(e("pairing"))?;
        let answer: Value = paired.body_mut().read_json().map_err(e("pairing's answer"))?;
        let token = answer["token"].as_str().ok_or("no token came back")?.to_string();
        stage("the first snapshot");
        let asked = Instant::now();
        let mut first = agent
            .get(format!("{base}/v1/snapshot"))
            .header("Authorization", format!("Bearer {token}"))
            .call()
            .map_err(e("the first snapshot"))?;
        let etag = first
            .headers()
            .get("ETag")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        stage("the first snapshot's body");
        let body = first
            .body_mut()
            .with_config()
            .limit(256 << 20)
            .read_to_vec()
            .map_err(e("the first snapshot's body"))?;
        let ms = asked.elapsed().as_millis() as u64;
        let doc: Value = serde_json::from_slice(&body).map_err(|e| format!("the first snapshot's body: {e}"))?;
        let songs = doc["songs"].as_array().map_or(0, Vec::len);
        if let Some(out) = crate::smoke::out() {
            phone_numbers(out, songs, &body, ms);
        }
        stage("the second snapshot");
        let second = agent
            .get(format!("{base}/v1/snapshot"))
            .header("Authorization", format!("Bearer {token}"))
            .header("If-None-Match", &etag)
            .call()
            .map_err(e("the second snapshot"))?;
        Ok(PhoneCheck {
            first: first.status().as_u16(),
            second: second.status().as_u16(),
            songs,
        })
    }
    /// `phone-snapshot.json` in the self-test's output: the library's size as the phone gets it (as sent, and
    /// gzipped as the hub sends it to a phone that asks), and how long the first fetch took over loopback.
    pub(super) fn phone_numbers(out: &std::path::Path, songs: usize, body: &[u8], ms: u64) {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let gzip = gz.write_all(body).and_then(|()| gz.finish()).map_or(0, |z| z.len());
        let numbers = serde_json::json!({"songs": songs, "bytes": body.len(), "gzipBytes": gzip, "fetchMs": ms});
        let _ = std::fs::write(
            out.join("phone-snapshot.json"),
            serde_json::to_vec_pretty(&numbers).unwrap_or_default(),
        );
    }
    pub fn phone_snapshot_ready(v: &mut View<'_>) -> bool {
        // Looked at, never taken: the case asks again each frame until its screenshot, and that can be well after
        // the phone has finished.
        let check = PHONE_CHECK.lock().unwrap();
        let Some(result) = check.as_ref() else {
            if let Some((what, since)) = *PHONE_STAGE.lock().unwrap()
                && since.elapsed() > Duration::from_secs(10)
            {
                crate::smoke::fail(format!("the phone is stuck at {what}"));
            }
            return false;
        };
        let want = v.s.models.songs.len();
        match result {
            Err(e) => crate::smoke::fail(format!("the phone's requests failed: {e}")),
            Ok(c) if (c.first, c.second, c.songs) != (200, 304, want) => crate::smoke::fail(format!(
                "the phone got {} then {} with {} songs; wanted 200, then 304, with {want}",
                c.first, c.second, c.songs
            )),
            Ok(_) if !v.platform.phone_link.phones().iter().any(|p| p.name == "Self-test phone") => {
                crate::smoke::fail("the paired phone isn't in Settings' list".into())
            }
            Ok(_) => {}
        }
        true
    }
    pub fn tidy() {
        let mut st = state();
        st.updates = Default::default();
        st.how_open = None;
    }
    static LOOK_AT: Mutex<Option<Instant>> = Mutex::new(None);
    /// Settings → Look, with whatever look the test profile has (a planted `look\look.css` shows its tint, logo and
    /// background here and on every page before).
    pub fn look(v: &mut View<'_>) {
        tidy();
        v.go(Route::Settings);
        state().reveal_look = 6;
        *LOOK_AT.lock().unwrap() = Some(Instant::now());
    }
    /// Once the look matches the switch, its pictures are on screen and the scroll has come to rest.
    pub fn look_ready(v: &mut View<'_>) -> bool {
        let on = v.s.setting("look").as_bool().unwrap_or(true);
        v.views.history.current == Route::Settings
            && state().reveal_look == 0
            && LOOK_AT
                .lock()
                .unwrap()
                .is_some_and(|t| t.elapsed() > Duration::from_millis(700))
            && crate::theme::look::settled(on)
    }
}
