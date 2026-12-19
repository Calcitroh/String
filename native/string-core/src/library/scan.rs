//! Discover music and folder art, then refresh changed rows in parallel.

#[cfg(windows)]
use super::native_path;
use super::{Art, Issue, Library, ScanReport, Track, track_id};
use crate::tags;
use rayon::prelude::*;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs, io,
    ops::DerefMut,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

fn audio(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| {
        matches!(
            e,
            "mp3"
                | "flac"
                | "m4a"
                | "m4b"
                | "aac"
                | "ogg"
                | "oga"
                | "opus"
                | "wav"
                | "weba"
                | "webm"
        )
    })
}
/// Whether a scan takes a file of this name as a song: by its extension, in any case.
pub fn is_song_name(name: &str) -> bool {
    audio(&name.to_lowercase())
}
fn cover(name: &str) -> bool {
    let Some((base, ext)) = name.rsplit_once('.') else {
        return false;
    };
    if !matches!(ext, "jpg" | "jpeg" | "png" | "webp") {
        return false;
    }
    if matches!(base, "cover" | "folder" | "front" | "album" | "art") {
        return true;
    }
    let Some(rest) = base.strip_prefix("albumart") else {
        return false;
    };
    let rest = rest
        .strip_suffix("large")
        .or_else(|| rest.strip_suffix("small"))
        .unwrap_or(rest);
    rest.is_empty()
        || rest
            .strip_prefix("_{")
            .and_then(|s| s.strip_suffix('}'))
            .is_some_and(|s| !s.contains('}'))
}
fn millis(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map_or_else(
        |e| -(e.duration().as_millis() as i64),
        |d| d.as_millis() as i64,
    )
}
fn path_string(path: &Path) -> io::Result<Cow<'_, str>> {
    if let Some(s) = path.to_str() {
        return Ok(Cow::Borrowed(s));
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let units: Vec<_> = path.as_os_str().encode_wide().collect();
        Ok(Cow::Owned(crate::data::text::from_units(&units)))
    }
    #[cfg(not(windows))]
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "path is not Unicode",
    ))
}
/// The filename spelling used in a profile. On Windows, `native_path` restores
/// the exact UTF-16 filename, including isolated surrogate code units.
pub fn saved_path(path: &Path) -> Cow<'_, str> {
    path_string(path).unwrap_or_else(|_| path.to_string_lossy())
}
// Folder and loose-file selections can come from either the profile or the OS.
fn scan_input(path: &Path) -> Cow<'_, Path> {
    #[cfg(windows)]
    if let Some(saved) = path.to_str().filter(|s| s.contains('\0')) {
        return Cow::Owned(native_path(saved));
    }
    Cow::Borrowed(path)
}
#[cfg(windows)]
fn child(path: &Path, name: &str) -> PathBuf {
    native_path(&format!(
        "{}\\{}",
        saved_path(path).trim_end_matches(['\\', '/']),
        name
    ))
}
#[cfg(not(windows))]
fn child(path: &Path, name: &str) -> PathBuf {
    path.join(name)
}
fn dir(s: &str) -> &str {
    s.rsplit_once(['\\', '/']).map_or("", |(d, _)| d)
}
fn below(id: &str, root: &str) -> bool {
    id.strip_prefix(root.trim_end_matches(['\\', '/']))
        .is_some_and(|s| s.starts_with(['\\', '/']))
}

const MAX_DEPTH: u8 = 14;

fn traversable(name: &str) -> bool {
    !name.starts_with(['.', '$'])
        && !matches!(
            name,
            "node_modules" | "system volume information" | "__macosx"
        )
}
/// Whether a scan goes into a subfolder of this name, found in a folder `depth` folders below the one scanned.
pub fn scan_enters(name: &str, depth: u8) -> bool {
    depth < MAX_DEPTH && traversable(&name.to_lowercase())
}

