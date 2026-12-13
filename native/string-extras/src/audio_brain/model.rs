//! Essentia `discogs-effnet-bsdynamic-1.onnx` downloader and official ONNX Runtime inference (`ort`).
//! Keeps `String.exe` standalone: both the 17.2 MB Essentia model and `onnxruntime.dll` are downloaded
//! on demand into `<data>\models\` only when the person enables local audio analysis.

use crate::{
    audio_brain::{
        mel::{N_MELS, PATCH_FRAMES, decode_mono_16k, mel_patches},
        store::{AudioProfile, quantize_embedding},
    },
    genres::clean::{from_curated, from_discogs_label},
};
use ort::{environment::Environment, session::Session, value::Tensor};
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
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

const AGENT: &str = concat!("String/", env!("CARGO_PKG_VERSION"));
const MIN_STYLE_SCORE: f32 = 0.10;

static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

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

pub fn status(data: &Path) -> ModelStatus {
    let dir = models_dir(data);
    if dir.join(MODEL_FILE).is_file()
        && dir.join(META_FILE).is_file()
        && dir.join(RUNTIME_DLL).is_file()
    {
        ModelStatus::Ready
    } else {
        ModelStatus::NotDownloaded
    }
}

/// Download `discogs-effnet-bsdynamic-1.onnx` (~17.2 MB), its 400-style JSON label map,
/// and Microsoft's official `onnxruntime.dll` (~14 MB zip) atomically into `<data>\models\`.
pub fn download(
    data: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<(), String> {
    download_from(data, MODEL_URL, META_URL, RUNTIME_ZIP_URL, cancel, &mut on_progress)
}

pub fn download_from(
    data: &Path,
    model_url: &str,
    meta_url: &str,
    runtime_zip_url: &str,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(), String> {
    let dir = models_dir(data);
    fs::create_dir_all(&dir).map_err(|e| format!("create models dir: {e}"))?;

    // 1. Metadata JSON (~15 KB)
    if !dir.join(META_FILE).is_file() {
        download_file(meta_url, &dir.join(META_FILE), cancel, |_| {})?;
    }
    // 2. ONNX weights (~17.2 MB)
    if !dir.join(MODEL_FILE).is_file() {
        download_file(model_url, &dir.join(MODEL_FILE), cancel, |p| on_progress(p))?;
    }
    // 3. Official onnxruntime.dll extracted from zip (~14 MB zip)
    if !dir.join(RUNTIME_DLL).is_file() {
        let zip_path = dir.join("onnxruntime.zip.tmp");
        download_file(runtime_zip_url, &zip_path, cancel, |p| on_progress(p))?;
        let res = extract_runtime_dll(&zip_path, &dir.join(RUNTIME_DLL));
        let _ = fs::remove_file(&zip_path);
        res?;
    }
    Ok(())
}

fn extract_runtime_dll(zip_path: &Path, dest: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| format!("open runtime zip: {e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("read runtime zip: {e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        let name = entry
            .name()
            .map_err(|e| format!("zip entry name: {e}"))?
            .replace('\\', "/");
        if name.ends_with("/lib/onnxruntime.dll") || name == "onnxruntime.dll" {
            let tmp = dest.with_extension("tmp");
            let mut out = File::create(&tmp).map_err(|e| format!("create dll: {e}"))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| format!("extract dll: {e}"))?;
            out.flush().map_err(|e| format!("flush dll: {e}"))?;
            drop(out);
            fs::rename(&tmp, dest).map_err(|e| format!("rename dll: {e}"))?;
            return Ok(());
        }
    }
    Err("onnxruntime.dll not found in archive".into())
}

fn download_file(
    url: &str,
    dest: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<(), String> {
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
    let total = res
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let tmp = dest.with_extension("tmp");
    let mut file = File::create(&tmp).map_err(|e| format!("create temp file: {e}"))?;
    let mut reader = res.body_mut().as_reader();
    let mut buf = [0u8; 32 * 1024];
    let mut done = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(&tmp);
            return Err("cancelled".into());
        }
        let n = reader.read(&mut buf).map_err(|e| format!("read error: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("write error: {e}"))?;
        done += n as u64;
        on_progress(DownloadProgress {
            bytes_done: done,
            bytes_total: total,
        });
    }
    file.flush().map_err(|e| format!("flush error: {e}"))?;
    drop(file);
    fs::rename(&tmp, dest).map_err(|e| format!("rename error: {e}"))?;
    Ok(())
}

fn ensure_ort(dll: &Path) -> Result<Environment, String> {
    ORT_ENV
        .get_or_init(|| {
            ort::init_from(dll)
                .map_err(|e| format!("load onnxruntime.dll: {e}"))?
                .with_name("string-audio-brain")
                .build()
                .map_err(|e| format!("init onnxruntime: {e}"))
        })
        .clone()
}

impl AudioBrainModel {
    pub fn load(data: &Path) -> Result<Self, String> {
        let dir = models_dir(data);
        let env = ensure_ort(&dir.join(RUNTIME_DLL))?;
        let meta_raw = fs::read_to_string(dir.join(META_FILE))
            .map_err(|e| format!("read model metadata: {e}"))?;
        let meta: MetaJson =
            serde_json::from_str(&meta_raw).map_err(|e| format!("parse model metadata: {e}"))?;
        let session = Session::builder(&env)
            .map_err(|e| format!("session builder: {e}"))?
            .with_intra_threads(2)
            .map_err(|e| format!("set threads: {e}"))?
            .commit_from_file(dir.join(MODEL_FILE))
            .map_err(|e| format!("load onnx model: {e}"))?;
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
