//! Explicit data folders, guarded reads, atomic replacement and daily backups.

use crate::{library::Library, state::State, stats::Listening};
use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
mod backup;
mod guard;
pub(crate) mod text;
use backup::public_bytes;
use serde_json::{Value, json};

#[cfg(test)]
mod profile_tests;

#[cfg(test)]
#[test]
fn final_inherited_daily_matching_live_must_survive_the_next_save() {
    let temp = tempfile::tempdir().unwrap();
    let backup = temp.path().join("backup");
    let folder = DataFolder::new(temp.path(), &backup);
    let live = folder.path::<State>();
    let date = Local::now().date_naive();
    let daily = backup.join(format!("state-{date}.json"));
    fs::write(&live, br#"{"route":"morning"}"#).unwrap();
    folder.keep_opening_copy_for(date).unwrap();
    let inherited = br#"{ "route": "afternoon" }"#;
    fs::write(&live, inherited).unwrap();
    fs::write(&daily, inherited).unwrap();
    let mut state = folder.read::<State>().unwrap();
    state.value.fields.insert("route".into(), "evening".into());
    assert!(state.save().unwrap().backup_error.is_none());
    assert_eq!(fs::read(&live).unwrap(), fs::read(&daily).unwrap());
    let kept = fs::read_dir(backup.join("opened").join(date.to_string())).unwrap();
    assert!(
        kept.into_iter()
            .any(|e| fs::read(e.unwrap().path()).unwrap() == inherited)
    );
}

pub(crate) fn object(value: Value) -> crate::Fields {
    match value {
        Value::Object(fields) => fields,
        _ => Default::default(),
    }
}
pub(crate) fn array(value: Value) -> Vec<Value> {
    match value {
        Value::Array(rows) => rows,
        _ => Vec::new(),
    }
}
pub(crate) fn take(fields: &mut crate::Fields, key: &str) -> Value {
    fields.remove(key).unwrap_or(Value::Null)
}

pub fn default_data_dir() -> Option<PathBuf> {
    env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("String"))
}

mod sealed {
    pub trait Sealed {}
}
pub trait Model: sealed::Sealed + Serialize + DeserializeOwned + Default {
    const NAME: &'static str;
    const CACHE: bool = false;
    fn read_regular(_bytes: &[u8]) -> Option<Self> {
        None
    }
    fn valid(&self) -> bool;
}
impl sealed::Sealed for State {}
impl Model for State {
    const NAME: &'static str = "state";
    fn valid(&self) -> bool {
        self.v == 1
    }
}
impl sealed::Sealed for Listening {}
impl Model for Listening {
    fn read_regular(bytes: &[u8]) -> Option<Self> {
        Listening::read_history(bytes)
    }
    const NAME: &'static str = "listening";
    fn valid(&self) -> bool {
        true
    }
}
impl sealed::Sealed for Library {}
impl Model for Library {
    const NAME: &'static str = "library";
    const CACHE: bool = true;
    fn read_regular(bytes: &[u8]) -> Option<Self> {
        Library::read_cache(bytes)
    }
    fn valid(&self) -> bool {
        self.v == 1
    }
}

/// Every play from a Spotify history export, in the same shape as listening.json. Its `spotify` top field says
/// how far the export reached.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SpotifyHistory(pub Listening);
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpotifyMeta {
    pub through: i64,
    #[serde(default)]
    pub plays: u64,
    #[serde(default)]
    pub imported: i64,
    #[serde(default)]
    pub files: u64,
}
impl SpotifyHistory {
    /// How far the history reaches: none yet for a new one. `None` when it holds plays but its record of them is
    /// missing or damaged, as importing from nothing would add every play it holds again.
    pub fn meta(&self) -> Option<SpotifyMeta> {
        let empty = self.0.days().is_empty() && self.0.track_count() == 0;
        self.0
            .top_field("spotify")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .or_else(|| empty.then(SpotifyMeta::default))
    }
    pub fn set_meta(&mut self, meta: SpotifyMeta) {
        self.0
            .set_top_field("spotify", serde_json::to_value(meta).expect("meta is JSON"));
    }
}
impl sealed::Sealed for SpotifyHistory {}
impl Model for SpotifyHistory {
    fn read_regular(bytes: &[u8]) -> Option<Self> {
        Listening::read_history(bytes).map(Self)
    }
    const NAME: &'static str = "spotify";
    fn valid(&self) -> bool {
        self.0.version() == 1
    }
}

