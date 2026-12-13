//! Compact persistent store for local audio analysis (`<data>\audio-brain.json`):
//! caches Discogs-EffNet top styles and L2-normalized 1280-dim sound fingerprints (i8 quantized,
//! ~1.3 KB/song) keyed by file path, size, and mtime so unchanged files are never re-analyzed.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, io, path::Path};

const FILE: &str = "audio-brain.json";
pub const EMBEDDING_DIM: usize = 1280;

#[derive(Debug, Clone, PartialEq)]
pub struct AudioProfile {
    pub size: u64,
    pub mtime: i64,
    /// Top cleaned style/genre names (max 3), strongest first.
    pub genres: Vec<String>,
    /// Raw top Discogs styles with confidence scores (`0.0..=1.0`).
    pub styles: Vec<(String, f32)>,
    /// L2-normalized 1280-dim embedding quantized to `i8` (`-127..=127`).
    pub embedding: Vec<i8>,
}

#[derive(Serialize, Deserialize)]
struct DiskFile {
    v: u32,
    songs: HashMap<String, DiskProfile>,
}

#[derive(Serialize, Deserialize)]
struct DiskProfile {
    size: u64,
    mtime: i64,
    genres: Vec<String>,
    #[serde(default)]
    styles: Vec<(String, f32)>,
    emb: String,
}

#[derive(Clone, Default)]
pub struct AudioBrainStore {
    songs: HashMap<String, std::sync::Arc<AudioProfile>>,
    revision: u64,
}

impl AudioBrainStore {
    pub fn load(data: &Path) -> Self {
        let mut out = Self::default();
        let Ok(raw) = fs::read_to_string(data.join(FILE)) else {
            return out;
        };
        let Ok(disk) = serde_json::from_str::<DiskFile>(&raw) else {
            return out;
        };
        if disk.v != 1 {
            return out;
        }
        for (id, p) in disk.songs {
            if let Ok(bytes) = STANDARD.decode(&p.emb) {
                let embedding: Vec<i8> = bytes.into_iter().map(|b| b as i8).collect();
                out.songs.insert(
                    id,
                    std::sync::Arc::new(AudioProfile {
                        size: p.size,
                        mtime: p.mtime,
                        genres: p.genres,
                        styles: p.styles,
                        embedding,
                    }),
                );
            }
        }
        out
    }

    pub fn get(&self, id: &str) -> Option<&AudioProfile> {
        self.songs.get(id).map(|p| p.as_ref())
    }

    pub fn is_fresh(&self, id: &str, size: u64, mtime: i64) -> bool {
        self.songs
            .get(id)
            .is_some_and(|p| p.size == size && p.mtime == mtime && !p.embedding.is_empty())
    }

    pub fn insert(&mut self, id: String, profile: AudioProfile) {
        self.songs.insert(id, std::sync::Arc::new(profile));
        self.revision += 1;
    }

    pub fn len(&self) -> usize {
        self.songs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &AudioProfile)> {
        self.songs.iter().map(|(id, p)| (id, p.as_ref()))
    }

    pub fn save(&self, data: &Path) -> io::Result<()> {
        let mut songs = HashMap::with_capacity(self.songs.len());
        for (id, p) in &self.songs {
            let bytes: Vec<u8> = p.embedding.iter().map(|&v| v as u8).collect();
            songs.insert(
                id.clone(),
                DiskProfile {
                    size: p.size,
                    mtime: p.mtime,
                    genres: p.genres.clone(),
                    styles: p.styles.clone(),
                    emb: STANDARD.encode(bytes),
                },
            );
        }
        let disk = DiskFile { v: 1, songs };
        let text = serde_json::to_string(&disk).map_err(io::Error::other)?;
        let tmp = data.join(format!("{FILE}.tmp"));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, data.join(FILE))
    }
}

/// Quantize an `f32` embedding vector to L2-normalized `i8` (`-127..=127`).
pub fn quantize_embedding(vec: &[f32]) -> Vec<i8> {
    let max_abs = vec.iter().fold(0.0_f32, |m, &v| m.max(v.abs()));
    if max_abs <= 1e-12 {
        return vec![0; vec.len()];
    }
    let scale = 127.0 / max_abs;
    vec.iter()
        .map(|&v| (v * scale).round().clamp(-127.0, 127.0) as i8)
        .collect()
}

/// Cosine similarity between two quantized embeddings in `[-1.0, 1.0]`.
pub fn cosine_similarity(a: &[i8], b: &[i8]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0_f32;
    let mut na = 0.0_f32;
    let mut nb = 0.0_f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let xf = x as f32;
        let yf = y as f32;
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    let denom = (na * nb).sqrt();
    if denom <= 1e-9 {
        0.0
    } else {
        (dot / denom).clamp(-1.0, 1.0)
    }
}
