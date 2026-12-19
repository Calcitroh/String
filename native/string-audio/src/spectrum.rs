//! The visualizer's feed: 64 log-spaced bands from 35 Hz to 15 kHz, measured from what the
//! decks play (before the volume, so muting doesn't stop the picture), the way the JS player's
//! Web Audio analyser did it: a 2048-point FFT with a Blackman window, magnitudes smoothed with
//! 0.7 of the last frame, decibels mapped from -88..-12 dB to 0..1, the loudest bin per band.
//!
//! The sound thread measures about 280 times a second (the rate the JS analyser ran at on a
//! 279 Hz screen, so the smoothing feels the same) and publishes the bands; a screen reads the
//! latest frame with a few atomic loads. The screen's own shaping (`pow(1.5)`, the treble lift,
//! its per-frame easing) stays on the screen's side, as in viz.js.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use crate::shared::SeqLock;

pub const BANDS: usize = 64;
const SIZE: usize = 2048;
const SMOOTHING: f32 = 0.7;
const MIN_DB: f32 = -88.0;
const MAX_DB: f32 = -12.0;
const LOW_HZ: f64 = 35.0;
const HIGH_HZ: f64 = 15_000.0;
/// Measurements per second.
const RATE_HZ: u32 = 280;

/// The published bands: 64 values packed two to a word, then the frame count.
pub(crate) type Published = SeqLock<{ BANDS / 2 }>;

/// A handle on the latest bands: cheap to clone, cheap to read, from any thread.
#[derive(Clone)]
pub struct Spectrum {
    pub(crate) shared: Arc<Published>,
}

impl Spectrum {
    pub(crate) fn new() -> Spectrum {
        Spectrum {
            shared: Arc::new(SeqLock::new()),
        }
    }

    /// Copies the latest 64 bands (0 silent to 1 loud, low to high) into `out` and returns how
    /// many frames have been measured so far (0: none yet).
    pub fn read(&self, out: &mut [f32; BANDS]) -> u64 {
        let mut words = [0u64; BANDS / 2];
        let n = self.shared.read(&mut words);
        for (pair, w) in out.as_chunks_mut::<2>().0.iter_mut().zip(words) {
            pair[0] = f32::from_bits(w as u32);
            pair[1] = f32::from_bits((w >> 32) as u32);
        }
        n
    }
}

pub(crate) struct Analyser {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    /// The last SIZE mono samples, oldest at `at`.
    history: Vec<f32>,
    at: usize,
    hop: usize,
    since: usize,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    smooth: Vec<f32>,
    /// Bin ranges per band.
    edges: [(usize, usize); BANDS],
    top_bin: usize,
    /// Samples since the last non-silent one (a quiet analyser stops working).
    quiet: usize,
    resting: bool,
    out: Arc<Published>,
}

// For two finite f32s, each square fits exactly in f64, and the sum
// cannot approach overflow or underflow. Match norm() on Windows x64,
// keeping the final f32 rounding before normalization.
#[inline]
fn magnitude(z: Complex<f32>) -> f32 {
    #[cfg(all(target_arch = "x86_64", target_env = "msvc", target_os = "windows"))]
    {
        if z.re.is_infinite() | z.im.is_infinite() {
            return f32::INFINITY;
        }
        let x = f64::from(z.re);
        let y = f64::from(z.im);
        (x * x + y * y).sqrt() as f32
    }
    #[cfg(not(all(target_arch = "x86_64", target_env = "msvc", target_os = "windows")))]
    z.norm()
}

// Bounds are deliberately outside the visible interval. Leave the
// transition at both ends to the original log and clamp.
fn intensity(peak: f32) -> f32 {
    if peak <= 0.000039 {
        0.
    } else if peak >= 0.252 {
        1.
    } else {
        ((20.0 * peak.log10() - MIN_DB) / (MAX_DB - MIN_DB)).clamp(0.0, 1.0)
    }
}

// A one-bin range is common at the bottom of the spectrum. For wider
// bands keep independent maxima, ignoring NaNs as f32::max(0., v) does.
fn peak(samples: &[f32]) -> f32 {
    let (blocks, tail) = samples.as_chunks::<4>();
    let mut lanes = [0f32; 4];
    for block in blocks {
        for (dst, &v) in lanes.iter_mut().zip(block) {
            if v > *dst {
                *dst = v;
            }
        }
    }
    let mut best = lanes[0].max(lanes[1]).max(lanes[2].max(lanes[3]));
    for &v in tail {
        if v > best {
            best = v;
        }
    }
    best
}

