//! Song-bound 44.1 kHz stereo stems. No disk access, allocations or new locks in render.
use std::sync::Arc;
pub const RATE: u32 = 44100;
pub const NAMES: [&str; 6] = ["Drums", "Bass", "Other", "Vocals", "Guitar", "Piano"];
pub type Audio = Vec<[i16; 12]>;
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
pub struct Binding {
    pub key: u64,
    pub frames: Arc<Audio>,
    pub mix: Mix,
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
        }
    }
    /// Export uses the same stereo balance, tone and room as playback.
    pub fn export_frame(&mut self, index: usize) -> [f32; 2] {
        let frame = self.binding.frames[index];
        self.process(&frame, 0., &frame, RATE)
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
        }
        self.expected = first + (out.len() / 2) as i64;
        let target = self.binding.mix;
        // The original recording is already decoded. Do not run the full DSP
        // indefinitely when the mix is neutral or Original has faded in.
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
            if pos < 0. || pos >= self.binding.frames.len() as f64 {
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
            let a = self.binding.frames[i];
            let b = self.binding.frames.get(i + 1).copied().unwrap_or(a);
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
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audit42_stem_tail_never_leaks_original_after_a_rate_rounding_difference() {
        let mut bus = Processor::new(Binding {
            key: 2,
            frames: Arc::new(vec![[0; 12]; 44100]),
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
            frames: Arc::new(frames),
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
}
