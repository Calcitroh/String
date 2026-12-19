use crate::{
    Args, Error,
    platform::Platform,
    playback::{self, Shared},
    route::Route,
    scan::Scanner,
    shell,
    smoke::Smoke,
    storage::{self, Storage},
    theme::{self, Tint},
    ui::{self, covers::CoverCache},
    view::{View, Views},
    viz::Viz,
};
use egui::{Context, Ui, ViewportCommand};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicI32, Ordering},
    },
    time::{Duration, Instant},
};
use string_audio::{BANDS, Player, Spectrum};
const ADD_CLOSE_WAIT: Duration = Duration::from_secs(1);
/// How long closing waits for a playlist picture just chosen, still being read, to reach its playlist.
const PICTURE_CLOSE_WAIT: Duration = Duration::from_secs(10);
/// Closing waits (from `deadline`, `ADD_CLOSE_WAIT` after the first close) for a playlist picture just chosen.
fn picture_unfinished(deadline: Instant, now: Instant) -> bool {
    crate::playlist_art::chosen() && now + ADD_CLOSE_WAIT < deadline + PICTURE_CLOSE_WAIT
}
/// Whether an add String has taken isn't finished: a drop still being sorted, or paths being checked. The sorter
/// queues a drop's songs before it stops counting the drop, so asking it first never misses songs passing between.
fn add_unfinished(sorting: impl FnOnce() -> bool, checking: impl FnOnce() -> bool) -> bool {
    sorting() || checking()
}
struct Runtime {
    session: Shared,
    player: Player,
    spectrum: SpectrumFeed,
    store: Storage,
}

struct SpectrumFeed {
    source: Spectrum,
    /// The last frame published before enabling. The audio command is asynchronous.
    enabled_after: Option<u64>,
}

impl SpectrumFeed {
    fn enable(&mut self, player: &Player, on: bool) {
        if self.enabled_after.is_some() != on {
            self.enabled_after = on.then(|| self.source.read(&mut [0.; BANDS]));
            player.set_spectrum(on);
        }
    }

    fn bands(&self) -> [f32; BANDS] {
        let mut bands = [0.; BANDS];
        if let Some(previous) = self.enabled_after
            && self.source.read(&mut bands) == previous
        {
            bands.fill(0.);
        }
        bands
    }
}

fn needs_spectrum(playing: bool, ring: bool, bars: bool, bounds: egui::Rect) -> bool {
    playing && (ring || (bars && crate::player_bar::bars_fit(bounds)))
}

fn draws_window(minimized: bool, smoke: bool) -> bool {
    !minimized || smoke
}

/// Whether other windows hide all of String's window, so what moves is drawn four times a second instead of at
/// every screen refresh (`ui::next_frame`). Windows is asked at most every `ui::HIDDEN_FRAME`. The window has the
/// keyboard or the pointer: it shows, without asking. Minimised has its own way (`draws_window`), and the self-test
/// draws off-screen on purpose.
struct Cover {
    hidden: bool,
    next_look: Instant,
}

impl Cover {
    fn new(now: Instant) -> Cover {
        Cover {
            hidden: false,
            next_look: now,
        }
    }

    fn update(
        &mut self,
        in_use: bool,
        skip: bool,
        now: Instant,
        look: impl FnOnce() -> bool,
    ) -> bool {
        if skip || in_use {
            // losing the keyboard or the pointer is looked at straight away
            self.hidden = false;
            self.next_look = now;
        } else if now >= self.next_look {
            self.hidden = look();
            self.next_look = now + ui::HIDDEN_FRAME;
        }
        self.hidden
    }
}

