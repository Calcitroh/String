//! Song-bound 44.1 kHz stereo stems. No disk access, allocations, frees, waits or new locks in
//! render. A split streams from its verified cache file: a reader thread of its own keeps a
//! small window of blocks around the playhead (plus a seek's target, a loop's start and the
//! song's start) and the sound thread copies frames out of it. A frame that isn't there yet
//! fades the stems to silence instead of waiting, and the reader is woken to catch up.
use std::{
    io,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{
            AtomicBool, AtomicU64, AtomicUsize,
            Ordering::{Acquire, Relaxed, Release},
            fence,
        },
    },
    thread::Thread,
    time::Duration,
};
pub const RATE: u32 = 44100;
pub const NAMES: [&str; 6] = ["Drums", "Bass", "Other", "Vocals", "Guitar", "Piano"];
/// One moment of all six stereo stems.
pub type Frame = [i16; 12];
pub type Audio = Vec<Frame>;
/// Frames per streamed block: 0.37 s, 384 KiB.
pub const BLOCK: usize = 1 << 14;
/// Blocks a streamed split holds in memory at most (4.5 MiB).
const SLOTS: usize = 12;
/// Blocks read ahead of the playhead (about 2 s).
const AHEAD: usize = 5;
/// Stem frames the sound thread copies out per stretch of output.
const LOCAL: usize = 512;
const NONE: usize = usize::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    pub levels: [f32; 12],
    pub eq: [f32; 3],
    pub width: f32,
    pub space: f32,
    pub original: bool,
}
impl Default for Mix {
    fn default() -> Self {
        Self {
            levels: [1.; 12],
            eq: [1.; 3],
            width: 1.,
            space: 0.,
            original: false,
        }
    }
}

/// Where a streamed split's frames come from. Called by its reader thread and by exports,
/// never by the sound thread.
pub trait Store: Send + Sync {
    /// Fills `out` with block `index` (`BLOCK` frames, fewer for the last one), exactly as
    /// verified. An error means the block can't be trusted.
    fn read_block(&self, index: usize, out: &mut [Frame]) -> io::Result<()>;
}

/// A split's frames: in memory, or streamed from its verified cache file. Never let go of
/// on the sound thread (the player drops its processor on its own thread).
pub struct Stems {
    len: usize,
    body: Body,
}
enum Body {
    Memory(Box<[Frame]>),
    Streamed {
        shared: Arc<Shared>,
        /// Given back to the reader thread on drop, so the file closes there.
        store: Option<Arc<dyn Store>>,
        reader: Thread,
    },
}
impl From<Audio> for Stems {
    fn from(frames: Audio) -> Self {
        Self {
            len: frames.len(),
            body: Body::Memory(frames.into_boxed_slice()),
        }
    }
}
impl Stems {
    /// Streams `len` frames from `store` through a reader thread of its own. The reader
    /// waits until playback, a prefetch or a pin asks for something.
    pub fn stream(len: usize, store: Arc<dyn Store>) -> io::Result<Self> {
        let shared = Arc::new(Shared::new(len));
        let (theirs, source) = (shared.clone(), store.clone());
        let reader = std::thread::Builder::new()
            .name("string-stems".into())
            .spawn(move || serve(&theirs, source))?
            .thread()
            .clone();
        Ok(Self {
            len,
            body: Body::Streamed {
                shared,
                store: Some(store),
                reader,
            },
        })
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// Reads block `index` into the start of `out` (room for `BLOCK` frames) and returns how
    /// many frames it has. Waits for the disk: for exports and checks, never the sound thread.
    pub fn read_block(&self, index: usize, out: &mut [Frame]) -> io::Result<usize> {
        let first = index
            .checked_mul(BLOCK)
            .filter(|&f| f < self.len)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "block past the end"))?;
        let n = (self.len - first).min(BLOCK);
        let out = out
            .get_mut(..n)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "block buffer too small"))?;
        match &self.body {
            Body::Memory(frames) => out.copy_from_slice(&frames[first..first + n]),
            Body::Streamed { store, .. } => store
                .as_ref()
                .ok_or_else(|| io::Error::other("split released"))?
                .read_block(index, out)?,
        }
        Ok(n)
    }
    /// Starts reading around `frame` before playback gets there: a seek's target, or where
    /// the song plays when the split is bound. Any thread but the sound thread.
    pub fn prefetch(&self, frame: usize) {
        if let Body::Streamed { shared, reader, .. } = &self.body {
            let block = frame.min(self.len.saturating_sub(1)) / BLOCK;
            let woke = !shared.active.swap(true, Relaxed);
            if shared.hint.swap(block, Relaxed) != block || woke {
                reader.unpark();
            }
        }
    }
    /// Keeps the A-B loop's start frame in memory, so every jump back plays at once.
    pub fn pin_loop(&self, start: Option<usize>) {
        if let Body::Streamed { shared, reader, .. } = &self.body {
            let block = start.map_or(NONE, |f| f.min(self.len.saturating_sub(1)) / BLOCK);
            if shared.pin.swap(block, Relaxed) != block {
                reader.unpark();
            }
        }
    }
    /// A block couldn't be read or failed its check after loading. Playback has gone back to
    /// the original; the screen should let go of the split.
    pub fn failed(&self) -> bool {
        matches!(&self.body, Body::Streamed { shared, .. } if shared.failed.load(Relaxed))
    }
    /// Prime a new binding without switching away from the original before
    /// playback can consume both sides of the next block boundary.
    pub fn prepare(&self, frame: usize) -> bool {
        if self.is_empty() {
            return false;
        }
        let first = frame.min(self.len - 1);
        self.prefetch(first);
        self.buffered_frame(first).is_some()
            && self
                .buffered_frame(first.saturating_add(BLOCK).min(self.len - 1))
                .is_some()
    }

    /// Read from the playback window only. The visualizer must never wait for
    /// the reader or request disk reads of its own while painting.
    pub fn buffered_frame(&self, index: usize) -> Option<Frame> {
        let mut frame = [0; 12];
        (self.fetch(index, std::slice::from_mut(&mut frame)) == 1).then_some(frame)
    }
    /// Sound thread: copies frames `first..` into `out` until one isn't in memory; returns
    /// how many it copied.
    fn fetch(&self, first: usize, out: &mut [Frame]) -> usize {
        match &self.body {
            Body::Memory(frames) => {
                let n = out.len().min(frames.len().saturating_sub(first));
                if n > 0 {
                    out[..n].copy_from_slice(&frames[first..first + n]);
                }
                n
            }
            Body::Streamed { shared, .. } => shared.fetch(first, out),
        }
    }
    /// Sound thread: playback reads `frame` now. One atomic exchange; the reader is woken
    /// (no lock, no allocation) only when playback enters another block.
    fn follow(&self, frame: usize) {
        if let Body::Streamed { shared, reader, .. } = &self.body
            && shared.at.swap(frame, Relaxed) / BLOCK != frame / BLOCK
        {
            shared.active.store(true, Relaxed);
            reader.unpark();
        }
    }
    /// Sound thread: a frame wasn't there in time. Wakes the reader once per pass.
    fn missed(&self) {
        if let Body::Streamed { shared, reader, .. } = &self.body
            && !shared.missed.swap(true, Relaxed)
        {
            shared.active.store(true, Relaxed);
            reader.unpark();
        }
    }
}
impl Drop for Stems {
    fn drop(&mut self) {
        if let Body::Streamed {
            shared,
            store,
            reader,
        } = &mut self.body
        {
            // The reader thread lets go of the file (and an uncached split's folder) last.
            if let Ok(mut retired) = shared.retired.lock() {
                *retired = store.take();
            }
            shared.stop.store(true, Release);
            reader.unpark();
        }
    }
}

