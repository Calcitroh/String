//! Essentia `discogs-effnet-bsdynamic-1.onnx` downloader and official ONNX Runtime inference (`ort`).
//! Keeps `String.exe` standalone: the 18 MB Essentia model and `onnxruntime.dll` (from Microsoft's 72 MB release
//! zip) are downloaded on demand into `<data>\models\` only when the person enables local audio analysis.
//!
//! Each file is pinned by its size and SHA-256. A download that isn't exactly that file is thrown away before it
//! takes a saved file's place, and a saved file that no longer matches is never loaded: the runtime is a program
//! String runs inside itself, so nothing but Microsoft's own copy may be loaded from there.

use crate::{
    audio_brain::{
        mel::{N_MELS, PATCH_FRAMES, decode_mono_16k, mel_patches},
        store::{AudioProfile, quantize_embedding},
    },
    genres::clean::{from_curated, from_discogs_label},
};
use ort::{environment::Environment, session::Session, value::Tensor};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use zip::ZipArchive;

pub const MODEL_FILE: &str = "discogs-effnet-bsdynamic-1.onnx";
pub const META_FILE: &str = "discogs-effnet-bsdynamic-1.json";
pub const RUNTIME_DLL: &str = "onnxruntime.dll";

pub const MODEL_URL: &str =
    "https://essentia.upf.edu/models/feature-extractors/discogs-effnet/discogs-effnet-bsdynamic-1.onnx";
pub const META_URL: &str =
    "https://essentia.upf.edu/models/feature-extractors/discogs-effnet/discogs-effnet-bsdynamic-1.json";
pub const RUNTIME_ZIP_URL: &str =
    "https://github.com/microsoft/onnxruntime/releases/download/v1.22.0/onnxruntime-win-x64-1.22.0.zip";

/// A file String downloads, as it must be: its exact size and SHA-256 in lower-case hex.
struct Pinned {
    name: &'static str,
    size: u64,
    sha256: &'static str,
}

const META: Pinned = Pinned {
    name: META_FILE,
    size: 14_986,
    sha256: "a2e85b2e7372d5f8e0f35bdd6aeae1139f101087d183d0b2fb60b0ea0f01a0ff",
};
const MODEL: Pinned = Pinned {
    name: MODEL_FILE,
    size: 18_027_718,
    sha256: "a280825b334797cf677939db8cd5762c0392aedd0ca6415dbc1cd083f045e43c",
};
const RUNTIME: Pinned = Pinned {
    name: RUNTIME_DLL,
    size: 12_418_080,
    sha256: "579b636403983254346a5c1d80bd28f1519cd1e284cd204f8d4ff41f8d711559",
};
/// Microsoft's release zip the runtime comes in, checked whole before anything is taken out of it.
const RUNTIME_ZIP: Pinned = Pinned {
    name: "onnxruntime-win-x64-1.22.0.zip",
    size: 72_368_545,
    sha256: "174c616efc0271194488642a72f1a514e01487da4dfe84c49296d66e40ebe0da",
};
/// Where the runtime sits in that zip.
const RUNTIME_IN_ZIP: &str = "onnxruntime-win-x64-1.22.0/lib/onnxruntime.dll";

const AGENT: &str = concat!("String/", env!("CARGO_PKG_VERSION"));
const MIN_STYLE_SCORE: f32 = 0.10;

static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();
/// Downloads run one at a time. Cancel lets go of a download without waiting for it to stop, so one started straight
/// after waits here until the old one has noticed, instead of sharing (and deleting) its `.part` files.
static DOWNLOADING: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelStatus {
    NotDownloaded,
    Ready,
}

#[derive(Debug, Clone, Copy)]
pub struct DownloadProgress {
    pub bytes_done: u64,
    pub bytes_total: u64,
}

#[derive(Deserialize)]
struct MetaJson {
    classes: Vec<String>,
}

pub struct AudioBrainModel {
    session: Session,
    classes: Vec<String>,
}

pub fn models_dir(data: &Path) -> PathBuf {
    data.join("models")
}

/// Ready when all three files are there at their pinned sizes (cheap enough to ask every frame). Their contents are
/// checked when they're loaded.
pub fn status(data: &Path) -> ModelStatus {
    let dir = models_dir(data);
    let fits = |pin: &Pinned| {
        fs::metadata(dir.join(pin.name)).is_ok_and(|m| m.is_file() && m.len() == pin.size)
    };
    if fits(&MODEL) && fits(&META) && fits(&RUNTIME) {
        ModelStatus::Ready
    } else {
        ModelStatus::NotDownloaded
    }
}

