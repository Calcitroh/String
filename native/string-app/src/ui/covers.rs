mod ambient;
mod grooves;
mod tint;

use crate::{model::CoverSource, theme::Tint};
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use fast_image_resize::{PixelType, ResizeOptions, Resizer, images::Image};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgba, RgbaImage};
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use std::{
    collections::VecDeque,
    fs::File,
    hash::Hasher,
    io::{Cursor, Read, Seek, SeekFrom},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};
use windows::{
    Storage::{
        FileProperties::{ThumbnailMode, ThumbnailType},
        StorageFile,
        Streams::DataReader,
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub enum Size {
    Row(u16),
    Small,
    Medium,
    Large,
    /// The playlist header uses the record's light without the vinyl.
    Glow,
}
impl Size {
    fn px(self) -> u32 {
        match self {
            Self::Row(px) => u32::from(px),
            Self::Small => 176,
            Self::Medium => 420,
            Self::Large | Self::Glow => grooves::SIDE as u32,
        }
    }
    fn limit(self) -> usize {
        match self {
            Self::Row(_) => 512,
            Self::Small => 128,
            Self::Medium => 40,
            Self::Large | Self::Glow => 4,
        }
    }
    fn upload_cost(self) -> u32 {
        match self {
            Self::Row(_) | Self::Small => 1,
            Self::Medium | Self::Large | Self::Glow => 4,
        }
    }
    /// Index into `Footprint::textures`.
    fn class(self) -> usize {
        match self {
            Self::Row(_) => 0,
            Self::Small => 1,
            Self::Medium => 2,
            Self::Large => 3,
            Self::Glow => 4,
        }
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct Key {
    source: Arc<CoverSource>,
    size: Size,
    tint: Option<Tint>,
}

/// Content-based deduplication key derived from raw encoded bytes (or procedural pattern parameters)
/// BEFORE JPEG/PNG decoding and GPU texture upload.
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct ContentKey {
    hash: u64,
    crc32: u32,
    len: u32,
    is_pattern: bool,
    size: Size,
    tint: Option<Tint>,
}

struct Pixels {
    cover: ColorImage,
    ambient: Option<ColorImage>,
}

pub struct Art {
    pub cover: TextureHandle,
    pub ambient: Option<TextureHandle>,
    pub ambient_opaque: bool,
    // All filenames sharing the picture refresh the same frame stamp.
    last: AtomicU64,
}

/// What the cache holds at one moment, for a memory probe around minimising and restoring. It only counts: nothing
/// decides from it. While minimised egui paints nothing, so `poll` doesn't run: covers decoded meanwhile wait here on
/// the CPU (`waiting`) and are uploaded on the first restored frames, and a texture dropped then is only freed on the
/// graphics card at the first painted frame.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Footprint {
    /// Cache entries per class: row, small, medium, record, header light.
    pub textures: [usize; 5],
    /// What those textures take on the graphics card (RGBA, no mipmaps), the large covers' light included.
    pub texture_bytes: usize,
    /// Pictures decoded and not uploaded yet.
    pub waiting: usize,
    pub waiting_bytes: usize,
    /// Covers asked for and not decoded yet.
    pub queued: usize,
}

fn rgba_bytes([w, h]: [usize; 2]) -> usize {
    w * h * 4
}

enum DedupStatus {
    InFlight(Vec<(u64, Key)>),
    Ready,
}

enum ReadyItem {
    Decoded {
        epoch: u64,
        key: Key,
        content: ContentKey,
        pixels: Pixels,
    },
    Alias {
        epoch: u64,
        key: Key,
        content: ContentKey,
    },
}

const MAX_PENDING_JOBS: usize = 64;
const UPLOAD_BUDGET_PER_FRAME: u32 = 4;

struct Shared {
    generation: u64,
    /// LIFO stack of pending decode requests; oldest entry dropped on overflow.
    jobs: Vec<(u64, Key)>,
    dedup: FxHashMap<ContentKey, DedupStatus>,
    ready: VecDeque<ReadyItem>,
    closed: bool,
}

struct SharedQueue {
    inner: Mutex<Shared>,
    wake: Condvar,
}

struct TextureEntry {
    // Share a single handle owner. Cloning a TextureHandle acquires the
    // texture manager lock on both retain and release, for every visible row.
    art: Arc<Art>,
    // Most pictures have just one source. Allocate an extra list only
    // for shared artwork, and keep size and tint on the content key.
    first: Arc<CoverSource>,
    aliases: Vec<Arc<CoverSource>>,
}

pub struct CoverCache {
    shared: Arc<SharedQueue>,
    pending: FxHashSet<Key>,
    entries: FxHashMap<Key, Arc<Art>>,
    counts: [usize; 5],
    textures: FxHashMap<ContentKey, TextureEntry>,
    clock: u64,
    pixels_per_point: f32,
}

impl Drop for CoverCache {
    fn drop(&mut self) {
        let mut s = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
        s.closed = true;
        s.jobs.clear();
        self.shared.wake.notify_all();
    }
}

impl CoverCache {
    pub fn new(ctx: &Context) -> Self {
        let shared = Arc::new(SharedQueue {
            inner: Mutex::new(Shared {
                generation: 0,
                jobs: Vec::with_capacity(MAX_PENDING_JOBS),
                dedup: FxHashMap::default(),
                ready: VecDeque::new(),
                closed: false,
            }),
            wake: Condvar::new(),
        });
        for _ in 0..2 {
            let shared = Arc::clone(&shared);
            let ctx = ctx.clone();
            thread::spawn(move || {
                let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
                let mut work = CoverWork::default();
                let mut raw_buf = Vec::<u8>::new();
                let mut used = false;
                loop {
                    let (epoch, key) = {
                        let mut s = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                        while s.jobs.is_empty() && !s.closed {
                            if used {
                                // Reuse scratch space during a scroll. After the burst
                                // release large files and resize buffers once, off-lock.
                                let (guard, timeout) = shared
                                    .wake
                                    .wait_timeout(s, std::time::Duration::from_secs(1))
                                    .unwrap_or_else(|e| e.into_inner());
                                s = guard;
                                if timeout.timed_out() && s.jobs.is_empty() && !s.closed {
                                    drop(s);
                                    work = CoverWork::default();
                                    raw_buf = Vec::new();
                                    crate::release_idle_pages();
                                    used = false;
                                    s = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                                }
                            } else {
                                s = shared.wake.wait(s).unwrap_or_else(|e| e.into_inner());
                            }
                        }
                        if s.closed {
                            break;
                        }
                        // LIFO: newest visible scroll target decodes first.
                        match s.jobs.pop() {
                            Some(job) => job,
                            None => continue,
                        }
                    };
                    used = true;
                    if worker_process(&shared, epoch, key, &mut work, &mut raw_buf) {
                        ctx.request_repaint();
                    }
                }
                if initialized {
                    unsafe { RoUninitialize() }
                }
            });
        }
        Self {
            shared,
            pending: FxHashSet::default(),
            entries: FxHashMap::default(),
            counts: [0; 5],
            textures: FxHashMap::default(),
            clock: 0,
            pixels_per_point: ctx.pixels_per_point(),
        }
    }

    /// Once per frame. `clock` counts frames, so a cover drawn this frame or the last one is never evicted: a screen
    /// showing more covers than the limit grows the cache instead of thrashing it (decode, evict, decode again).
    pub fn poll(&mut self, ctx: &Context) {
        self.pixels_per_point = ctx.pixels_per_point();
        self.clock += 1;
        let mut budget = UPLOAD_BUDGET_PER_FRAME;
        let mut uploads_done = 0u32;
        let mut evicted_contents: Vec<ContentKey> = Vec::new();
        let mut requeue: Vec<Key> = Vec::new();

        loop {
            let (item, current_gen) = {
                let mut s = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                let Some(front) = s.ready.front() else {
                    break;
                };
                if let ReadyItem::Decoded { key, .. } = front {
                    let cost = key.size.upload_cost();
                    if uploads_done > 0 && cost > budget {
                        ctx.request_repaint();
                        break;
                    }
                }
                let item = s.ready.pop_front().unwrap();
                let current_gen = s.generation;
                (item, current_gen)
            };

            let (epoch, key, content, pixels) = match item {
                ReadyItem::Decoded {
                    epoch,
                    key,
                    content,
                    pixels,
                } => (epoch, key, content, Some(pixels)),
                ReadyItem::Alias {
                    epoch,
                    key,
                    content,
                } => (epoch, key, content, None),
            };
            if epoch != current_gen {
                continue;
            }
            self.pending.remove(&key);
            let size = key.size;
            let decoded = pixels.is_some();
            let slot = match self.entries.entry(key) {
                std::collections::hash_map::Entry::Occupied(hit) => {
                    hit.get().last.store(self.clock, Ordering::Relaxed);
                    continue;
                }
                std::collections::hash_map::Entry::Vacant(slot) => slot,
            };
            if let Some(existing) = self.textures.get_mut(&content) {
                existing.art.last.store(self.clock, Ordering::Relaxed);
                existing.aliases.push(slot.key().source.clone());
                slot.insert(existing.art.clone());
            } else if let Some(pixels) = pixels {
                uploads_done += 1;
                budget = budget.saturating_sub(size.upload_cost());
                let upload = |p| ctx.load_texture("cover", p, TextureOptions::LINEAR);
                let ambient_opaque = pixels
                    .ambient
                    .as_ref()
                    .is_some_and(|image| image.pixels.iter().all(|color| color.a() == 255));
                // When the record and a playlist use exactly the same
                // pixels, share the light across both cache entries.
                let other = |size| self.textures.get(&ContentKey { size, ..content });
                let cover = if size == Size::Glow
                    && let Some(light) = other(Size::Large).and_then(|t| t.art.ambient.as_ref())
                {
                    light.clone()
                } else {
                    upload(pixels.cover)
                };
                let ambient = pixels.ambient.map(|image| {
                    other(Size::Glow).map_or_else(|| upload(image), |t| t.art.cover.clone())
                });
                let art = Arc::new(Art {
                    cover,
                    ambient,
                    ambient_opaque,
                    last: AtomicU64::new(self.clock),
                });
                self.textures.insert(
                    content,
                    TextureEntry {
                        art: art.clone(),
                        first: slot.key().source.clone(),
                        aliases: Vec::new(),
                    },
                );
                slot.insert(art);
                self.counts[size.class()] += 1;
            } else {
                // Evicted between worker dedup check and poll: re-enqueue once.
                requeue.push(slot.into_key());
            }
            if decoded {
                self.evict_class(size, &mut evicted_contents);
            }
        }
        if !evicted_contents.is_empty() || !requeue.is_empty() {
            let mut s = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
            for cid in evicted_contents {
                if !self.textures.contains_key(&cid) {
                    s.dedup.remove(&cid);
                }
            }
            let epoch = s.generation;
            let mut notified = false;
            for key in requeue {
                if self.pending.insert(key.clone()) {
                    if s.jobs.len() >= MAX_PENDING_JOBS {
                        let (_, dropped) = s.jobs.remove(0);
                        self.pending.remove(&dropped);
                    }
                    s.jobs.push((epoch, key));
                    notified = true;
                }
            }
            if notified {
                self.shared.wake.notify_one();
            }
        }
    }

    fn evict_class(&mut self, size: Size, evicted: &mut Vec<ContentKey>) {
        let class = size.class();
        let recent = self.clock.saturating_sub(1);
        while self.counts[class] > size.limit() {
            let Some((_, old)) = self
                .textures
                .iter()
                .filter(|(cid, _)| cid.size.class() == class)
                .map(|(&cid, t)| (t.art.last.load(Ordering::Relaxed), cid))
                .filter(|(last, _)| *last < recent)
                .min_by_key(|(last, _)| *last)
            else {
                break;
            };
            let entry = self.textures.remove(&old).expect("selected cover");
            self.counts[class] -= 1;
            // Remove just the file references for this picture. A single
            // album can have hundreds of them, spread across the library.
            for source in std::iter::once(entry.first).chain(entry.aliases) {
                let removed = self.entries.remove(&Key {
                    source,
                    size: old.size,
                    tint: old.tint,
                });
                debug_assert!(removed.is_some_and(|art| Arc::ptr_eq(&art, &entry.art)));
            }
            evicted.push(old);
        }
    }
    pub fn row_size(&self, points: f32) -> Size {
        let pixels = points * self.pixels_per_point;
        let edge = [16, 20, 24, 32, 40, 48, 60, 72, 80, 96, 120, 160]
            .into_iter()
            .find(|&edge| f32::from(edge) >= pixels)
            .unwrap_or(192);
        Size::Row(edge)
    }

    pub fn get_row(
        &mut self,
        source: &Arc<CoverSource>,
        points: f32,
        tint: Option<Tint>,
    ) -> Option<Arc<Art>> {
        self.get(source, self.row_size(points), tint)
    }

    pub fn get(
        &mut self,
        source: &Arc<CoverSource>,
        size: Size,
        tint: Option<Tint>,
    ) -> Option<Arc<Art>> {
        let key = Key {
            source: source.clone(),
            size,
            tint,
        };
        if let Some(art) = self.cached(&key) {
            return Some(art.clone());
        }
        self.request(key);
        None
    }

    /// Playlist headers only draw the light. Keep the full record ready
    /// for the current song, using a loaded light while it is prepared.
    pub fn playlist_light(
        &mut self,
        source: &Arc<CoverSource>,
        tint: Option<Tint>,
        current: bool,
    ) -> Option<egui::TextureId> {
        let mut key = Key {
            source: source.clone(),
            size: Size::Large,
            tint,
        };
        if let Some(art) = self.cached(&key) {
            return art.ambient.as_ref().map(TextureHandle::id);
        }
        let preparing = if current {
            self.request(key.clone());
            true
        } else {
            self.pending.contains(&key)
        };
        key.size = Size::Glow;
        if let Some(art) = self.cached(&key) {
            return Some(art.cover.id());
        }
        if !preparing {
            self.request(key);
        }
        None
    }

    fn cached(&self, key: &Key) -> Option<&Arc<Art>> {
        let art = if let Some(art) = self.entries.get(key) {
            art
        } else if !key.source.has_image() {
            // No files or embedded pictures to check. Reuse an identical
            // generated cover without a worker job or a new filename alias.
            let content = content_key_pattern(&key.source.seed, key.size, key.tint);
            &self.textures.get(&content)?.art
        } else {
            return None;
        };
        art.last.store(self.clock, Ordering::Relaxed);
        Some(art)
    }

    fn request(&mut self, key: Key) {
        if !self.pending.contains(&key) {
            let mut s = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
            if s.jobs.len() >= MAX_PENDING_JOBS {
                let (_, dropped) = s.jobs.remove(0);
                self.pending.remove(&dropped);
            }
            let epoch = s.generation;
            s.jobs.push((epoch, key.clone()));
            self.pending.insert(key);
            self.shared.wake.notify_one();
        }
    }

    pub fn clear(&mut self) {
        {
            let mut s = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
            s.generation = s.generation.wrapping_add(1);
            s.jobs.clear();
            s.ready.clear();
            s.dedup.clear();
        }
        self.pending.clear();
        self.entries.clear();
        self.textures.clear();
        self.counts = [0; 5];
    }

    /// A count for memory probes (see `Footprint`). One short lock; safe to call from `logic` while minimised.
    #[allow(dead_code)]
    pub fn footprint(&self) -> Footprint {
        let mut f = Footprint::default();
        for (content, t) in &self.textures {
            f.textures[content.size.class()] += 1;
            if content.size == Size::Glow
                && let Some(record) = self.textures.get(&ContentKey {
                    size: Size::Large,
                    ..*content
                })
                && record
                    .art
                    .ambient
                    .as_ref()
                    .is_some_and(|light| light.id() == t.art.cover.id())
            {
                continue;
            }
            f.texture_bytes += rgba_bytes(t.art.cover.size())
                + t.art.ambient.as_ref().map_or(0, |a| rgba_bytes(a.size()));
        }
        let s = self.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
        f.queued = s.jobs.len();
        for item in &s.ready {
            if let ReadyItem::Decoded { pixels, .. } = item {
                f.waiting += 1;
                f.waiting_bytes += rgba_bytes(pixels.cover.size)
                    + pixels.ambient.as_ref().map_or(0, |a| rgba_bytes(a.size));
            }
        }
        f
    }
}

fn hash_bytes(bytes: &[u8]) -> (u64, u32) {
    let crc = crc32fast::hash(bytes);
    let mut h = FxHasher::default();
    h.write(bytes);
    (h.finish(), crc)
}

fn content_key_bytes(bytes: &[u8], size: Size, tint: Option<Tint>) -> ContentKey {
    let (hash, crc32) = hash_bytes(bytes);
    ContentKey {
        hash,
        crc32,
        len: bytes.len().min(u32::MAX as usize) as u32,
        is_pattern: false,
        size,
        tint,
    }
}

fn content_key_pattern(seed: &str, size: Size, tint: Option<Tint>) -> ContentKey {
    ContentKey {
        hash: u64::from(pattern_id(seed)),
        crc32: 0,
        len: 0,
        is_pattern: true,
        size,
        tint,
    }
}

enum Claim {
    AlreadyHandled(bool),
    Decode,
    Stale,
}

fn try_claim(shared: &SharedQueue, epoch: u64, key: &Key, content: ContentKey) -> Claim {
    let mut s = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
    if epoch != s.generation {
        return Claim::Stale;
    }
    match s.dedup.get_mut(&content) {
        Some(DedupStatus::Ready) => {
            s.ready.push_back(ReadyItem::Alias {
                epoch,
                key: key.clone(),
                content,
            });
            Claim::AlreadyHandled(true)
        }
        Some(DedupStatus::InFlight(waiters)) => {
            waiters.push((epoch, key.clone()));
            Claim::AlreadyHandled(false)
        }
        None => {
            s.dedup.insert(content, DedupStatus::InFlight(Vec::new()));
            Claim::Decode
        }
    }
}

fn finish_decoded(
    shared: &SharedQueue,
    epoch: u64,
    key: Key,
    content: ContentKey,
    pixels: Pixels,
) -> bool {
    let mut s = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
    if epoch != s.generation {
        // clear() retired this claim. Another worker may already be
        // decoding the same content in a new generation.
        return false;
    }
    let prev = s.dedup.insert(content, DedupStatus::Ready);
    s.ready.push_back(ReadyItem::Decoded {
        epoch,
        key,
        content,
        pixels,
    });
    if let Some(DedupStatus::InFlight(waiters)) = prev {
        for (wgen, wkey) in waiters {
            if wgen == s.generation {
                s.ready.push_back(ReadyItem::Alias {
                    epoch: wgen,
                    key: wkey,
                    content,
                });
            }
        }
    }
    true
}

fn abort_claim(shared: &SharedQueue, epoch: u64, content: ContentKey) {
    let mut s = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
    if epoch != s.generation || !matches!(s.dedup.get(&content), Some(DedupStatus::InFlight(_))) {
        return;
    }
    if let Some(DedupStatus::InFlight(waiters)) = s.dedup.remove(&content) {
        let cur_gen = s.generation;
        for (wgen, wkey) in waiters {
            if wgen == cur_gen {
                s.jobs.push((wgen, wkey));
            }
        }
        if !s.jobs.is_empty() {
            shared.wake.notify_all();
        }
    }
}

fn read_file_bytes(path: &str, buf: &mut Vec<u8>) -> bool {
    if path.is_empty() {
        return false;
    }
    buf.clear();
    let Ok(f) = File::open(path) else {
        return false;
    };
    f.take(32 * 1024 * 1024).read_to_end(buf).is_ok() && !buf.is_empty()
}

fn read_embedded_offset(s: &CoverSource, buf: &mut Vec<u8>) -> bool {
    if s.embedded.is_empty() {
        return false;
    }
    let Some((off, n)) = s.offset() else {
        return false;
    };
    if n == 0 || n > 32 * 1024 * 1024 {
        return false;
    }
    buf.clear();
    let Ok(mut f) = File::open(&*s.embedded) else {
        return false;
    };
    if f.seek(SeekFrom::Start(off)).is_err() {
        return false;
    }
    f.take(n).read_to_end(buf).is_ok() && !buf.is_empty()
}

/// A cover is decoded whole before it's shrunk, so a picture claiming huge dimensions (a few bytes of PNG can) would
/// take gigabytes first. Real covers are far smaller; one over these limits isn't decoded, and the next way to a cover
/// (Windows' own thumbnail, the folder's picture, the pattern) takes over.
const MAX_SIDE: u32 = 10_000;
const MAX_DECODE: u64 = 400 * 1024 * 1024;
fn cover_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE);
    limits
}
fn limited(mut reader: ImageReader<impl std::io::BufRead + Seek>) -> Option<DynamicImage> {
    reader.limits(cover_limits());
    reader.decode().ok().filter(has_pixels)
}
fn decode_raw_bytes(bytes: &[u8]) -> Option<DynamicImage> {
    limited(
        ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?,
    )
}

/// A picture of no width or height (a broken file) counts as none: resizing it would stop a cover worker.
fn has_pixels(im: &DynamicImage) -> bool {
    im.width() > 0 && im.height() > 0
}

/// One working area per cover worker, dropped together after a scroll burst.
/// Keep at most one 2048-square RGB buffer. The limit only controls reuse:
/// unusually large images still decode at full resolution.
const REUSE_BYTES: usize = 2048 * 2048 * 3;
#[derive(Default)]
struct CoverWork {
    resizer: Resizer,
    decoded: Vec<u8>,
}
impl CoverWork {
    fn decode(&mut self, bytes: &[u8], size: Size, tint: Option<Tint>) -> Option<Pixels> {
        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        if !matches!(reader.format(), Some(ImageFormat::Jpeg | ImageFormat::Png)) {
            self.decoded = Vec::new();
            return Some(process_image(
                limited(reader)?,
                size,
                tint,
                &mut self.resizer,
            ));
        }

        // Match ImageReader::decode's limits, including the output reservation
        // deducted before decoding. PNG also needs the limits during construction.
        let mut limits = cover_limits();
        reader.limits(limits.clone());
        let mut decoder = reader.into_decoder().ok()?;
        let bytes = decoder.total_bytes();
        limits.reserve(bytes).ok()?;
        decoder.set_limits(limits).ok()?;
        let (width, height) = decoder.dimensions();
        if width == 0 || height == 0 {
            return None;
        }
        let len = usize::try_from(bytes).ok()?;
        let format = match decoder.color_type() {
            image::ColorType::Rgb8 if len <= REUSE_BYTES => PixelType::U8x3,
            image::ColorType::Rgba8 if len <= REUSE_BYTES => PixelType::U8x4,
            _ => {
                self.decoded = Vec::new();
                let image = DynamicImage::from_decoder(decoder).ok()?;
                return Some(process_image(image, size, tint, &mut self.resizer));
            }
        };
        if self.decoded.capacity() < len {
            self.decoded = Vec::new();
            self.decoded.try_reserve_exact(len).ok()?;
        }
        // The ordinary decoder starts with zeros. Keep that guarantee for
        // partial or corrupt inputs, even after a successful previous cover.
        self.decoded.clear();
        self.decoded.resize(len, 0);
        decoder.read_image(&mut self.decoded).ok()?;
        let src = Image::from_slice_u8(width, height, &mut self.decoded, format).ok()?;
        Some(process_pixels(src, size, tint, &mut self.resizer))
    }
}

/// Attempts a raw-byte candidate with pre-decode content deduplication.
/// Returns `Some(needs_repaint)` if this job is now resolved (dedup hit, in-flight waiter, stale, or decoded),
/// or `None` if this candidate failed to decode and the next fallback should be tried.
fn try_bytes_candidate(
    shared: &SharedQueue,
    epoch: u64,
    key: &Key,
    bytes: &[u8],
    work: &mut CoverWork,
) -> Option<bool> {
    let content = content_key_bytes(bytes, key.size, key.tint);
    match try_claim(shared, epoch, key, content) {
        Claim::Stale => return Some(false),
        Claim::AlreadyHandled(repaint) => return Some(repaint),
        Claim::Decode => {}
    }
    let Some(pixels) = work.decode(bytes, key.size, key.tint) else {
        abort_claim(shared, epoch, content);
        return None;
    };
    Some(finish_decoded(shared, epoch, key.clone(), content, pixels))
}

fn worker_process(
    shared: &SharedQueue,
    epoch: u64,
    key: Key,
    work: &mut CoverWork,
    buf: &mut Vec<u8>,
) -> bool {
    let px = key.size.px();
    let s = &key.source;

    // 1. Explicit art file
    if read_file_bytes(s.file(), buf)
        && let Some(repaint) = try_bytes_candidate(shared, epoch, &key, buf, work)
    {
        return repaint;
    }

    // 2. Embedded artwork: fast byte-offset range first, then tag reader, then WinRT thumbnail
    if !s.embedded.is_empty() {
        if read_embedded_offset(s, buf)
            && let Some(repaint) = try_bytes_candidate(shared, epoch, &key, buf, work)
        {
            return repaint;
        }
        if let Ok(Some(bytes)) = string_core::tags::picture(std::path::Path::new(&*s.embedded))
            && let Some(repaint) = try_bytes_candidate(shared, epoch, &key, &bytes, work)
        {
            return repaint;
        }
        if let Some(bytes) = win_thumbnail(&s.embedded, px)
            && let Some(repaint) = try_bytes_candidate(shared, epoch, &key, &bytes, work)
        {
            return repaint;
        }
    }

    // 3. Folder fallback image (cover.jpg, folder.jpg, etc.)
    if read_file_bytes(&s.fallback, buf)
        && let Some(repaint) = try_bytes_candidate(shared, epoch, &key, buf, work)
    {
        return repaint;
    }

    // 4. Procedural fallback, deduplicated by pattern + size + tint
    let content = content_key_pattern(&s.seed, key.size, key.tint);
    match try_claim(shared, epoch, &key, content) {
        Claim::Stale => false,
        Claim::AlreadyHandled(repaint) => repaint,
        Claim::Decode => {
            let img = pattern(&s.seed);
            let pixels = process_image(img, key.size, key.tint, &mut work.resizer);
            finish_decoded(shared, epoch, key, content, pixels)
        }
    }
}

fn win_thumbnail(path: &str, px: u32) -> Option<Vec<u8>> {
    let f = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))
        .ok()?
        .join()
        .ok()?;
    let thumb = f
        .GetThumbnailAsyncOverloadDefaultOptions(ThumbnailMode::MusicView, px)
        .ok()?
        .join()
        .ok()?;
    if thumb.Type().ok()? != ThumbnailType::Image {
        return None;
    }
    let n = u32::try_from(thumb.Size().ok()?)
        .ok()?
        .min(32 * 1024 * 1024);
    let r = DataReader::CreateDataReader(&thumb.GetInputStreamAt(0).ok()?).ok()?;
    let read = r.LoadAsync(n).ok()?.join().ok()?;
    let mut bytes = vec![0; read as usize];
    r.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