/// The window the reader fills and the sound thread reads.
struct Shared {
    len: usize,
    slots: [Slot; SLOTS],
    /// The frame playback reads now (NONE before it starts).
    at: AtomicUsize,
    /// Blocks to hold besides the playhead's: a seek's target and a loop's start (NONE: none).
    hint: AtomicUsize,
    pin: AtomicUsize,
    active: AtomicBool,
    missed: AtomicBool,
    failed: AtomicBool,
    stop: AtomicBool,
    retired: Mutex<Option<Arc<dyn Store>>>,
}
struct Slot {
    /// Even: `tag` and `data` hold that block. Odd: being rewritten.
    seq: AtomicU64,
    tag: AtomicUsize,
    /// Four samples per word, allocated when the slot is first used.
    data: OnceLock<Box<[AtomicU64]>>,
}
impl Shared {
    fn new(len: usize) -> Self {
        Self {
            len,
            slots: std::array::from_fn(|_| Slot {
                seq: AtomicU64::new(0),
                tag: AtomicUsize::new(NONE),
                data: OnceLock::new(),
            }),
            at: AtomicUsize::new(NONE),
            hint: AtomicUsize::new(NONE),
            pin: AtomicUsize::new(NONE),
            active: AtomicBool::new(false),
            missed: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            retired: Mutex::new(None),
        }
    }
    /// Sound thread. A sequence lock over atomics: a block being replaced is never used.
    fn fetch(&self, first: usize, out: &mut [Frame]) -> usize {
        let mut done = 0;
        while done < out.len() {
            let i = first + done;
            if i >= self.len {
                break;
            }
            let (block, offset) = (i / BLOCK, i % BLOCK);
            let n = (BLOCK - offset).min(out.len() - done).min(self.len - i);
            let Some(slot) = self.slots.iter().find(|s| s.tag.load(Relaxed) == block) else {
                break;
            };
            let Some(data) = slot.data.get() else { break };
            let seq = slot.seq.load(Acquire);
            if seq % 2 == 1 || slot.tag.load(Relaxed) != block {
                break;
            }
            for (frame, words) in out[done..done + n]
                .iter_mut()
                .zip(data[offset * 3..].chunks_exact(3))
            {
                *frame = unpack([
                    words[0].load(Relaxed),
                    words[1].load(Relaxed),
                    words[2].load(Relaxed),
                ]);
            }
            fence(Acquire);
            if slot.seq.load(Relaxed) != seq {
                break;
            }
            done += n;
        }
        done
    }
    /// Reader thread (the only writer): puts `frames` in `slot` as block `block`.
    fn fill(&self, slot: usize, block: usize, frames: &[Frame]) {
        let slot = &self.slots[slot];
        let data = slot
            .data
            .get_or_init(|| (0..BLOCK * 3).map(|_| AtomicU64::new(0)).collect());
        let seq = slot.seq.load(Relaxed);
        slot.seq.store(seq.wrapping_add(1), Relaxed);
        fence(Release);
        slot.tag.store(block, Relaxed);
        for (words, frame) in data.chunks_exact(3).zip(frames) {
            for (word, value) in words.iter().zip(pack(frame)) {
                word.store(value, Relaxed);
            }
        }
        slot.seq.store(seq.wrapping_add(2), Release);
    }
    fn holds(&self, block: usize) -> bool {
        self.slots.iter().any(|s| s.tag.load(Relaxed) == block)
    }
    /// The blocks to hold, most urgent first. Never more than there are slots, so a missing
    /// one always has a slot to go in that holds nothing wanted.
    fn wanted(&self, blocks: usize) -> [Option<usize>; SLOTS] {
        let mut want = [None; SLOTS];
        let mut n = 0;
        let mut add = |b: usize| {
            if b < blocks && n < SLOTS && !want[..n].contains(&Some(b)) {
                want[n] = Some(b);
                n += 1;
            }
        };
        let at = self.at.load(Relaxed);
        let hint = self.hint.load(Relaxed);
        let pin = self.pin.load(Relaxed);
        let cur = if at == NONE { hint } else { at / BLOCK };
        add(cur);
        add(cur.saturating_add(1));
        add(hint);
        add(hint.saturating_add(1));
        // An end seek can land 250 ms before EOF in the previous block.
        if hint > 0 && hint == blocks.saturating_sub(1) {
            add(hint - 1);
        }
        add(pin);
        add(pin.saturating_add(1));
        for k in 2..=AHEAD {
            add(cur.saturating_add(k));
        }
        // The song's start (Repeat one, a restart) and the block just played.
        add(0);
        if let Some(b) = cur.checked_sub(1) {
            add(b);
        }
        want
    }
    fn victim(&self, want: &[Option<usize>]) -> Option<usize> {
        let tags = || self.slots.iter().map(|s| s.tag.load(Relaxed));
        tags()
            .position(|t| t == NONE)
            .or_else(|| tags().position(|t| !want.contains(&Some(t))))
    }
}
fn pack(f: &Frame) -> [u64; 3] {
    std::array::from_fn(|w| {
        (0..4).fold(0, |word, k| word | (f[w * 4 + k] as u16 as u64) << (16 * k))
    })
}
fn unpack(words: [u64; 3]) -> Frame {
    std::array::from_fn(|c| (words[c / 4] >> (16 * (c % 4))) as u16 as i16)
}
/// The reader thread: keeps the wanted blocks in memory until its split is let go, then lets
/// go of the store here, so closing the file (and removing an uncached split) never lands
/// on the sound, engine or screen thread.
fn serve(shared: &Shared, store: Arc<dyn Store>) {
    let blocks = shared.len.div_ceil(BLOCK);
    let mut bad = vec![false; blocks];
    let mut buf: Vec<Frame> = Vec::new();
    while !shared.stop.load(Acquire) {
        if !shared.active.load(Relaxed) {
            std::thread::park();
            continue;
        }
        shared.missed.store(false, Relaxed);
        let want = shared.wanted(blocks);
        let next = want
            .iter()
            .flatten()
            .copied()
            .find(|&b| !bad[b] && !shared.holds(b));
        let (Some(block), Some(slot)) = (next, shared.victim(&want)) else {
            // Everything wanted is in. Playback wakes this thread when it enters another block
            // or misses a frame; seeks, pins and the split's release wake it too.
            std::thread::park_timeout(Duration::from_secs(2));
            continue;
        };
        if buf.is_empty() {
            buf = vec![[0; 12]; BLOCK];
        }
        let n = (shared.len - block * BLOCK).min(BLOCK);
        // A busy or briefly unreachable drive gets two more tries before the split fails.
        let mut tries = 0;
        loop {
            match store.read_block(block, &mut buf[..n]) {
                Ok(()) => {
                    shared.fill(slot, block, &buf[..n]);
                    break;
                }
                Err(_) if tries < 2 && !shared.stop.load(Acquire) => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => {
                    bad[block] = true;
                    shared.failed.store(true, Relaxed);
                    break;
                }
            }
        }
    }
    drop(store);
    let retired = shared.retired.lock().ok().and_then(|mut r| r.take());
    drop(retired);
}

