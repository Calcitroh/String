use crate::playback::Session;
use crossbeam_channel::{Receiver, bounded};
use egui::Context;
use std::{collections::HashSet, path::PathBuf, thread, time::Instant};
use string_core::library::{Library, ScanReport};
struct Job {
    rx: Receiver<(Library, ScanReport)>,
    inputs: [Vec<PathBuf>; 2],
    /// `Session::removals` when the scan started
    removals: u64,
    reread: HashSet<String>,
    start: Instant,
}

#[derive(Default)]
pub struct Scanner {
    job: Option<Job>,
    /// An accepted duplicate move must transfer its history before a scan can remove its row.
    pub(crate) recycling: bool,
    pub requested: bool,
    pub completed: usize,
    /// Whether the last scan whose result was taken had no issues (None before the first one).
    pub(crate) last_clean: Option<bool>,
    reread: HashSet<String>,
}
impl Scanner {
    /// A file changed identity even though its cached length and write time can still match.
    pub fn reread_files(&mut self, paths: HashSet<String>) {
        self.reread.extend(paths);
        self.requested = true;
    }
    pub fn running(&self) -> bool {
        self.job.is_some()
    }
    pub fn status(&self) -> Option<String> {
        let j = self.job.as_ref()?;
        Some(format!(
            "Scanning {} locations · {}s",
            j.inputs[0].len() + j.inputs[1].len(),
            j.start.elapsed().as_secs()
        ))
    }
    fn inputs(s: &Session) -> [Vec<PathBuf>; 2] {
        ["roots", "files"].map(|key| {
            s.field(key)
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(PathBuf::from))
                .collect()
        })
    }
    pub fn poll(&mut self, s: &mut Session, ctx: &Context) -> Vec<String> {
        let mut errors = vec![];
        if self.recycling {
            return errors;
        }
        if let Some(j) = &self.job {
            match j.rx.try_recv() {
                Ok((lib, report)) => {
                    // a song moved to the Recycle Bin since this scan began would come back with its result
                    if j.inputs == Self::inputs(s) && j.removals == s.removals {
                        // Edits made while this scan ran still refer to the previous catalog.
                        s.remember_saved_song_files();
                        let relinked = s.state.relink_saved_songs(&lib);
                        s.state_dirty |= relinked;
                        if report.changed() || relinked {
                            s.library = lib;
                            s.library_dirty |= report.changed();
                            s.rebuild();
                        }
                        if !self.requested {
                            crate::playlist_add::resolve_folders(s, &report.complete_folders);
                        }
                        self.last_clean = Some(report.issues.is_empty());
                        errors.extend(
                            report
                                .issues
                                .into_iter()
                                .map(|e| format!("Scanning {}: {}", e.path.display(), e.error)),
                        );
                    } else {
                        self.reread.extend(j.reread.iter().cloned());
                        self.requested = true;
                    }
                    self.job = None;
                    self.completed += 1;
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.job = None;
                    errors.push("Library scan stopped unexpectedly.".into())
                }
                _ => {}
            }
        }
        if self.requested && self.job.is_none() {
            self.requested = false;
            let inputs = Self::inputs(s);
            let [roots, files] = inputs.clone();
            let (tx, rx) = bounded(1);
            let mut lib = s.library.clone();
            let reread = std::mem::take(&mut self.reread);
            if !reread.is_empty() {
                for t in &mut lib.tracks {
                    if reread.contains(&t.path) {
                        t.read_error = 1; // bypass cache reuse in this scan only
                    }
                }
            }
            let ctx = ctx.clone();
            self.job = Some(Job {
                rx,
                inputs,
                removals: s.removals,
                reread,
                start: Instant::now(),
            });
            thread::spawn(move || {
                let rep = lib.scan(&roots, &files);
                let _ = tx.send((lib, rep));
                ctx.request_repaint();
            });
        }
        errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Storage;
    use std::{fs, time::Duration};
    use string_core::data::DataFolder;

    fn scan(s: &mut Session) {
        let ctx = Context::default();
        let mut scanner = Scanner {
            requested: true,
            ..Default::default()
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while scanner.completed == 0 {
            assert!(scanner.poll(s, &ctx).is_empty());
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn saved_like_and_playlist_follow_a_renamed_file_on_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path().join("Music");
        fs::create_dir(&music).unwrap();
        let old = music.join("before.flac");
        let new = music.join("after.flac");
        fs::write(
            &old,
            include_bytes!("../../string-core/tests/fixtures/tag-scan/tone.flac"),
        )
        .unwrap();
        let folder = DataFolder::new(dir.path().join("profile"), dir.path().join("backup"));
        let (mut storage, mut s) = Storage::open(&folder, &Context::default()).unwrap();
        s.set_field("roots", serde_json::json!([music]));
        scan(&mut s);
        let ids = s.models.songs.clone();
        s.toggle_like(&ids);
        let playlist = s.new_playlist("Mix".into(), &ids);
        assert!(!storage.flush(&mut s).failed());
        drop(storage);
        fs::rename(&old, &new).unwrap();
        fs::write(
            &old,
            include_bytes!("../../string-core/tests/fixtures/tag-scan/tone.ogg"),
        )
        .unwrap();
        let (mut storage, mut s) = Storage::open(&folder, &Context::default()).unwrap();
        scan(&mut s);
        let id = string_core::library::track_id(new.to_str().unwrap());
        assert_eq!(&*s.models.liked, std::slice::from_ref(&id));
        assert_eq!(s.playlist_entries(&playlist)[0].1, id);
        assert!(!storage.flush(&mut s).failed());
        assert!(
            folder.open().unwrap().state.value.fields["liked"]
                .get(id)
                .is_some()
        );
    }
}