fn advance_hidden(viz: &mut Viz, playing: bool, elapsed: Duration) {
    // Advance the usual decay once on restore. Six seconds covers even the record's
    // full-speed coast to rest, so a long absence costs a bounded number of steps.
    let mut remaining = elapsed.as_secs_f32().min(6.);
    while remaining > 0. && (playing || viz.settling()) {
        let dt = remaining.min(1. / 60.);
        viz.step(&[0.; BANDS], playing, dt);
        remaining -= dt;
    }
}
pub struct App {
    args: Args,
    runtime: Option<Runtime>,
    error: String,
    platform: Platform,
    adds: crate::add_work::Adds,
    views: Views,
    covers: CoverCache,
    viz: Viz,
    scan: Scanner,
    smoke: Option<Smoke>,
    exit: Arc<AtomicI32>,
    closing: bool,
    /// Finish accepted adds and pending moves to the Recycle Bin before closing.
    close_work_deadline: Option<Instant>,
    minimized: bool,
    cover: Cover,
    last: Instant,
    close_reason: String,
    transport_until: Instant,
}
impl App {
    pub(crate) fn new(
        cc: &eframe::CreationContext<'_>,
        args: Args,
        mut platform: Platform,
        adds: crate::add_work::Adds,
        exit: Arc<AtomicI32>,
    ) -> Result<Self, Error> {
        let ctx = &cc.egui_ctx;
        let lyrics = crate::screens::lyrics::LyricsView::new(&args.root, args.smoke.is_some());
        platform.attach(cc, lyrics.ollama())?;
        adds.attach(ctx);
        theme::install(ctx);
        let now = Instant::now();
        let account = crate::accounts::Account::new(
            &args.root,
            args.smoke.is_some() || (args.explicit && !args.profile_pilot()),
            args.profile_pilot(),
        );
        let profile = crate::screens::profile::ProfileView::new(&args.root, ctx);
        let mut a = Self {
            smoke: args.smoke.clone().map(Smoke::new),
            args,
            runtime: None,
            error: String::new(),
            platform,
            adds,
            views: Views {
                lyrics: Some(lyrics),
                account,
                profile,
                ..Default::default()
            },
            covers: CoverCache::new(ctx),
            viz: Default::default(),
            scan: Default::default(),
            exit,
            closing: false,
            close_work_deadline: None,
            minimized: false,
            cover: Cover::new(now),
            last: now,
            close_reason: String::new(),
            transport_until: now,
        };
        a.open(ctx);
        Ok(a)
    }
    fn open(&mut self, ctx: &Context) {
        let folder = storage::folder(&self.args.root, self.args.explicit);
        match Storage::open(&folder, ctx) {
            Ok((mut store, s)) => {
                Self::save_feedback(&self.platform, &mut self.views, &mut store);
                self.views.history.current =
                    Route::parse(s.field("route").as_str().unwrap_or("home"));
                if let Some(sm) = &mut self.smoke
                    && s.current().is_some()
                {
                    sm.expect_resume(s.state.queue.pos());
                }
                let session = Arc::new(Mutex::new(s));
                let player = playback::open(&session, ctx, self.smoke.is_some());
                player.set_spectrum(false);
                self.runtime = Some(Runtime {
                    spectrum: SpectrumFeed {
                        source: player.spectrum(),
                        enabled_after: None,
                    },
                    player,
                    session,
                    store,
                });
                self.error.clear();
                self.scan.requested = true;
            }
            Err(e) => {
                self.error = e.to_string();
                self.platform.log.write("open profile", &self.error);
            }
        }
    }
    /// An add that String has taken but not finished: paths being checked, or a drop still being sorted.
    fn adding(&self) -> bool {
        add_unfinished(|| self.views.drops.sorting(), || self.adds.pending())
    }
    fn save_feedback(platform: &Platform, views: &mut Views, store: &mut Storage) {
        for msg in store.feedback.logs.drain(..) {
            platform.log.write("save", &msg);
        }
        for msg in store.feedback.messages.drain(..) {
            views.toast.set(msg);
        }
    }
    fn flush(&mut self) -> bool {
        self.adds.set_closed(true);
        let add_deadline = self
            .close_work_deadline
            .take()
            .unwrap_or_else(|| Instant::now() + ADD_CLOSE_WAIT);
        if let Some(rt) = &self.runtime {
            let (drops, scan) = (&self.views.drops, &mut self.scan);
            // A drop still being sorted queues its songs once sorted (no new drop starts now adds are closed). Looking
            // again soon takes in one sorted meanwhile, though another may still be sorting at the end.
            self.adds.finish_at_exit(
                add_deadline,
                |adds| add_unfinished(|| drops.sorting(), || adds.pending()),
                |until| drops.wait_sorted(until),
                |batch| {
                    batch.apply(&mut rt.session.lock().unwrap(), scan);
                },
            );
        }
        let mut reasons = Vec::new();
        if self.adding() {
            reasons.push(
                if self.runtime.is_some() {
                    "String is still checking paths for a pending add."
                } else {
                    "String cannot apply the pending add because the profile could not open."
                }
                .to_owned(),
            );
        }
        self.platform.save_placement();
        // Completed work gets the full save window even when a filesystem check has stalled.
        let deadline = Instant::now() + Duration::from_secs(10);
        if let Some(error) = self.platform.phone.wait(deadline) {
            if self.platform.phone.busy() {
                reasons.push(error);
                self.close_reason = reasons.join("\n");
                return false;
            }
            self.platform.log.write("phone listening", &error);
        }
        let Some(rt) = self.runtime.as_mut() else {
            self.close_reason = reasons.join("\n");
            return reasons.is_empty();
        };
        let mut s = rt.session.lock().unwrap();
        s.tick(rt.player.status(), true);
        if let Some(msg) = self.platform.phone.backup_warning.take() {
            rt.store.feedback.backup(msg);
        }
        let r = rt.store.flush_until(&mut s, deadline);
        if r.failed() {
            reasons.push(
                rt.store
                    .feedback
                    .reason
                    .clone()
                    .unwrap_or_else(|| "The profile could not be saved.".into()),
            );
        }
        self.close_reason = reasons.join("\n");
        Self::save_feedback(&self.platform, &mut self.views, &mut rt.store);
        reasons.is_empty()
    }
    fn finish(&mut self, ctx: &Context, mut err: Option<String>) {
        if !self.flush() && err.is_none() {
            err = Some(self.close_reason.clone());
        }
        if let Some(sm) = &self.smoke
            && let Err(e) = sm.report(err.as_deref())
        {
            err = Some(e.to_string());
        }
        if let Some(e) = &err
            && e != &self.close_reason
        {
            self.platform.log.write("close", e);
        }
        self.exit.store(i32::from(err.is_some()), Ordering::Release);
        self.closing = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}
impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        // the theme's page colour, so a resize never shows anything brighter
        let [r, g, b, _] = theme::themes::current().pal.bg.to_array();
        [r as f32 / 255., g as f32 / 255., b as f32 / 255., 1.]
    }
    fn logic(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        if self.closing {
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.adds.set_closed(true);
            let now = Instant::now();
            let deadline = *self.close_work_deadline.get_or_insert(now + ADD_CLOSE_WAIT);
            // songs still moving to the Recycle Bin: wait for them, so the copies kept take over their likes,
            // plays and playlist places before the last save
            if crate::screens::dupes::recycling()
                || (self.runtime.is_some() && self.adding() && now < deadline)
                || picture_unfinished(deadline, now)
            {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                ctx.request_repaint_after(Duration::from_millis(50));
            } else if self.flush() {
                self.closing = true;
                return;
            } else {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.views.close_failed = true;
            }
        }
        if self.smoke.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        }
        let was_minimized = self.minimized;
        self.minimized = frame
            .winit_window()
            .and_then(|w| w.is_minimized())
            .unwrap_or(false);
        let in_use = ctx.input(|i| i.focused || i.pointer.has_pointer());
        let platform = &self.platform;
        ui::set_hidden(self.cover.update(
            in_use,
            self.minimized || self.smoke.is_some(),
            Instant::now(),
            || platform.hidden_by_others(),
        ));
        if self.minimized && !was_minimized {
            crate::release_idle_pages();
        }
        self.platform.open_dialogs();
        let Some(rt) = &mut self.runtime else {
            self.platform.commands(ctx, None);
            return;
        };
        let mut s = rt.session.lock().unwrap();
        self.platform.commands(ctx, Some((&mut s, &rt.player)));
        crate::integration::update_check::tick(ctx, &mut s, &mut self.views, self.smoke.is_some());
        let st = rt.player.status();
        let in_room = self.views.history.current == crate::route::Route::Isolator;
        if in_room || self.views.isolator.awake() {
            self.views
                .isolator
                .tick(&s, &rt.player, st, ctx, self.platform.root(), in_room);
        }
        if !draws_window(self.minimized, self.smoke.is_some()) {
            // The native backend can skip ui() entirely while minimized.
            rt.spectrum.enable(&rt.player, false);
        } else if was_minimized && self.smoke.is_none() {
            let now = Instant::now();
            advance_hidden(&mut self.viz, st.playing, now.duration_since(self.last));
            self.last = now;
        }
        if let Some(lyrics) = &mut self.views.lyrics {
            lyrics.check_visible(self.views.overlay, self.minimized, s.state.queue.current());
        }
        rt.store.tick(&mut s, st, Instant::now());
        self.views.account.tick(&mut s, ctx);
        // Record and Lyrics cover the page without leaving it: then no page is in view.
        let visible = self
            .views
            .overlay
            .is_none()
            .then_some(&self.views.history.current);
        crate::screens::profile::tie_note(
            &mut self.views.account,
            &mut self.views.profile,
            visible,
        );
        // Songs moved to the Recycle Bin are merged into the copies kept here, which runs while String is minimised
        // too; a close that waited for them goes on once they are. Paths from `--add` are added here too, so a
        // helper's songs come in while String is minimised.
        if !self.views.close_failed {
            // Hold unapplied results until the person decides whether to keep the profile open.
            self.views.drops.poll(&mut s, &mut self.views.toast);
            self.adds
                .poll(&mut s, &mut self.scan, &mut self.views.toast);
            crate::playlist_art::poll(&mut s, &mut self.views.toast);
        }
        let recycling = crate::screens::dupes::recycling();
        if recycling {
            let theme = crate::theme::themes::by_id(s.setting("theme").as_str());
            crate::theme::themes::set_current(&ctx, theme);
            let tint = Tint::parse(s.setting("tint").as_str(), theme);
            let mono = s.setting("artMono").as_bool().unwrap_or(true);
            let mut v = View {
                adds: &self.adds.input,
                platform: &mut self.platform,
                s: &mut s,
                player: &rt.player,
                st,
                views: &mut self.views,
                covers: &mut self.covers,
                viz: &self.viz,
                scan: &mut self.scan,
                tint,
                mono,
                force_mute: self.smoke.is_some(),
            };
            crate::screens::dupes::settle(&mut v);
        }
        if let Some(deadline) = self.close_work_deadline {
            let adding = add_unfinished(|| self.views.drops.sorting(), || self.adds.pending());
            let now = Instant::now();
            if crate::screens::dupes::recycling()
                || (adding && now < deadline)
                || picture_unfinished(deadline, now)
            {
                ctx.request_repaint_after(Duration::from_millis(50));
            } else {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        self.platform.publish(&s, st, ctx);
        if s.resync {
            s.resync = false;
            let pos = s.state.queue.pos();
            s.load_current(&rt.player, st.playing, pos);
        }
        let generation = s.generation;
        let errors = self.scan.poll(&mut s, ctx);
        if generation != s.generation {
            rt.player.queue_changed();
            if !s.previewing() && st.key.is_none() && s.current().is_some() {
                let pos = s.state.queue.pos();
                s.load_current(&rt.player, false, pos);
            }
        }
        for msg in errors {
            self.platform.log.write("scan", &msg);
            self.views.toast.set(msg);
        }
        while let Some(msg) = s.notices.pop_front() {
            self.platform.log.write("player", &msg);
            self.views.toast.set(msg);
        }
        rt.store.poll(&mut s);
        let generation = s.generation;
        if let Some(msg) = s.poll_spotify() {
            self.views.toast.set(msg);
        }
        // Its artist links can join albums: what plays after an album's end is decided again.
        if generation != s.generation {
            rt.player.queue_changed();
        }
        let viewing_stats = !self.minimized
            && !self.cover.hidden
            && self.views.overlay.is_none()
            && self.views.history.current == crate::route::Route::Stats;
        self.views.stats.idle(viewing_stats, ctx, &rt.store);
        if self.views.stats.sync_phone(&self.platform.phone.users) {
            self.platform.phone.request();
        }
        if let Some(msg) = self.platform.phone.poll(
            s.setting("phoneStats") != false,
            self.minimized,
            &rt.session,
            &rt.store,
            ctx,
        ) {
            self.platform.log.write("phone listening", &msg);
        }
        self.platform.genres.ctx.get_or_insert_with(|| ctx.clone());
        self.platform.genres.tick(&s);
        self.platform
            .audio_brain
            .ctx
            .get_or_insert_with(|| ctx.clone());
        self.platform.audio_brain.tick(&s);
        self.platform.suggestions.ctx.get_or_insert_with(|| ctx.clone());
        self.platform.suggestions.poll();
        if let Some(msg) = self.platform.phone.backup_warning.take() {
            rt.store.feedback.backup(msg);
        }
        if let Some(msg) = self.platform.phone.worker_warning.take() {
            self.views.toast.set(msg);
        }
        Self::save_feedback(&self.platform, &mut self.views, &mut rt.store);
        if !self.platform.phone.busy()
            && let Some(delay) = rt.store.autosave(&mut s, Instant::now())
        {
            ctx.request_repaint_after(delay);
        }
        if self.minimized && st.playing {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if self.scan.running() {
            ctx.request_repaint_after(Duration::from_millis(350));
        }
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        if self.closing {
            return;
        }
        let ctx = ui.ctx().clone();
        if !draws_window(self.minimized, self.smoke.is_some()) {
            return;
        }
        let adding = self.adding();
        if self.views.close_failed
            && let Some(quit) = ui::confirm(
                &ctx,
                if adding {
                    "String couldn’t finish the add"
                } else {
                    "Your latest changes aren’t saved"
                },
                &format!(
                    "{}\n\n{}",
                    self.close_reason,
                    if adding {
                        "Keep String open to retry, or close and discard the pending add and any unsaved changes."
                    } else {
                        "Keep String open to retry saving, or close and discard the unsaved changes."
                    }
                ),
                "Close anyway",
            )
        {
            self.views.close_failed = false;
            if quit {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            self.adds.set_closed(false);
        }
        if self.runtime.is_none() {
            let mut retry = false;
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.35);
                ui.heading("Your library could not open");
                ui.label(&self.error);
                if ui::btn(ui, "Try again").clicked() {
                    retry = true;
                }
            });
            if retry {
                self.open(&ctx);
            }
            if self.smoke.is_some() {
                self.finish(&ctx, Some(self.error.clone()));
            }
            return;
        }
        let rt = self.runtime.as_mut().unwrap();
        self.covers.poll(&ctx);
        let picked = self.platform.picked_paths().unwrap_or_else(|e| {
            self.views.toast.set(e.to_string());
            None
        });
        let mut s = rt.session.lock().unwrap();
        let st = rt.player.status();
        let theme = crate::theme::themes::by_id(s.setting("theme").as_str());
        crate::theme::themes::set_current(&ctx, theme);
        let tint = Tint::parse(s.setting("tint").as_str(), theme);
        let mono = s.setting("artMono").as_bool().unwrap_or(true);
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.1);
        self.last = now;
        let bounds = ui.max_rect();
        // Hidden behind other windows, the bars and the ring aren't seen: the sound needn't be measured for them.
        let shown = !self.cover.hidden;
        let needs_feed = |s: &playback::Session, views: &Views| {
            needs_spectrum(
                st.playing && shown,
                views.overlay.is_some() && s.current().is_some(),
                s.setting("viz").as_bool().unwrap_or(true),
                bounds,
            )
        };
        rt.spectrum.enable(&rt.player, needs_feed(&s, &self.views));
        self.viz.tint = tint;
        let animate = st.playing || self.viz.settling();
        if animate {
            self.viz.step(&rt.spectrum.bands(), st.playing, dt);
        }
        let mut v = View {
            adds: &self.adds.input,
            platform: &mut self.platform,
            s: &mut s,
            player: &rt.player,
            st,
            views: &mut self.views,
            covers: &mut self.covers,
            viz: &self.viz,
            scan: &mut self.scan,
            tint,
            mono,
            force_mute: self.smoke.is_some(),
        };
        if ctx.input(|i| !i.events.is_empty()) {
            self.transport_until = now + Duration::from_millis(350);
        }
        match picked {
            Some((picker, paths)) if picker.spotify() => {
                if !paths.is_empty()
                    && let Err(why) = v.s.import_spotify(paths)
                {
                    v.views.toast.set(why);
                }
            }
            Some((_, paths)) => {
                for path in paths {
                    v.add_path(path);
                }
            }
            None => {}
        }
        let overlay = v.views.overlay;
        shell::shortcuts(ui, &mut v);
        if v.views.overlay != overlay {
            rt.spectrum.enable(&rt.player, needs_feed(v.s, v.views));
        }
        shell::show(ui, &mut v);
        // A control in the settings page or bar can reveal a consumer within this pass.
        if st.playing && rt.spectrum.enabled_after.is_none() && needs_feed(v.s, v.views) {
            rt.spectrum.enable(&rt.player, true);
            ctx.request_discard("Spectrum became visible");
        }
        if v.platform.picker.is_some() {
            ctx.request_repaint();
        }
        let result = self.smoke.as_mut().map(|sm| sm.tick(&ctx, &mut v));
        drop(s);
        match result {
            Some(Err(e)) => self.finish(&ctx, Some(e)),
            Some(Ok(true)) => self.finish(&ctx, None),
            _ if self.smoke.is_some() => ctx.request_repaint(),
            _ if animate => ui::next_frame(&ctx),
            _ if now < self.transport_until => ctx.request_repaint_after(Duration::from_millis(16)),
            _ => {}
        }
    }
    fn on_exit(&mut self) {
        if !self.closing && !self.flush() {
            self.platform.log.write("close", &self.close_reason);
        }
    }
}

