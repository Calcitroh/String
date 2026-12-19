use crate::playback::{LibrarySnapshot, Session};
use crossbeam_channel::{Receiver, bounded};
use egui::Context;
use std::{collections::HashSet, path::PathBuf, sync::Arc, thread, time::Instant};
use string_core::library::{Library, ScanReport};
struct Job {
    rx: Receiver<(LibrarySnapshot, ScanReport)>,
    inputs: Arc<[Vec<PathBuf>; 2]>,
    /// `Session::removals` when the scan started
    removals: u64,
    reread: Arc<HashSet<String>>,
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
    // Compare against the live settings without allocating every path again.
    // Keep Path's equality rules, order, duplicates and non-string filtering.
    fn same_inputs(s: &Session, inputs: &[Vec<PathBuf>; 2]) -> bool {
        ["roots", "files"].into_iter().zip(inputs).all(|(key, saved)| {
            s.field(key)
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(std::path::Path::new))
                .eq(saved.iter().map(PathBuf::as_path))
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
                    if Self::same_inputs(s, &j.inputs) && j.removals == s.removals {
                        // Edits made while this scan ran still refer to the previous catalog.
                        s.remember_saved_song_files();
                        let relinked = s.state.relink_saved_songs(&lib);
                        s.state_dirty |= relinked;
                        if report.changed() || relinked {
                            s.library = lib;
                            s.library.accept_scan();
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
            let inputs = Arc::new(Self::inputs(s));
            let worker_inputs = inputs.clone();
            let (tx, rx) = bounded(1);
            let mut lib = s.library.clone();
            let reread = Arc::new(std::mem::take(&mut self.reread));
            let force = reread.clone();
            let ctx = ctx.clone();
            self.job = Some(Job {
                rx,
                inputs,
                removals: s.removals,
                reread,
                start: Instant::now(),
            });
            thread::spawn(move || {
                // Pass the shared wrapper through to the scanner. Taking &mut Library
                // here would copy every track even on a fully cached scan.
                if !force.is_empty() {
                    for t in &mut lib.tracks {
                        if force.contains(&*t.path) {
                            t.read_error = 1;
                        }
                    }
                }
                let [roots, files] = worker_inputs.as_ref();
                let rep = Library::scan_candidate_once(&mut lib, roots, files);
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
    fn input_check_matches_the_original_snapshot_rules() {
        let mut s = Session::new(Default::default(), Default::default(), Default::default());
        s.set_field("roots", serde_json::json!(["a", "b", 3]));
        s.set_field("files", serde_json::json!(["one", "one"]));
        let saved = Scanner::inputs(&s);
        for files in [
            serde_json::json!(["one", null, "one"]),
            serde_json::json!(["one"]),
            serde_json::json!(["one", "two"]),
            serde_json::json!([]),
        ] {
            s.set_field("files", files);
            assert_eq!(Scanner::same_inputs(&s, &saved), Scanner::inputs(&s) == saved);
        }
        s.set_field("roots", serde_json::json!(["b", "a"]));
        s.set_field("files", serde_json::json!(["one", "one"]));
        assert!(!Scanner::same_inputs(&s, &saved));
    }

    #[test]
    fn cached_scan_shares_rows_and_a_changed_scan_keeps_old_snapshots_and_slots() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let roots = [root.to_owned()];
        let bytes = [0x1a, 0x45, 0xdf, 0xa3];
        for name in ["a.webm", "b.webm", "c.webm", "d.webm"] {
            fs::write(root.join(name), bytes).unwrap();
        }
        let mut library = Library::default();
        assert_eq!(library.scan_once(&roots, &[]).read, 4);
        // Reopening the cache clears the scanner's in-memory first-scan flag.
        let mut cached: Library =
            serde_json::from_value(serde_json::to_value(library).unwrap()).unwrap();
        cached.tracks[3].extra.insert("custom".into(), 17.into());
        let s = Session::new(Default::default(), Default::default(), cached);
        let mut candidate = s.library.clone();
        let report = Library::scan_candidate_once(&mut candidate, &roots, &[]);
        assert!(!report.changed());
        assert_eq!(report.reused, 4);
        assert!(std::ptr::eq(&*s.library, &*candidate));

        fs::remove_file(root.join("a.webm")).unwrap();
        fs::remove_file(root.join("c.webm")).unwrap();
        fs::write(root.join("d.webm"), bytes.repeat(2)).unwrap();
        fs::write(root.join("aa.webm"), bytes).unwrap();
        fs::write(root.join("cover.jpg"), b"picture").unwrap();
        let report = Library::scan_candidate_once(&mut candidate, &roots, &[]);
        assert_eq!((report.read, report.reused, report.removed), (2, 1, 2));
        assert_eq!(report.covers_changed, 1);
        assert_eq!(s.library.tracks.len(), 4);
        assert!(s.library.tracks[1].cover.is_empty());
        assert_eq!(s.library.tracks[3].size, 4);
        assert_eq!(candidate.tracks.len(), 3);
        assert!(candidate.tracks[0].path.ends_with("b.webm"));
        assert!(candidate.tracks[1].path.ends_with("d.webm"));
        assert!(candidate.tracks[2].path.ends_with("aa.webm"));
        assert_eq!(candidate.tracks[1].extra["custom"], 17);
        assert_eq!(candidate.tracks[1].added, s.library.tracks[3].added);
        assert_eq!(candidate.tracks[1].size, 8);
        assert!(
            candidate
                .tracks
                .iter()
                .all(|t| t.cover.ends_with("cover.jpg"))
        );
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
