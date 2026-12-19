//! Background manager for String's local Essentia `Discogs-EffNet` audio brain:
//! - Opt-in download (~90 MB: the 18 MB model and Microsoft's 72 MB ONNX Runtime zip, of which about 30 MB is kept).
//! - Low OS thread priority (`THREAD_PRIORITY_BELOW_NORMAL`).
//! - Automatically pauses while fullscreen 3D games / fullscreen apps are active; Pause lets go of the model.
//! - Permanently caches results by `(id, file_size, mtime)` in `<data>\audio-brain.json`, written on a thread of its
//!   own so the window never waits for it.

use crate::playback::{Session, SongRevision};
use std::{
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use string_extras::audio_brain::{
    AudioBrainModel, AudioBrainStore, AudioProfile, DownloadProgress, ModelStatus,
    is_gaming_or_fullscreen, lower_thread_priority, model,
};

/// Pending work shares immutable metadata with the library. The native
/// path is needed for just one file at a time, on the analysis thread.
struct PendingSong {
    id: string_core::queue::SongId,
    title: Arc<str>,
    path: Arc<str>,
    size: u64,
    mtime: i64,
}

const SAVE_EVERY: Duration = Duration::from_secs(20);
/// How long a look at the model files holds: it reads three files' sizes on disk, so not every frame.
const READY_FOR: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioBrainStatus {
    Off,
    NeedsDownload,
    Downloading { bytes_done: u64, bytes_total: u64 },
    PausedGaming { done: usize, total: usize },
    PausedUser { done: usize, total: usize },
    Analyzing { done: usize, total: usize, current: String },
    Done { analyzed: usize },
    Error(String),
}

enum Event {
    DownloadProgress(DownloadProgress),
    DownloadDone(Result<(), String>),
    Analyzed { id: String, profile: AudioProfile, done: usize, total: usize },
    Progress { done: usize, total: usize, current: String },
    PausedGaming { done: usize, total: usize },
    Finished,
    Error(String),
}

struct Worker {
    rx: Receiver<Event>,
    stop: Arc<AtomicBool>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct AudioBrain {
    root: PathBuf,
    smoke: bool,
    pub store: AudioBrainStore,
    worker: Option<Worker>,
    downloader: Option<Worker>,
    status: AudioBrainStatus,
    dirty: bool,
    saved_at: Instant,
    /// The save on its way (one at a time), and whether another should start as soon as it's done.
    saving: Option<thread::JoinHandle<io::Result<()>>>,
    save_soon: bool,
    save_error: Option<String>,
    /// When the model files were last looked at, and whether they were all there.
    ready: Option<(Instant, bool)>,
    // A completed check or paused count only depends on the actual songs.
    // A started worker can fail or skip files. Preserve its usual retries
    // on the next edit until a complete check verifies that all are fresh.
    built_for: Option<(SongRevision, Option<u64>)>,
    last_on: Option<bool>,
    last_paused: Option<bool>,
    /// Songs a pass had done when it was paused: the pass after Resume counts on from there.
    carried: usize,
    /// The running pass's own count, as it last said.
    pass_done: usize,
    pub(crate) ctx: Option<egui::Context>,
}

impl AudioBrain {
    pub fn new(root: &Path, smoke: bool) -> Self {
        Self {
            root: root.to_path_buf(),
            smoke,
            store: AudioBrainStore::load(root),
            worker: None,
            downloader: None,
            status: AudioBrainStatus::Off,
            dirty: false,
            saved_at: Instant::now(),
            saving: None,
            save_soon: false,
            save_error: None,
            ready: None,
            built_for: None,
            last_on: None,
            last_paused: None,
            carried: 0,
            pass_done: 0,
            ctx: None,
        }
    }

    pub fn status(&self) -> &AudioBrainStatus {
        &self.status
    }

    /// Why the analysis couldn't be saved the last time it was tried, until a save works again.
    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    pub fn model_ready(&mut self) -> bool {
        match self.ready {
            Some((at, ready)) if at.elapsed() < READY_FOR => ready,
            _ => {
                let ready = model::status(&self.root) == ModelStatus::Ready;
                self.ready = Some((Instant::now(), ready));
                ready
            }
        }
    }

    /// Start downloading the local audio model + ONNX runtime (~90 MB) on explicit user click.
    pub fn start_download(&mut self) {
        if self.smoke || self.downloader.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let halt = stop.clone();
        let root = self.root.clone();
        let ctx = self.ctx.clone();
        let spawned = thread::Builder::new()
            .name("string-audio-brain-dl".into())
            .spawn(move || {
                let res = model::download(&root, &halt, |p| {
                    let _ = tx.send(Event::DownloadProgress(p));
                    if let Some(c) = &ctx {
                        c.request_repaint();
                    }
                });
                let _ = tx.send(Event::DownloadDone(res));
                if let Some(c) = &ctx {
                    c.request_repaint();
                }
            });
        if let Err(e) = spawned {
            self.status = AudioBrainStatus::Error(format!("couldn't start the download: {e}"));
            return;
        }
        self.status = AudioBrainStatus::Downloading {
            bytes_done: 0,
            bytes_total: 0,
        };
        self.downloader = Some(Worker { rx, stop });
    }

    pub fn cancel_download(&mut self) {
        self.downloader = None;
        self.ready = None;
        // A cancelled repair can leave a full-sized model on disk. Do not
        // let the previous scan keep the download progress on screen.
        self.built_for = None;
        if !self.model_ready() {
            self.status = AudioBrainStatus::NeedsDownload;
        }
    }

    pub fn tick(&mut self, s: &Session) {
        if self.smoke {
            self.status = AudioBrainStatus::Off;
            return;
        }
        self.save(false);
        // Poll active download first.
        if let Some(dl) = &self.downloader {
            let mut finished = false;
            loop {
                match dl.rx.try_recv() {
                    Ok(Event::DownloadProgress(p)) => {
                        self.status = AudioBrainStatus::Downloading {
                            bytes_done: p.bytes_done,
                            bytes_total: p.bytes_total,
                        };
                    }
                    Ok(Event::DownloadDone(res)) => {
                        finished = true;
                        self.ready = None;
                        match res {
                            Ok(()) => self.built_for = None, // Trigger scan pass now that model is ready.
                            Err(e) if e == "cancelled" => self.status = AudioBrainStatus::NeedsDownload,
                            Err(e) => self.status = AudioBrainStatus::Error(e),
                        }
                    }
                    Ok(_) => {}
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        // It ended without a word: it failed on the way (errors.log has why).
                        if !finished {
                            finished = true;
                            self.ready = None;
                            self.status = AudioBrainStatus::Error("the download stopped unexpectedly".into());
                        }
                        break;
                    }
                }
            }
            if finished {
                self.downloader = None;
            }
            return;
        }

        let on = s.setting("audioBrain").as_bool().unwrap_or(false);
        let user_paused = s.setting("audioBrainPaused").as_bool().unwrap_or(false);
        if self.last_on != Some(on) {
            self.last_on = Some(on);
            self.worker = None;
            self.built_for = None;
            self.carried = 0;
            self.pass_done = 0;
            if !on {
                self.status = AudioBrainStatus::Off;
                self.save(true);
                return;
            }
        }
        if !on {
            self.worker = None;
            self.status = AudioBrainStatus::Off;
            return;
        }
        if !self.model_ready() {
            self.worker = None;
            if !matches!(self.status, AudioBrainStatus::Error(_)) {
                self.status = AudioBrainStatus::NeedsDownload;
            }
            return;
        }
        if self.last_paused.replace(user_paused) != Some(user_paused) {
            // Paused or resumed: what's left is counted again (and, resumed, started).
            self.built_for = None;
        }

        if let Some(w) = &self.worker {
            let mut ended = false;
            loop {
                match w.rx.try_recv() {
                    Ok(Event::Analyzed {
                        id,
                        profile,
                        done,
                        total,
                    }) => {
                        self.store.insert(id, profile);
                        self.dirty = true;
                        self.pass_done = done;
                        self.status = shown(self.carried, user_paused, done, total, String::new());
                    }
                    Ok(Event::Progress {
                        done,
                        total,
                        current,
                    }) => {
                        self.pass_done = done;
                        self.status = shown(self.carried, user_paused, done, total, current);
                    }
                    Ok(Event::PausedGaming { done, total }) => {
                        self.status = AudioBrainStatus::PausedGaming {
                            done: self.carried + done,
                            total: self.carried + total,
                        };
                    }
                    Ok(Event::Finished) => {
                        ended = true;
                        self.status = AudioBrainStatus::Done {
                            analyzed: self.store.len(),
                        };
                    }
                    Ok(Event::Error(e)) => {
                        ended = true;
                        self.ready = None;
                        self.status = AudioBrainStatus::Error(e);
                    }
                    Ok(_) => {}
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        // It ended without a word: it failed on the way (errors.log has why).
                        if !ended {
                            ended = true;
                            self.ready = None;
                            self.status =
                                AudioBrainStatus::Error("the sound analysis stopped unexpectedly".into());
                        }
                        break;
                    }
                }
            }
            if ended {
                self.worker = None;
                self.carried = 0;
                self.pass_done = 0;
                self.save(true);
            } else if user_paused {
                // Paused, the worker and the model it holds are let go: nothing runs or wakes the window meanwhile.
                self.worker = None;
                self.carried += self.pass_done;
                self.pass_done = 0;
            }
        }

        if self.worker.is_none() {
            let songs = s.song_revision();
            if self.built_for.as_ref().is_some_and(|(checked, retry)| {
                checked == &songs && retry.is_none_or(|generation| generation == s.generation)
            }) {
                return;
            }
            self.built_for = Some((songs, None));
            let (remaining, todo) = self.pending_songs(s, user_paused);
            if remaining == 0 {
                self.carried = 0;
                self.status = AudioBrainStatus::Done {
                    analyzed: self.store.len(),
                };
            } else if user_paused {
                self.status = AudioBrainStatus::PausedUser {
                    done: self.carried,
                    total: self.carried + remaining,
                };
            } else {
                if let Some((_, retry)) = &mut self.built_for {
                    *retry = Some(s.generation);
                }
                self.start_pass(todo);
            }
        }
    }

    fn pending_songs(&self, s: &Session, paused: bool) -> (usize, Vec<PendingSong>) {
        let mut todo = Vec::new();
        let mut remaining = 0;
        for (track, song) in s.models.by_id.tracks_with_songs(&s.library) {
            let missing;
            let id = match song {
                Some(song) => song.id.as_str(),
                None => {
                    missing = track.id();
                    missing.as_str()
                }
            };
            if s.state.hidden(id) || self.store.is_fresh(id, track.size, track.mtime) {
                continue;
            }
            remaining += 1;
            if !paused {
                todo.push(PendingSong {
                    id: song.map_or_else(|| id.into(), |m| m.id.clone()),
                    title: song.map_or(&track.tags.title, |m| &m.title).clone(),
                    path: track.path.clone(),
                    size: track.size,
                    mtime: track.mtime,
                });
            }
        }
        (remaining, todo)
    }

    /// Analyzes `todo` on a worker of its own until it's done or let go.
    fn start_pass(&mut self, todo: Vec<PendingSong>) {
        let total = todo.len();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let halt = stop.clone();
        let root = self.root.clone();
        let ctx = self.ctx.clone();
        let spawned = thread::Builder::new()
            .name("string-audio-brain".into())
            .spawn(move || {
                lower_thread_priority();
                let send = |ev: Event| {
                    let ok = tx.send(ev).is_ok();
                    if let Some(c) = &ctx {
                        c.request_repaint();
                    }
                    ok
                };
                let mut model = match AudioBrainModel::load(&root) {
                    Ok(m) => m,
                    Err(e) => {
                        let _ = send(Event::Error(e));
                        return;
                    }
                };
                let mut done = 0usize;
                let mut idx = 0usize;
                let mut gaming = false;
                while idx < todo.len() {
                    if halt.load(Ordering::Relaxed) {
                        return;
                    }
                    if is_gaming_or_fullscreen() {
                        // Said once, not every look, so a game isn't interrupted by String's window drawing.
                        if !gaming && !send(Event::PausedGaming { done, total }) {
                            return;
                        }
                        gaming = true;
                        thread::sleep(Duration::from_secs(2));
                        continue;
                    }
                    gaming = false;
                    let song = &todo[idx];
                    if !send(Event::Progress {
                        done,
                        total,
                        current: song.title.to_string(),
                    }) {
                        return;
                    }
                    let should_stop = || halt.load(Ordering::Relaxed) || is_gaming_or_fullscreen();
                    // A song that makes the decoder fail outright is skipped like an unreadable one, not the pass.
                    let analyzed = catch_unwind(AssertUnwindSafe(|| {
                        let path = string_core::library::native_path(&song.path);
                        model.analyze_file(&path, song.size, song.mtime, should_stop)
                    }))
                    .unwrap_or_else(|_| Err("analysis failed".into()));
                    match analyzed {
                        Ok(profile) => {
                            done += 1;
                            idx += 1;
                            if !send(Event::Analyzed {
                                id: song.id.to_string(),
                                profile,
                                done,
                                total,
                            }) {
                                return;
                            }
                            // Brief yield between songs so foreground work always breathes.
                            thread::sleep(Duration::from_millis(60));
                        }
                        Err(e) if e == "paused" => {
                            // Retry this exact track once gaming/pause ends.
                            thread::sleep(Duration::from_millis(500));
                        }
                        Err(_) => {
                            // Unreadable/short file: skip cleanly and continue.
                            done += 1;
                            idx += 1;
                        }
                    }
                }
                let _ = send(Event::Finished);
            });
        match spawned {
            Ok(_) => {
                self.pass_done = 0;
                self.status = shown(self.carried, false, 0, total, String::new());
                self.worker = Some(Worker { rx, stop });
            }
            Err(e) => {
                self.status = AudioBrainStatus::Error(format!("couldn't start the sound analysis: {e}"));
            }
        }
    }

    /// Hears how the save on its way went, then starts the next when there is something new and it's time (`now`: as
    /// soon as the one on its way is done). The store is copied here (its profiles are shared, so that's quick) and
    /// written on a thread of its own.
    fn save(&mut self, now: bool) {
        self.save_soon |= now;
        if let Some(saving) = &self.saving {
            if !saving.is_finished() {
                return;
            }
            match self.saving.take().map(thread::JoinHandle::join) {
                Some(Ok(Ok(()))) => self.save_error = None,
                Some(Ok(Err(e))) => self.failed_save(e.to_string()),
                _ => self.failed_save("the save stopped unexpectedly".into()),
            }
        }
        if !self.dirty || !(self.save_soon || self.saved_at.elapsed() >= SAVE_EVERY) {
            return;
        }
        self.saved_at = Instant::now();
        self.save_soon = false;
        if self.store.unreadable() {
            // Refused at once, without copying anything.
            if let Err(e) = self.store.save(&self.root) {
                self.save_error = Some(e.to_string());
            }
            return;
        }
        let store = self.store.clone();
        let root = self.root.clone();
        match thread::Builder::new()
            .name("string-audio-brain-save".into())
            .spawn(move || store.save(&root))
        {
            Ok(saving) => {
                self.saving = Some(saving);
                self.dirty = false;
            }
            Err(e) => self.failed_save(format!("couldn't start saving: {e}")),
        }
    }

    fn failed_save(&mut self, why: String) {
        eprintln!("audio-brain: {why}");
        self.dirty = true;
        self.save_error = Some(why);
    }
}