#[cfg(test)]
mod spectrum_tests {
    use super::*;

    #[test]
    fn minimizing_hides_the_consumers_except_for_offscreen_smoke_paints() {
        assert!(!draws_window(true, false));
        assert!(draws_window(true, true));
        assert!(draws_window(false, false));
    }

    #[test]
    fn playing_needs_a_ring_or_bars_that_fit_and_are_enabled() {
        let narrow = crate::ui::area(0., 0., 1200., 800.);
        let wide = crate::ui::area(0., 0., 1600., 800.);
        assert!(!needs_spectrum(true, false, true, narrow));
        assert!(!needs_spectrum(true, false, false, wide));
        assert!(needs_spectrum(true, false, true, wide));
        assert!(needs_spectrum(true, true, false, narrow));
        assert!(!needs_spectrum(false, true, true, wide));
    }

    #[test]
    fn restored_levels_rise_from_silence_and_a_paused_record_finishes_coasting() {
        let mut viz = Viz::default();
        for _ in 0..120 {
            viz.step(&[1.; BANDS], true, 1. / 60.);
        }
        advance_hidden(&mut viz, true, Duration::from_secs(2));
        assert!(viz.turning());
        assert!(viz.level.iter().all(|&level| level < 0.001));
        viz.step(&[1.; BANDS], true, 1. / 60.);
        assert!((0.5..0.6).contains(&viz.level[0]));
        advance_hidden(&mut viz, false, Duration::from_millis(100));
        assert!(viz.turning());
        advance_hidden(&mut viz, false, Duration::from_secs(60));
        assert!(!viz.settling());
    }