fn image_bytes(bytes: Vec<u8>) -> Option<DynamicImage> {
    decode_raw_bytes(&bytes)
}

fn file_image(path: &str) -> Option<DynamicImage> {
    if path.is_empty() {
        return None;
    }
    limited(ImageReader::open(path).ok()?.with_guessed_format().ok()?)
}

fn embedded(s: &CoverSource, px: u32) -> Option<DynamicImage> {
    if s.embedded.is_empty() {
        return None;
    }
    if let Some((off, n)) = s.offset()
        && n <= 32 * 1024 * 1024
    {
        let mut f = File::open(&*s.embedded).ok()?;
        f.seek(SeekFrom::Start(off)).ok()?;
        let mut bytes = Vec::new();
        f.take(n).read_to_end(&mut bytes).ok()?;
        if let Some(im) = image_bytes(bytes) {
            return Some(im);
        }
    }
    string_core::tags::picture(std::path::Path::new(&*s.embedded))
        .ok()
        .flatten()
        .and_then(image_bytes)
        .or_else(|| win_thumbnail(&s.embedded, px).and_then(image_bytes))
}

/// The grid is always the same. Diagonal stripes use only the pattern
/// number (mod 5) and phase (mod 17), both preserved by mod 85. All
/// other designs need the original value for their center position.
fn pattern_id(seed: &str) -> u32 {
    let h = seed
        .encode_utf16()
        .fold(2166136261u32, |a, b| (a ^ b as u32).wrapping_mul(16777619));
    match h % 5 {
        1 => 1,
        3 => h % 85,
        _ => h,
    }
}