#[derive(Clone, Debug)]
pub struct DataFolder {
    root: PathBuf,
    backup: PathBuf,
}
pub struct Document<T> {
    folder: DataFolder,
    previous: Option<[u8; 32]>,
    previous_bytes: usize,
    daily_written: Option<NaiveDate>,
    pub value: T,
}
#[derive(Debug)]
pub struct SaveResult {
    pub bytes_changed: bool,
    pub backup_error: Option<io::Error>,
}
pub struct Profile {
    pub state: Document<State>,
    pub listening: Document<Listening>,
    pub library: Document<Library>,
}

fn read_existing(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
/// The writer already holds the replacement. Check every byte of the live
/// file under the same lock without holding both versions in memory.
fn existing_hash(path: &Path) -> io::Result<Option<[u8; 32]>> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut digest = Sha256::new();
    let mut chunk = [0; 64 * 1024];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return Ok(Some(digest.finalize().into())),
            Ok(n) => digest.update(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}
fn hash_name(bytes: &[u8]) -> String {
    hash(bytes).iter().map(|b| format!("{b:02x}")).collect()
}
fn invalid(message: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
type CheckFields = fn(&crate::Fields) -> io::Result<()>;

fn decode<T: Model>(bytes: &[u8], check: Option<CheckFields>) -> io::Result<T> {
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let json = text::read_json(bytes);
    // Only ordinary histories and library caches opt in. Keep all backups, version checks,
    // error handling and state location checks on the original path.
    if check.is_none()
        && let Some(value) = T::read_regular(&json)
    {
        return Ok(value);
    }
    let parsed = match serde_json::from_slice::<Value>(&json) {
        Ok(value) => value,
        // A syntactically broken cache can be rebuilt. A well-formed document in another
        // format must never become a writable empty cache.
        Err(_)
            if T::CACHE
                && serde_json::from_slice::<&serde_json::value::RawValue>(&json).is_err() =>
        {
            return Ok(T::default());
        }
        Err(e) => return Err(invalid(e)),
    };
    let Value::Object(mut fields) = parsed else {
        return Err(invalid("expected a document object"));
    };
    if fields
        .get("v")
        .is_some_and(|v| v.as_f64() != Some(1.) && v.as_str() != Some("1"))
    {
        return Err(invalid("unsupported document version"));
    }
    if let Some(check) = check {
        check(&fields)?;
    }
    fields.insert("v".into(), json!(1));
    let value: T = serde_json::from_value(Value::Object(fields)).map_err(invalid)?;
    if !value.valid() {
        return Err(invalid("unsupported document version"));
    }
    Ok(value)
}

// JSON.stringify writes whole seconds (including the 24 empty hour buckets) as integers.
struct Compact;
impl serde_json::ser::Formatter for Compact {
    fn write_f64<W: Write + ?Sized>(&mut self, w: &mut W, n: f64) -> io::Result<()> {
        if n.fract() == 0. && n.abs() <= 9_007_199_254_740_991. {
            return self.write_i64(w, n as i64);
        }
        serde_json::ser::CompactFormatter.write_f64(w, n)
    }
}

impl DataFolder {
    pub fn new(root: impl Into<PathBuf>, backup: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            backup: backup.into(),
        }
    }
    fn path<T: Model>(&self) -> PathBuf {
        self.root.join(format!("{}.json", T::NAME))
    }
    /// An I/O failure blocks every model. Only the rebuildable song cache may have broken JSON.
    pub fn read<T: Model>(&self) -> io::Result<Document<T>> {
        self.read_checked(None)
    }
    fn read_checked<T: Model>(&self, check: Option<CheckFields>) -> io::Result<Document<T>> {
        let path = self.path::<T>();
        let result = (|| {
            let bytes = read_existing(&path)?;
            let value = match bytes.as_deref() {
                Some(b) => decode(b, check)?,
                None => T::default(),
            };
            Ok(Document {
                folder: self.clone(),
                previous: bytes.as_deref().map(hash),
                previous_bytes: bytes.as_ref().map_or(0, Vec::len),
                daily_written: None,
                value,
            })
        })();
        result.map_err(|e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
    }
    /// The first time String opens this profile on a day, a copy of its files as they are, and of today's daily
    /// backups, in `<backup>/opened/<date>/`; ten days are kept. The daily backup holds what String last saved that
    /// day, so a profile another version of String saved earlier the same day would otherwise have no copy from before
    /// this version's first save (and with a file missing, today's backup of it may be the only copy left).
    /// A Spotify history that can't be copied is an error naming it, but the other copies are kept.
    pub fn keep_opening_copy(&self) -> io::Result<()> {
        match self.keep_opening_copy_for(Local::now().date_naive())? {
            Some(spotify) => Err(spotify),
            None => Ok(()),
        }
    }
    /// `Ok(Some(error))`: everything but the Spotify history was copied.
    fn keep_opening_copy_for(&self, date: NaiveDate) -> io::Result<Option<io::Error>> {
        let root = guard::resolve(&self.root)?;
        let backup = guard::backup_folder(&self.root, &self.backup)?;
        let days = guard::subfolder(&backup, "opened")?;
        let today = days.join(date.to_string());
        if today.is_dir() {
            return Ok(None);
        }
        if today.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} is in the way", today.display()),
            ));
        }
        let staging = tempfile::Builder::new()
            .prefix(".copying-")
            .tempdir_in(&days)?;
        let dir = staging.path();
        let copy = |name: &str| -> io::Result<()> {
            if let Some(bytes) = guard::read_inside(&root, format!("{name}.json"))?
                && let Some(export) = self.recovery_bytes(name, &bytes)?
            {
                replace(dir, &dir.join(format!("{name}.json")), &export)?;
            }
            let daily = format!("{name}-{date}.json");
            if let Some(bytes) = guard::read_inside(&backup, &daily)?
                && let Some(export) = self.recovery_bytes(name, &bytes)?
            {
                replace(dir, &dir.join(daily), &export)?;
            }
            Ok(())
        };
        for name in [State::NAME, Listening::NAME, Library::NAME] {
            copy(name)?;
        }
        let spotify = copy(SpotifyHistory::NAME)
            .err()
            .map(|e| io::Error::new(e.kind(), format!("{}.json: {e}", SpotifyHistory::NAME)));
        if let Err(e) = fs::rename(dir, &today) {
            if today.is_dir() {
                return Ok(None);
            }
            return Err(e);
        }
        let mut kept = vec![];
        for entry in fs::read_dir(&days)? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && entry.file_name().to_str().is_some_and(|s| {
                    s.len() == 10 && NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
                })
            {
                kept.push(entry.path());
            }
        }
        kept.sort_unstable_by(|a, b| b.cmp(a));
        for old in kept.into_iter().skip(10) {
            fs::remove_dir_all(old)?;
        }
        Ok(spotify)
    }
    /// A damaged state with an ambiguous credential cannot be exported. Keep its original
    /// bytes in the local profile and continue backing up the intact documents.
    fn recovery_bytes<'a>(
        &self,
        name: &str,
        bytes: &'a [u8],
    ) -> io::Result<Option<std::borrow::Cow<'a, [u8]>>> {
        match public_bytes(name, bytes) {
            Ok(export) => Ok(Some(export)),
            Err(_) => {
                fs::create_dir_all(&self.root)?;
                let path = self
                    .root
                    .join(format!("state-private-recovery-{}.json", hash_name(bytes)));
                match stage(&self.root, bytes)?.persist_noclobber(&path) {
                    Ok(_) => Ok(None),
                    Err(e)
                        if e.error.kind() == io::ErrorKind::AlreadyExists
                            && fs::read(path)? == bytes =>
                    {
                        Ok(None)
                    }
                    Err(e) => Err(e.error),
                }
            }
        }
    }
    /// Moves a model's file into the backup folder as `<name>-removed-<stamp>.json`, or `None` when there is no
    /// file. An existing target is never overwritten: that fails with `AlreadyExists`. Takes the lock saves take.
    pub fn set_aside<T: Model>(&self, stamp: &str) -> io::Result<Option<PathBuf>> {
        fs::create_dir_all(&self.root)?;
        let lock: File = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(format!(".{}.lock", T::NAME)))?;
        lock.lock()?;
        let from = self.path::<T>();
        let Some(bytes) = read_existing(&from)? else {
            return Ok(None);
        };
        let exported = public_bytes(T::NAME, &bytes)?;
        // written through the folder as Windows resolves it (checked to be the profile's own), named as configured
        let backup = guard::backup_folder(&self.root, &self.backup)?;
        let name = format!("{}-removed-{stamp}.json", T::NAME);
        let to = backup.join(&name);
        // A hard link fails if the target exists (rename would replace it on Windows), so nothing is overwritten
        // even when two callers race. Where a link can't be made (another volume), copy into a new file instead.
        // Any failure after the target appears removes it again while the original is still intact, so a retry works.
        let moved = if exported.as_ref() != bytes.as_slice() {
            stage(&backup, &exported)?
                .persist_noclobber(&to)
                .map(|_| ())
                .map_err(|e| e.error)
        } else {
            match fs::hard_link(&from, &to) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
                Err(_) => (|| {
                    let mut copy = OpenOptions::new().write(true).create_new(true).open(&to)?;
                    let written = copy.write_all(&bytes).and_then(|()| copy.sync_all());
                    drop(copy);
                    if let Err(e) = written {
                        let _ = fs::remove_file(&to);
                        return Err(e);
                    }
                    if fs::read(&to).ok().as_deref() != Some(&bytes[..]) {
                        let _ = fs::remove_file(&to);
                        return Err(io::Error::other("the copy differs from the original"));
                    }
                    Ok(())
                })(),
            }
        };
        moved?;
        if let Err(e) = fs::remove_file(&from) {
            let _ = fs::remove_file(&to);
            return Err(e);
        }
        Ok(Some(self.backup.join(name)))
    }
    /// Load the whole profile before enabling saves in the application.
    pub fn open(&self) -> io::Result<Profile> {
        self.load_profile(self.read()?, self.read()?)
    }
    /// A desktop scan uses the saved selections to prune cached rows. Inspect the original
    /// fields before State substitutes defaults or drops damaged list entries.
    pub fn open_for_scan(&self) -> io::Result<Profile> {
        let library = self.read::<Library>()?;
        let state = if library.value.tracks.is_empty() {
            self.read()?
        } else {
            let state = self.read_checked(Some(validate_locations))?;
            if !state.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "state.json is missing. Restore it from backup before opening this saved library.",
                ));
            }
            state
        };
        self.load_profile(state, library)
    }
    fn load_profile(
        &self,
        state: Document<State>,
        library: Document<Library>,
    ) -> io::Result<Profile> {
        let mut listening = self.read::<Listening>()?;
        if let Some(status) = state.value.fields.get("phone") {
            listening.value.recover_legacy_cursor(status);
        }
        Ok(Profile {
            state,
            listening,
            library,
        })
    }
}