struct Found {
    path: String,
    created: u64,
    size: u64,
    mtime: i64,
}
/// The folder links (symlinks, junctions) on the way to a folder, as the real folder holding each one. A link back to
/// one of them, to this folder or to a folder above one, leads round in a loop and is left out. Where a link leads is
/// kept too: a scan follows links to the same real folder once, so many names for one folder (a folder of links to the
/// next folder, again and again) can't multiply the work at every level.
struct Links<'a> {
    folder: &'a Path,
    crossed: &'a [PathBuf],
    real: Option<Option<PathBuf>>,
}
impl Links<'_> {
    /// The links on the way to the folder `link` leads to and that real folder (when it can be told), or `None` for a
    /// loop.
    fn through(&mut self, link: &Path) -> Option<(Vec<PathBuf>, Option<PathBuf>)> {
        let folder = self.folder;
        let here = self
            .real
            .get_or_insert_with(|| fs::canonicalize(folder).ok());
        let (Ok(target), Some(here)) = (fs::canonicalize(link), here.as_ref()) else {
            // Where it leads can't be told: followed, as before.
            return Some((self.crossed.to_vec(), None));
        };
        if self
            .crossed
            .iter()
            .chain([here])
            .any(|p| p.starts_with(&target))
        {
            return None;
        }
        Some((self.crossed.iter().chain([here]).cloned().collect(), Some(target)))
    }
}

#[derive(Default)]
struct Listing {
    /// Subfolders to list next: the path, the links crossed on the way, and the real folder a link leads to.
    dirs: Vec<(PathBuf, Vec<PathBuf>, Option<PathBuf>)>,
    files: Vec<Found>,
    cover: std::sync::Arc<str>,
    issues: Vec<Issue>,
    unread: Vec<String>,
}
impl Listing {
    fn file(&mut self, path: &Path, m: &fs::Metadata) -> io::Result<()> {
        if m.is_file() && m.len() > 0 {
            self.files.push(Found {
                path: path_string(path)?.into_owned(),
                created: super::song_files::creation_time(m),
                size: m.len(),
                mtime: millis(m.modified()?),
            });
        }
        Ok(())
    }
    fn entry(
        &mut self,
        entry: fs::DirEntry,
        path: &Path,
        name: &str,
        depth: u8,
        links: &mut Links,
    ) -> io::Result<()> {
        let kind = entry.file_type()?;
        // A folder picture that is a link could show (and, with a cover server, publish) a picture from anywhere, or
        // reach out to a file share: only a real file in the folder is its cover, and a link isn't even followed.
        if kind.is_symlink() && cover(name) {
            return Ok(());
        }
        let visit = depth < MAX_DEPTH && traversable(name);
        let m = if kind.is_symlink() {
            match fs::metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    // A missing directory target leaves this part of the scan unfinished.
                    #[cfg(windows)]
                    let could_be_dir = std::os::windows::fs::FileTypeExt::is_symlink_dir(&kind);
                    #[cfg(not(windows))]
                    let could_be_dir = true; // The link itself does not record its target's type.
                    if could_be_dir && visit {
                        self.inaccessible(path, error);
                    }
                    return Ok(());
                }
                result => result?,
            }
        } else {
            entry.metadata()?
        };
        if m.is_dir() {
            if visit {
                let (crossed, target) = if kind.is_symlink() {
                    let Some(through) = links.through(path) else {
                        return Ok(());
                    };
                    through
                } else {
                    (links.crossed.to_vec(), None)
                };
                self.dirs.push((path.to_owned(), crossed, target));
            }
        } else if cover(name) {
            if self.cover.is_empty()
                || ["cover.", "folder.", "front."]
                    .iter()
                    .any(|s| name.starts_with(s))
            {
                self.cover = path_string(path)?.as_ref().into();
            }
        } else if audio(name) {
            self.file(path, &m)?;
        }
        Ok(())
    }
    fn inaccessible(&mut self, path: &Path, error: io::Error) {
        self.unread.push(track_id(&saved_path(path)));
        self.issues.push(Issue {
            path: path.into(),
            error,
        });
    }
}
fn list(root: &Path, depth: u8, crossed: &[PathBuf]) -> Listing {
    let mut out = Listing::default();
    let root = scan_input(root);
    let root = root.as_ref();
    let mut links = Links {
        folder: root,
        crossed,
        real: None,
    };
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => {
            out.inaccessible(root, error);
            return out;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(error) => {
                // The missed name is unknown, so keep cached descendants of this folder.
                out.inaccessible(root, error);
                continue;
            }
        };
        let name = entry.file_name();
        let Ok(name) = path_string(Path::new(&name)) else {
            continue;
        };
        let path = child(root, &name);
        if let Err(error) = out.entry(entry, &path, &name.to_lowercase(), depth, &mut links)
            && error.kind() != io::ErrorKind::NotFound
        {
            out.inaccessible(&path, error);
        }
    }
    out
}

