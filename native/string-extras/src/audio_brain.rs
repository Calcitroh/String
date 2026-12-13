//! Local offline audio analysis powered by Essentia's `discogs-effnet-bsdynamic-1.onnx`.
//! Produces BOTH 400-style Discogs genre scores and 1280-dim sound fingerprints per song,
//! running at low priority and automatically pausing while fullscreen games are active.

pub mod mel;
pub mod model;
pub mod store;
pub mod throttle;

pub use model::{MODEL_FILE, META_FILE, AudioBrainModel, DownloadProgress, ModelStatus};
pub use store::{AudioBrainStore, AudioProfile, cosine_similarity};
pub use throttle::{is_gaming_or_fullscreen, lower_thread_priority};