/// What a pass's own count looks like with the songs done before it was last paused.
fn shown(carried: usize, paused: bool, done: usize, total: usize, current: String) -> AudioBrainStatus {
    let (done, total) = (carried + done, carried + total);
    if paused {
        AudioBrainStatus::PausedUser { done, total }
    } else {
        AudioBrainStatus::Analyzing {
            done,
            total,
            current,
        }
    }
}

impl Drop for AudioBrain {
    fn drop(&mut self) {
        // Closing waits for the save on its way, then writes here whatever came after it.
        if let Some(saving) = self.saving.take()
            && !matches!(saving.join(), Ok(Ok(())))
        {
            self.dirty = true;
        }
        if self.dirty
            && let Err(e) = self.store.save(&self.root)
        {
            eprintln!("audio-brain: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use string_extras::audio_brain::AudioProfile;

    fn profile() -> AudioProfile {
        AudioProfile {
            size: 1,
            mtime: 2,
            genres: vec![],
            styles: vec![],
            embedding: vec![1, 2, 3],
        }
    }

    fn wait_for_save(brain: &mut AudioBrain) {
        let started = Instant::now();
        while brain.saving.as_ref().is_some_and(|s| !s.is_finished()) {
            assert!(started.elapsed() < Duration::from_secs(10), "the save never finished");
            thread::sleep(Duration::from_millis(5));
        }
        brain.save(false);
    }

    #[test]
    fn saving_happens_on_a_thread_of_its_own_and_closing_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut brain = AudioBrain::new(dir.path(), false);
        brain.store.insert("a".into(), profile());
        brain.dirty = true;
        brain.save(true);
        assert!(brain.saving.is_some(), "handed to a saver");
        assert!(!brain.dirty);
        // More comes in while that save is on its way: it waits for the next, and closing writes it.
        brain.store.insert("b".into(), profile());
        brain.dirty = true;
        brain.save(true);
        drop(brain);
        let saved = AudioBrainStore::load(dir.path());
        assert_eq!(saved.len(), 2);
    }

    #[test]
    fn a_failed_save_is_said_and_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        // Where the data folder should be there is a file, so nothing can be written in it.
        let root = dir.path().join("not-a-folder");
        std::fs::write(&root, b"").unwrap();
        let mut brain = AudioBrain::new(&root, false);
        brain.store.insert("a".into(), profile());
        brain.dirty = true;
        brain.save(true);
        wait_for_save(&mut brain);
        assert!(brain.save_error().is_some());
        assert!(brain.dirty, "kept for the next try");
        brain.root = dir.path().to_path_buf();
        brain.save(true);
        wait_for_save(&mut brain);
        assert_eq!(brain.save_error(), None);
        assert!(!brain.dirty);
        assert_eq!(AudioBrainStore::load(dir.path()).len(), 1);
    }

    #[test]
    fn a_worker_that_ends_without_a_word_is_an_error_not_endless_progress() {
        let dir = tempfile::tempdir().unwrap();
        let mut brain = AudioBrain::new(dir.path(), false);
        let (tx, rx) = mpsc::channel();
        drop(tx);
        brain.downloader = Some(Worker {
            rx,
            stop: Arc::new(AtomicBool::new(false)),
        });
        brain.status = AudioBrainStatus::Downloading {
            bytes_done: 0,
            bytes_total: 0,
        };
        let s = crate::playback::Session::new(Default::default(), Default::default(), Default::default());
        brain.tick(&s);
        assert!(brain.downloader.is_none());
        assert!(matches!(brain.status(), AudioBrainStatus::Error(e) if e.contains("unexpectedly")));
    }

    #[test]
    fn the_model_files_are_looked_at_now_and_then_not_every_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut brain = AudioBrain::new(dir.path(), false);
        assert!(!brain.model_ready());
        let looked = brain.ready.unwrap().0;
        assert!(!brain.model_ready());
        assert_eq!(brain.ready.unwrap().0, looked, "the last look still holds");
        brain.ready = Some((looked - READY_FOR, false));
        assert!(!brain.model_ready());
        assert!(brain.ready.unwrap().0 > looked, "looked again once it's old");
    }