fn validate_locations(fields: &crate::Fields) -> io::Result<()> {
    let has = |key: &str| fields.contains_key(key);
    if !has("roots") && !has("files") {
        return Err(invalid(
            "The library locations are missing. Restore state.json from backup before scanning.",
        ));
    }
    // One list lost and the other empty would prune every cached song; neither version writes that next to a cache
    // that still holds songs (this check runs only then), so it's damage, not a library the person emptied.
    let empty = |key: &str| {
        fields
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|a| a.is_empty())
    };
    if (!has("roots") && empty("files")) || (!has("files") && empty("roots")) {
        return Err(invalid(
            "A library location list is missing. Restore state.json from backup before scanning.",
        ));
    }
    let valid_path = |v: &Value| v.as_str().is_some_and(|p| !p.is_empty());
    for key in ["roots", "files"] {
        if let Some(list) = fields.get(key)
            && !list
                .as_array()
                .is_some_and(|paths| paths.iter().all(valid_path))
        {
            return Err(invalid(format!(
                "The '{key}' list is damaged. Restore state.json from backup before scanning."
            )));
        }
    }
    Ok(())
}

fn stage(dir: &Path, bytes: &[u8]) -> io::Result<NamedTempFile> {
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    Ok(temp)
}
fn replace(dir: &Path, target: &Path, bytes: &[u8]) -> io::Result<()> {
    stage(dir, bytes)?.persist(target).map_err(|e| e.error)?;
    Ok(())
}
fn backup(dir: &Path, name: &str, date: NaiveDate, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    replace(
        dir,
        &dir.join(format!("{name}-{date}.json")),
        &public_bytes(name, bytes)?,
    )
}
fn prune_backups(dir: &Path, name: &str) -> io::Result<()> {
    let prefix = format!("{name}-");
    let mut dates = vec![];
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(s) = name
            .to_str()
            .and_then(|s| s.strip_prefix(&prefix))
            .and_then(|s| s.strip_suffix(".json"))
            && s.len() == 10
            && NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
            && entry.file_type()?.is_file()
        {
            dates.push(entry.path());
        }
    }
    dates.sort_unstable_by(|a, b| b.cmp(a));
    for old in dates.into_iter().skip(60) {
        fs::remove_file(old)?;
    }
    Ok(())
}
impl<T: Model> Document<T> {
    fn protect_inherited_daily(&self, date: NaiveDate) -> io::Result<()> {
        if self.daily_written == Some(date) {
            return Ok(());
        }
        let name = format!("{}-{date}.json", T::NAME);
        let backup = guard::backup_folder(&self.folder.root, &self.folder.backup)?;
        let Some(bytes) = guard::read_inside(&backup, &name)? else {
            return Ok(());
        };
        // A Spotify history that couldn't be copied doesn't touch this document's copy, checked below.
        let _ = self.folder.keep_opening_copy_for(date)?;
        let Some(bytes) = self.folder.recovery_bytes(T::NAME, &bytes)? else {
            return Ok(());
        };
        let opened = guard::subfolder(&guard::subfolder(&backup, "opened")?, date.to_string())?;
        if guard::read_inside(&opened, &name)?.as_deref() == Some(bytes.as_ref())
            || guard::read_inside(&opened, format!("{}.json", T::NAME))?.as_deref()
                == Some(bytes.as_ref())
        {
            return Ok(());
        }
        // Another writer may have made a different daily backup since the morning's
        // snapshot. Both the live file and today's backup are about to be replaced.
        let hex = hash_name(&bytes);
        let kept = format!("{}-daily-{hex}.json", T::NAME);
        match stage(&opened, &bytes)?.persist_noclobber(opened.join(&kept)) {
            Ok(_) => Ok(()),
            Err(e)
                if e.error.kind() == io::ErrorKind::AlreadyExists
                    && guard::read_inside(&opened, &kept)?.as_deref() == Some(bytes.as_ref()) =>
            {
                Ok(())
            }
            Err(e) => Err(e.error),
        }
    }
    pub fn exists(&self) -> bool {
        self.previous.is_some()
    }
    pub fn json(&self) -> io::Result<Vec<u8>> {
        self.json_for(&self.value)
    }
    fn json_for(&self, value: &T) -> io::Result<Vec<u8>> {
        if !value.valid() {
            return Err(invalid("unsupported document version"));
        }
        let mut bytes = Vec::new();
        // Most saves change a handful of fields. Reserve once from the last
        // successful read/write size, with room for a few new rows. This is a
        // bounded hint, never a restriction on how large a profile can be.
        if self.previous_bytes > 0 {
            let last = self.previous_bytes.min(128 * 1024 * 1024);
            let _ = bytes.try_reserve_exact(last + (last / 32).clamp(256, 256 * 1024));
        }
        value
            .serialize(&mut serde_json::Serializer::with_formatter(
                &mut bytes, Compact,
            ))
            .map_err(invalid)?;
        Ok(text::write_json(bytes))
    }
    pub fn save(&mut self) -> io::Result<SaveResult> {
        self.save_bytes(self.json()?)
    }
    /// Write a caller-owned snapshot with the same conflict and backup rules.
    /// Only the disk fingerprint and backup bookkeeping change, not self.value.
    pub fn save_snapshot(&mut self, value: &T) -> io::Result<SaveResult> {
        self.save_bytes(self.json_for(value)?)
    }
    fn save_bytes(&mut self, bytes: Vec<u8>) -> io::Result<SaveResult> {
        let dir = &self.folder.root;
        fs::create_dir_all(dir)?;
        // The stable sibling lock survives replacement and is released by the OS on exit.
        let lock: File = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(format!(".{}.lock", T::NAME)))?;
        lock.lock()?;
        let path = self.folder.path::<T>();
        if existing_hash(&path)? != self.previous {
            return Err(io::Error::other(format!(
                "{} changed since load; reload before saving",
                path.display()
            )));
        }
        let digest = hash(&bytes);
        let bytes_changed = self.previous != Some(digest);
        let date = Local::now().date_naive();
        // Before this writer first replaces today's backup, secure the copy it inherited.
        // Retry even after a live save succeeded: the daily file may still be the only good copy.
        let protect_daily = self.protect_inherited_daily(date);
        replace(dir, &path, &bytes)?;
        self.previous = Some(digest);
        self.previous_bytes = bytes.len();
        let backup_error = protect_daily
            .and_then(|()| {
                let dir = guard::backup_folder(&self.folder.root, &self.folder.backup)?;
                backup(&dir, T::NAME, date, &bytes)?;
                // Today's backup is this writer's now, even if an old one can't be deleted: kept again as an
                // inherited copy, every later save would leave one more file.
                self.daily_written = Some(date);
                prune_backups(&dir, T::NAME)
            })
            .err();
        Ok(SaveResult {
            bytes_changed,
            backup_error,
        })
    }
}