#[inline(always)]
fn smooth_bins(smooth: &mut [f32], output: &[Complex<f32>]) {
    let norm = 1.0 / SIZE as f32;
    for (s, &bin) in smooth.iter_mut().zip(output) {
        let mag = magnitude(bin) * norm;
        *s = SMOOTHING * *s + (1.0 - SMOOTHING) * mag;
    }
}

// Let the compiler vectorize the same calculation on newer CPUs. Avoid
// changing the order of the two multiplies and the add (no fused step).
#[cfg(all(target_arch = "x86_64", target_env = "msvc", target_os = "windows"))]
#[target_feature(enable = "avx2")]
fn smooth_avx2(smooth: &mut [f32], output: &[Complex<f32>]) {
    smooth_bins(smooth, output);
}

fn update_bins(smooth: &mut [f32], output: &[Complex<f32>]) {
    #[cfg(all(target_arch = "x86_64", target_env = "msvc", target_os = "windows"))]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: this check covers the only extra CPU feature required.
        unsafe { smooth_avx2(smooth, output) };
        return;
    }
    smooth_bins(smooth, output);
}

impl Analyser {
    pub fn new(rate: u32, out: Arc<Published>) -> Analyser {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(SIZE);
        let window = (0..SIZE)
            .map(|n| {
                let x = std::f32::consts::TAU * n as f32 / SIZE as f32;
                0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos()
            })
            .collect();
        let mut a = Analyser {
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window,
            history: vec![0.0; SIZE],
            at: 0,
            hop: 1,
            since: 0,
            smooth: vec![0.0; SIZE / 2 + 1],
            edges: [(1, 2); BANDS],
            top_bin: 2,
            quiet: 0,
            resting: true,
            out,
        };
        a.set_rate(rate);
        a
    }

    pub fn set_rate(&mut self, rate: u32) {
        self.hop = (rate / RATE_HZ).max(1) as usize;
        let bin_hz = rate as f64 / SIZE as f64;
        let edge = |i: usize| -> usize {
            let hz = LOW_HZ * (HIGH_HZ / LOW_HZ).powf(i as f64 / BANDS as f64);
            ((hz / bin_hz).round() as usize).max(1)
        };
        let bins = SIZE / 2;
        for (b, e) in self.edges.iter_mut().enumerate() {
            let lo = edge(b).min(bins - 1);
            let hi = edge(b + 1).max(lo + 1).min(bins);
            *e = (lo, hi);
        }
        self.top_bin = self.edges[BANDS - 1].1;
    }

    /// Takes in a block of stereo frames.
    pub fn feed(&mut self, block: &[f32]) {
        let mut frames = block.as_chunks::<2>().0;
        while !frames.is_empty() {
            // Mix a contiguous run up to the next measurement or ring wrap.
            // After a rate change the new hop can be shorter than `since`.
            let left = self.hop.saturating_sub(self.since).max(1);
            let n = frames.len().min(left).min(SIZE - self.at);
            let (run, rest) = frames.split_at(n);
            frames = rest;
            let history = &mut self.history[self.at..self.at + n];
            for (m, f) in history.iter_mut().zip(run) {
                *m = 0.5 * (f[0] + f[1]);
            }
            // Only the trailing silence matters at the measurement boundary.
            // In music we usually only inspect the very last sample.
            if let Some(last) = history.iter().rposition(|&sample| sample != 0.0) {
                self.quiet = n - 1 - last;
                self.resting = false;
            } else {
                self.quiet += n;
            }
            self.at = (self.at + n) % SIZE;
            self.since += n;
            if self.since >= self.hop {
                self.since = 0;
                if !self.resting {
                    self.measure();
                }
            }
        }
    }