impl Library {
    /// This folded folder ID and the parent root IDs from which a scan can enumerate it.
    /// Keep the spelling used by the scanner when it constructs a child's song ID.
    pub fn scan_ancestors(folder: &str) -> impl Iterator<Item = &str> {
        std::iter::successors(Some(folder.trim_end_matches(['\\', '/'])), |&p| {
            let (parent, name) = p.rsplit_once(std::path::MAIN_SEPARATOR)?;
            (!name.is_empty() && !(cfg!(windows) && name.contains('/')) && traversable(name))
                .then_some(parent)
        })
        .take(usize::from(MAX_DEPTH) + 1)
    }

    /// A desktop rescan runs on its own background thread. Let its parallel
    /// workers and their thread-local buffers exit once the batch is done.
    pub fn scan_once(&mut self, roots: &[PathBuf], loose: &[PathBuf]) -> ScanReport {
        let report = Self::scan_candidate_once(&mut &mut *self, roots, loose);
        self.accept_scan();
        report
    }

    /// The desktop keeps a shared snapshot until a change actually requires a
    /// private copy. An unchanged result can still be discarded as stale.
    /// Call accept_scan on installation, including a relink-only installation.
    pub fn scan_candidate_once(
        cache: &mut (impl DerefMut<Target = Self> + Send),
        roots: &[PathBuf],
        loose: &[PathBuf],
    ) -> ScanReport {
        match rayon::ThreadPoolBuilder::new().build() {
            Ok(pool) => pool.install(|| Self::scan_candidate(cache, roots, loose)),
            Err(_) => Self::scan_candidate(cache, roots, loose),
        }
    }

    /// Even an empty first scan counts when choosing dates for later additions.
    pub fn accept_scan(&mut self) {
        self.scanned = true;
    }

    pub fn scan(&mut self, roots: &[PathBuf], loose: &[PathBuf]) -> ScanReport {
        let report = Self::scan_candidate(&mut &mut *self, roots, loose);
        self.accept_scan();
        report
    }