pub struct Binding {
    pub key: u64,
    pub frames: Arc<Stems>,
    pub mix: Mix,
}

impl Mix {
    fn approach(&mut self, target: &Mix, speed: f32) {
        let slew = |v: &mut f32, t: f32| *v += (t - *v) * speed;
        for c in 0..12 {
            slew(&mut self.levels[c], target.levels[c]);
        }
        for c in 0..3 {
            slew(&mut self.eq[c], target.eq[c]);
        }
        slew(&mut self.width, target.width);
        slew(&mut self.space, target.space);
    }

    // Smoothing settles a few bits short of the requested value. Only reuse
    // the actual gains if another step changes no bits, including signed zero.
    fn steady_gains(self, target: &Mix, speed: f32) -> Option<[f32; 12]> {
        let mut next = self;
        next.approach(target, speed);
        (self.levels.map(f32::to_bits) == next.levels.map(f32::to_bits)
            && self.eq.map(f32::to_bits) == next.eq.map(f32::to_bits)
            && self.width.to_bits() == next.width.to_bits()
            && self.space.to_bits() == next.space.to_bits())
        .then(|| self.levels.map(|v| v / 32768.))
    }
}

// The device rate is constant throughout one output buffer. Keep the exact
// cutoff and integer delay calculations off the individual sample path.
struct Filters {
    speed: f32,
    steady: Option<[f32; 12]>,
    low: f32,
    high: f32,
    taps: [[usize; 3]; 2],
}
impl Filters {
    #[inline]
    fn new(rate: u32) -> Self {
        let back = |ms: usize| (ms * rate as usize / 1000).clamp(1, 32767);
        Self {
            speed: (620. / rate as f32).min(1.),
            steady: None,
            low: (950. / rate as f32).min(1.),
            high: (16900. / rate as f32).min(1.),
            taps: [[37, 71, 109].map(back), [43, 79, 113].map(back)],
        }
    }
}