/// Download `discogs-effnet-bsdynamic-1.onnx` (~18 MB), its 400-style JSON label map,
/// and Microsoft's official `onnxruntime.dll` (from a ~72 MB zip) into `<data>\models\`.
pub fn download(
    data: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<(), String> {
    download_from(data, MODEL_URL, META_URL, RUNTIME_ZIP_URL, cancel, &mut on_progress)
}

/// Fetches whichever of the three files isn't already there as pinned. A file already there that doesn't match
/// (cut short, damaged, replaced) is downloaded again and replaced.
pub fn download_from(
    data: &Path,
    model_url: &str,
    meta_url: &str,
    runtime_zip_url: &str,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(), String> {
    let _one_at_a_time = DOWNLOADING.lock().unwrap_or_else(|e| e.into_inner());
    let dir = models_dir(data);
    fs::create_dir_all(&dir).map_err(|e| format!("create models dir: {e}"))?;

    // 1. Metadata JSON (~15 KB)
    if !holds(&dir, &META) {
        let part = fetch(meta_url, &dir, &META, cancel, &mut |_| {})?;
        put(&part, &dir, &META)?;
    }
    // 2. ONNX weights (~18 MB)
    if !holds(&dir, &MODEL) {
        let part = fetch(model_url, &dir, &MODEL, cancel, on_progress)?;
        put(&part, &dir, &MODEL)?;
    }
    // 3. Official onnxruntime.dll taken out of Microsoft's zip (~72 MB), the zip deleted after
    if !holds(&dir, &RUNTIME) {
        let zip = fetch(runtime_zip_url, &dir, &RUNTIME_ZIP, cancel, on_progress)?;
        let res = extract_runtime_dll(&zip, &dir);
        let _ = fs::remove_file(&zip);
        res?;
    }
    Ok(())
}

/// `<dir>\<name>.part`: where a file is written until it has been checked. One fixed name per file (downloads run
/// one at a time), so a copy left by a crash is simply taken over by the next try.
fn part_of(dir: &Path, pin: &Pinned) -> PathBuf {
    dir.join(format!("{}.part", pin.name))
}

/// The checked `.part` file takes the saved file's place.
fn put(part: &Path, dir: &Path, pin: &Pinned) -> Result<(), String> {
    fs::rename(part, dir.join(pin.name)).map_err(|e| {
        let _ = fs::remove_file(part);
        format!("save {}: {e}", pin.name)
    })
}

fn not_pinned(pin: &Pinned) -> String {
    format!("the downloaded {} isn't the file String expects, so it wasn't kept", pin.name)
}

fn hex(bytes: impl IntoIterator<Item = u8>) -> String {
    bytes.into_iter().map(|b| format!("{b:02x}")).collect()
}

/// Copies `from` into `to`, never more than the pinned size, then checks that exactly the pinned file came and that
/// it has reached the disk. `each` hears the bytes copied so far after every piece and may stop the copy.
fn copy_pinned(
    from: &mut dyn Read,
    to: &mut File,
    pin: &Pinned,
    each: &mut dyn FnMut(u64) -> Result<(), String>,
) -> Result<(), String> {
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let n = from.read(&mut buf).map_err(|e| format!("read error: {e}"))?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > pin.size {
            return Err(not_pinned(pin));
        }
        to.write_all(&buf[..n]).map_err(|e| format!("write error: {e}"))?;
        hash.update(&buf[..n]);
        each(done)?;
    }
    if done != pin.size || hex(hash.finalize()) != pin.sha256 {
        return Err(not_pinned(pin));
    }
    to.sync_all().map_err(|e| format!("save error: {e}"))
}

/// Downloads `url` into the pinned file's `.part`, checked, and returns that path; anything else leaves no `.part`.
fn fetch(
    url: &str,
    dir: &Path,
    pin: &Pinned,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<PathBuf, String> {
    let part = part_of(dir, pin);
    let got = fetch_into(url, &part, pin, cancel, on_progress);
    if got.is_err() {
        let _ = fs::remove_file(&part);
    }
    got.map(|()| part)
}

fn fetch_into(
    url: &str,
    part: &Path,
    pin: &Pinned,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let mut res = string_http::HTTP
        .get(url, Duration::from_secs(60), 5, |r| {
            r.header("User-Agent", AGENT)
                .config()
                .http_status_as_error(false)
                .build()
        })
        .map_err(|e| format!("download failed: {e}"))?;
    let status = res.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("server answered {status}"));
    }
    let offered = res
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    if offered.is_some_and(|n| n != pin.size) {
        return Err(not_pinned(pin));
    }
    let mut file = File::create(part).map_err(|e| format!("create temp file: {e}"))?;
    let mut reader = res.body_mut().as_reader();
    copy_pinned(&mut reader, &mut file, pin, &mut |done| {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        on_progress(DownloadProgress {
            bytes_done: done,
            bytes_total: pin.size,
        });
        Ok(())
    })
}

