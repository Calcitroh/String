use crate::{model::CoverSource, theme::Tint};
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use fast_image_resize::{PixelType, ResizeOptions, Resizer, images::Image};
use image::{DynamicImage, ImageReader, Rgba, RgbaImage, imageops::FilterType};
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use std::{
    collections::VecDeque,
    fs::File,
    hash::Hasher,
    io::{Cursor, Read, Seek, SeekFrom},
    sync::{Arc, Condvar, Mutex},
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
}
impl Size {
    fn px(self) -> u32 {
        match self {
            Self::Row(px) => u32::from(px),
            Self::Small => 176,
            Self::Medium => 420,
            Self::Large => 960,
        }
    }
    fn limit(self) -> usize {
        match self {
            Self::Row(_) => 512,
            Self::Small => 128,
            Self::Medium => 40,
            Self::Large => 4,
        }
    }
    fn upload_cost(self) -> u32 {
        match self {
            Self::Row(_) | Self::Small => 1,
            Self::Medium | Self::Large => 4,
        }
    }
    /// Index into `Footprint::textures`.
    fn class(self) -> usize {
        match self {
            Self::Row(_) => 0,
            Self::Small => 1,
            Self::Medium => 2,
            Self::Large => 3,
        }
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct Key {
    source: Arc<CoverSource>,
    size: Size,
    tint: Option<Tint>,
}

/// Content-based deduplication key derived from raw encoded bytes (or procedural pattern seed)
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

#[derive(Clone)]
pub struct Art {
    pub cover: TextureHandle,
    pub ambient: Option<TextureHandle>,
}

/// What the cache holds at one moment, for a memory probe around minimising and restoring. It only counts: nothing
/// decides from it. While minimised egui paints nothing, so `poll` doesn't run: covers decoded meanwhile wait here on
/// the CPU (`waiting`) and are uploaded on the first restored frames, and a texture dropped then is only freed on the
/// graphics card at the first painted frame.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Footprint {
    /// Textures per size class: row, small, medium, large.
    pub textures: [usize; 4],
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
    art: Art,
    size: Size,
    refs: usize,
    last: u64,
}

pub struct CoverCache {
    shared: Arc<SharedQueue>,
    pending: FxHashSet<Key>,
    entries: FxHashMap<Key, (Art, ContentKey, u64)>,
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
                let mut resizer = Resizer::new();
                let mut raw_buf = Vec::<u8>::with_capacity(64 * 1024);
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
                                    resizer = Resizer::new();
                                    if raw_buf.capacity() > 256 * 1024 {
                                        raw_buf = Vec::new();
                                    }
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
                    if worker_process(&shared, epoch, key, &mut resizer, &mut raw_buf) {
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

            match item {
                ReadyItem::Decoded {
                    epoch,
                    key,
                    content,
                    pixels,
                } => {
                    if epoch != current_gen {
                        continue;
                    }
                    self.pending.remove(&key);
                    let art = if let Some(existing) = self.textures.get_mut(&content) {
                        existing.refs += 1;
                        existing.last = self.clock;
                        existing.art.clone()
                    } else {
                        let cost = key.size.upload_cost();
                        uploads_done += 1;
                        budget = budget.saturating_sub(cost);
                        let upload = |p| ctx.load_texture("cover", p, TextureOptions::LINEAR);
                        let art = Art {
                            cover: upload(pixels.cover),
                            ambient: pixels.ambient.map(upload),
                        };
                        self.textures.insert(
                            content,
                            TextureEntry {
                                art: art.clone(),
                                size: key.size,
                                refs: 1,
                                last: self.clock,
                            },
                        );
                        art
                    };
                    self.insert_entry(key.clone(), art, content, &mut evicted_contents);
                    self.evict_class(key.size, &mut evicted_contents);
                }
                ReadyItem::Alias {
                    epoch,
                    key,
                    content,
                } => {
                    if epoch != current_gen {
                        continue;
                    }
                    self.pending.remove(&key);
                    if let Some(existing) = self.textures.get_mut(&content) {
                        existing.refs += 1;
                        existing.last = self.clock;
                        let art = existing.art.clone();
                        self.insert_entry(key, art, content, &mut evicted_contents);
                    } else {
                        // Evicted between worker dedup check and poll: re-enqueue once.
                        requeue.push(key);
                    }
                }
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

    fn insert_entry(
        &mut self,
        key: Key,
        art: Art,
        content: ContentKey,
        evicted: &mut Vec<ContentKey>,
    ) {
        if let Some((_, old_cid, _)) = self.entries.insert(key, (art, content, self.clock)) {
            if let Some(old) = self.textures.get_mut(&old_cid) {
                old.refs = old.refs.saturating_sub(1);
                if old.refs == 0 {
                    self.textures.remove(&old_cid);
                    evicted.push(old_cid);
                }
            }
        }
    }

    fn evict_class(&mut self, size: Size, evicted: &mut Vec<ContentKey>) {
        let recent = self.clock.saturating_sub(1);
        let class = std::mem::discriminant(&size);
        let same_class = |sz: Size| std::mem::discriminant(&sz) == class;
        while self
            .textures
            .values()
            .filter(|t| same_class(t.size))
            .count()
            > size.limit()
        {
            let Some(old_cid) = self
                .textures
                .iter()
                .filter(|(_, t)| same_class(t.size) && t.last < recent)
                .min_by_key(|(_, t)| t.last)
                .map(|(&cid, _)| cid)
            else {
                break;
            };
            self.textures.remove(&old_cid);
            self.entries.retain(|_, (_, cid, _)| *cid != old_cid);
            evicted.push(old_cid);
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
    ) -> Option<Art> {
        self.get(source, self.row_size(points), tint)
    }

    pub fn get(
        &mut self,
        source: &Arc<CoverSource>,
        size: Size,
        tint: Option<Tint>,
    ) -> Option<Art> {
        let key = Key {
            source: source.clone(),
            size,
            tint,
        };
        if let Some((art, cid, last)) = self.entries.get_mut(&key) {
            *last = self.clock;
            if let Some(tex) = self.textures.get_mut(cid) {
                tex.last = self.clock;
            }
            return Some(art.clone());
        }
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
        None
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
    }

    /// A count for memory probes (see `Footprint`). One short lock; safe to call from `logic` while minimised.
    #[allow(dead_code)]
    pub fn footprint(&self) -> Footprint {
        let mut f = Footprint::default();
        for t in self.textures.values() {
            f.textures[t.size.class()] += 1;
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
    let (hash, crc32) = hash_bytes(seed.as_bytes());
    ContentKey {
        hash,
        crc32,
        len: seed.len().min(u32::MAX as usize) as u32,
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
        if matches!(s.dedup.get(&content), Some(DedupStatus::InFlight(_))) {
            s.dedup.remove(&content);
        }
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

fn abort_claim(shared: &SharedQueue, content: ContentKey) {
    let mut s = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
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
    let Some((off, n)) = s.offset else {
        return false;
    };
    if n == 0 || n > 32 * 1024 * 1024 {
        return false;
    }
    buf.clear();
    let Ok(mut f) = File::open(&s.embedded) else {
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
fn limited(mut reader: ImageReader<impl std::io::BufRead + Seek>) -> Option<DynamicImage> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE);
    reader.limits(limits);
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

/// Attempts a raw-byte candidate with pre-decode content deduplication.
/// Returns `Some(needs_repaint)` if this job is now resolved (dedup hit, in-flight waiter, stale, or decoded),
/// or `None` if this candidate failed to decode and the next fallback should be tried.
fn try_bytes_candidate(
    shared: &SharedQueue,
    epoch: u64,
    key: &Key,
    bytes: &[u8],
    resizer: &mut Resizer,
) -> Option<bool> {
    let content = content_key_bytes(bytes, key.size, key.tint);
    match try_claim(shared, epoch, key, content) {
        Claim::Stale => return Some(false),
        Claim::AlreadyHandled(repaint) => return Some(repaint),
        Claim::Decode => {}
    }
    let Some(img) = decode_raw_bytes(bytes) else {
        abort_claim(shared, content);
        return None;
    };
    let pixels = process_image(img, key.size, key.tint, resizer);
    Some(finish_decoded(shared, epoch, key.clone(), content, pixels))
}

fn worker_process(
    shared: &SharedQueue,
    epoch: u64,
    key: Key,
    resizer: &mut Resizer,
    buf: &mut Vec<u8>,
) -> bool {
    let px = key.size.px();
    let s = &key.source;

    // 1. Explicit art file
    if read_file_bytes(&s.file, buf)
        && let Some(repaint) = try_bytes_candidate(shared, epoch, &key, buf, resizer)
    {
        return repaint;
    }

    // 2. Embedded artwork: fast byte-offset range first, then tag reader, then WinRT thumbnail
    if !s.embedded.is_empty() {
        if read_embedded_offset(s, buf)
            && let Some(repaint) = try_bytes_candidate(shared, epoch, &key, buf, resizer)
        {
            return repaint;
        }
        if let Ok(Some(bytes)) = string_core::tags::picture(std::path::Path::new(&s.embedded))
            && let Some(repaint) = try_bytes_candidate(shared, epoch, &key, &bytes, resizer)
        {
            return repaint;
        }
        if let Some(bytes) = win_thumbnail(&s.embedded, px)
            && let Some(repaint) = try_bytes_candidate(shared, epoch, &key, &bytes, resizer)
        {
            return repaint;
        }
    }

    // 3. Folder fallback image (cover.jpg, folder.jpg, etc.)
    if read_file_bytes(&s.fallback, buf)
        && let Some(repaint) = try_bytes_candidate(shared, epoch, &key, buf, resizer)
    {
        return repaint;
    }

    // 4. Procedural pattern fallback (also deduplicated by seed + size + tint)
    let content = content_key_pattern(&s.seed, key.size, key.tint);
    match try_claim(shared, epoch, &key, content) {
        Claim::Stale => false,
        Claim::AlreadyHandled(repaint) => repaint,
        Claim::Decode => {
            let img = pattern(&s.seed);
            let pixels = process_image(img, key.size, key.tint, resizer);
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
    if let Some((off, n)) = s.offset
        && n <= 32 * 1024 * 1024
    {
        let mut f = File::open(&s.embedded).ok()?;
        f.seek(SeekFrom::Start(off)).ok()?;
        let mut bytes = Vec::new();
        f.take(n).read_to_end(&mut bytes).ok()?;
        if let Some(im) = image_bytes(bytes) {
            return Some(im);
        }
    }
    string_core::tags::picture(std::path::Path::new(&s.embedded))
        .ok()
        .flatten()
        .and_then(image_bytes)
        .or_else(|| win_thumbnail(&s.embedded, px).and_then(image_bytes))
}

fn pattern(seed: &str) -> DynamicImage {
    let h = seed
        .encode_utf16()
        .fold(2166136261u32, |a, b| (a ^ b as u32).wrapping_mul(16777619));
    let offset = (h >> 8) as f32 / u32::MAX as f32 * 256.;
    let f = (h % 17) as f32;
    DynamicImage::ImageRgba8(RgbaImage::from_fn(176, 176, |x, y| {
        let x = x as f32;
        let y = y as f32;
        let d = (x - 70. - offset * 30.).hypot(y - 80. + f);
        let line = match h % 5 {
            0 => (d / 7.).fract() < 0.13,
            1 => (x / 11.).fract() < 0.07 || (y / 11.).fract() < 0.07,
            2 => (x % 12. - 6.).hypot(y % 12. - 6.) < (4. - d / 48.).max(0.8),
            3 => ((x + y * 0.5 + f) / 9.).fract() < 0.26,
            _ => {
                (d / 10.).fract() < 0.12
                    && ((y - 80.).atan2(x - 80.) * 3. + (d / 10.).floor()).sin() > -0.3
            }
        };
        let v = if line { 61 } else { 12 };
        Rgba([v, v, v + 1, 255])
    }))
}

fn color(im: &RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], im.as_raw())
}

pub(crate) fn source_image(s: &CoverSource, px: u32) -> DynamicImage {
    file_image(&s.file)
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
    let px = size.px();
    let input = source.into_rgba8();
    let src = Image::from_vec_u8(
        input.width(),
        input.height(),
        input.into_raw(),
        PixelType::U8x4,
    )
    .expect("RGBA source buffer");
    let mut dst = Image::new(px, px, PixelType::U8x4);
    resizer
        .resize(
            &src,
            &mut dst,
            &ResizeOptions::new().fit_into_destination(None),
        )
        .expect("matching RGBA formats");
    let mut im = RgbaImage::from_raw(px, px, dst.into_vec()).expect("RGBA thumbnail buffer");
    if let Some(tint) = tint {
        let [r, g, b] = tint.rgb();
        for p in im.pixels_mut() {
            let v = (0.213 * p[0] as f32 + 0.715 * p[1] as f32 + 0.072 * p[2] as f32) / 242.;
            p.0 = [
                (v * r as f32) as u8,
                (v * g as f32) as u8,
                (v * b as f32) as u8,
                p[3],
            ];
        }
    }
    // Large is consumed only as a grooved record and its blurred light.
    // Derive the light first, then reuse the same pixel buffer for the disc.
    let mut ambient = None;
    if size == Size::Large {
        let mut bg = image::imageops::blur(
            &image::imageops::resize(&im, 160, 96, FilterType::Triangle),
            13.,
        );
        for (x, y, p) in bg.enumerate_pixels_mut() {
            let d = ((x as f32 / 159. - 0.5) / 0.7).hypot((y as f32 / 95. - 0.45) / 0.63);
            for c in &mut p.0[..3] {
                *c = (5. + *c as f32 * 0.144 * (1. - 0.78 * d.min(1.))) as u8;
            }
        }
        ambient = Some(color(&bg));
        for (x, y, p) in im.enumerate_pixels_mut() {
            let dx = (x as f32 + 0.5) * 2. / px as f32 - 1.;
            let dy = (y as f32 + 0.5) * 2. / px as f32 - 1.;
            let r = dx.hypot(dy);
            let groove = ((r * 49.).fract() - 0.78).abs();
            let edge = ((r - 0.65) / 0.35).clamp(0., 1.);
            let gain = (1. - 0.13 * (1. - (groove / 0.17).min(1.))) * (1. - 0.22 * edge * edge);
            let sheen = (2. * dy.atan2(dx) - 0.4).cos().max(0.).powi(4) * 7.;
            for c in &mut p.0[..3] {
                *c = (*c as f32 * gain + sheen) as u8;
            }
        }
    }
    Pixels {
        cover: color(&im),
        ambient,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn identical_cover_bytes_share_one_gpu_texture() {
        let dir = tempfile::tempdir().unwrap();
        let img = RgbaImage::from_pixel(16, 16, Rgba([120, 40, 200, 255]));
        let path_a = dir.path().join("a.png");
        let path_b = dir.path().join("b.png");
        img.save(&path_a).unwrap();
        img.save(&path_b).unwrap();

        let src_a = Arc::new(CoverSource {
            file: path_a.to_string_lossy().into_owned(),
            seed: "a".into(),
            ..Default::default()
        });
        let src_b = Arc::new(CoverSource {
            file: path_b.to_string_lossy().into_owned(),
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
        assert_eq!(before.textures, [0, 0, 1, 0]);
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
        let sources: Vec<_> = (0..6)
            .map(|i| pattern_source(&format!("minimised {i}")))
            .collect();
        for s in &sources {
            assert!(covers.get(s, Size::Small, None).is_none());
        }

        // Minimised from here: no `poll`. The workers still finish what was asked for before.
        wait_for(|| covers.footprint().waiting == sources.len());
        let held = covers.footprint();
        assert_eq!(held.waiting, sources.len());
        assert_eq!(held.waiting_bytes, sources.len() * 176 * 176 * 4);
        assert_eq!(held.textures, [0; 4]);
        assert_eq!(held.queued, 0);

        // Restore: the budget uploads four small covers on the first frame and the rest on the next, without decoding
        // any again.
        let first = UPLOAD_BUDGET_PER_FRAME as usize;
        covers.poll(&ctx);
        let f = covers.footprint();
        assert_eq!(f.textures, [0, first, 0, 0]);
        assert_eq!(f.waiting, sources.len() - first);
        covers.poll(&ctx);
        let f = covers.footprint();
        assert_eq!(f.textures, [0, sources.len(), 0, 0]);
        assert_eq!(f.waiting, 0);
        assert_eq!(f.texture_bytes, held.waiting_bytes);
        for s in &sources {
            assert!(covers.get(s, Size::Small, None).is_some());
        }
        assert!(covers.pending.is_empty());
        assert_eq!(covers.footprint().queued, 0);
    }
}
