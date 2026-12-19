//! Exact 960×960 to 160×96 triangle reduction for the album glow.
//! Accumulate vertically in source order, then horizontally, rounding
//! only once. Store one row of floating point pixels instead of 96.
use image::RgbaImage;

use super::grooves::SIDE;
const WIDTH: usize = 160;
const HEIGHT: usize = 96;
const ROW: usize = SIDE * 4;

// Three kernels per axis: first pixel, interior pixels and last pixel.
// At these exact even scale factors all interior samples have the same
// fractional offsets. Only the two edges have truncated support.
struct Axis<const LEN: usize> {
    count: usize,
    weights: [[f32; LEN]; 3],
}
impl<const LEN: usize> Axis<LEN> {
    fn new(count: usize) -> Self {
        let scale = LEN / 2;
        assert!(scale.is_multiple_of(2) && scale * count == SIDE);
        let mut weights = [[0.; LEN]; 3];
        for (row, i) in weights.iter_mut().zip([0, 1, count - 1]) {
            let center = i * scale + scale / 2;
            let start = center.saturating_sub(scale);
            let end = (center + scale).min(SIDE);
            let mut sum = 0.;
            for (dst, x) in row.iter_mut().zip(start..end) {
                *dst = 1. - ((x as f32 - (center as f32 - 0.5)) / scale as f32).abs();
                sum += *dst;
            }
            for value in row {
                *value /= sum;
            }
        }
        Self { count, weights }
    }
    fn sample(&self, index: usize) -> (usize, &[f32]) {
        let start = (index * (LEN / 2)).saturating_sub(LEN / 4);
        let edge = LEN - LEN / 4;
        match index {
            0 => (0, &self.weights[0][..edge]),
            i if i == self.count - 1 => (start, &self.weights[2][..edge]),
            _ => (start, &self.weights[1]),
        }
    }
}
const _: () = assert!(ROW.is_multiple_of(64));

#[inline(always)]
fn triangle(source: &[u8]) -> RgbaImage {
    let mut result = RgbaImage::new(WIDTH as u32, HEIGHT as u32);
    let vertical = Axis::<{ 2 * SIDE / HEIGHT }>::new(HEIGHT);
    let horizontal = Axis::<{ 2 * SIDE / WIDTH }>::new(WIDTH);
    let rows = source.as_chunks::<ROW>().0;
    for (y, out) in result.as_mut().chunks_exact_mut(WIDTH * 4).enumerate() {
        let mut line = [0.; ROW];
        let (start, weights) = vertical.sample(y);
        // Accumulate 16 pixels at a time to keep their sums in registers.
        for (tile, dst) in line.as_chunks_mut::<64>().0.iter_mut().enumerate() {
            let mut values = [0f32; 64];
            for (&w, row) in weights.iter().zip(&rows[start..]) {
                for (v, &p) in values.iter_mut().zip(&row.as_chunks::<64>().0[tile]) {
                    *v += p as f32 * w;
                }
            }
            *dst = values;
        }
        for (x, p) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (left, weights) = horizontal.sample(x);
            let mut sum = [0.; 4];
            for (&w, pixel) in weights.iter().zip(&line.as_chunks::<4>().0[left..]) {
                for (dst, &value) in sum.iter_mut().zip(pixel) {
                    *dst += value * w;
                }
            }
            *p = sum.map(|v| v.round() as u8);
        }
    }
    result
}

// LLVM can widen the vertical sums on AVX2 CPUs without changing
// the accumulation order within a channel. Use the same code on both paths.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn wide(pixels: &[u8]) -> RgbaImage {
    triangle(pixels)
}

pub(super) fn resize(pixels: &[u8]) -> RgbaImage {
    assert_eq!(pixels.len(), SIDE * ROW);
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU and operating system have AVX2 support.
        return unsafe { wide(pixels) };
    }
    triangle(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::imageops::FilterType;

    #[test]
    fn full_cover_reduction_matches_triangle_including_alpha_and_edges() {
        let mut seed = 0xd1cc_e601u32;
        let mut pixels = RgbaImage::new(SIDE as u32, SIDE as u32);
        for k in 0..8 {
            for (i, v) in pixels.as_mut().iter_mut().enumerate() {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *v = match k {
                    0 => 255,
                    1 => [0, 1, 127, 253][i % 4],
                    2 => {
                        if i & 4 == 0 {
                            0
                        } else {
                            255
                        }
                    }
                    3 => {
                        if i % ROW < 4 || i % ROW >= ROW - 4 || i < ROW || i >= (SIDE - 1) * ROW {
                            255
                        } else {
                            0
                        }
                    }
                    4 => (i / ROW) as u8,
                    5 => (i / 4) as u8,
                    6 => ((seed >> 29) as u8) * 35,
                    _ => (seed >> 24) as u8,
                }
            }
            let expected =
                image::imageops::resize(&pixels, WIDTH as u32, HEIGHT as u32, FilterType::Triangle);
            for actual in [triangle(pixels.as_raw()), resize(pixels.as_raw())] {
                if let Some(i) = expected
                    .as_raw()
                    .iter()
                    .zip(actual.as_raw())
                    .position(|(a, b)| a != b)
                {
                    panic!(
                        "case {k}, byte {i}: {} vs {}",
                        actual.as_raw()[i],
                        expected.as_raw()[i]
                    );
                }
            }
        }
    }
}