    fn measure(&mut self) {
        let silent = self.quiet >= SIZE;
        if silent {
            // nothing but zeros in the window: the bands only fall
            for s in &mut self.smooth[..self.top_bin] {
                *s *= SMOOTHING;
            }
        } else {
            let (old, new) = self.history.split_at(self.at);
            let (first, last) = self.input.split_at_mut(new.len());
            let (a, b) = self.window.split_at(new.len());
            for (dst, samples, weights) in [(first, new, a), (last, old, b)] {
                for ((i, w), s) in dst.iter_mut().zip(weights).zip(samples) {
                    *i = s * w;
                }
            }
            if self
                .fft
                .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
                .is_err()
            {
                return;
            }
            update_bins(&mut self.smooth[1..self.top_bin], &self.output[1..]);
        }
        let mut words = [0u64; BANDS / 2];
        let mut any = false;
        let mut last_range = (0, 0);
        let mut level = 0.;
        for (b, &(lo, hi)) in self.edges.iter().enumerate() {
            // Low bands can refer to the same FFT bin. Compute it once.
            if last_range != (lo, hi) {
                last_range = (lo, hi);
                let peak = if hi == lo + 1 {
                    self.smooth[lo].max(0.)
                } else {
                    peak(&self.smooth[lo..hi])
                };
                level = intensity(peak);
                any |= level > 0.0;
            }
            words[b / 2] |= (level.to_bits() as u64) << (32 * (b % 2));
        }
        self.out.write(&words);
        if silent && !any {
            // everything has fallen to nothing: rest until sound comes back
            self.resting = true;
            self.smooth.iter_mut().for_each(|s| *s = 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bin_math_matches_norm_and_scalar_smoothing() {
        let mut seed = 9123_u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            f32::from_bits(seed)
        };
        for _ in 0..100_000 {
            let z = Complex::new(next(), next());
            let got = magnitude(z);
            let want = z.norm();
            assert!(
                (got.is_nan() && want.is_nan()) || got.to_bits() == want.to_bits(),
                "{z:?}"
            );
        }
        for x in [
            f32::NEG_INFINITY,
            f32::INFINITY,
            -0.,
            0.,
            f32::NAN,
            f32::MAX,
            f32::from_bits(1),
        ] {
            for y in [f32::NAN, f32::INFINITY, 0., f32::MIN_POSITIVE, f32::MAX] {
                let z = Complex::new(x, y);
                let got = magnitude(z);
                let want = z.norm();
                assert!(
                    (got.is_nan() && want.is_nan()) || got.to_bits() == want.to_bits(),
                    "{z:?}"
                );
            }
        }
        for len in [1, 7, 16, 43, 640, 1023] {
            let mut got = vec![0.03125; len];
            let mut want = got.clone();
            let mut scalar = got.clone();
            for _ in 0..40 {
                let bins: Vec<_> = (0..len + 1)
                    .map(|_| Complex::new(next().clamp(-2., 2.), next().clamp(-2., 2.)))
                    .map(|z| {
                        if z.re.is_nan() || z.im.is_nan() {
                            Complex::new(0., 0.)
                        } else {
                            z
                        }
                    })
                    .collect();
                update_bins(&mut got, &bins);
                smooth_bins(&mut scalar, &bins);
                for (s, &z) in want.iter_mut().zip(&bins) {
                    let mag = z.norm() * (1.0 / SIZE as f32);
                    *s = SMOOTHING * *s + (1.0 - SMOOTHING) * mag;
                }
                assert_eq!(got, want);
                assert_eq!(scalar, want);
            }
        }
    }

    #[test]
    fn peak_and_clipping_match_the_full_logarithm() {
        let values = [
            0.,
            -0.,
            0.01,
            f32::NAN,
            0.14,
            0.17,
            0.08,
            0.,
            0.01,
            0.9,
            0.,
            f32::INFINITY,
        ];
        for start in 0..values.len() {
            for end in start..=values.len() {
                let slice = &values[start..end];
                assert_eq!(peak(slice), slice.iter().copied().fold(0., f32::max));
            }
        }
        let reference = |x: f32| ((20. * x.log10() - MIN_DB) / (MAX_DB - MIN_DB)).clamp(0., 1.);
        for x in [
            0.,
            f32::MIN_POSITIVE,
            0.000039,
            10f32.powf(MIN_DB / 20.),
            0.252,
            10f32.powf(MAX_DB / 20.),
            f32::MAX,
        ] {
            for bits in x.to_bits().saturating_sub(32)..=x.to_bits() + 32 {
                let v = f32::from_bits(bits);
                if !v.is_nan() {
                    assert_eq!(intensity(v).to_bits(), reference(v).to_bits());
                }
            }
        }
    }

    fn run(rate: u32, hz: f32, amp: f32, secs: f32) -> [f32; BANDS] {
        let spec = Spectrum::new();
        let mut a = Analyser::new(rate, spec.shared.clone());
        let n = (rate as f32 * secs) as usize;
        let block: Vec<f32> = (0..n)
            .flat_map(|i| {
                let v = amp * (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin();
                [v, v]
            })
            .collect();
        a.feed(&block);
        let mut out = [0.0; BANDS];
        assert!(spec.read(&mut out) > 0);
        out
    }

    #[test]
    fn mixed_blocks_and_rate_changes_match_one_frame_at_a_time() {
        let x = Spectrum::new();
        let y = Spectrum::new();
        let mut a = Analyser::new(48000, x.shared.clone());
        let mut b = Analyser::new(48000, y.shared.clone());
        for rate in [48000, 192000, 8000, 44100, 768000, 16000] {
            a.set_rate(rate);
            b.set_rate(rate);
            for n in [1, 171, 512, SIZE + 1, 77, 4501, 32768, 169] {
                let mut block = Vec::new();
                for i in 0..n {
                    let v = (i % 71) as f32 / 71.;
                    block.extend([v, if n == 32768 || i % 23 == 0 { -v } else { 0. }]);
                }
                a.feed(&block);
                for pair in block.chunks_exact(2) {
                    b.feed(pair);
                }
                a.feed(&[0.5]); // incomplete stereo frame
                assert_eq!(
                    (a.at, a.quiet, a.since, a.resting),
                    (b.at, b.quiet, b.since, b.resting)
                );
                assert_eq!(a.smooth, b.smooth);
                let mut left = [0.; BANDS];
                let mut right = [0.; BANDS];
                assert_eq!(x.read(&mut left), y.read(&mut right));
                assert_eq!(left.map(f32::to_bits), right.map(f32::to_bits));
            }
        }
    }

    #[test]
    fn a_tone_lights_its_band() {
        let bands = run(48_000, 1000.0, 0.5, 0.5);
        let loudest = (0..BANDS)
            .max_by(|a, b| bands[*a].total_cmp(&bands[*b]))
            .unwrap();
        // 1 kHz sits about 37 bands up a 35 Hz..15 kHz log scale of 64
        let want = (64.0 * (1000.0f64 / 35.0).ln() / (15000.0f64 / 35.0).ln()) as usize;
        assert!(
            loudest.abs_diff(want) <= 1,
            "band {loudest}, want about {want}"
        );
        assert!(
            bands[loudest] > 0.8,
            "a loud tone reads near the top: {}",
            bands[loudest]
        );
        assert!(bands[5] < 0.1 && bands[60] < 0.1, "far bands stay dark");
    }

    #[test]
    fn same_picture_at_any_rate() {
        // the FFT is 2048 points at any rate (as Web Audio's), so bins fall a little differently
        // beside a pure tone; the picture as a whole stays the same
        let a = run(44_100, 440.0, 0.3, 0.5);
        let b = run(48_000, 440.0, 0.3, 0.5);
        let peak = |x: &[f32; BANDS]| (0..BANDS).max_by(|i, j| x[*i].total_cmp(&x[*j])).unwrap();
        assert!(peak(&a).abs_diff(peak(&b)) <= 1);
        let mean = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).sum::<f32>() / BANDS as f32;
        assert!(mean < 0.05, "the pictures differ by {mean} on average");
    }

    #[test]
    fn silence_falls_to_zero_then_rests() {
        let spec = Spectrum::new();
        let mut a = Analyser::new(48_000, spec.shared.clone());
        let tone: Vec<f32> = (0..24_000)
            .flat_map(|i| {
                let v = 0.5 * (i as f32 * 0.1).sin();
                [v, v]
            })
            .collect();
        a.feed(&tone);
        a.feed(&vec![0.0; 2 * 48_000]);
        let mut out = [1.0; BANDS];
        spec.read(&mut out);
        assert!(out.iter().all(|v| *v == 0.0));
        assert!(a.resting);
    }
}