    fn scan_candidate(
        cache: &mut impl DerefMut<Target = Self>,
        roots: &[PathBuf],
        loose: &[PathBuf],
    ) -> ScanReport {
        let mut report = ScanReport::default();
        let mut found = HashMap::new();
        let mut covers = HashMap::new();
        let mut unread = vec![];
        let mut keep = HashSet::new();
        let mut seen = HashSet::new();
        let mut followed = HashSet::new();
        let mut dirs: Vec<_> = roots.iter().map(|root| (root.clone(), vec![], None)).collect();
        for depth in 0..=MAX_DEPTH {
            dirs.retain(|(p, _, target): &(PathBuf, Vec<PathBuf>, Option<PathBuf>)| {
                seen.insert(track_id(&saved_path(p)))
                    && target
                        .as_ref()
                        .is_none_or(|t| followed.insert(track_id(&saved_path(t))))
            });
            if dirs.is_empty() {
                break;
            }
            let batch: Vec<_> = dirs
                .par_iter()
                .map(|(root, crossed, _)| list(root, depth, crossed))
                .collect();
            let mut next = vec![];
            for ((root, _, _), l) in dirs.iter().zip(batch) {
                covers.insert(
                    track_id(saved_path(root).trim_end_matches(['\\', '/'])),
                    l.cover,
                );
                next.extend(l.dirs);
                report.issues.extend(l.issues);
                unread.extend(l.unread);
                for f in l.files {
                    found.insert(track_id(&f.path), f);
                }
            }
            dirs = next;
        }
        for path in loose {
            let path = scan_input(path);
            let path = path.as_ref();
            let mut l = Listing::default();
            match fs::metadata(path).and_then(|m| l.file(path, &m)) {
                Ok(()) => {
                    for f in l.files {
                        found.insert(track_id(&f.path), f);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    keep.insert(track_id(&saved_path(path)));
                    report.issues.push(Issue {
                        path: path.to_owned(),
                        error,
                    });
                }
            }
        }
        let now = millis(SystemTime::now());
        let first = !cache.scanned && cache.tracks.is_empty();
        let mut todo = vec![];
        let mut removed = vec![];
        for i in 0..cache.tracks.len() {
            let t = &cache.tracks[i];
            let id = t.id();
            if let Some(f) = found.remove(&id) {
                let cover = covers.get(dir(&id));
                if t.read_error == 0 && t.size == f.size && t.mtime == f.mtime {
                    report.reused += 1;
                    let cover_changed = &*t.cover != cover.map_or("", AsRef::as_ref);
                    if !super::song_files::cached_at(&t.file_key, f.created) {
                        let key = fs::File::open(super::native_path(&f.path)).ok()
                            .and_then(|file| super::song_files::file_key(&file))
                            .unwrap_or_default();
                        if key != t.file_key {
                            cache.tracks[i].file_key = key;
                            report.identities_changed = true;
                        }
                    }
                    if cover_changed {
                        cache.tracks[i].cover = cover.cloned().unwrap_or_default();
                        report.covers_changed += 1;
                    }
                } else {
                    // Replacements use the slot after earlier removals are compacted.
                    todo.push((
                        f,
                        cover.cloned().unwrap_or_default(),
                        t.added,
                        Some(i - removed.len()),
                    ));
                }
            } else if !keep.contains(&id)
                && !unread.iter().any(|r| id == *r || below(&id, r))
                && !t.selected_wide_path_exists(roots, loose)
            {
                removed.push(i);
            }
        }
        report.removed = removed.len();
        if !removed.is_empty() {
            let mut removed = removed.into_iter().peekable();
            let mut index = 0;
            cache.tracks.retain(|_| {
                let keep = removed.next_if_eq(&index).is_none();
                index += 1;
                keep
            });
        }
        let additions = found.len();
        for (id, f) in found {
            let added = Some(if first { f.mtime } else { now }).filter(|&v| v != 0);
            todo.push((
                f,
                covers.get(dir(&id)).cloned().unwrap_or_default(),
                added,
                None,
            ));
        }
        todo.sort_unstable_by(|a, b| a.0.path.cmp(&b.0.path));
        report.read = todo.len();
        let rows: Vec<_> = todo
            .into_par_iter()
            .map(|(f, cover, added, slot)| {
                let mut t = Track {
                    path: f.path.into(),
                    size: f.size,
                    mtime: f.mtime,
                    added,
                    cover,
                    ..Default::default()
                };
                let mut issue = None;
                let path = scan_input(Path::new(&*t.path));
                let metadata = fs::File::open(&path).and_then(|file| {
                    t.file_key = super::song_files::file_key(&file).unwrap_or_default();
                    tags::read_file(file)
                });
                match metadata {
                    Ok(meta) => {
                        t.tags = meta.tags;
                        if meta.cover_mime.is_some() {
                            t.art = Art::Present;
                        }
                    }
                    Err(error) => {
                        t.read_error = 1;
                        issue = Some(Issue {
                            path: path.into_owned(),
                            error,
                        });
                    }
                }
                (slot, t, issue)
            })
            .collect();
        if additions != 0 {
            cache.tracks.reserve_exact(additions);
        }
        let mut labels = super::labels::Labels::default();
        for (slot, mut t, issue) in rows {
            labels.share(&mut t.tags);
            if let Some(i) = slot {
                t.extra = std::mem::take(&mut cache.tracks[i].extra);
                cache.tracks[i] = t;
            } else {
                cache.tracks.push(t);
            }
            report.issues.extend(issue);
        }
        report.complete_folders = covers.into_keys().collect();
        for path in &unread {
            for parent in Path::new(path).ancestors() {
                report
                    .complete_folders
                    .remove(parent.to_string_lossy().trim_end_matches(['\\', '/']));
            }
        }
        if report.changed() {
            cache.saved = Some(now);
        }
        report
    }
}

#[cfg(all(test, windows))]
#[test]
fn folder_picture_is_shared_and_rotates_when_the_file_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    for song in ["a.webm", "b.webm", "c.webm"] {
        fs::write(root.join(song), [0x1a, 0x45, 0xdf, 0xa3]).unwrap();
    }
    fs::write(root.join("cover.png"), []).unwrap();
    let mut lib = Library::default();
    let folders = std::slice::from_ref(&root);
    let cold = lib.scan(folders, &[]);
    assert_eq!((cold.read, cold.issues.len()), (3, 0));
    let first = lib.tracks[0].cover.clone();
    assert!(
        lib.tracks
            .iter()
            .all(|t| std::sync::Arc::ptr_eq(&t.cover, &first))
    );
    fs::rename(root.join("cover.png"), root.join("front.jpg")).unwrap();
    let warm = lib.scan(folders, &[]);
    assert_eq!((warm.reused, warm.covers_changed), (3, 3));
    let next = &lib.tracks[0].cover;
    assert_eq!(native_path(&first), root.join("cover.png"));
    assert_eq!(native_path(next), root.join("front.jpg"));
    assert!(
        lib.tracks
            .iter()
            .all(|t| std::sync::Arc::ptr_eq(&t.cover, next))
    );
}