    #[test]
    fn covered_is_asked_at_most_every_hidden_frame_and_use_wins_at_once() {
        let t0 = Instant::now();
        let mut cover = Cover::new(t0);
        let asked = std::cell::Cell::new(0);
        let look = |answer: bool| {
            let asked = &asked;
            move || {
                asked.set(asked.get() + 1);
                answer
            }
        };
        assert!(cover.update(false, false, t0, look(true)));
        // within the wait, the last answer stands
        assert!(cover.update(false, false, t0 + ui::HIDDEN_FRAME / 2, look(false)));
        assert_eq!(asked.get(), 1);
        assert!(!cover.update(false, false, t0 + ui::HIDDEN_FRAME, look(false)));
        assert_eq!(asked.get(), 2);
        // the keyboard or the pointer in the window: showing, without asking, and the next pass asks again
        let t1 = t0 + ui::HIDDEN_FRAME * 2;
        assert!(cover.update(false, false, t1, look(true)));
        assert!(!cover.update(true, false, t1, look(true)));
        assert_eq!(asked.get(), 3);
        assert!(cover.update(false, false, t1, look(true)));
        assert_eq!(asked.get(), 4);
        // minimised or the self-test: never "covered"
        assert!(!cover.update(false, true, t1 + ui::HIDDEN_FRAME * 9, look(true)));
        assert_eq!(asked.get(), 4);
    }
}