pub struct Processor {
    pub(crate) binding: Binding,
    current: Mix,
    wet: f32,
    low: [f32; 2],
    high: [f32; 2],
    delay: Vec<[f32; 2]>,
    at: usize,
    expected: i64,
    filled: usize,
    /// Stem frames copied out for the stretch being rendered.
    local: Box<[Frame]>,
    /// The stems' level after a stall: 0 silent, 1 heard. Fades back in when frames arrive.
    level: f32,
    /// The stems' last output, decaying to silence while frames are late.
    hold: [f32; 2],
}
impl Processor {
    pub fn new(binding: Binding) -> Self {
        let current = binding.mix;
        Self {
            binding,
            current,
            wet: 0.,
            low: [0.; 2],
            high: [0.; 2],
            delay: vec![[0.; 2]; 32768],
            at: 0,
            expected: -1,
            filled: 0,
            local: vec![[0; 12]; LOCAL].into_boxed_slice(),
            level: 1.,
            hold: [0.; 2],
        }
    }
    /// Export uses the same stereo balance, tone and room as playback.
    pub fn export_frame(&mut self, frame: &Frame) -> [f32; 2] {
        self.process(frame, 0., frame, &Filters::new(RATE))
    }
    #[inline]
    fn process(&mut self, a: &Frame, fract: f32, b: &Frame, filters: &Filters) -> [f32; 2] {
        let mut pair = [0.; 2];
        let m = &self.current;
        let gains = filters
            .steady
            .unwrap_or_else(|| m.levels.map(|v| v / 32768.));
        if fract == 0. {
            // Native-rate output and export start exactly on a stem frame.
            for c in 0..12 {
                pair[c % 2] += a[c] as f32 * gains[c];
            }
        } else {
            for c in 0..12 {
                let v = a[c] as f32 + (b[c] as f32 - a[c] as f32) * fract;
                pair[c % 2] += v * gains[c];
            }
        }
        let mid = (pair[0] + pair[1]) * 0.5;
        let side = (pair[0] - mid) * m.width;
        pair = [mid + side, mid - side];
        let [bass, body, air] = m.eq;
        let mut delayed = [0.; 2];
        for c in 0..2 {
            let x = pair[c];
            self.low[c] += filters.low * (x - self.low[c]);
            self.high[c] += filters.high * (x - self.high[c]);
            let y = x * body + self.low[c] * (bass - body) + (x - self.high[c]) * (air - body);
            let read = |back: usize, ch| {
                if back > self.filled {
                    0.
                } else {
                    self.delay[(self.at + 32768 - back) & 32767][ch]
                }
            };
            let [early, middle, late] = filters.taps[c];
            let tap = read(early, 1 - c) * 0.43 + read(middle, c) * 0.34 + read(late, 1 - c) * 0.23;
            delayed[c] = y + tap * 0.61;
            let sample = y + tap * m.space;
            // Soft knee keeps boosted mixes below full scale without hard clipping.
            pair[c] = if sample.abs() <= 0.9 {
                sample
            } else {
                sample.signum() * (1. - 0.1 / (1. + 10. * (sample.abs() - 0.9)))
            };
        }
        self.delay[self.at] = delayed;
        self.at = (self.at + 1) & 32767;
        self.filled = (self.filled + 1).min(32767);
        pair
    }
    pub(crate) fn render(&mut self, first: i64, rate: u32, original: &[f32], out: &mut [f32]) {
        if self.expected != first {
            self.filled = 0;
            self.low = [0.; 2];
            self.high = [0.; 2];
            self.hold = [0.; 2];
        }
        self.expected = first + (out.len() / 2) as i64;
        let mut target = self.binding.mix;
        // A block that can't be read or trusted any more: the original plays, as it will
        // once the screen lets go of the split.
        target.original |= self.binding.frames.failed();
        // The original recording is already decoded. Do not run the full DSP
        // indefinitely when the mix is neutral or Original has faded in.
        if target.original && self.wet < 0.00001 {
            self.wet = 0.;
            self.filled = 0;
            self.low = [0.; 2];
            self.high = [0.; 2];
            self.hold = [0.; 2];
            self.current = target;
            out.copy_from_slice(original);
            return;
        }
        let head = first as f64 * RATE as f64 / rate as f64;
        if head >= 0. && head < self.binding.frames.len() as f64 {
            self.binding.frames.follow(head as usize);
        }
        let mut filters = Filters::new(rate);
        filters.steady = self.current.steady_gains(&target, filters.speed);
        // Samples per stretch: its stem frames, and the one after for interpolation, fit `local`.
        let span = ((LOCAL - 4) as u64 * rate as u64 / RATE as u64).max(1) as usize * 2;
        for (k, (dry, part)) in original.chunks(span).zip(out.chunks_mut(span)).enumerate() {
            self.stretch(
                first + (k * span / 2) as i64,
                rate,
                target,
                &filters,
                dry,
                part,
            );
        }
    }
    fn stretch(
        &mut self,
        first: i64,
        rate: u32,
        target: Mix,
        filters: &Filters,
        original: &[f32],
        out: &mut [f32],
    ) {
        let len = self.binding.frames.len();
        let song = |n: i64| n as f64 * RATE as f64 / rate as f64;
        let last = song(first + (original.len() / 2) as i64 - 1);
        // Copy out the stem frames this stretch reads: from the first output frame's to the
        // one after the last output frame's.
        let lo = song(first).max(0.) as usize;
        let hi = if last < 0. {
            0
        } else {
            (last as usize).saturating_add(2).min(len)
        };
        let want = hi.saturating_sub(lo).min(self.local.len());
        let got = if want > 0 {
            self.binding.frames.fetch(lo, &mut self.local[..want])
        } else {
            0
        };
        let decay = 1. - (300. / rate as f32).min(1.);
        let rise = (200. / rate as f32).min(1.);
        let mut late = false;
        for (n, (dry, frame)) in original
            .chunks_exact(2)
            .zip(out.chunks_exact_mut(2))
            .enumerate()
        {
            let pos = (first + n as i64) as f64 * RATE as f64 / rate as f64;
            if pos < 0. || pos >= len as f64 {
                // Different device and model sample rates can produce one
                // extra frame. A muted or soloed source must stay isolated.
                if target.original {
                    frame.copy_from_slice(dry)
                } else {
                    frame.fill(0.)
                }
                continue;
            }
            let i = pos as usize;
            let next = (i + 1).min(len - 1);
            if filters.steady.is_none() {
                self.current.approach(&target, filters.speed);
            }
            let wet = if target.original { 0. } else { 1. };
            self.wet += (wet - self.wet) * filters.speed;
            let mixed = if next - lo < got {
                let (a, b) = (self.local[i - lo], self.local[next - lo]);
                let mut mixed = self.process(&a, (pos - i as f64) as f32, &b, filters);
                if self.level < 1. {
                    // Frames are back after a stall: the stems fade in.
                    self.level = (self.level + rise).min(1.);
                    let level = self.level;
                    mixed = mixed.map(|v| v * level);
                }
                self.hold = mixed;
                mixed
            } else {
                // Not read yet. Never wait, and never let the unseparated original through.
                late = true;
                self.level = 0.;
                self.hold = self.hold.map(|v| v * decay);
                self.hold
            };
            for c in 0..2 {
                frame[c] = dry[c] + self.wet * (mixed[c] - dry[c]);
            }
        }
        if late {
            self.binding.frames.missed();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// String 4.0.2's processor over a whole song in memory, kept verbatim as the reference.
    struct Old {
        frames: Arc<Audio>,
        mix: Mix,
        current: Mix,
        wet: f32,
        low: [f32; 2],
        high: [f32; 2],
        delay: Vec<[f32; 2]>,
        at: usize,
        expected: i64,
        filled: usize,
    }
    impl Old {
        fn new(frames: Arc<Audio>, mix: Mix) -> Self {
            Self {
                frames,
                mix,
                current: mix,
                wet: 0.,
                low: [0.; 2],
                high: [0.; 2],
                delay: vec![[0.; 2]; 32768],
                at: 0,
                expected: -1,
                filled: 0,
            }
        }
        fn process(&mut self, a: &[i16; 12], fract: f32, b: &[i16; 12], rate: u32) -> [f32; 2] {
            let mut pair = [0.; 2];
            let m = &self.current;
            for c in 0..12 {
                let v = a[c] as f32 + (b[c] as f32 - a[c] as f32) * fract;
                pair[c % 2] += v * (m.levels[c] / 32768.);
            }
            let mid = (pair[0] + pair[1]) * 0.5;
            let side = (pair[0] - mid) * m.width;
            pair = [mid + side, mid - side];
            let [bass, body, air] = m.eq;
            let mut delayed = [0.; 2];
            for c in 0..2 {
                let x = pair[c];
                self.low[c] += ((950. / rate as f32).min(1.)) * (x - self.low[c]);
                self.high[c] += ((16900. / rate as f32).min(1.)) * (x - self.high[c]);
                let y = x * body + self.low[c] * (bass - body) + (x - self.high[c]) * (air - body);
                let read = |ms: usize, ch| {
                    let back = (ms * rate as usize / 1000).clamp(1, 32767);
                    if back > self.filled {
                        0.
                    } else {
                        self.delay[(self.at + 32768 - back) & 32767][ch]
                    }
                };
                let tap = read(37 + c * 6, 1 - c) * 0.43
                    + read(71 + c * 8, c) * 0.34
                    + read(109 + c * 4, 1 - c) * 0.23;
                delayed[c] = y + tap * 0.61;
                let sample = y + tap * m.space;
                pair[c] = if sample.abs() <= 0.9 {
                    sample
                } else {
                    sample.signum() * (1. - 0.1 / (1. + 10. * (sample.abs() - 0.9)))
                };
            }
            self.delay[self.at] = delayed;
            self.at = (self.at + 1) & 32767;
            self.filled = (self.filled + 1).min(32767);
            pair
        }
        fn render(&mut self, first: i64, rate: u32, original: &[f32], out: &mut [f32]) {
            if self.expected != first {
                self.filled = 0;
                self.low = [0.; 2];
                self.high = [0.; 2];
            }
            self.expected = first + (out.len() / 2) as i64;
            let target = self.mix;
            if target.original && self.wet < 0.00001 {
                self.wet = 0.;
                self.filled = 0;
                self.low = [0.; 2];
                self.high = [0.; 2];
                self.current = target;
                out.copy_from_slice(original);
                return;
            }
            let speed = (620. / rate as f32).min(1.);
            for (n, (dry, frame)) in original
                .chunks_exact(2)
                .zip(out.chunks_exact_mut(2))
                .enumerate()
            {
                let pos = (first + n as i64) as f64 * RATE as f64 / rate as f64;
                if pos < 0. || pos >= self.frames.len() as f64 {
                    if target.original {
                        frame.copy_from_slice(dry)
                    } else {
                        frame.fill(0.)
                    }
                    continue;
                }
                let i = pos as usize;
                let a = self.frames[i];
                let b = self.frames.get(i + 1).copied().unwrap_or(a);
                let slew = |v: &mut f32, t: f32| {
                    *v += (t - *v) * speed;
                };
                for c in 0..12 {
                    slew(&mut self.current.levels[c], target.levels[c]);
                }
                for c in 0..3 {
                    slew(&mut self.current.eq[c], target.eq[c]);
                }
                slew(&mut self.current.width, target.width);
                slew(&mut self.current.space, target.space);
                slew(&mut self.wet, if target.original { 0. } else { 1. });
                let mixed = self.process(&a, pos.fract() as f32, &b, rate);
                for c in 0..2 {
                    frame[c] = dry[c] + self.wet * (mixed[c] - dry[c]);
                }
            }
        }
    }

    /// An in-memory store that can hold reads back, break a block, and note where it's let go.
    struct Shelf {
        frames: Audio,
        closed: AtomicBool,
        broken: Option<usize>,
        reads: AtomicUsize,
        dropped: Arc<Mutex<Option<String>>>,
    }
    impl Shelf {
        fn new(frames: Audio) -> Self {
            Self {
                frames,
                closed: AtomicBool::new(false),
                broken: None,
                reads: AtomicUsize::new(0),
                dropped: Default::default(),
            }
        }
    }
    impl Store for Shelf {
        fn read_block(&self, index: usize, out: &mut [Frame]) -> io::Result<()> {
            while self.closed.load(Acquire) {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.reads.fetch_add(1, Relaxed);
            if self.broken == Some(index) {
                return Err(io::Error::other("damaged"));
            }
            let first = index * BLOCK;
            out.copy_from_slice(&self.frames[first..first + out.len()]);
            Ok(())
        }
    }
    impl Drop for Shelf {
        fn drop(&mut self) {
            let name = std::thread::current().name().unwrap_or_default().to_owned();
            *self.dropped.lock().unwrap() = Some(name);
        }
    }

    fn noise(len: usize, seed: u64) -> Audio {
        let mut x = seed;
        (0..len)
            .map(|_| {
                std::array::from_fn(|_| {
                    x = x
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    (x >> 48) as i16
                })
            })
            .collect()
    }
    fn dry(first: i64, n: usize) -> Vec<f32> {
        (0..n * 2)
            .map(|k| ((first * 2 + k as i64) as f32 * 0.013).sin() * 0.3)
            .collect()
    }
    fn play(p: &mut Processor, first: i64, rate: u32, n: usize) -> Vec<f32> {
        let input = dry(first, n);
        let mut out = vec![0.; n * 2];
        p.render(first, rate, &input, &mut out);
        out
    }
    fn play_old(p: &mut Old, first: i64, rate: u32, n: usize) -> Vec<f32> {
        let input = dry(first, n);
        let mut out = vec![0.; n * 2];
        p.render(first, rate, &input, &mut out);
        out
    }
    fn streamed(audio: &Audio) -> Arc<Stems> {
        Arc::new(Stems::stream(audio.len(), Arc::new(Shelf::new(audio.clone()))).unwrap())
    }
    /// Waits until the reader has `first..first + n` in memory, without moving the playhead.
    fn wait_for(stems: &Stems, first: usize, n: usize) {
        let mut buf = vec![[0; 12]; n.min(stems.len() - first)];
        let begin = Instant::now();
        while stems.fetch(first, &mut buf) < buf.len() {
            assert!(
                begin.elapsed() < Duration::from_secs(20),
                "the reader never brought in {first}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    /// Moves the playhead to `first` and waits until `first..first + n` is in memory.
    fn settle(stems: &Stems, first: usize, n: usize) {
        let mut buf = vec![[0; 12]; n.min(stems.len() - first)];
        let begin = Instant::now();
        loop {
            stems.follow(first);
            if stems.fetch(first, &mut buf) == buf.len() {
                return;
            }
            stems.missed();
            assert!(
                begin.elapsed() < Duration::from_secs(20),
                "the reader never brought in {first}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn mixes() -> [Mix; 5] {
        let mut vocals = Mix {
            levels: [0.; 12],
            ..Default::default()
        };
        vocals.levels[6] = 1.;
        vocals.levels[7] = 1.;
        [
            Mix {
                eq: [1.4, 0.7, 1.9],
                width: 1.6,
                space: 0.8,
                ..Default::default()
            },
            vocals,
            Mix {
                original: true,
                ..Default::default()
            },
            Mix {
                levels: [0.5; 12],
                width: 0.2,
                space: 0.3,
                ..Default::default()
            },
            Mix::default(),
        ]
    }

    #[test]
    fn audit42_stem_tail_never_leaks_original_after_a_rate_rounding_difference() {
        let mut bus = Processor::new(Binding {
            key: 2,
            frames: Arc::new(Stems::from(vec![[0; 12]; 44100])),
            mix: Mix {
                levels: [0.; 12],
                ..Default::default()
            },
        });
        let mut output = vec![0.; 48001 * 2];
        bus.render(0, 48000, &vec![0.3; output.len()], &mut output);
        assert!(output[output.len() - 4..].iter().all(|x| x.abs() < 0.0001));
    }
    #[test]
    fn solo_pan_bypass_and_device_rate_follow_song_time() {
        let mut frames = vec![[0; 12]; 88200];
        for f in &mut frames[44100..] {
            f[6] = 16384;
            f[7] = 8192;
            f[0] = -16384;
        }
        let mut b = Processor::new(Binding {
            key: 1,
            frames: Arc::new(Stems::from(frames)),
            mix: Mix {
                levels: [0.; 12],
                ..Default::default()
            },
        });
        b.binding.mix.levels[6] = 1.;
        let mut out = [0.; 4096];
        b.render(48000, 48000, &[0.; 4096], &mut out);
        assert!((out[4094] - 0.5).abs() < 0.001);
        assert_eq!(out[4095], 0.);
        b.binding.mix.original = true;
        b.render(50048, 48000, &[0.42; 4096], &mut out);
        assert!((out[4094] - 0.42).abs() < 0.001);
        b.binding.mix.original = false;
        b.render(0, 44100, &[0.; 4096], &mut out);
        assert_eq!(out[4094], 0.);
    }
    #[test]
    fn streamed_and_memory_stems_match_the_old_processor_bit_for_bit() {
        let len = 3 * BLOCK + 17;
        let audio = noise(len, 7);
        let mixes = mixes();
        for rate in [22050, 44100, 48000, 96000] {
            let mut old = Old::new(Arc::new(audio.clone()), mixes[0]);
            let stream = streamed(&audio);
            stream.prefetch(0);
            wait_for(&stream, 0, len);
            let mut news = [Arc::new(Stems::from(audio.clone())), stream].map(|frames| {
                Processor::new(Binding {
                    key: 1,
                    frames,
                    mix: mixes[0],
                })
            });
            let end = len as i64 * rate as i64 / RATE as i64 + 400;
            let mut first = -300i64;
            let mut step = 0;
            while first < end {
                // A seek to just before a block's edge, and one back near the start.
                if step == 13 {
                    first = 2 * BLOCK as i64 * rate as i64 / RATE as i64 - 37;
                } else if step == 31 {
                    first = 11;
                }
                if step % 5 == 2 {
                    let mix = mixes[(step / 5) % mixes.len()];
                    old.mix = mix;
                    for p in &mut news {
                        p.binding.mix = mix;
                    }
                }
                let n = [1, 7, 64, 256, 333, 512, 4096][step % 7];
                let expected = play_old(&mut old, first, rate, n);
                for (kind, p) in news.iter_mut().enumerate() {
                    assert_eq!(
                        play(p, first, rate, n),
                        expected,
                        "rate {rate}, step {step}, stems {kind}"
                    );
                }
                first += n as i64;
                step += 1;
            }
        }
    }
    #[test]
    fn settled_mix_keeps_rounded_gains_until_a_control_moves() {
        let audio = noise(44_100, 9);
        let mut target = Mix::default();
        target.levels[6..8].fill(0.);
        target.eq = [0.625, 1.25, 1.125];
        target.width = 0.42;
        target.space = 0.5;
        let mut old = Old::new(Arc::new(audio.clone()), Mix::default());
        let mut new = Processor::new(Binding {
            key: 1,
            frames: Arc::new(Stems::from(audio)),
            mix: Mix::default(),
        });
        let speed = 620. / 48_000.;
        assert!(new.current.steady_gains(&target, speed).is_none());
        for n in 0..95 {
            if n == 50 {
                let gains = new.current.steady_gains(&target, speed).unwrap();
                assert_eq!(gains, old.current.levels.map(|v| v / 32768.));
                assert_ne!(new.current.width.to_bits(), target.width.to_bits());
                target.space = 0.1;
                assert!(new.current.steady_gains(&target, speed).is_none());
            }
            old.mix = target;
            new.binding.mix = target;
            let expected = play_old(&mut old, n * 480, 48000, 480);
            let got = play(&mut new, n * 480, 48000, 480);
            assert!(
                got.iter()
                    .zip(expected)
                    .all(|(&a, b)| a.to_bits() == b.to_bits())
            );
            assert_eq!(new.current, old.current);
        }
    }

    #[test]
    fn block_edges_and_song_ends_match_the_old_processor() {
        for len in [1, BLOCK - 1, BLOCK, BLOCK + 1, 2 * BLOCK + 3] {
            let audio = noise(len, len as u64);
            for rate in [44100, 48000] {
                let mix = mixes()[0];
                let mut old = Old::new(Arc::new(audio.clone()), mix);
                let stems = streamed(&audio);
                stems.prefetch(0);
                wait_for(&stems, 0, len);
                let mut new = Processor::new(Binding {
                    key: 1,
                    frames: stems,
                    mix,
                });
                let end = len as i64 * rate as i64 / RATE as i64 + 5;
                let mut first = -5;
                while first < end {
                    assert_eq!(
                        play(&mut new, first, rate, 999),
                        play_old(&mut old, first, rate, 999),
                        "len {len}, rate {rate}, at {first}"
                    );
                    first += 999;
                }
            }
        }
    }
    #[test]
    fn whole_blocks_come_back_with_a_short_last_one() {
        let len = 2 * BLOCK + 5;
        let audio = noise(len, 3);
        let memory = Stems::from(audio.clone());
        let stream = streamed(&audio);
        let mut buf = vec![[0; 12]; BLOCK];
        for stems in [&memory, &*stream] {
            for (index, size) in [(0, BLOCK), (1, BLOCK), (2, 5)] {
                assert_eq!(stems.read_block(index, &mut buf).unwrap(), size);
                assert_eq!(&buf[..size], &audio[index * BLOCK..index * BLOCK + size]);
            }
            assert!(stems.read_block(3, &mut buf).is_err());
            assert!(stems.read_block(0, &mut buf[..BLOCK - 1]).is_err());
        }
    }
    #[test]
    fn seeks_play_at_once_when_prefetched_and_fade_in_without_the_original_when_late() {
        let len = 24 * BLOCK;
        let audio = noise(len, 11);
        let rate = 48000;
        let out = |stem: usize| stem as i64 * rate as i64 / RATE as i64;
        // Vocals out and a tone change: the stems never sound like the original.
        let mut mix = Mix {
            eq: [1.3, 1., 0.6],
            ..Default::default()
        };
        mix.levels[6] = 0.;
        mix.levels[7] = 0.;
        let mut old = Old::new(Arc::new(audio.clone()), mix);
        let shelf = Arc::new(Shelf::new(audio.clone()));
        let stems = Arc::new(Stems::stream(len, shelf.clone()).unwrap());
        stems.prefetch(0);
        wait_for(&stems, 0, 2 * BLOCK);
        let mut new = Processor::new(Binding {
            key: 1,
            frames: stems.clone(),
            mix,
        });
        let mut first = 0;
        for _ in 0..8 {
            assert_eq!(
                play(&mut new, first, rate, 512),
                play_old(&mut old, first, rate, 512)
            );
            first += 512;
        }
        // The player's seek hint arrives before the jump: identical from the first frame.
        let target = 15 * BLOCK + 100;
        stems.prefetch(target);
        wait_for(&stems, target, BLOCK - 100);
        first = out(target);
        for _ in 0..4 {
            assert_eq!(
                play(&mut new, first, rate, 512),
                play_old(&mut old, first, rate, 512)
            );
            first += 512;
        }
        // A jump nobody announced while the drive holds every read back: never waits, silent.
        shelf.closed.store(true, Release);
        first = out(10 * BLOCK + 3);
        let mut loudest = 0f32;
        for _ in 0..4 {
            let begin = Instant::now();
            let heard = play(&mut new, first, rate, 512);
            assert!(begin.elapsed() < Duration::from_secs(1), "render waited");
            let reference = play_old(&mut old, first, rate, 512);
            loudest = reference.iter().fold(loudest, |m, v| m.max(v.abs()));
            assert!(
                heard.iter().all(|v| v.abs() < 1e-6),
                "a late block must be silent, never the original"
            );
            first += 512;
        }
        assert!(loudest > 0.01, "the reference had something to hear");
        assert!(!stems.failed());
        // The drive answers: the stems fade back in and line up with the reference again.
        shelf.closed.store(false, Release);
        wait_for(&stems, 10 * BLOCK, 2 * BLOCK);
        let heard = play(&mut new, first, rate, 512);
        let reference = play_old(&mut old, first, rate, 512);
        let top = reference.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(heard[0].abs() <= 0.05 * top + 1e-6, "fades in, no jump");
        first += 512;
        for k in 0..16 {
            let heard = play(&mut new, first, rate, 512);
            let reference = play_old(&mut old, first, rate, 512);
            if k >= 12 {
                for (a, b) in heard.iter().zip(&reference) {
                    assert!((a - b).abs() < 1e-4, "{a} vs {b}");
                }
            }
            first += 512;
        }
    }
    #[test]
    fn a_damaged_block_turns_the_split_back_into_the_original() {
        let len = 3 * BLOCK;
        let mut shelf = Shelf::new(noise(len, 5));
        shelf.broken = Some(1);
        let stems = Arc::new(Stems::stream(len, Arc::new(shelf)).unwrap());
        let mut buf = vec![[0; 12]; BLOCK];
        assert!(stems.read_block(1, &mut buf).is_err());
        // Vocals soloed: a damaged split can't keep them isolated, so the original plays, as it
        // will once the screen lets go of the split.
        let mut p = Processor::new(Binding {
            key: 1,
            frames: stems.clone(),
            mix: mixes()[1],
        });
        stems.prefetch(0);
        let begin = Instant::now();
        while !stems.failed() {
            assert!(begin.elapsed() < Duration::from_secs(20), "never gave up");
            std::thread::sleep(Duration::from_millis(1));
        }
        wait_for(&stems, 0, BLOCK);
        let mut first = 0;
        for _ in 0..4 {
            play(&mut p, first, 44100, 512);
            first += 512;
        }
        assert_eq!(play(&mut p, first, 44100, 512), dry(first, 512));
    }
    #[test]
    fn the_reader_lets_go_of_the_file_on_its_own_thread_after_the_last_user() {
        for active in [false, true] {
            let shelf = Shelf::new(noise(2 * BLOCK, 1));
            let dropped = shelf.dropped.clone();
            let stems = Arc::new(Stems::stream(2 * BLOCK, Arc::new(shelf)).unwrap());
            let mut p = Processor::new(Binding {
                key: 1,
                frames: stems.clone(),
                mix: mixes()[1],
            });
            if active {
                stems.prefetch(0);
                wait_for(&stems, 0, BLOCK);
                play(&mut p, 0, 48000, 512);
            }
            drop(stems);
            std::thread::sleep(Duration::from_millis(50));
            assert!(
                dropped.lock().unwrap().is_none(),
                "the player still uses it"
            );
            drop(p);
            let begin = Instant::now();
            let name = loop {
                if let Some(name) = dropped.lock().unwrap().clone() {
                    break name;
                }
                assert!(begin.elapsed() < Duration::from_secs(20), "never let go");
                std::thread::sleep(Duration::from_millis(1));
            };
            assert_eq!(name, "string-stems");
        }
    }
    #[test]
    fn a_block_being_replaced_is_never_handed_out_torn() {
        let shared = Arc::new(Shared::new(2 * BLOCK));
        let writer = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                let mut frames = vec![[0i16; 12]; BLOCK];
                for k in 1..=300i16 {
                    frames.iter_mut().for_each(|f| *f = [k; 12]);
                    shared.fill(0, (k % 2) as usize, &frames);
                }
            })
        };
        let mut buf = vec![[0i16; 12]; 600];
        let mut check = |block: usize| {
            let got = shared.fetch(block * BLOCK + 9000, &mut buf);
            if got > 0 {
                let k = buf[0][0];
                assert!(buf[..got].iter().all(|f| *f == [k; 12]), "torn block");
                assert_eq!((k % 2) as usize, block);
            }
            got
        };
        while !writer.is_finished() {
            check(0);
            check(1);
        }
        writer.join().unwrap();
        // The last write (300) left block 0 in place.
        assert_eq!(check(0), 600);
        assert_eq!(check(1), 0);
    }
    #[test]
    fn a_slow_reader_keeps_the_mix_pending_and_bypass_does_not_stream() {
        let len = 14 * BLOCK + 500;
        let shelf = Arc::new(Shelf::new(noise(len, 19)));
        shelf.closed.store(true, Release);
        let frames = Arc::new(Stems::stream(len, shelf.clone()).unwrap());
        let ready = frames.prepare(BLOCK - 1);
        shelf.closed.store(false, Release);
        assert!(!ready);
        wait_for(&frames, 0, 6 * BLOCK);
        assert!(frames.prepare(BLOCK - 1));
        let mut p = Processor::new(Binding {
            key: 1,
            frames: frames.clone(),
            mix: Mix {
                original: true,
                ..Mix::default()
            },
        });
        let before = shelf.reads.load(Relaxed);
        for i in 6..14 {
            let mut out = [0.; 1024];
            p.render((i * BLOCK) as i64, RATE, &[0.2; 1024], &mut out);
            assert!(out.iter().all(|&v| v == 0.2));
        }
        if let Body::Streamed { shared, .. } = &frames.body {
            assert_eq!(shared.at.load(Relaxed), NONE);
        }
        assert_eq!(shelf.reads.load(Relaxed), before);
        frames.follow(0);
        frames.prefetch(len);
        wait_for(&frames, 13 * BLOCK, 2 * BLOCK);
        assert!(frames.prepare(13 * BLOCK));
    }

    #[test]
    fn playing_through_reads_each_block_once_in_a_bounded_window() {
        assert!(SLOTS * BLOCK * size_of::<Frame>() <= 5 << 20);
        let len = 40 * BLOCK;
        let shelf = Arc::new(Shelf::new(noise(len, 9)));
        let stems = Stems::stream(len, shelf.clone()).unwrap();
        stems.pin_loop(Some(30 * BLOCK + 5));
        stems.prefetch(0);
        for frame in (0..len).step_by(BLOCK / 4) {
            settle(&stems, frame, BLOCK / 4);
        }
        // Still held at the end: the loop's start and the song's start.
        wait_for(&stems, 30 * BLOCK, 2 * BLOCK);
        wait_for(&stems, 0, BLOCK);
        assert_eq!(
            shelf.reads.load(Relaxed),
            40,
            "every block read once, in order"
        );
    }
}