#[cfg(all(test, windows))]
#[test]
fn distinct_wide_folders_keep_their_tracks_and_covers() {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let wide = root.join(OsString::from_wide(&[0xd800]));
    let replacement = root.join("\u{fffd}");
    for folder in [&wide, &replacement] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("song.webm"), [0x1a, 0x45, 0xdf, 0xa3]).unwrap();
        fs::write(folder.join("cover.png"), []).unwrap();
    }
    let mut library = Library::default();
    let cold = library.scan(std::slice::from_ref(&root), &[]);
    assert_eq!(cold.read, 2);
    assert!(cold.issues.is_empty());
    for track in &library.tracks {
        let song = native_path(&track.path);
        assert_eq!(native_path(&track.cover), song.with_file_name("cover.png"));
    }
    let saved_wide = root.join("\0\u{e000}");
    let warm = library.scan(std::slice::from_ref(&saved_wide), &[]);
    assert!(warm.issues.is_empty());
    assert_eq!((warm.read, warm.reused, warm.removed), (0, 1, 1));
    let id = library.tracks[0].id();
    let song = wide.join("song.webm");
    assert_eq!(native_path(&library.tracks[0].path), song);
    fs::write(
        song,
        include_bytes!("../../tests/fixtures/tag-scan/tone.flac"),
    )
    .unwrap();
    let changed = library.scan(&[], &[saved_wide.join("song.webm")]);
    assert_eq!(changed.read, 1);
    assert!(changed.issues.is_empty());
    assert_eq!(library.tracks[0].id(), id);
    assert_eq!(library.tracks[0].tags.year, 2009);
}

/// A folder picture that is a link to a picture elsewhere is never the folder's cover (a real one beside it still is).
/// Making a file link needs Windows' developer mode or an administrator; without either the test has nothing to check.
#[cfg(all(test, windows))]
#[test]
fn a_linked_folder_picture_is_not_a_cover() {
    let dir = tempfile::tempdir().unwrap();
    let private = tempfile::tempdir().unwrap();
    fs::write(private.path().join("photo.jpg"), [0xff, 0xd8, 0xff]).unwrap();
    let album = dir.path().join("Album");
    fs::create_dir(&album).unwrap();
    fs::write(album.join("song.webm"), [0x1a, 0x45, 0xdf, 0xa3]).unwrap();
    if std::os::windows::fs::symlink_file(private.path().join("photo.jpg"), album.join("cover.jpg")).is_err() {
        eprintln!("skipped: this account can't make file links");
        return;
    }
    let mut library = Library::default();
    library.scan(&[dir.path().to_path_buf()], &[]);
    assert_eq!(library.tracks.len(), 1);
    assert!(library.tracks[0].cover.is_empty(), "{}", library.tracks[0].cover);
    fs::write(album.join("folder.png"), []).unwrap();
    let mut library = Library::default();
    library.scan(&[dir.path().to_path_buf()], &[]);
    assert_eq!(native_path(&library.tracks[0].cover), album.join("folder.png"));
}

/// Folders that are links to the same real folder are followed once per scan: a chain of folders each holding three
/// links to the next used to be listed 3 + 9 + 27 + 81 times, and each song kept under every one of those names.
#[cfg(all(test, windows))]
#[test]
fn many_links_to_one_folder_are_followed_once() {
    let junction = |link: &Path, target: &Path| {
        let ok = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "could not make a junction for the test");
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let real = dir.path().join("real");
    fs::create_dir(&root).unwrap();
    let levels: Vec<_> = (1..=4).map(|n| real.join(format!("d{n}"))).collect();
    for (n, d) in levels.iter().enumerate() {
        fs::create_dir_all(d).unwrap();
        fs::write(d.join(format!("song{n}.webm")), [0x1a, 0x45, 0xdf, 0xa3]).unwrap();
    }
    let mut links = vec![];
    for name in ["a", "b", "c"] {
        junction(&root.join(name), &levels[0]);
        links.push(root.join(name));
        for (n, d) in levels.iter().enumerate().skip(1) {
            junction(&levels[n - 1].join(name), d);
            links.push(levels[n - 1].join(name));
        }
    }
    let mut library = Library::default();
    let report = library.scan(std::slice::from_ref(&root), &[]);
    for link in &links {
        fs::remove_dir(link).unwrap();
    }
    assert!(report.issues.is_empty(), "{:?}", report.issues.len());
    assert_eq!(library.tracks.len(), 4, "one copy of each folder's song");
}