fn pattern(seed: &str) -> DynamicImage {
    let h = pattern_id(seed);
    let offset = (h >> 8) as f32 / u32::MAX as f32 * 256.;
    let f = (h % 17) as f32;
    DynamicImage::ImageRgba8(RgbaImage::from_fn(176, 176, |x, y| {
        let x = x as f32;
        let y = y as f32;
        let distance = || (x - 70. - offset * 30.).hypot(y - 80. + f);
        let line = match h % 5 {
            0 => (distance() / 7.).fract() < 0.13,
            1 => (x / 11.).fract() < 0.07 || (y / 11.).fract() < 0.07,
            2 => (x % 12. - 6.).hypot(y % 12. - 6.) < (4. - distance() / 48.).max(0.8),
            3 => ((x + y * 0.5 + f) / 9.).fract() < 0.26,
            _ => {
                let d = distance();
                (d / 10.).fract() < 0.12
                    && ((y - 80.).atan2(x - 80.) * 3. + (d / 10.).floor()).sin() > -0.3
            }
        };
        let v = if line { 61 } else { 12 };
        Rgba([v, v, v + 1, 255])
    }))
}

/// The resizer writes RGB into the first three quarters of the final
/// buffer. Expand backwards so no write can destroy unread input.
fn expand_rgb(bytes: &mut [u8]) {
    debug_assert_eq!(bytes.len() % 4, 0);
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("ssse3") {
        // SAFETY: the processor supports the byte shuffle used below.
        return unsafe { expand_rgb_wide(bytes) };
    }
    expand_rgb_scalar(bytes);
}