/// Takes the runtime out of the checked zip, checks it too, and puts it in place.
fn extract_runtime_dll(zip_path: &Path, dir: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| format!("open runtime zip: {e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("read runtime zip: {e}"))?;
    let mut entry = archive
        .by_name(RUNTIME_IN_ZIP)
        .map_err(|e| format!("onnxruntime.dll not found in archive: {e}"))?;
    let part = part_of(dir, &RUNTIME);
    let copied = File::create(&part)
        .map_err(|e| format!("create dll: {e}"))
        .and_then(|mut out| copy_pinned(&mut entry, &mut out, &RUNTIME, &mut |_| Ok(())));
    if let Err(e) = copied {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    put(&part, dir, &RUNTIME)
}

/// `<dir>\<name>`, checked to be exactly the pinned file, opened so others may read it but nobody can change,
/// replace or delete it while the handle is held: what was checked is what gets loaded. A file that doesn't match is
/// deleted, so Settings offers the download again.
fn hold_pinned(dir: &Path, pin: &Pinned) -> Result<File, String> {
    let path = dir.join(pin.name);
    match check_pinned(&path, pin) {
        Ok(Some(file)) => Ok(file),
        Ok(None) => Err(match fs::remove_file(&path) {
            Ok(()) => format!(
                "{} was damaged or changed, so String removed it. Download the audio model again.",
                pin.name
            ),
            Err(e) => format!(
                "{} was damaged or changed, and String couldn't remove it ({e}). Delete {}, then download the \
                 audio model again.",
                pin.name,
                path.display()
            ),
        }),
        Err(e) => Err(format!("read {}: {e}", pin.name)),
    }
}

/// The open file when it is the pinned one, `None` when it isn't.
fn check_pinned(path: &Path, pin: &Pinned) -> std::io::Result<Option<File>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        options.share_mode(FILE_SHARE_READ);
    }
    let mut file = options.open(path)?;
    if file.metadata()?.len() != pin.size {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok((hex(hash.finalize()) == pin.sha256).then_some(file))
}

/// Whether `<dir>\<name>` is there and exactly the pinned file.
fn holds(dir: &Path, pin: &Pinned) -> bool {
    check_pinned(&dir.join(pin.name), pin).is_ok_and(|f| f.is_some())
}

/// The runtime, loaded once per run. It is checked before the first load, outside the cache, so a runtime that
/// failed the check can be downloaded again and loaded without restarting String.
fn ensure_ort(dir: &Path) -> Result<Environment, String> {
    if let Some(env) = ORT_ENV.get() {
        return env.clone();
    }
    let held = hold_pinned(dir, &RUNTIME)?;
    let env = ORT_ENV
        .get_or_init(|| {
            ort::init_from(dir.join(RUNTIME.name))
                .map_err(|e| format!("load onnxruntime.dll: {e}"))?
                .with_name("string-audio-brain")
                .build()
                .map_err(|e| format!("init onnxruntime: {e}"))
        })
        .clone();
    drop(held);
    env
}

impl AudioBrainModel {
    pub fn load(data: &Path) -> Result<Self, String> {
        // A whole path: ONNX Runtime's loader looks for a relative one beside String.exe first, which could be
        // another file than the one checked here.
        let dir = std::path::absolute(models_dir(data))
            .map_err(|e| format!("find the models folder: {e}"))?;
        let env = ensure_ort(&dir)?;
        let mut meta_file = hold_pinned(&dir, &META)?;
        let mut meta_raw = String::new();
        std::io::Seek::rewind(&mut meta_file)
            .and_then(|()| meta_file.read_to_string(&mut meta_raw))
            .map_err(|e| format!("read model metadata: {e}"))?;
        drop(meta_file);
        let meta: MetaJson =
            serde_json::from_str(&meta_raw).map_err(|e| format!("parse model metadata: {e}"))?;
        // Held, so the model ONNX Runtime reads is the one just checked.
        let model = hold_pinned(&dir, &MODEL)?;
        let session = Session::builder(&env)
            .map_err(|e| format!("session builder: {e}"))?
            .with_intra_threads(2)
            .map_err(|e| format!("set threads: {e}"))?
            .commit_from_file(dir.join(MODEL_FILE))
            .map_err(|e| format!("load onnx model: {e}"))?;
        drop(model);
        Ok(Self {
            session,
            classes: meta.classes,
        })
    }

    /// Analyze a local audio file, returning top Discogs styles and a 1280-dim sound fingerprint.
    /// Runs in small chunks (checking `should_stop` between patches) so gaming/shutdown pauses instantly.
    pub fn analyze_file(
        &mut self,
        path: &Path,
        size: u64,
        mtime: i64,
        should_stop: impl Fn() -> bool,
    ) -> Result<AudioProfile, String> {
        let samples = decode_mono_16k(path)?;
        if should_stop() {
            return Err("paused".into());
        }
        let (n_patches, data) = mel_patches(&samples)?;
        let patch_elems = PATCH_FRAMES * N_MELS;
        let mut pred_sum = vec![0.0_f32; self.classes.len()];
        let mut emb_sum: Vec<f32> = Vec::new();
        let mut ran = 0usize;

        // Run 4 patches per batch: fast SIMD utilization while staying responsive to pause checks.
        let mut p = 0;
        while p < n_patches {
            if should_stop() {
                return Err("paused".into());
            }
            let batch = (n_patches - p).min(4);
            let slice = data[p * patch_elems..(p + batch) * patch_elems].to_vec();
            let input = Tensor::from_array(([batch, PATCH_FRAMES, N_MELS], slice))
                .map_err(|e| format!("tensor: {e}"))?;
            let outputs = self
                .session
                .run(ort::inputs![input])
                .map_err(|e| format!("inference failed: {e}"))?;

            // Output 0: [batch, 400] Discogs style probabilities; Output 1: [batch, 1280] sound embedding.
            if let Ok((_, preds)) = outputs[0].try_extract_tensor::<f32>() {
                let n_classes = self.classes.len();
                for row in preds.chunks_exact(n_classes) {
                    for (acc, &v) in pred_sum.iter_mut().zip(row.iter()) {
                        *acc += v;
                    }
                }
            }
            if outputs.len() > 1
                && let Ok((shape, emb)) = outputs[1].try_extract_tensor::<f32>()
            {
                let dim = shape.last().copied().unwrap_or(1280) as usize;
                if dim > 0 {
                    if emb_sum.is_empty() {
                        emb_sum = vec![0.0_f32; dim];
                    }
                    for row in emb.chunks_exact(dim) {
                        for (acc, &v) in emb_sum.iter_mut().zip(row.iter()) {
                            *acc += v;
                        }
                    }
                }
            }
            ran += batch;
            p += batch;
        }

        if ran == 0 {
            return Err("no patches analyzed".into());
        }
        let inv = 1.0 / ran as f32;
        for v in &mut pred_sum {
            *v *= inv;
        }
        for v in &mut emb_sum {
            *v *= inv;
        }

        let mut ranked: Vec<(usize, f32)> = pred_sum.iter().copied().enumerate().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));

        let mut raw_styles = Vec::new();
        let mut style_names = Vec::new();
        for (idx, score) in ranked.into_iter().take(6) {
            if score < MIN_STYLE_SCORE {
                break;
            }
            if let Some(label) = self.classes.get(idx) {
                let (style, _broad) = from_discogs_label(label);
                raw_styles.push((label.clone(), score));
                style_names.push(style);
            }
        }
        let genres = from_curated(&style_names, "");
        let embedding = quantize_embedding(&emb_sum);

        Ok(AudioProfile {
            size,
            mtime,
            genres,
            styles: raw_styles,
            embedding,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "hello", pinned.
    const HELLO: Pinned = Pinned {
        name: "hello.bin",
        size: 5,
        sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
    };

    fn copy(bytes: &[u8]) -> Result<Vec<u8>, String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out");
        let mut out = File::create(&path).unwrap();
        copy_pinned(&mut &bytes[..], &mut out, &HELLO, &mut |_| Ok(()))?;
        drop(out);
        Ok(fs::read(path).unwrap())
    }

    #[test]
    fn only_the_pinned_bytes_are_accepted() {
        assert_eq!(copy(b"hello").unwrap(), b"hello");
        assert!(copy(b"hell").is_err(), "cut short");
        assert!(copy(b"hello!").is_err(), "too long");
        assert!(copy(b"jello").is_err(), "same size, other bytes");
        assert!(copy(b"").is_err(), "nothing");
    }

    #[test]
    fn a_copy_stops_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let mut out = File::create(dir.path().join("out")).unwrap();
        let stopped = copy_pinned(&mut &b"hello"[..], &mut out, &HELLO, &mut |_| Err("cancelled".into()));
        assert_eq!(stopped, Err("cancelled".into()));
    }

    #[test]
    fn a_file_that_no_longer_matches_is_removed_not_loaded() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(HELLO.name), b"hello").unwrap();
        assert!(holds(dir.path(), &HELLO));
        assert!(hold_pinned(dir.path(), &HELLO).is_ok());
        fs::write(dir.path().join(HELLO.name), b"jello").unwrap();
        assert!(!holds(dir.path(), &HELLO));
        assert!(hold_pinned(dir.path(), &HELLO).is_err());
        assert!(!dir.path().join(HELLO.name).exists(), "removed, so it can be downloaded again");
    }

    #[test]
    #[cfg(windows)]
    fn a_damaged_file_that_cannot_be_removed_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HELLO.name);
        fs::write(&path, b"jello").unwrap();
        // Another program has it open and won't let it be deleted (a virus scanner, say).
        let other = {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 1;
            fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&path).unwrap()
        };
        let said = hold_pinned(dir.path(), &HELLO).unwrap_err();
        assert!(said.contains("couldn't remove"), "{said}");
        assert!(said.contains(&path.display().to_string()), "names the file: {said}");
        assert!(path.exists());
        drop(other);
        assert!(hold_pinned(dir.path(), &HELLO).unwrap_err().contains("removed it"));
        assert!(!path.exists());
    }

    #[test]
    fn a_download_waits_for_the_one_before_it() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().to_path_buf();
        let earlier = DOWNLOADING.lock().unwrap();
        let next = std::thread::spawn(move || {
            let cancel = AtomicBool::new(true);
            // Cancelled from the start, so it never reaches the network once it gets its turn.
            let nowhere = "http://127.0.0.1:9/";
            download_from(&root, nowhere, nowhere, nowhere, &cancel, &mut |_| {})
        });
        std::thread::sleep(Duration::from_millis(200));
        assert!(!next.is_finished(), "started while another download was still running");
        drop(earlier);
        assert_eq!(next.join().unwrap(), Err("cancelled".into()));
    }

    #[test]
    fn a_held_file_cannot_be_changed_or_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(HELLO.name);
        fs::write(&path, b"hello").unwrap();
        let held = hold_pinned(dir.path(), &HELLO).unwrap();
        assert!(fs::OpenOptions::new().write(true).open(&path).is_err(), "no writer while held");
        assert!(fs::remove_file(&path).is_err(), "no delete while held");
        assert_eq!(fs::read(&path).unwrap(), b"hello", "readers are fine");
        drop(held);
        assert!(fs::OpenOptions::new().write(true).open(&path).is_ok());
    }

    #[test]
    fn ready_only_when_every_file_is_its_pinned_size() {
        let data = tempfile::tempdir().unwrap();
        let dir = models_dir(data.path());
        fs::create_dir_all(&dir).unwrap();
        for pin in [&META, &MODEL, &RUNTIME] {
            assert_eq!(status(data.path()), ModelStatus::NotDownloaded);
            File::create(dir.join(pin.name)).unwrap().set_len(pin.size).unwrap();
        }
        assert_eq!(status(data.path()), ModelStatus::Ready);
        File::create(dir.join(RUNTIME.name)).unwrap().set_len(RUNTIME.size - 1).unwrap();
        assert_eq!(status(data.path()), ModelStatus::NotDownloaded, "a runtime cut short");
    }
}
