//! Song-specific local stem mixing. Only a deliberate Split starts model inference.
mod files;
mod room;
use crate::{
    playback::Session,
    route::Route,
    ui as widgets,
    view::{Overlay, View},
};
use egui::{Align2, Color32, Pos2, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use files::Progress;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering, mpsc},
    time::Duration,
};
use string_audio::{
    Player, Status,
    stems::{Binding, Mix, NAMES, RATE, Stems},
};
const ORDER: [usize; 6] = [3, 0, 1, 4, 5, 2];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Controls {
    gain: [f32; 6],
    pan: [f32; 6],
    mute: [bool; 6],
    solo: [bool; 6],
    eq: [f32; 3],
    width: f32,
    space: f32,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            gain: [1.; 6],
            pan: [0.; 6],
            mute: [false; 6],
            solo: [false; 6],
            eq: [0.; 3],
            width: 1.,
            space: 0.,
        }
    }
}
impl Controls {
    fn valid(&self) -> bool {
        self.gain.iter().all(|v| (0.0..=1.5).contains(v))
            && self.pan.iter().all(|v| v.abs() <= 1.)
            && self.eq.iter().all(|v| v.abs() <= 9.)
            && (0.0..=2.).contains(&self.width)
            && (0.0..=1.).contains(&self.space)
    }
    fn heard(&self, i: usize) -> bool {
        !self.mute[i] && (!self.solo.contains(&true) || self.solo[i])
    }
    fn mix(&self, bypass: bool) -> Mix {
        let levels = std::array::from_fn(|c| {
            let i = c / 2;
            if !self.heard(i) {
                return 0.;
            }
            let pan = if c % 2 == 0 {
                self.pan[i]
            } else {
                -self.pan[i]
            };
            self.gain[i] * (1. - pan.max(0.)).sqrt()
        });
        Mix {
            levels,
            eq: self.eq.map(|v| 10f32.powf(v / 20.)),
            width: self.width,
            space: self.space,
            original: bypass || *self == Self::default(),
        }
    }
    fn focus(&mut self, i: usize) {
        let on = self.solo[i] && self.solo.iter().filter(|&&x| x).count() == 1;
        self.solo = [false; 6];
        if !on {
            self.solo[i] = true;
            self.mute[i] = false;
        }
    }
}
struct Loaded {
    /// Streamed from the checked cache file; only a small window is ever in memory.
    frames: Arc<Stems>,
    /// Each stem's mean energy every `files::METER` frames, for the meter.
    levels: Vec<[f32; 6]>,
    settings: PathBuf,
    cached: bool,
    controls: Option<Controls>,
}
struct Task {
    id: String,
    title: String,
    create: bool,
    rx: mpsc::Receiver<Result<Option<Loaded>, String>>,
    progress: Arc<Progress>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}
