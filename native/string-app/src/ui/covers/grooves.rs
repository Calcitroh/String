//! The 960 px record is lit on a fixed grid. Keep exact output bytes,
//! including where a small change in the highlight crosses an integer.
pub(super) const SIDE: usize = 960;

#[cfg(target_arch = "x86_64")]
mod avx2;

fn coordinate(i: usize) -> f32 {
    (i as f32 + 0.5) * 2. / SIDE as f32 - 1.
}

// A square of a grid coordinate and the sum of two squares fit in f64.
// All radii are small and finite. No rescaling for overflow is needed.
fn radius(x: f32, y: f32) -> f32 {
    let (x, y) = (f64::from(x), f64::from(y));
    (x * x + y * y).sqrt() as f32
}
fn gain(r: f32) -> f32 {
    let groove = ((r * 49.).fract() - 0.78).abs();
    let edge = ((r - 0.65) / 0.35).clamp(0., 1.);
    (1. - 0.13 * (1. - (groove / 0.17).min(1.))) * (1. - 0.22 * edge * edge)
}
fn original(x: f32, y: f32) -> f32 {
    (2. * y.atan2(x) - 0.4).cos().max(0.).powi(4) * 7.
}
fn highlight(x: f32, y: f32) -> f32 {
    // cos(2θ - 0.4) by the double-angle identities. The even grid has
    // no pixel centered at the origin.
    let (xx, yy) = (x * x, y * y);
    let n = (xx - yy) * 0.4f32.cos() + (2. * x * y) * 0.4f32.sin();
    (n / (xx + yy)).max(0.).powi(4) * 7.
}

// The largest difference before the byte conversion is below 0.00005 on
// this grid. Re-evaluate any channel close enough to round differently.
// Negative highlights clamp to exactly zero in both calculations.
const GUARD: f32 = 0.00025;
fn near_integer(v: f32) -> bool {
    (v - v.round_ties_even()).abs() < GUARD
}

fn light(rgb: [u8; 3], x: f32, y: f32) -> [u8; 3] {
    let g = gain(radius(x, y));
    let h = highlight(x, y);
    let base = rgb.map(|c| c as f32 * g);
    let c = base.map(|v| v + h);
    if h > 0. && (near_integer(c[0]) | near_integer(c[1]) | near_integer(c[2])) {
        let exact = original(x, y);
        base.map(|v| (v + exact) as u8)
    } else {
        c.map(|v| v as u8)
    }
}

pub(super) fn apply(pixels: &mut [u8]) {
    debug_assert_eq!(pixels.len(), SIDE * SIDE * 4);
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU and operating system have AVX2 support.
        return unsafe { avx2::apply(pixels) };
    }
    apply_scalar(pixels);
}

fn apply_scalar(pixels: &mut [u8]) {
    let coordinates: [f32; SIDE] = std::array::from_fn(coordinate);
    for (row, &y) in pixels.chunks_exact_mut(SIDE * 4).zip(&coordinates) {
        for (pixel, &x) in row.chunks_exact_mut(4).zip(&coordinates) {
            let rgb = light([pixel[0], pixel[1], pixel[2]], x, y);
            pixel[..3].copy_from_slice(&rgb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(level: u8) {
        let mut pixels = vec![0; SIDE * SIDE * 4];
        for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
            let x = i as u8;
            p.copy_from_slice(&[level, level.wrapping_add(x), level.wrapping_mul(137), x]);
        }
        let mut reference = pixels.clone();
        apply_scalar(&mut reference);
        apply(&mut pixels);
        if let Some(i) = pixels.iter().zip(&reference).position(|(a, b)| a != b) {
            panic!("level {level}, byte {i}: {} vs {}", pixels[i], reference[i]);
        }
    }

    #[test]
    fn selected_implementation_keeps_lighting_and_alpha() {
        for level in [0, 1, 37, 128, 239, 254, 255] {
            compare(level);
        }
    }

    #[test]
    #[ignore = "full comparison of dispatched and scalar lighting, run optimized"]
    fn dispatched_lighting_matches_all_channels_and_positions() {
        for level in 0..=255 {
            compare(level);
        }
    }

    #[test]
    fn full_grid_preserves_radii_and_bounds_highlights() {
        for y in (0..SIDE).map(coordinate) {
            for x in (0..SIDE).map(coordinate) {
                assert_eq!(radius(x, y), x.hypot(y));
                let (h, exact) = (highlight(x, y), original(x, y));
                assert!((h - exact).abs() < GUARD * 0.1);
                if h == 0. {
                    assert_eq!(exact, 0.);
                }
            }
        }
    }

    #[test]
    #[ignore = "exhaustive record lighting equivalence, run optimized"]
    fn all_colors_on_every_pixel() {
        let mut max_error = 0.0f32;
        for y in (0..SIDE).map(coordinate) {
            for x in (0..SIDE).map(coordinate) {
                let g = gain(x.hypot(y));
                let (h, exact) = (highlight(x, y), original(x, y));
                // A second or third channel can only force the exact branch.
                // The same-channel case is the one that must stand alone.
                for c in 0..=255u8 {
                    let old = c as f32 * g + exact;
                    let fast = c as f32 * g + h;
                    max_error = max_error.max((old - fast).abs());
                    let out = light([c; 3], x, y);
                    assert_eq!(out, [old as u8; 3], "x={x} y={y} channel={c}");
                }
            }
        }
        assert!(max_error < GUARD / 4.);
        println!(
            "checked {} colors; max before conversion {max_error}",
            SIDE * SIDE * 256
        );
    }
}