fn expand_rgb_scalar(bytes: &mut [u8]) {
    for i in (0..bytes.len() / 4).rev() {
        let j = 3 * i;
        let rgba = [bytes[j], bytes[j + 1], bytes[j + 2], 255];
        bytes[4 * i..4 * i + 4].copy_from_slice(&rgba);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
fn expand_rgb_wide(bytes: &mut [u8]) {
    use std::arch::x86_64::{_mm_or_si128, _mm_set1_epi32, _mm_setr_epi8, _mm_shuffle_epi8};
    let mask = _mm_setr_epi8(0, 1, 2, -1, 3, 4, 5, -1, 6, 7, 8, -1, 9, 10, 11, -1);
    let alpha = _mm_set1_epi32(0xff000000u32 as i32);
    let mut n = bytes.len() / 4;
    while n >= 4 {
        n -= 4;
        // Load 12 RGB bytes and ignore the last four. Even the rightmost
        // group ends inside the buffer because it has at least four pixels.
        let src: [u8; 16] = bytes[3 * n..3 * n + 16].try_into().unwrap();
        let rgba = _mm_or_si128(_mm_shuffle_epi8(bytemuck::cast(src), mask), alpha);
        let dst: [u8; 16] = bytemuck::cast(rgba);
        bytes[4 * n..4 * n + 16].copy_from_slice(&dst);
    }
    expand_rgb_scalar(&mut bytes[..n * 4]);
}

fn finish_color(size: [usize; 2], mut pixels: Vec<egui::Color32>) -> ColorImage {
    for p in &mut pixels {
        let [r, g, b, a] = p.to_array();
        if a != 255 {
            *p = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
        }
    }
    ColorImage::new(size, pixels)
}

pub(crate) fn source_image(s: &CoverSource, px: u32) -> DynamicImage {
    file_image(s.file())
        .or_else(|| embedded(s, px))
        .or_else(|| file_image(&s.fallback))
        .unwrap_or_else(|| pattern(&s.seed))
}

fn process_image(
    source: DynamicImage,
    size: Size,
    tint: Option<Tint>,
    resizer: &mut Resizer,
) -> Pixels {
    // Keep ordinary RGB covers packed through the resize. Expanding first also
    // makes the resizer build a second full-size copy for alpha processing.
    let (width, height) = (source.width(), source.height());
    let (format, bytes) = match source {
        DynamicImage::ImageRgb8(rgb) => (PixelType::U8x3, rgb.into_raw()),
        other => (PixelType::U8x4, other.into_rgba8().into_raw()),
    };
    let src = Image::from_vec_u8(width, height, bytes, format).expect("cover source buffer");
    process_pixels(src, size, tint, resizer)
}

fn process_pixels(src: Image<'_>, size: Size, tint: Option<Tint>, resizer: &mut Resizer) -> Pixels {
    let px = size.px();
    let format = src.pixel_type();
    // Allocate with the final pixel alignment. RGB thumbnails use just the
    // first three bytes per pixel until the resize has finished.
    let count = px as usize * px as usize;
    let mut pixels = vec![egui::Color32::TRANSPARENT; count];
    let bytes: &mut [u8] = bytemuck::cast_slice_mut(&mut pixels);
    let mut dst = Image::from_slice_u8(px, px, bytes, format).expect("thumbnail buffer");
    resizer
        .resize(
            &src,
            &mut dst,
            &ResizeOptions::new().fit_into_destination(None),
        )
        .expect("matching cover formats");
    drop(src);
    if format == PixelType::U8x3 {
        expand_rgb(bytes);
    }
    if let Some(tint) = tint {
        tint::apply(bytes, tint.rgb());
    }
    // Use the identical 960px crop, tint and blur for both consumers.
    // A playlist needs only the 160x96 result, without a vinyl texture.
    let mut ambient = None;
    if matches!(size, Size::Large | Size::Glow) {
        let mut bg = image::imageops::blur(&ambient::resize(bytes), 13.);
        for (x, y, p) in bg.enumerate_pixels_mut() {
            let d = ((x as f32 / 159. - 0.5) / 0.7).hypot((y as f32 / 95. - 0.45) / 0.63);
            for c in &mut p.0[..3] {
                *c = (5. + *c as f32 * 0.144 * (1. - 0.78 * d.min(1.))) as u8;
            }
        }
        let light = ColorImage::from_rgba_unmultiplied([160, 96], bg.as_raw());
        if size == Size::Glow {
            return Pixels {
                cover: light,
                ambient: None,
            };
        }
        ambient = Some(light);
        grooves::apply(bytes);
    }
    // Tint and grooves only change RGB. An RGB source is still fully
    // opaque, so no channel needs premultiplication.
    let size = [px as usize; 2];
    Pixels {
        cover: if format == PixelType::U8x3 {
            ColorImage::new(size, pixels)
        } else {
            finish_color(size, pixels)
        },
        ambient,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_expansion_preserves_every_byte_and_stays_within_the_buffer() {
        for count in (0..=264).chain([420 * 420, 960 * 960]) {
            let mut seed = 23u32;
            let mut src: Vec<u8> = (0..4 * count + 10)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
                .collect();
            let mut expected = src.clone();
            expand_rgb_scalar(&mut expected[3..3 + 4 * count]);
            expand_rgb(&mut src[3..3 + 4 * count]);
            assert_eq!(src, expected, "{count} pixels");
        }
    }

    #[test]
    fn reused_storage_matches_all_alpha_levels() {
        let im = RgbaImage::from_fn(256, 256, |x, a| {
            Rgba([x as u8, (x ^ a) as u8, (255 - x) as u8, a as u8])
        });
        let mut pixels = vec![egui::Color32::TRANSPARENT; 256 * 256];
        bytemuck::cast_slice_mut(&mut pixels).copy_from_slice(im.as_raw());
        let original = pixels.as_ptr();
        let expected = ColorImage::from_rgba_unmultiplied([256, 256], im.as_raw());
        let actual = finish_color([256, 256], pixels);
        assert_eq!(actual.pixels.as_ptr(), original);
        assert_eq!(actual.pixels, expected.pixels);
    }

    #[test]
    fn row_size_follows_the_current_display_scale() {
        let ctx = Context::default();
        let mut covers = CoverCache::new(&ctx);
        for (scale, song, queue) in [
            (1., 40, 40),
            (1.25, 48, 48),
            (1.5, 60, 60),
            (2., 80, 72),
            (1., 40, 40),
        ] {
            let mut input = egui::RawInput::default();
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(scale);
            let _ = ctx.run_ui(input, |_| covers.poll(&ctx));
            assert_eq!(covers.row_size(38.).px(), song);
            assert_eq!(covers.row_size(36.).px(), queue);
        }
    }

    #[test]
    fn a_picture_past_the_size_limits_is_not_decoded() {
        let png = |w: u32, h: u32| {
            let mut out = Vec::new();
            image::DynamicImage::ImageLuma8(image::GrayImage::new(w, h))
                .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            out
        };
        assert!(decode_raw_bytes(&png(64, 64)).is_some());
        assert!(decode_raw_bytes(&png(MAX_SIDE + 1, 1)).is_none());
        assert!(decode_raw_bytes(&png(1, MAX_SIDE + 1)).is_none());
        let mut work = CoverWork::default();
        assert!(
            work.decode(&png(MAX_SIDE + 1, 1), Size::Small, None)
                .is_none()
        );
        assert!(
            work.decode(&png(1, MAX_SIDE + 1), Size::Small, None)
                .is_none()
        );
    }

    #[test]
    fn cover_worker_reuses_only_storage_and_matches_complete_decodes() {
        fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
            let mut bytes = Cursor::new(Vec::new());
            image.write_to(&mut bytes, format).unwrap();
            bytes.into_inner()
        }
        let photo = DynamicImage::ImageRgb8(image::RgbImage::from_fn(497, 373, |x, y| {
            image::Rgb([x as u8, (y * 23) as u8, (x ^ y) as u8])
        }));
        let alpha = DynamicImage::ImageRgba8(RgbaImage::from_fn(196, 203, |x, y| {
            Rgba([x as u8, y as u8, (x + y) as u8, (x ^ y) as u8])
        }));
        let gray = DynamicImage::ImageLuma16(image::ImageBuffer::from_fn(19, 31, |x, y| {
            image::Luma([((x + y) * 171) as u16])
        }));
        let mut reference = Resizer::new();
        let mut work = CoverWork::default();
        let jpeg = encode(&photo, ImageFormat::Jpeg);
        let png = encode(&alpha, ImageFormat::Png);
        work.decode(&jpeg, Size::Small, None).unwrap();
        let original = work.decoded.as_ptr();
        assert!(work.decode(&png[..26], Size::Small, None).is_none());
        work.decoded.fill(177);
        work.decode(&png, Size::Small, None).unwrap();
        assert_eq!(work.decoded.as_ptr(), original);
        assert_eq!(work.decoded.as_slice(), alpha.as_bytes());
        for bytes in [
            jpeg.clone(),
            png.clone(),
            encode(&photo, ImageFormat::Png),
            encode(&gray, ImageFormat::Png),
            encode(&alpha, ImageFormat::Bmp),
            jpeg[..jpeg.len() / 2].to_vec(),
            png[..png.len() / 2].to_vec(),
            vec![],
            jpeg,
        ] {
            for (size, tint) in [(Size::Row(72), None), (Size::Large, Some(Tint::Arc))] {
                let expected = decode_raw_bytes(&bytes)
                    .map(|image| process_image(image, size, tint, &mut reference));
                let actual = work.decode(&bytes, size, tint);
                match (actual, expected) {
                    (Some(a), Some(b)) => assert!(a.cover == b.cover && a.ambient == b.ambient),
                    (None, None) => (),
                    _ => panic!("decoder disagreement on {} bytes", bytes.len()),
                }
            }
        }
        let big = encode(&DynamicImage::new_rgba8(2049, 1536), ImageFormat::Png);
        assert!(work.decode(&big, Size::Small, None).is_some());
        assert_eq!(work.decoded.capacity(), 0);
    }

    #[test]
    fn rgb_resize_matches_expanding_to_rgba_first_pixel_for_pixel() {
        let mut direct = Resizer::new();
        let mut reference = Resizer::new();
        for (width, height, size, tint) in [
            (1001, 689, Size::Row(40), None),
            (693, 1003, Size::Row(72), Some(Tint::Ember)),
            (1537, 1537, Size::Small, None),
            (177, 176, Size::Small, Some(Tint::Mono)),
            (176, 176, Size::Small, None),
            (97, 133, Size::Small, None),
            (517, 299, Size::Medium, Some(Tint::Custom([7, 240, 139]))),
            (909, 1001, Size::Medium, None),
            (321, 321, Size::Large, Some(Tint::Arc)),
        ] {
            let source =
                DynamicImage::ImageRgb8(image::RgbImage::from_fn(width, height, |x, y| {
                    image::Rgb([
                        (x * 67 + y * 29) as u8,
                        ((x * 13) ^ (y * 91)) as u8,
                        if (x + y) % 2 == 0 { 255 } else { 0 },
                    ])
                }));
            // Force the old RGBA path, including its alpha and crop handling.
            let rgba = DynamicImage::ImageRgba8(source.to_rgba8());
            let expected = process_image(rgba, size, tint, &mut reference);
            let actual = process_image(source, size, tint, &mut direct);
            assert!(
                actual.cover == expected.cover && actual.ambient == expected.ambient,
                "{width}x{height} -> {} with {tint:?}",
                size.px()
            );
        }
    }

    #[test]
    fn playlist_light_matches_the_entire_record_background() {
        let mut resize = Resizer::new();
        for (width, height) in [(21, 45), (1091, 793)] {
            let source = DynamicImage::ImageRgba8(RgbaImage::from_fn(width, height, |x, y| {
                Rgba([
                    (x * 7) as u8,
                    (x + y * 3) as u8,
                    (x * y) as u8,
                    (x * 5 + y * 2) as u8,
                ])
            }));
            for src in [DynamicImage::ImageRgb8(source.to_rgb8()), source] {
                for tint in [None, Some(Tint::Mono), Some(Tint::Custom([107, 199, 54]))] {
                    let record = process_image(src.clone(), Size::Large, tint, &mut resize);
                    let glow = process_image(src.clone(), Size::Glow, tint, &mut resize);
                    assert!(glow.ambient.is_none());
                    assert_eq!(glow.cover.size, [160, 96]);
                    assert_eq!(glow.cover.pixels, record.ambient.unwrap().pixels);
                }
            }
        }
    }

    #[test]
    fn opening_a_playlist_then_playing_its_cover_keeps_one_light() {
        let ctx = Context::default();
        let mut cache = CoverCache::new(&ctx);
        let source = pattern_source("album");
        let mut visible = None;
        wait_for(|| {
            cache.poll(&ctx);
            visible = cache.playlist_light(&source, None, false);
            visible.is_some()
        });
        let light = visible.expect("playlist light ready");
        assert_eq!(cache.footprint().textures, [0, 0, 0, 0, 1]);
        assert_eq!(cache.footprint().texture_bytes, 160 * 96 * 4);
        assert_eq!(cache.playlist_light(&source, None, true), Some(light));
        let mut record = None;
        wait_for(|| {
            cache.poll(&ctx);
            record = cache.get(&source, Size::Large, None);
            assert_eq!(cache.playlist_light(&source, None, true), Some(light));
            record.is_some()
        });
        let record = record.expect("record ready");
        assert_eq!(record.cover.size(), [960, 960]);
        assert_eq!(record.ambient.as_ref().unwrap().id(), light);
        assert_eq!(cache.footprint().texture_bytes, (960 * 960 + 160 * 96) * 4);
        assert_eq!(cache.playlist_light(&source, None, false), Some(light));
        assert!(cache.pending.is_empty());
    }

    #[test]
    fn opening_a_playlist_with_the_current_record_requests_no_extra_art() {
        let ctx = Context::default();
        let mut cache = CoverCache::new(&ctx);
        let source = pattern_source("already playing");
        let mut visible = None;
        wait_for(|| {
            cache.poll(&ctx);
            visible = cache.playlist_light(&source, Some(Tint::Mono), true);
            visible.is_some()
        });
        let light = visible.expect("playlist light ready");
        assert_eq!(cache.footprint().textures, [0, 0, 0, 1, 0]);
        assert_eq!(
            cache.playlist_light(&source, Some(Tint::Mono), false),
            Some(light)
        );
        assert!(cache.pending.is_empty());
    }

    #[test]
    fn large_art_keeps_the_grooves_and_uses_unmodified_pixels_for_light() {
        let source = RgbaImage::from_pixel(960, 960, Rgba([120, 40, 200, 255]));
        let mut r = Resizer::new();
        let p = process_image(DynamicImage::ImageRgba8(source), Size::Large, None, &mut r);
        assert_eq!(p.cover.size, [960, 960]);
        let bg = p.ambient.unwrap();
        assert_eq!(bg.size, [160, 96]);
        assert_eq!(bg[(80, 48)].a(), 255);
        // The light peaks at 45% height. At y=48 the original red channel (120) gives 21.
        assert_eq!(bg[(80, 48)].r(), 21);
        assert!(p.cover.pixels.iter().any(|v| v.r() < 105));
        assert!(p.cover.pixels.iter().any(|v| v.r() >= 120));
    }

    #[test]
    fn selected_pictures_and_legacy_ranges_keep_their_priority() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["picked.png", "inside.png", "folder.png"].map(|n| dir.path().join(n));
        let colors = [
            Rgba([255, 0, 0, 255]),
            Rgba([0, 255, 0, 255]),
            Rgba([0, 0, 255, 255]),
        ];
        for (path, color) in paths.iter().zip(colors) {
            RgbaImage::from_pixel(8, 8, color).save(path).unwrap();
        }
        let cover = std::fs::read(&paths[1]).unwrap();
        let song = dir.path().join("track.mp3");
        let mut bytes = b"prefix".to_vec();
        bytes.extend(&cover);
        bytes.extend(b"suffix");
        std::fs::write(&song, &bytes).unwrap();
        let range = Some((6, cover.len() as u64));
        let mut src = CoverSource {
            details: CoverSource::details(&paths[0].to_string_lossy(), range),
            embedded: song.to_string_lossy().as_ref().into(),
            fallback: paths[2].to_string_lossy().as_ref().into(),
            ..Default::default()
        };
        let mut raw = Vec::new();
        assert!(read_embedded_offset(&src, &mut raw));
        assert_eq!(raw, cover);
        let color = |src: &CoverSource| source_image(src, 8).to_rgba8()[(0, 0)];
        assert_eq!(color(&src), colors[0]);
        src.details = CoverSource::details("", range);
        assert_eq!(color(&src), colors[1]);
        src.details = CoverSource::details("", None);
        src.embedded = Default::default();
        assert_eq!(color(&src), colors[2]);
        src.fallback = Default::default();
        assert!(!src.has_image());
        assert!(src.details.is_none());
    }

    #[test]
    fn identical_cover_bytes_share_one_gpu_texture() {
        let dir = tempfile::tempdir().unwrap();
        let img = RgbaImage::from_pixel(16, 16, Rgba([120, 40, 200, 255]));
        let path_a = dir.path().join("a.png");
        let path_b = dir.path().join("b.png");
        img.save(&path_a).unwrap();
        img.save(&path_b).unwrap();

        let src_a = Arc::new(CoverSource {
            details: CoverSource::details(&path_a.to_string_lossy(), None),
            seed: "a".into(),
            ..Default::default()
        });
        let src_b = Arc::new(CoverSource {
            details: CoverSource::details(&path_b.to_string_lossy(), None),
            seed: "b".into(),
            ..Default::default()
        });
        let ctx = Context::default();
        let mut covers = CoverCache::new(&ctx);
        assert!(covers.get(&src_a, Size::Row(40), None).is_none());
        assert!(covers.get(&src_b, Size::Row(40), None).is_none());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let (mut art_a, mut art_b) = (None, None);
        while (art_a.is_none() || art_b.is_none()) && std::time::Instant::now() < deadline {
            covers.poll(&ctx);
            art_a = covers.get(&src_a, Size::Row(40), None);
            art_b = covers.get(&src_b, Size::Row(40), None);
            thread::sleep(std::time::Duration::from_millis(2));
        }
        let a = art_a.expect("cover a loaded");
        let b = art_b.expect("cover b loaded");
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(
            a.cover.id(),
            b.cover.id(),
            "identical bytes must share one TextureHandle"
        );
        assert_eq!(covers.textures.len(), 1);
        assert_eq!(covers.entries.len(), 2);
    }

    fn pattern_source(seed: &str) -> Arc<CoverSource> {
        // no file, no embedded art, no folder picture: the pattern, so no disk is read
        Arc::new(CoverSource {
            seed: seed.into(),
            ..Default::default()
        })
    }

    fn queued_key(name: &str, size: Size) -> Key {
        Key {
            source: pattern_source(name),
            size,
            tint: None,
        }
    }

    fn pixels() -> Pixels {
        Pixels {
            cover: ColorImage::filled([1, 1], egui::Color32::WHITE),
            ambient: None,
        }
    }

    #[test]
    fn equal_pattern_keys_preserve_every_input_to_the_design() {
        let mut designs = FxHashMap::default();
        for i in 0..20000 {
            let seed = format!("日本語 🎵 Album {i}");
            let original = seed
                .encode_utf16()
                .fold(2166136261u32, |a, b| (a ^ b as u32).wrapping_mul(16777619));
            let id = pattern_id(&seed);
            assert_eq!(id % 5, original % 5);
            match original % 5 {
                1 => assert_eq!(id, 1),
                3 => assert_eq!(id % 17, original % 17),
                _ => assert_eq!(id, original),
            }
            if matches!(original % 5, 1 | 3) {
                let group = (
                    original % 5,
                    if original % 5 == 1 { 0 } else { original % 17 },
                );
                assert_eq!(*designs.entry(group).or_insert(id), id);
            }
        }
        assert_eq!(designs.len(), 18);
    }

    #[test]
    fn repeated_grid_reuses_one_upload_but_cannot_replace_a_real_image() {
        let ctx = Context::default();
        let mut cache = CoverCache::new(&ctx);
        let first = queued_key("texture 3", Size::Medium);
        let mut second = queued_key("texture 6", Size::Medium);
        assert_eq!(pattern_id(&first.source.seed), 1);
        assert_eq!(pattern_id(&second.source.seed), 1);
        let content = content_key_pattern(&first.source.seed, first.size, None);
        assert!(finish_decoded(
            &cache.shared,
            0,
            first.clone(),
            content,
            pixels()
        ));
        cache.poll(&ctx);
        let a = cache.get(&first.source, first.size, None).unwrap();
        let b = cache.get(&second.source, second.size, None).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.pending.is_empty());
        second.tint = Some(Tint::Mono);
        assert!(cache.cached(&second).is_none());
        second.tint = None;
        second.size = Size::Small;
        assert!(cache.cached(&second).is_none());
        second.size = Size::Medium;
        Arc::make_mut(&mut second.source).fallback = "folder.jpg".into();
        assert!(cache.cached(&second).is_none());
        Arc::make_mut(&mut second.source).fallback = Arc::default();
        Arc::make_mut(&mut second.source).embedded = "song.mp3".into();
        assert!(cache.cached(&second).is_none());
        Arc::make_mut(&mut second.source).embedded = Arc::default();
        Arc::make_mut(&mut second.source).details = CoverSource::details("custom.png", None);
        assert!(cache.cached(&second).is_none());
    }

    #[test]
    fn earlier_workers_cannot_discard_a_new_request_for_the_same_cover() {
        let ctx = Context::default();
        let mut cache = CoverCache::new(&ctx);
        let first = queued_key("first", Size::Medium);
        let other = queued_key("other", Size::Medium);
        let content = content_key_pattern("same", Size::Medium, None);
        assert!(matches!(
            try_claim(&cache.shared, 0, &first, content),
            Claim::Decode
        ));
        cache.clear();
        assert!(matches!(
            try_claim(&cache.shared, 1, &first, content),
            Claim::Decode
        ));
        assert!(matches!(
            try_claim(&cache.shared, 1, &other, content),
            Claim::AlreadyHandled(false)
        ));
        abort_claim(&cache.shared, 0, content);
        assert!(!finish_decoded(
            &cache.shared,
            0,
            first.clone(),
            content,
            pixels()
        ));
        assert!(finish_decoded(
            &cache.shared,
            1,
            first.clone(),
            content,
            pixels()
        ));
        cache.poll(&ctx);
        let a = cache.get(&first.source, first.size, None).unwrap();
        let b = cache.get(&other.source, other.size, None).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.footprint().textures, [0, 0, 1, 0, 0]);
    }

    #[test]
    fn using_an_alias_keeps_the_shared_texture_until_all_its_sources_age_out() {
        let ctx = Context::default();
        let mut cache = CoverCache::new(&ctx);
        let key = |i| queued_key(&format!("texture {i}"), Size::Large);
        let alias = queued_key("same release", Size::Large);
        let install = |cache: &mut CoverCache, i| {
            let k = key(i);
            // This test needs ten distinct pictures, independent of the
            // number of generated designs these strings might select.
            let content = content_key_bytes(k.source.seed.as_bytes(), k.size, None);
            assert!(finish_decoded(&cache.shared, 0, k, content, pixels()));
            if i == 0 {
                assert!(matches!(
                    try_claim(&cache.shared, 0, &alias, content),
                    Claim::AlreadyHandled(true)
                ));
            }
            cache.poll(&ctx);
        };
        for i in 0..4 {
            install(&mut cache, i);
        }
        let shared = cache.get(&alias.source, alias.size, None).unwrap();
        install(&mut cache, 4);
        assert!(cache.entries.contains_key(&key(0)));
        assert!(cache.entries.contains_key(&alias));
        assert!(!cache.entries.contains_key(&key(1)));
        assert_eq!(cache.footprint().textures, [0, 0, 0, 4, 0]);
        for i in 5..10 {
            install(&mut cache, i);
        }
        assert!(!cache.entries.contains_key(&alias));
        assert!(!cache.entries.contains_key(&key(0)));
        assert_eq!(cache.entries.len(), 4);
        // The frame holding a picture retains its own handle.
        assert_eq!(shared.cover.size(), [1, 1]);
        assert_eq!(cache.counts, cache.footprint().textures);
        cache.clear();
        assert_eq!(cache.counts, [0; 5]);
        assert!(cache.entries.is_empty());
    }

    fn wait_for(mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !done() && std::time::Instant::now() < deadline {
            thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn a_minimised_gap_keeps_every_texture_and_restore_decodes_nothing() {
        let ctx = Context::default();
        let mut covers = CoverCache::new(&ctx);
        let src = pattern_source("restore");
        let mut art = None;
        wait_for(|| {
            covers.poll(&ctx);
            art = covers.get(&src, Size::Medium, None);
            art.is_some()
        });
        let art = art.expect("cover loaded");
        let before = covers.footprint();
        assert_eq!(before.textures, [0, 0, 1, 0, 0]);
        assert_eq!(before.texture_bytes, 420 * 420 * 4);

        // Minimised: neither `poll` nor `get` runs.
        thread::sleep(std::time::Duration::from_millis(50));

        // The first restored frame draws the same texture, with nothing queued to decode again.
        covers.poll(&ctx);
        let again = covers
            .get(&src, Size::Medium, None)
            .expect("drawn on the first restored frame");
        assert_eq!(again.cover.id(), art.cover.id());
        assert!(covers.pending.is_empty());
        assert_eq!(covers.footprint(), before);
    }

    #[test]
    fn covers_decoded_while_minimised_wait_on_the_cpu_and_upload_on_restore() {
        let ctx = Context::default();
        let mut covers = CoverCache::new(&ctx);
        let mut seen = FxHashSet::default();
        let sources: Vec<_> = (0..100)
            .map(|i| pattern_source(&format!("minimised {i}")))
            .filter(|s| seen.insert(pattern_id(&s.seed)))
            .take(6)
            .collect();
        assert_eq!(sources.len(), 6);
        for s in &sources {
            assert!(covers.get(s, Size::Small, None).is_none());
        }

        // Minimised from here: no `poll`. The workers still finish what was asked for before.
        wait_for(|| covers.footprint().waiting == sources.len());
        let held = covers.footprint();
        assert_eq!(held.waiting, sources.len());
        assert_eq!(held.waiting_bytes, sources.len() * 176 * 176 * 4);
        assert_eq!(held.textures, [0; 5]);
        assert_eq!(held.queued, 0);

        // Restore: the budget uploads four small covers on the first frame and the rest on the next, without decoding
        // any again.
        let first = UPLOAD_BUDGET_PER_FRAME as usize;
        covers.poll(&ctx);
        let f = covers.footprint();
        assert_eq!(f.textures, [0, first, 0, 0, 0]);
        assert_eq!(f.waiting, sources.len() - first);
        covers.poll(&ctx);
        let f = covers.footprint();
        assert_eq!(f.textures, [0, sources.len(), 0, 0, 0]);
        assert_eq!(f.waiting, 0);
        assert_eq!(f.texture_bytes, held.waiting_bytes);
        for s in &sources {
            assert!(covers.get(s, Size::Small, None).is_some());
        }
        assert!(covers.pending.is_empty());
        assert_eq!(covers.footprint().queued, 0);
    }
}