#[derive(Default)]
pub struct Studio {
    id: String,
    controls: Controls,
    alternate: Controls,
    bank_b: bool,
    original: bool,
    effects: bool,
    pan_mode: bool,
    task: Option<Task>,
    loaded: Option<Loaded>,
    checked: bool,
    edited: bool,
    preset_pending: bool,
    published: Option<(u64, Mix)>,
    exporting: Option<mpsc::Receiver<Result<PathBuf, String>>>,
    message: String,
    output: Option<PathBuf>,
    meters: [f32; 6],
    // Keep the simulated job open only for the muted offscreen progress check.
    smoke_sender: Option<mpsc::Sender<Result<Option<Loaded>, String>>>,
}
impl Studio {
    pub(crate) fn smoke_progress(&mut self, muted: bool) {
        if !muted || crate::smoke::out().is_none() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.smoke_sender = Some(tx);
        let progress = Arc::new(Progress::default());
        progress.update(730, 1000);
        self.loaded = None;
        self.controls.gain[3] = 0.;
        self.task = Some(Task {
            id: self.id.clone(),
            title: "Test split".into(),
            create: true,
            rx,
            progress,
        });
    }
    pub(crate) fn smoke_mix(&mut self, muted: bool) {
        if let Some(out) = crate::smoke::out()
            && muted
        {
            self.task = None;
            self.smoke_sender = None;
            self.controls = Default::default();
            let audio = vec![[0; 12]; RATE as usize * 3];
            self.loaded = Some(Loaded {
                levels: files::summary(&audio),
                frames: Arc::new(Stems::from(audio)),
                settings: out.join("fixture.json"),
                cached: true,
                controls: None,
            });
            self.controls.focus(3);
            self.effects = true;
        }
    }
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }
    pub fn awake(&self) -> bool {
        !self.id.is_empty() || self.busy() || self.exporting.is_some()
    }
    pub fn badge(&self) -> &'static str {
        if self.task.as_ref().is_some_and(|j| j.create) {
            "…"
        } else if self.published.is_some_and(|(_, m)| !m.original) {
            "ON"
        } else {
            ""
        }
    }
    fn start(&mut self, s: &Session, root: &Path, ctx: &egui::Context, create: bool) {
        let Some(song) = s.current() else { return };
        let source = string_core::library::native_path(&song.path);
        let dir = root.join("Isolator");
        let progress = Arc::new(Progress {
            estimated_frames: (song.duration * RATE as f64) as u64,
            ..Default::default()
        });
        let worker = progress.clone();
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        self.checked = true;
        self.message.clear();
        if std::thread::Builder::new()
            .name("string-isolator".into())
            .spawn(move || {
                let result = files::load(&source, &dir, create, &worker).map_err(|e| e.to_string());
                let _ = tx.send(result);
                wake.request_repaint();
            })
            .is_err()
        {
            self.message = "Could not start the local worker".into();
            return;
        }
        self.task = Some(Task {
            id: song.id.as_str().to_owned(),
            title: song.title.to_string(),
            rx,
            progress,
            create,
        });
    }
    fn publish(&mut self, p: &Player, s: &Session, st: Status, ctx: &egui::Context) {
        if s.previewing() {
            return;
        }
        if let Some(l) = &self.loaded
            && let Some(key) = st.key
            && s.bar_song(st).is_some_and(|song| song.id == self.id)
        {
            // Keep the loop's start in memory, so every jump back plays at once.
            l.frames.pin_loop(
                s.loop_for(&self.id)
                    .map(|lp| (lp.start.max(0.) * RATE as f64) as usize),
            );
            let mix = self.controls.mix(self.original);
            if self.published != Some((key, mix)) {
                // Until the current and next blocks are ready, the original
                // keeps playing. Never wait on the audio or UI thread.
                if !mix.original
                    && self
                        .published
                        .is_none_or(|(k, old)| k != key || old.original)
                    && !l
                        .frames
                        .prepare((st.position.max(0.) * RATE as f64) as usize)
                {
                    ctx.request_repaint_after(Duration::from_millis(5));
                    return;
                }
                p.set_stems(Some(Binding {
                    frames: l.frames.clone(),
                    key,
                    mix,
                }));
                self.published = Some((key, mix));
            }
        }
    }
    pub fn tick(
        &mut self,
        s: &Session,
        p: &Player,
        st: Status,
        ctx: &egui::Context,
        root: &Path,
        visible: bool,
    ) {
        let current = s.current().map_or("", |x| x.id.as_str());
        if self.id != current {
            if self.published.take().is_some() {
                p.set_stems(None);
            }
            self.id = current.into();
            self.checked = false;
            self.edited = false;
            self.preset_pending = false;
            // A new song should not wait on an obsolete cache read. A user
            // requested split continues in the background for reuse.
            if self
                .task
                .as_ref()
                .is_some_and(|t| !t.create && t.id != current)
            {
                self.task = None;
            }
            self.loaded = None;
            self.controls = Default::default();
            self.alternate = Default::default();
            self.bank_b = false;
            self.original = false;
            self.message.clear();
            self.meters = [0.; 6];
        }
        if let Some(t) = &self.task {
            match t.rx.try_recv() {
                Ok(result) => {
                    let same = t.id == current;
                    let created = t.create;
                    let canceled = t.progress.cancel.load(Ordering::Relaxed);
                    self.task = None;
                    let preset = std::mem::take(&mut self.preset_pending);
                    match result {
                        _ if canceled => self.message = "Separation canceled".into(),
                        Ok(Some(l)) if same => {
                            if !self.edited
                                && !self.bank_b
                                && self.controls == Controls::default()
                                && let Some(c) = l.controls.clone()
                            {
                                self.controls = c;
                                self.message = "Saved mix loaded".into();
                            }
                            self.loaded = Some(l);
                        }
                        Ok(Some(l)) => {
                            self.message = if l.cached {
                                "Previous song separated. Play it again to mix."
                            } else {
                                "Cache full. Stay on the song while it splits."
                            }
                            .into();
                        }
                        Ok(None) if !created && same && preset && !s.previewing() => {
                            self.start(s, root, ctx, true)
                        }
                        Ok(None) if created => self.message = "Separation canceled".into(),
                        Err(e) if same || created => self.message = e,
                        _ => {}
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.task = None;
                    self.preset_pending = false;
                    self.message = "Could not finish separation".into();
                }
                Err(_) => ctx.request_repaint_after(Duration::from_millis(220)),
            }
        }
        if visible
            && !current.is_empty()
            && !self.checked
            && self.task.is_none()
            && self.loaded.is_none()
        {
            self.start(s, root, ctx, false);
        }
        if let Some(rx) = &self.exporting {
            match rx.try_recv() {
                Ok(Ok(path)) => {
                    self.output = Some(path);
                    self.exporting = None;
                    self.message = "Mix exported".into();
                }
                Ok(Err(msg)) => {
                    self.message = msg;
                    self.exporting = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.exporting = None;
                    self.message = "Export failed".into();
                }
                _ => {}
            }
        }
        if self.loaded.as_ref().is_some_and(|l| l.frames.failed()) {
            // A block couldn't be read back as checked. The player already went back to the
            // original; let go of the split.
            self.loaded = None;
            if self.published.take().is_some() {
                p.set_stems(None);
            }
            self.message = "Cached audio is damaged. Split the song again.".into();
        }
        self.publish(p, s, st, ctx);
    }
    fn export(&mut self, song: &crate::model::Song, root: &Path, ctx: &egui::Context) {
        let Some(loaded) = &self.loaded else { return };
        let audio = loaded.frames.clone();
        let title = song.title.clone();
        let source = string_core::library::native_path(&song.path);
        let settings = loaded.settings.clone();
        let mix = self.controls.mix(false);
        let folder = root.join("Isolator");
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        self.message.clear();
        self.output = None;
        if std::thread::Builder::new()
            .name("string-wave-export".into())
            .spawn(move || {
                let _ = tx.send(
                    files::export(&folder, &title, audio, mix, Some((&source, &settings)))
                        .map_err(|e| e.to_string()),
                );
                wake.request_repaint();
            })
            .is_ok()
        {
            self.exporting = Some(rx);
        } else {
            self.message = "Could not start export".into();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn install_pending(cancel: bool) -> Studio {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        progress.cancel.store(cancel, Ordering::Relaxed);
        let mut s = Studio {
            id: "a.wav".into(),
            checked: true,
            task: Some(Task {
                id: "a.wav".into(),
                title: "Test".into(),
                create: true,
                rx,
                progress,
            }),
            ..Default::default()
        };
        s.controls.gain[3] = 0.;
        assert!(
            tx.send(Ok(Some(Loaded {
                frames: Arc::new(Stems::from(vec![[0; 12]])),
                levels: vec![[0.; 6]],
                cached: true,
                settings: Default::default(),
                controls: Some(Controls::default())
            })))
            .is_ok()
        );
        let (player, session) = world();
        s.tick(
            &session,
            &player,
            Status::default(),
            &egui::Context::default(),
            Path::new(""),
            false,
        );
        s
    }
    /// A muted player and a session playing "a.wav".
    fn world() -> (Player, Session) {
        struct Quiet;
        impl string_audio::Host for Quiet {
            fn next_after(&mut self, _: &string_audio::Track) -> Option<string_audio::Track> {
                None
            }
            fn event(&mut self, _: string_audio::Event) {}
        }
        let player = Player::new(
            string_audio::Config {
                muted: true,
                ..Default::default()
            },
            Quiet,
        );
        let mut lib = string_core::library::Library::default();
        lib.tracks.push(
            serde_json::from_value(serde_json::json!({"path":"a.wav","duration":4})).unwrap(),
        );
        let mut session = Session::new(Default::default(), Default::default(), lib);
        assert!(session.state.queue.play_ids(
            &["a.wav"],
            0,
            serde_json::json!({}),
            &session.models.catalog
        ));
        (player, session)
    }
    #[test]
    fn a_damaged_split_goes_back_to_the_original_with_a_message() {
        struct Damaged;
        impl string_audio::stems::Store for Damaged {
            fn read_block(
                &self,
                _: usize,
                _: &mut [string_audio::stems::Frame],
            ) -> std::io::Result<()> {
                Err(std::io::Error::other("damaged"))
            }
        }
        let stems = Arc::new(Stems::stream(RATE as usize, Arc::new(Damaged)).unwrap());
        stems.prefetch(0);
        let begin = std::time::Instant::now();
        while !stems.failed() {
            assert!(begin.elapsed() < Duration::from_secs(20), "never failed");
            std::thread::sleep(Duration::from_millis(1));
        }
        let (player, session) = world();
        let mut s = Studio {
            id: "a.wav".into(),
            checked: true,
            loaded: Some(Loaded {
                frames: stems,
                levels: vec![[0.; 6]],
                cached: true,
                settings: Default::default(),
                controls: None,
            }),
            ..Default::default()
        };
        s.tick(
            &session,
            &player,
            Status::default(),
            &egui::Context::default(),
            Path::new(""),
            false,
        );
        assert!(s.loaded.is_none());
        assert!(s.message.contains("damaged"));
    }
    #[test]
    fn the_meter_reads_the_same_from_the_summary_as_from_the_frames() {
        // The same energy in every frame: the old sampled sum and the summary agree.
        let mut audio = vec![[0i16; 12]; 5000];
        for (n, f) in audio.iter_mut().enumerate() {
            let sign = if n % 2 == 0 { 1 } else { -1 };
            for (c, v) in f.iter_mut().enumerate() {
                *v = sign * 1000 * (c as i16 + 1);
            }
        }
        let old = |position: f64| {
            let mut rms = [0f32; 6];
            let start = (position * RATE as f64) as usize;
            for f in audio.iter().skip(start).take(2048).step_by(16) {
                for i in 0..6 {
                    for j in 0..2 {
                        rms[i] += (f[2 * i + j] as f32 / 32768.).powi(2);
                    }
                }
            }
            rms.map(|v| (v.sqrt() * 0.75).sqrt().min(1.))
        };
        let l = Loaded {
            levels: files::summary(&audio),
            frames: Arc::new(Stems::from(audio.clone())),
            cached: true,
            settings: Default::default(),
            controls: None,
        };
        for position in [0., 0.01, 4000. / 44100., 4990. / 44100., 1.] {
            let start = (position * RATE as f64) as usize;
            let (a, b) = (
                fallback_levels(&l, start, (start + 2048).min(l.frames.len())),
                old(position),
            );
            for (x, y) in a.iter().zip(&b) {
                assert!((x - y).abs() < 1e-4, "{position}: {a:?} vs {b:?}");
            }
        }
    }
    #[test]
    fn the_meter_matches_the_original_on_rapid_transients() {
        // Sharp transients between sampled frames must not change the meter.
        let mut audio = vec![[0i16; 12]; 5000];
        for (n, f) in audio.iter_mut().enumerate() {
            let sign = if n % 2 == 0 { 1 } else { -1 };
            for (c, v) in f.iter_mut().enumerate() {
                *v = sign * ((n * 37 + c * 11) % 900) as i16;
            }
        }
        let old = |position: f64| {
            let mut rms = [0f32; 6];
            let start = (position * RATE as f64) as usize;
            for f in audio.iter().skip(start).take(2048).step_by(16) {
                for i in 0..6 {
                    for j in 0..2 {
                        rms[i] += (f[2 * i + j] as f32 / 32768.).powi(2);
                    }
                }
            }
            rms.map(|v| (v.sqrt() * 0.75).sqrt().min(1.))
        };
        let l = Loaded {
            levels: files::summary(&audio),
            frames: Arc::new(Stems::from(audio.clone())),
            cached: true,
            settings: Default::default(),
            controls: None,
        };
        for position in [0., 0.01, 4000. / 44100., 4990. / 44100., 1.] {
            let (a, b) = (levels_at(&l, position), old(position));
            assert_eq!(a, b);
        }
    }
    #[test]
    fn audit42_pending_edit_beats_saved_mix() {
        let s = install_pending(false);
        assert!(s.loaded.is_some());
        assert_eq!(s.controls.gain[3], 0.);
    }
    #[test]
    fn audit42_cancel_between_completion_and_ui_poll_wins() {
        assert!(install_pending(true).loaded.is_none());
    }
    #[test]
    fn solo_and_mute_are_independent_and_neutral_bypasses() {
        let mut c = Controls::default();
        assert!(c.mix(false).original);
        c.focus(3);
        assert_eq!(
            c.mix(false).levels,
            [0., 0., 0., 0., 0., 0., 1., 1., 0., 0., 0., 0.]
        );
        c.focus(3);
        c.mute[3] = true;
        assert_eq!(c.mix(false).levels[6], 0.);
        c.pan[1] = 1.;
        assert_eq!(c.mix(false).levels[2], 0.);
        assert!(c.mix(true).original);
    }
}

fn gray(x: u8) -> Color32 {
    Color32::from_gray(x)
}
fn box_at(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn btn(ui: &mut Ui, r: Rect, label: &str, on: bool, hint: &str) -> bool {
    // Switched on is a step up in grey, not a white block.
    let look = if on {
        [(46, 64), (151, 206), (240, 255)]
    } else {
        [(13, 35), (47, 115), (217, 217)]
    };
    plate(ui, r, label, look, hint)
}
/// The page's one main button (Split song, Choose song): dark, with a lit edge.
fn main_btn(ui: &mut Ui, r: Rect, label: &str, hint: &str) -> bool {
    plate(ui, r, label, [(20, 40), (172, 252), (240, 255)], hint)
}
/// A button whose fill, edge and words are each a grey at rest and one under the pointer.
fn plate(ui: &mut Ui, r: Rect, label: &str, look: [(u8, u8); 3], hint: &str) -> bool {
    let response = widgets::hit(ui, r, ("iso", label, r.center().x.round() as i32), label)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.12);
    let [fill, edge, ink] =
        look.map(|(rest, lit)| gray(rest + (hover * f32::from(lit - rest)) as u8));
    let p = ui.painter();
    p.rect(r, 2., fill, Stroke::new(1., edge), StrokeKind::Inside);
    widgets::spaced(
        p,
        r.shrink(1.),
        label,
        "HUD",
        if r.width() < 37. { 9. } else { 10. },
        0.4,
        ink,
        Align2::CENTER_CENTER,
    );
    response.clicked()
}
fn slider(ui: &mut Ui, r: Rect, id: usize, value: &mut f32, min: f32, max: f32, reset: f32) {
    let resp = ui
        .interact(
            r,
            ui.scope_id().with(("stem-slider", id)),
            egui::Sense::click_and_drag(),
        )
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
        .on_hover_text("Drag to adjust · Double-click to reset");
    let x0 = r.left() + 5.;
    let len = (r.width() - 10.).max(1.);
    if resp.double_clicked() {
        *value = reset;
    } else if (resp.clicked() || resp.dragged())
        && let Some(pt) = resp.interact_pointer_pos()
    {
        let x = (pt.x - x0).clamp(0., len);
        *value = if (x - len * (reset - min) / (max - min)).abs() < 2.5 {
            reset
        } else {
            ((min + (max - min) * x / len) * 100.).round() / 100.
        };
    }
    let p = ui.painter();
    let y = r.center().y;
    let x = |a: f32| x0 + len * (a - min) / (max - min);
    p.line_segment([pos2(x0, y), pos2(x0 + len, y)], Stroke::new(3., gray(48)));
    p.line_segment(
        [pos2(x(0.), y), pos2(x(*value), y)],
        Stroke::new(2., gray(206)),
    );
    p.line_segment(
        [pos2(x(reset), y - 4.), pos2(x(reset), y + 4.)],
        Stroke::new(1., gray(138)),
    );
    let pt = pos2(x(*value), y);
    p.circle_filled(
        pt,
        if resp.hovered() || resp.dragged() {
            9.
        } else {
            6.
        },
        Color32::from_white_alpha(32),
    );
    p.circle_filled(pt, 4., gray(245));
}
/// Preserve the original sample positions and arithmetic, including partial
/// windows near the end. Only use the verified summary during a read miss.
fn levels_at(l: &Loaded, position: f64) -> [f32; 6] {
    let mut rms = [0f32; 6];
    let start = (position * RATE as f64) as usize;
    let end = start.saturating_add(2048).min(l.frames.len());
    for index in (start..end).step_by(16) {
        let Some(f) = l.frames.buffered_frame(index) else {
            return fallback_levels(l, start, end);
        };
        for i in 0..6 {
            for j in 0..2 {
                rms[i] += (f[2 * i + j] as f32 / 32768.).powi(2);
            }
        }
    }
    rms.map(|v| (v.sqrt() * 0.75).sqrt().min(1.))
}
fn fallback_levels(l: &Loaded, start: usize, end: usize) -> [f32; 6] {
    let mut rms = [0f32; 6];
    if start < end
        && let Some(blocks) = l
            .levels
            .get(start / files::METER..=(end - 1) / files::METER)
    {
        let taken = (end - start).div_ceil(16) as f32 / blocks.len() as f32;
        for block in blocks {
            for (v, e) in rms.iter_mut().zip(block) {
                *v += e * taken;
            }
        }
    }
    rms.map(|v| (v.sqrt() * 0.75).sqrt().min(1.))
}
fn meter(studio: &mut Studio, st: Status, viz: &crate::viz::Viz, dt: f32) {
    let mut rms = [0f32; 6];
    if st.playing {
        if let Some(l) = &studio.loaded {
            // The bypassed processor sleeps. Only the visible meter needs
            // current samples then. This hint does no disk work on the UI.
            if studio.published.is_none_or(|(_, mix)| mix.original) {
                l.frames
                    .prefetch((st.position.max(0.) * RATE as f64) as usize);
            }
            rms = levels_at(l, st.position);
        } else {
            for (i, v) in rms.iter_mut().enumerate() {
                *v = viz.level[i * viz.level.len() / 6].clamp(0., 1.);
            }
        }
    }
    for (m, v) in studio.meters.iter_mut().zip(rms) {
        *m += (v - *m) * (1. - (-dt * if v > *m { 27. } else { 6. }).exp());
    }
}
pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    let h = ui.available_height();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let narrow = ui.available_width() < 710.;
            let short = h < 455.;
            // Leave the status text and presets above the player, even at 820 x 520.
            let (_, all) = ui.allocate_space(vec2(ui.available_width(), h.max(350.)));
            let w = all.width();
            let x = all.left();
            let y = all.top();
            let right = all.right();
            let song = v.s.current();
            let root = v.platform.root();
            let mut choose = false;
            let mut lyrics = false;
            let studio = &mut v.views.isolator;
            // Transport commands and the audio thread can advance the queue
            // between logic and painting. Never label or export A as song B.
            if studio.id!=song.map_or("",|song|song.id.as_str()){
                ui.ctx().request_repaint();
                return;
            }
            let ready = studio.loaded.is_some();
            let busy = studio.busy();
            let preview = v.s.previewing();
            let p = ui.painter().clone();
            let mut start = false;
            let mut title_end = right;
            if song.is_none() && !busy {
                choose = main_btn(
                    ui,
                    box_at(right - 118., y + 3., 118., 30.),
                    "CHOOSE SONG",
                    "Open Songs",
                );
                title_end -= 128.;
            } else if ready && song.is_some() {
                let mut end = right;
                for (i, (label, hint)) in [
                    (
                        if studio.exporting.is_some() {
                            "WRITING…"
                        } else {
                            "EXPORT WAV"
                        },
                        "Save this mix as a new stereo WAV file",
                    ),
                    (
                        "SAVE MIX",
                        "Remember this mix next time this song opens in Isolator",
                    ),
                    (
                        if studio.original {
                            "HEAR MIX"
                        } else {
                            "ORIGINAL"
                        },
                        "Compare the original recording with your mix",
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let len = if narrow { 79. } else { 96. };
                    end -= len;
                    if btn(
                        ui,
                        box_at(end, y + 3., len, 30.),
                        label,
                        i == 2 && studio.original,
                        hint,
                    ) {
                        match i {
                            0 if studio.exporting.is_none() => {
                                studio.export(song.unwrap(), root, ui.ctx())
                            }
                            1 => {
                                studio.message = if files::write_mix(
                                    &studio.loaded.as_ref().unwrap().settings,
                                    &studio.controls,
                                )
                                .is_ok()
                                {
                                    "Mix saved for this song"
                                } else {
                                    "Could not save mix"
                                }
                                .into()
                            }
                            2 => studio.original = !studio.original,
                            _ => {}
                        }
                    }
                    end -= 6.;
                }
                title_end = end;
            } else if let Some(t) = &studio.task {
                if t.create {
                    if btn(
                        ui,
                        box_at(right - 86., y + 3., 86., 30.),
                        "CANCEL",
                        false,
                        "Stop separation and discard unfinished audio",
                    ) {
                        t.progress.cancel.store(true, Ordering::Relaxed);
                    }
                    title_end -= 98.;
                    let percent=t.progress.percent.load(Ordering::Relaxed);
                    let txt=if t.progress.cancel.load(Ordering::Relaxed){
                        "CANCELING".to_owned()
                    }else if percent==u32::MAX{ "SPLITTING…".into() }else if studio.id!=t.id{
                        format!("PREVIOUS SONG   {percent}%")
                    }else if narrow{
                        format!("SPLITTING   {percent}%")
                    }else{
                        format!("SPLITTING   {percent}%    /    ORIGINAL AUDIO")
                    };
                    let width=if narrow{164.}else{282.};
                    title_end-=width;
                    let area=box_at(title_end,y+3.,width,30.);
                    p.rect(area,2.,gray(14),Stroke::new(1.,gray(54)),StrokeKind::Inside);
                    p.rect_filled(box_at(area.left(),area.bottom()-2.,area.width()*(if percent<=99 {percent}else{0}) as f32/100.,2.),0.,gray(238));
                    widgets::spaced(&p,area,&txt,"HUD",10.5,0.8,gray(240),Align2::CENTER_CENTER);
                    title_end-=12.;
                }
            } else if !preview {
                start = main_btn(
                    ui,
                    box_at(right - 120., y + 3., 120., 30.),
                    "SPLIT SONG",
                    "Separate six parts on this PC. Original file stays intact.",
                );
                title_end -= 132.;
            }
            let full_title = narrow || title_end - x < 420.;
            let title_w = if full_title { title_end - x } else { 206. };
            widgets::spaced(
                &p,
                box_at(x, y, title_w, 36.),
                "ISOLATOR",
                "HUD",
                if narrow { 16. } else { 21. },
                if narrow { 3. } else { 5. },
                gray(242),
                Align2::LEFT_CENTER,
            );
            if !full_title && let Some(s) = song {
                widgets::label(
                    &p,
                    box_at(x + title_w, y, title_end - x - title_w - 8., 36.),
                    &format!("{}   /   {}", s.artist, s.title),
                    "Medium",
                    13.,
                    gray(178),
                );
            }
            let sy = y + 47.;
            let bar = all.bottom() - if narrow { 88. } else { 55. };
            let bottom = bar - if short { 106. } else { 143. };
            let scene = box_at(x, sy, w, bottom - sy);
            meter(studio, v.st, v.viz, ui.input(|i| i.stable_dt));
            let before = studio.controls.clone();
            if let Some(i) = room::paint(
                ui,
                scene,
                studio.meters,
                &studio.controls,
                v.st.position as f32,
                ready,
            ) {
                studio.controls.focus(i);
            }
            if let Some(t) = &studio.task
                && t.create
            {
                let percent = t.progress.percent.load(Ordering::Relaxed);
                let percent=if percent<=99{percent}else{0};
                p.rect_filled(
                    box_at(x, scene.bottom() - 3., w * percent as f32 / 100., 3.),
                    0.,
                    gray(244),
                );
            }
            let cell = w / 6.;
            for (j, i) in ORDER.into_iter().enumerate() {
                let left = x + cell * j as f32;
                let selected = studio.controls.solo[i] && !studio.controls.mute[i];
                if j > 0 {
                    p.vline(left, bottom + 10. ..=bar - 12., Stroke::new(1., gray(34)));
                }
                let col = box_at(
                    left,
                    bottom + if short { 1. } else { 6. },
                    cell,
                    if short { 20. } else { 26. },
                );
                let resp = widgets::hit(ui, col, ("channel", i), NAMES[i])
                    .on_hover_text("Focus on this part");
                if resp.clicked() {
                    studio.controls.focus(i);
                }
                let name = NAMES[i].to_uppercase();
                let bright = if resp.hovered() || selected {
                    255
                } else if studio.controls.heard(i) {
                    224
                } else {
                    111
                };
                widgets::spaced(
                    &p,
                    col,
                    &name,
                    "HUD",
                    if narrow { 10. } else { 12. },
                    if narrow { 0.9 } else { 2. },
                    gray(bright),
                    Align2::CENTER_CENTER,
                );
                if studio.effects {
                    continue;
                }
                let pad = (cell * 0.1).clamp(4., 25.);
                let pan = studio.pan_mode;
                let a = if pan {
                    &mut studio.controls.pan[i]
                } else {
                    &mut studio.controls.gain[i]
                };
                slider(
                    ui,
                    box_at(
                        left + pad,
                        bottom + if short { 38. } else { 56. },
                        cell - 2. * pad,
                        if short { 24. } else { 30. },
                    ),
                    i,
                    a,
                    if pan { -1. } else { 0. },
                    if pan { 1. } else { 1.5 },
                    if pan { 0. } else { 1. },
                );
                let val = if !pan {
                    format!("{:.0}%", *a * 100.)
                } else if *a == 0. {
                    "CENTER".into()
                } else {
                    format!("{} {:.0}", if *a < 0. { "L" } else { "R" }, a.abs() * 100.)
                };
                widgets::spaced(
                    &p,
                    box_at(
                        left,
                        bottom + if short { 21. } else { 31. },
                        cell,
                        if short { 16. } else { 21. },
                    ),
                    &val,
                    "Mono",
                    12.,
                    0.,
                    gray(bright),
                    Align2::CENTER_CENTER,
                );
                let bw = ((cell - 2. * pad - 4.) * 0.5).min(62.);
                let cx = col.center().x;
                if btn(
                    ui,
                    box_at(
                        cx - bw - 2.,
                        bottom + if short { 66. } else { 93. },
                        bw,
                        27.,
                    ),
                    "MUTE",
                    studio.controls.mute[i],
                    "Silence just this part",
                ) {
                    studio.controls.mute[i] ^= true;
                    if studio.controls.mute[i] {
                        studio.controls.solo[i] = false;
                    }
                }
                if btn(
                    ui,
                    box_at(cx + 2., bottom + if short { 66. } else { 93. }, bw, 27.),
                    "SOLO",
                    studio.controls.solo[i],
                    "Hear only soloed parts. You can solo several together.",
                ) {
                    studio.controls.solo[i] ^= true;
                    if studio.controls.solo[i] {
                        studio.controls.mute[i] = false;
                    }
                }
            }
            if studio.effects {
                let c = &mut studio.controls;
                for (i, name) in ["LOW", "MID", "HIGH", "WIDTH", "ROOM"].iter().enumerate() {
                    let width = w / 5.;
                    let l = x + i as f32 * width;
                    let (a, min, max, def) = match i {
                        0..=2 => (&mut c.eq[i], -9., 9., 0.),
                        3 => (&mut c.width, 0., 2., 1.),
                        _ => (&mut c.space, 0., 1., 0.),
                    };
                    p.rect_filled(
                        box_at(
                            l,
                            bottom + if short { 23. } else { 36. },
                            width,
                            bar - bottom - if short { 27. } else { 40. },
                        ),
                        0.,
                        gray(8),
                    );
                    slider(
                        ui,
                        box_at(
                            l + 10.,
                            bottom + if short { 47. } else { 74. },
                            width - 20.,
                            if short { 24. } else { 30. },
                        ),
                        10 + i,
                        a,
                        min,
                        max,
                        def,
                    );
                    let value = if i < 3 {
                        format!("{:+.1} dB", *a)
                    } else {
                        format!("{:.0}%", *a * 100.)
                    };
                    widgets::spaced(
                        &p,
                        box_at(
                            l,
                            bottom + if short { 24. } else { 44. },
                            width,
                            if short { 21. } else { 24. },
                        ),
                        name,
                        "HUD",
                        11.,
                        1.,
                        gray(232),
                        Align2::CENTER_CENTER,
                    );
                    widgets::spaced(
                        &p,
                        box_at(l, bottom + if short { 73. } else { 105. }, width, 20.),
                        &value,
                        "Mono",
                        11.,
                        0.,
                        gray(204),
                        Align2::CENTER_CENTER,
                    );
                }
            }
            let mut left = x;
            for (k, (name, bw, hint, on)) in [
                (
                    "LEVEL",
                    60.,
                    "Adjust volume per part",
                    !studio.effects && !studio.pan_mode,
                ),
                (
                    "PAN",
                    47.,
                    "Position each part left or right",
                    !studio.effects && studio.pan_mode,
                ),
                (
                    "EFFECTS",
                    70.,
                    "Tone, stereo width and room ambience",
                    studio.effects,
                ),
                ("A", 29., "Switch to mix A", !studio.bank_b),
                ("B", 29., "Switch to mix B", studio.bank_b),
                ("RESET", 57., "Reset the selected mix", false),
            ]
            .into_iter()
            .enumerate()
            {
                if k == 3 || k == 5 {
                    left += 9.;
                }
                if btn(ui, box_at(left, bar, bw, 26.), name, on, hint) {
                    match k {
                        0..=2 => {
                            studio.effects = k == 2;
                            studio.pan_mode = k == 1;
                        }
                        3 | 4 if !on => {
                            std::mem::swap(&mut studio.controls, &mut studio.alternate);
                            studio.bank_b = !studio.bank_b;
                            studio.edited=true;
                            studio.original = false;
                        }
                        5 => {
                            studio.controls = Default::default();
                            studio.edited=true;
                            studio.preset_pending=false;
                            studio.original = false;
                        }
                        _ => {}
                    }
                }
                left += bw + 4.;
            }
            let mut end = right;
            let row = bar + if narrow { 33. } else { 0. };
            for (k, (name, bw, hint)) in [
                ("LYRICS", 62., "Open song lyrics"),
                ("RHYTHM", 70., "Drums and bass"),
                ("INSTRUMENTAL", 113., "Everything except vocals"),
                ("VOCALS", 68., "Just the lead and backing vocals"),
            ]
            .into_iter()
            .enumerate()
            {
                end -= bw;
                if btn(ui, box_at(end, row, bw, 26.), name, false, hint) {
                    if k == 0 {
                        lyrics = song.is_some();
                        choose = song.is_none();
                    } else {
                        studio.controls = Default::default();
                        match k {
                            1 => {
                                studio.controls.solo[0] = true;
                                studio.controls.solo[1] = true;
                            }
                            2 => studio.controls.mute[3] = true,
                            _ => studio.controls.solo[3] = true,
                        }
                        studio.original = false;
                        studio.edited=true;
                        if !ready && !preview && studio.task.as_ref().is_some_and(|t|!t.create && t.id==studio.id){
                            studio.preset_pending=true;
                        }
                        if !ready && !busy && !preview {
                            start = song.is_some();
                            choose = song.is_none();
                        }
                    }
                }
                end -= 4.;
            }
            if studio.controls != before {
                studio.edited=true;
                studio.original = false;
                studio.message.clear();
            }
            if start {
                studio.start(v.s, root, ui.ctx(), true);
            }
            let msg = if preview {
                "Finish the preview to mix the current song.".into()
            } else if let Some(t) = &studio.task {
                if !t.create {
                    "Checking for a saved split…".into()
                } else if t.progress.cancel.load(Ordering::Relaxed) {
                    "Canceling…".into()
                } else {
                    if t.id!=studio.id{
                        format!("Finishing {}. Cancel to split this song instead.",t.title)
                    }else{
                        "You hear the original until the split finishes. Your edits will apply then.".into()
                    }
                }
            } else if song.is_none() {
                "Play a local song to get started.".into()
            } else if !studio.message.is_empty() {
                studio.message.clone()
            } else if !ready {
                if studio.edited{"Click Split Song to hear these settings.".into()}else{"Split this song once, or pick Vocals, Instrumental or Rhythm to start.".into()}
            } else if studio.original {
                "Playing the original   ·   Click Hear Mix to return.".into()
            } else if studio.loaded.as_ref().is_some_and(|l| !l.cached) {
                "Cache full   ·   This split lasts until you change songs.".into()
            } else if studio.effects {
                "Effects apply to the whole mix. Double-click to reset a control.".into()
            } else {
                "Click a waveform to isolate one part. Use Solo to combine parts.".into()
            };
            let mut width = w.max(1.);
            if let Some(path) = &studio.output {
                if btn(
                    ui,
                    box_at(right - 103., row + 29., 103., 22.),
                    "SHOW FILE",
                    false,
                    "Reveal the last export",
                ) {
                    let path = path.clone();
                    crate::services::fire(ui.ctx(), move |s| s.reveal(&path));
                }
                width -= 112.;
            }
            widgets::label(
                &p,
                box_at(x, row + 29., width, 22.),
                &msg,
                "Mono",
                11.,
                gray(if studio.busy(){232}else{161}),
            );
            studio.publish(v.player, v.s, v.st, ui.ctx());
            if choose {
                v.go(Route::Songs);
            }
            if lyrics {
                v.views.overlay = Some(Overlay::Lyrics);
            }
        });
}