#[cfg(test)]
mod add_close_tests {
    use super::*;
    use crate::add_work::Adds;
    use std::{path::Path, sync::mpsc};
    use string_platform::instance::{self, Claim, Names};

    fn app(root: &Path, adds: Adds) -> App {
        let ctx = Context::default();
        let args = Args {
            root: root.to_owned(),
            explicit: true,
            smoke: Some(root.join("out")),
            quit: false,
            add: None,
            playlist: None,
        };
        let names = Names {
            add: None,
            ..Names::custom(&format!("AddClose.{}", rand::random::<u64>()))
        };
        let Claim::First(first) = instance::claim_quietly(&names).unwrap() else {
            panic!()
        };
        let log = Arc::new(string_platform::errors_log::ErrorLog::new(root));
        let now = Instant::now();
        App {
            platform: Platform::new(first, &args, log),
            args,
            runtime: None,
            adds,
            error: String::new(),
            views: Views::default(),
            covers: CoverCache::new(&ctx),
            viz: Default::default(),
            scan: Scanner::default(),
            smoke: Some(Smoke::new(root.join("out"))),
            exit: Default::default(),
            closing: false,
            close_work_deadline: None,
            minimized: false,
            cover: Cover::new(now),
            last: now,
            close_reason: String::new(),
            transport_until: now,
        }
    }

