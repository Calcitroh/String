//! Background manager for String's local Essentia `Discogs-EffNet` audio brain:
//! - Opt-in download (~31 MB total: 17.2 MB ONNX model + official onnxruntime.dll).
//! - Low OS thread priority (`THREAD_PRIORITY_BELOW_NORMAL`).
//! - Automatically pauses while fullscreen 3D games / fullscreen apps are active.
//! - Permanently caches results by `(id, file_size, mtime)` in `<data>\audio-brain.json`.

use crate::playback::Session;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};
use string_extras::audio_brain::{
    AudioBrainModel, AudioBrainStore, AudioProfile, DownloadProgress, ModelStatus,
    is_gaming_or_fullscreen, lower_thread_priority, model,
};

const SAVE_EVERY: Duration = Duration::from_secs(20);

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
    paused: Arc<AtomicBool>,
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
    built_for: Option<u64>,
    last_on: Option<bool>,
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
            built_for: None,
            last_on: None,
            ctx: None,
        }
    }

    pub fn status(&self) -> &AudioBrainStatus {
        &self.status
    }

    pub fn model_ready(&self) -> bool {
        model::status(&self.root) == ModelStatus::Ready
    }

    /// Start downloading the ~31 MB local audio model + ONNX runtime on explicit user click.
    pub fn start_download(&mut self) {
        if self.smoke || self.downloader.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let halt = stop.clone();
        let root = self.root.clone();
        let ctx = self.ctx.clone();
        let _ = thread::Builder::new()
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
        self.status = AudioBrainStatus::Downloading {
            bytes_done: 0,
            bytes_total: 0,
        };
        self.downloader = Some(Worker { rx, stop, paused });
    }

    pub fn cancel_download(&mut self) {
        self.downloader = None;
        if !self.model_ready() {
            self.status = AudioBrainStatus::NeedsDownload;
        }
    }

    pub fn tick(&mut self, s: &Session) {
        if self.smoke {
            self.status = AudioBrainStatus::Off;
            return;
        }
        // Poll active download first.
        if let Some(dl) = &self.downloader {
            let mut finished = false;
            for ev in dl.rx.try_iter() {
                match ev {
                    Event::DownloadProgress(p) => {
                        self.status = AudioBrainStatus::Downloading {
                            bytes_done: p.bytes_done,
                            bytes_total: p.bytes_total,
                        };
                    }
                    Event::DownloadDone(Ok(())) => {
                        finished = true;
                        self.built_for = None; // Trigger scan pass now that model is ready.
                    }
                    Event::DownloadDone(Err(e)) => {
                        finished = true;
                        self.status = if e == "cancelled" {
                            AudioBrainStatus::NeedsDownload
                        } else {
                            AudioBrainStatus::Error(e)
                        };
                    }
                    _ => {}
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

        if let Some(w) = &self.worker {
            w.paused.store(user_paused, Ordering::Relaxed);
            let mut ended = false;
            for ev in w.rx.try_iter() {
                match ev {
                    Event::Analyzed {
                        id,
                        profile,
                        done,
                        total,
                    } => {
                        self.store.insert(id, profile);
                        self.dirty = true;
                        self.status = if user_paused {
                            AudioBrainStatus::PausedUser { done, total }
                        } else {
                            AudioBrainStatus::Analyzing {
                                done,
                                total,
                                current: String::new(),
                            }
                        };
                    }
                    Event::Progress {
                        done,
                        total,
                        current,
                    } => {
                        self.status = if user_paused {
                            AudioBrainStatus::PausedUser { done, total }
                        } else {
                            AudioBrainStatus::Analyzing {
                                done,
                                total,
                                current,
                            }
                        };
                    }
                    Event::PausedGaming { done, total } => {
                        self.status = AudioBrainStatus::PausedGaming { done, total };
                    }
                    Event::Finished => {
                        ended = true;
                        self.status = AudioBrainStatus::Done {
                            analyzed: self.store.len(),
                        };
                    }
                    Event::Error(e) => {
                        ended = true;
                        self.status = AudioBrainStatus::Error(e);
                    }
                    _ => {}
                }
            }
            if ended {
                self.worker = None;
                self.save(true);
            }
        }

        if self.worker.is_none() && self.built_for != Some(s.generation) {
            self.built_for = Some(s.generation);
            // Collect unanalyzed or changed visible songs.
            let mut todo: Vec<(String, String, PathBuf, u64, i64)> = Vec::new();
            for track in &s.library.tracks {
                let id = track.id();
                if s.state.hidden(&id) {
                    continue;
                }
                if self.store.is_fresh(&id, track.size, track.mtime) {
                    continue;
                }
                let path = string_core::library::native_path(&track.path);
                let title = s
                    .models
                    .by_id
                    .get(&id)
                    .map(|m| m.title.clone())
                    .unwrap_or_else(|| track.tags.title.clone());
                todo.push((id, title, path, track.size, track.mtime));
            }
            if todo.is_empty() {
                self.status = AudioBrainStatus::Done {
                    analyzed: self.store.len(),
                };
            } else {
                let total = todo.len();
                let (tx, rx) = mpsc::channel();
                let stop = Arc::new(AtomicBool::new(false));
                let paused = Arc::new(AtomicBool::new(user_paused));
                let halt = stop.clone();
                let pause_flag = paused.clone();
                let root = self.root.clone();
                let ctx = self.ctx.clone();
                let _ = thread::Builder::new()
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
                        while idx < todo.len() {
                            if halt.load(Ordering::Relaxed) {
                                return;
                            }
                            if pause_flag.load(Ordering::Relaxed) {
                                let _ = send(Event::Progress {
                                    done,
                                    total,
                                    current: String::new(),
                                });
                                thread::sleep(Duration::from_millis(400));
                                continue;
                            }
                            if is_gaming_or_fullscreen() {
                                let _ = send(Event::PausedGaming { done, total });
                                thread::sleep(Duration::from_secs(2));
                                continue;
                            }
                            let (id, title, path, size, mtime) = &todo[idx];
                            if !send(Event::Progress {
                                done,
                                total,
                                current: title.clone(),
                            }) {
                                return;
                            }
                            let should_stop = || {
                                halt.load(Ordering::Relaxed)
                                    || pause_flag.load(Ordering::Relaxed)
                                    || is_gaming_or_fullscreen()
                            };
                            match model.analyze_file(path, *size, *mtime, should_stop) {
                                Ok(profile) => {
                                    done += 1;
                                    idx += 1;
                                    if !send(Event::Analyzed {
                                        id: id.clone(),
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
                self.status = if user_paused {
                    AudioBrainStatus::PausedUser { done: 0, total }
                } else {
                    AudioBrainStatus::Analyzing {
                        done: 0,
                        total,
                        current: String::new(),
                    }
                };
                self.worker = Some(Worker { rx, stop, paused });
            }
        }
        self.save(false);
    }

    fn save(&mut self, now: bool) {
        if self.dirty && (now || self.saved_at.elapsed() >= SAVE_EVERY) {
            match self.store.save(&self.root) {
                Ok(()) => self.dirty = false,
                Err(e) => eprintln!("audio-brain: {e}"),
            }
            self.saved_at = Instant::now();
        }
    }
}

impl Drop for AudioBrain {
    fn drop(&mut self) {
        self.save(true);
    }
}