    /// Model files at their full sizes but empty: enough for `model_ready`, never to load.
    fn model_files(root: &Path) {
        let dir = model::models_dir(root);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, size) in [
            (model::MODEL_FILE, 18_027_718),
            (model::META_FILE, 14_986),
            (model::RUNTIME_DLL, 12_418_080),
        ] {
            std::fs::File::create(dir.join(name)).unwrap().set_len(size).unwrap();
        }
    }

    #[test]
    fn cancelling_a_repair_refreshes_the_status_even_with_full_size_files() {
        let dir = tempfile::tempdir().unwrap();
        model_files(dir.path());
        let mut s = Session::new(Default::default(), Default::default(), Default::default());
        s.set_setting("audioBrain", true.into());
        let mut brain = AudioBrain::new(dir.path(), false);
        brain.tick(&s);
        assert_eq!(brain.status(), &AudioBrainStatus::Done { analyzed: 0 });
        brain.status = AudioBrainStatus::Downloading { bytes_done: 0, bytes_total: 1 };
        brain.cancel_download();
        brain.tick(&s);
        assert_eq!(brain.status(), &AudioBrainStatus::Done { analyzed: 0 });
    }

    #[test]
    fn paused_at_the_start_nothing_runs_or_loads_until_resume() {
        let dir = tempfile::tempdir().unwrap();
        model_files(dir.path());
        let mut library = string_core::library::Library::default();
        for path in ["one.mp3", "two.mp3"] {
            library
                .tracks
                .push(serde_json::from_value(serde_json::json!({"path": path, "title": path})).unwrap());
        }
        let mut s = Session::new(Default::default(), Default::default(), library);
        s.state
            .fields
            .insert("set".into(), serde_json::json!({"audioBrain": true, "audioBrainPaused": true}));
        let mut brain = AudioBrain::new(dir.path(), false);
        brain.tick(&s);
        assert!(brain.worker.is_none(), "no worker, so no model in memory");
        assert_eq!(brain.status(), &AudioBrainStatus::PausedUser { done: 0, total: 2 });
        // Songs done before a pause still count after it.
        brain.carried = 5;
        brain.built_for = None;
        brain.tick(&s);
        assert_eq!(brain.status(), &AudioBrainStatus::PausedUser { done: 5, total: 7 });
    }

    #[test]
    fn analysis_queue_preserves_duplicate_occurrences_and_uses_each_files_own_path() {
        use serde_json::json;
        let dir = tempfile::tempdir().unwrap();
        let mut library = string_core::library::Library::default();
        for (i, path) in ["A.wav", "a.wav", "b.wav", "Fresh.wav", "c.wav"]
            .iter()
            .enumerate()
        {
            library.tracks.push(
                serde_json::from_value(
                    json!({"path":path, "title":format!("Title {i}"), "size":i+1,"mtime":2}),
                )
                .unwrap(),
            );
        }
        let mut s = Session::new(Default::default(), Default::default(), library);
        let mut brain = AudioBrain::new(dir.path(), false);
        brain.store.insert(
            "fresh.wav".into(),
            AudioProfile {
                size: 4,
                ..profile()
            },
        );
        s.state
            .fields
            .object("hidden")
            .insert("b.wav".into(), true.into());
        for edit in 0..3 {
            if edit == 1 {
                s.library.tracks.remove(1);
                s.library.tracks.push(
                    serde_json::from_value(
                        json!({"path":"Björk.wav","title":"Álbum","size":23,"mtime":5}),
                    )
                    .unwrap(),
                );
            } else if edit == 2 {
                s.rebuild();
            }
            let expected: Vec<_> = s
                .library
                .tracks
                .iter()
                .filter_map(|track| {
                    let id = track.id();
                    if s.state.hidden(&id) || brain.store.is_fresh(&id, track.size, track.mtime) {
                        return None;
                    }
                    let title = s
                        .models
                        .by_id
                        .get(&id)
                        .map_or(&track.tags.title, |m| &m.title);
                    Some((id, title, track))
                })
                .collect();
            let (count, paused) = brain.pending_songs(&s, true);
            assert_eq!(count, expected.len());
            assert_eq!(paused.capacity(), 0);
            let (count, pending) = brain.pending_songs(&s, false);
            assert_eq!(count, expected.len());
            assert_eq!(pending.len(), expected.len());
            for (song, (id, title, track)) in pending.iter().zip(expected) {
                assert_eq!(song.id.as_str(), id);
                assert!(Arc::ptr_eq(&song.title, title));
                assert!(Arc::ptr_eq(&song.path, &track.path));
                assert_eq!((song.size, song.mtime), (track.size, track.mtime));
            }
        }
    }

    #[test]
    fn paused_analysis_sees_pending_removals_hides_and_file_changes_between_rebuilds() {
        use serde_json::json;
        let dir = tempfile::tempdir().unwrap();
        model_files(dir.path());
        let mut library = string_core::library::Library::default();
        for path in ["a.wav", "b.wav", "c.wav"] {
            library.tracks.push(
                serde_json::from_value(json!({"path":path,"title":path,"size":1,"mtime":2}))
                    .unwrap(),
            );
        }
        let mut s = Session::new(Default::default(), Default::default(), library);
        s.set_setting("audioBrain", true.into());
        s.set_setting("audioBrainPaused", true.into());
        let mut brain = AudioBrain::new(dir.path(), false);
        brain.store.insert("a.wav".into(), profile());
        let mut check = |s: &Session, expected| {
            brain.tick(s);
            assert_eq!(
                brain.status(),
                &AudioBrainStatus::PausedUser {
                    done: 0,
                    total: expected
                }
            );
            assert!(brain.worker.is_none());
        };
        check(&s, 2);
        let original = s.song_revision();
        s.toggle_like(&["b.wav"]);
        s.models.sort_songs(&s.state);
        assert_eq!(s.song_revision(), original);
        check(&s, 2);
        s.state
            .fields
            .object("hidden")
            .insert("b.wav".into(), true.into());
        check(&s, 1);
        s.library.tracks[0].mtime += 1;
        check(&s, 2);
        s.library.tracks.remove(0);
        check(&s, 1);
        s.state.fields.remove("hidden");
        s.rebuild();
        check(&s, 2);
    }

    #[test]
    fn a_paused_pass_counts_on_after_resume() {
        assert_eq!(
            shown(40, false, 2, 60, "Song".into()),
            AudioBrainStatus::Analyzing {
                done: 42,
                total: 100,
                current: "Song".into()
            }
        );
        assert_eq!(shown(40, true, 0, 60, String::new()), AudioBrainStatus::PausedUser { done: 40, total: 100 });
    }
}