    #[test]
    fn review_close_explains_pending_add_without_an_open_profile() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app(dir.path(), Adds::new().unwrap());
        assert!(
            a.adds
                .input
                .submit(None, vec![dir.path().join("song.wav")], 128)
        );
        assert!(!a.flush());
        assert!(
            a.close_reason.contains("profile") && a.close_reason.contains("add"),
            "close reason: {:?}",
            a.close_reason
        );
    }

    #[test]
    fn review_close_saves_completed_changes_with_a_stalled_add() {
        let dir = tempfile::tempdir().unwrap();
        let (release, gate) = mpsc::channel();
        let adds = Adds::with_classifier(move |paths| {
            let _ = gate.recv_timeout(Duration::from_secs(5));
            crate::add_work::classify(paths)
        })
        .unwrap();
        let mut a = app(dir.path(), adds);
        a.open(&Context::default());
        let song = dir.path().join("song.wav");
        std::fs::write(&song, []).unwrap();
        a.runtime
            .as_ref()
            .unwrap()
            .session
            .lock()
            .unwrap()
            .set_field("route", "liked".into());
        assert!(a.adds.input.submit(None, vec![song.clone()], 128));
        let start = Instant::now();
        assert!(
            !a.flush(),
            "close consumed a stalled add without a decision"
        );
        assert!(start.elapsed() < Duration::from_secs(4));
        assert!(a.close_reason.contains("add"), "{}", a.close_reason);
        let folder = storage::folder(dir.path(), true);
        assert_eq!(folder.open().unwrap().state.value.fields["route"], "liked");
        release.send(()).unwrap();
        assert!(a.flush());
        assert_eq!(
            folder.open().unwrap().state.value.fields["files"],
            serde_json::json!([song])
        );
    }

    #[test]
    fn review_normal_close_reaches_a_decision_while_worker_is_stalled() {
        let dir = tempfile::tempdir().unwrap();
        let (_release, gate) = mpsc::channel::<()>();
        let adds = Adds::with_classifier(move |_| {
            let _ = gate.recv_timeout(Duration::from_secs(8));
            Vec::new()
        })
        .unwrap();
        let ctx = Context::default();
        let mut a = app(dir.path(), adds);
        a.open(&ctx);
        assert!(
            a.adds
                .input
                .submit(None, vec![dir.path().join("pending.wav")], 128)
        );
        let start = Instant::now();
        let mut close = true;
        let mut frame = eframe::Frame::_new_kittest();
        while !a.views.close_failed {
            let mut input = egui::RawInput::default();
            if close {
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .events
                    .push(egui::ViewportEvent::Close);
            }
            let out = ctx.run_ui(input, |ui| eframe::App::logic(&mut a, ui.ctx(), &mut frame));
            close = out.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::Close));
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "close never offered a decision"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(a.adds.pending() && !a.closing);
    }

    #[test]
    fn a_close_waits_for_a_drop_still_being_sorted() {
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("song.wav");
        std::fs::write(&song, []).unwrap();
        let (entered, sorting) = mpsc::channel();
        let (release, gate) = mpsc::channel::<()>();
        let ctx = Context::default();
        let mut a = app(dir.path(), Adds::new().unwrap());
        a.open(&ctx);
        a.views.drops = crate::integration::spotify::Drops::with_classifier(move |_| {
            let _ = entered.send(());
            let _ = gate.recv_timeout(Duration::from_secs(5));
            string_extras::spotify::Holds {
                music: true,
                ..Default::default()
            }
        });
        a.views.drops.attach(&ctx);
        assert!(a.views.drops.send(vec![song.clone()], false, &a.adds.input));
        sorting.recv_timeout(Duration::from_secs(2)).unwrap();
        let start = Instant::now();
        let mut frame = eframe::Frame::_new_kittest();
        let mut close = true;
        let mut first = true;
        while !a.closing {
            let mut input = egui::RawInput::default();
            if close {
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .events
                    .push(egui::ViewportEvent::Close);
            }
            let out = ctx.run_ui(input, |ui| eframe::App::logic(&mut a, ui.ctx(), &mut frame));
            let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
            if std::mem::take(&mut first) {
                assert!(
                    !a.closing,
                    "the close didn't wait for the drop being sorted"
                );
                assert!(commands.contains(&ViewportCommand::CancelClose));
                release.send(()).unwrap();
            }
            close = commands.contains(&ViewportCommand::Close);
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "the close never ended"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let folder = storage::folder(dir.path(), true);
        assert_eq!(
            folder.open().unwrap().state.value.fields["files"],
            serde_json::json!([song])
        );
    }

    #[test]
    fn the_close_check_asks_the_sorter_before_the_add_queue() {
        // The sorter puts a drop's songs in the add queue, then stops counting the drop. Should that happen between
        // the two questions, asking the queue first would hear "no" from both.
        let moved = std::cell::Cell::new(false);
        let sorting = || !moved.replace(true);
        let checking = || moved.replace(true);
        assert!(add_unfinished(sorting, checking));
    }

    #[test]
    fn an_exit_without_close_frames_waits_for_a_drop_being_sorted() {
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("song.wav");
        std::fs::write(&song, []).unwrap();
        let (entered, sorting) = mpsc::channel();
        let (release, gate) = mpsc::channel::<()>();
        let ctx = Context::default();
        let mut a = app(dir.path(), Adds::new().unwrap());
        a.open(&ctx);
        a.views.drops = crate::integration::spotify::Drops::with_classifier(move |_| {
            let _ = entered.send(());
            let _ = gate.recv_timeout(Duration::from_secs(5));
            string_extras::spotify::Holds {
                music: true,
                ..Default::default()
            }
        });
        assert!(a.views.drops.send(vec![song.clone()], false, &a.adds.input));
        sorting.recv_timeout(Duration::from_secs(2)).unwrap();
        // The sort ends well inside the time a close gives an add.
        let sorter = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let _ = release.send(());
        });
        let flushed = a.flush();
        sorter.join().unwrap();
        assert!(flushed, "{}", a.close_reason);
        let folder = storage::folder(dir.path(), true);
        assert_eq!(
            folder.open().unwrap().state.value.fields["files"],
            serde_json::json!([song])
        );
    }

    #[test]
    fn an_exit_keeps_a_sorted_drop_while_another_is_still_sorting() {
        let dir = tempfile::tempdir().unwrap();
        let [first, second] = ["first.wav", "second.wav"].map(|n| dir.path().join(n));
        for song in [&first, &second] {
            std::fs::write(song, []).unwrap();
        }
        let (entered, sorting) = mpsc::channel();
        let (release_first, first_gate) = mpsc::channel::<()>();
        let (_hold_second, second_gate) = mpsc::channel::<()>();
        let ctx = Context::default();
        let mut a = app(dir.path(), Adds::new().unwrap());
        a.open(&ctx);
        let held = first.clone();
        a.views.drops = crate::integration::spotify::Drops::with_classifier(move |path: &Path| {
            let _ = entered.send(());
            // The first is sorted once the exit has begun; the second is still sorting when it ends.
            let gate = if path == held.as_path() {
                &first_gate
            } else {
                &second_gate
            };
            let _ = gate.recv_timeout(Duration::from_secs(3));
            string_extras::spotify::Holds {
                music: true,
                ..Default::default()
            }
        });
        for song in [&first, &second] {
            assert!(a.views.drops.send(vec![song.clone()], false, &a.adds.input));
        }
        sorting.recv_timeout(Duration::from_secs(2)).unwrap();
        let sorter = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            let _ = release_first.send(());
        });
        let start = Instant::now();
        assert!(!a.flush(), "the exit didn't see the drop still sorting");
        sorter.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(3));
        assert!(a.close_reason.contains("add"), "{}", a.close_reason);
        let folder = storage::folder(dir.path(), true);
        assert_eq!(
            folder.open().unwrap().state.value.fields["files"],
            serde_json::json!([first])
        );
    }
}
