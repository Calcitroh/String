//! Keep the same order of floating-point operations as the scalar tint,
//! including the division by 242 before applying each channel.
pub(super) fn apply(bytes: &mut [u8], tint: [u8; 3]) {
    debug_assert_eq!(bytes.len() % 4, 0);
    let tint = tint.map(f32::from);
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU and operating system have AVX2 support.
        return unsafe { wide(bytes, tint) };
    }
    scalar(bytes, tint);
}

fn scalar(bytes: &mut [u8], [r, g, b]: [f32; 3]) {
    for p in bytes.as_chunks_mut::<4>().0 {
        let v = (0.213 * p[0] as f32 + 0.715 * p[1] as f32 + 0.072 * p[2] as f32) / 242.;
        *p = [(v * r) as u8, (v * g) as u8, (v * b) as u8, p[3]];
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn wide(bytes: &mut [u8], [r, g, b]: [f32; 3]) {
    use std::arch::x86_64::*;
    let (block, tail) = bytes.as_chunks_mut::<32>();
    let byte = _mm256_set1_epi32(255);
    let broadcast = |x| _mm256_set1_ps(x);
    let unpack = |src| _mm256_cvtepi32_ps(_mm256_and_si256(src, byte));
    for part in block {
        let rgb: __m256i = bytemuck::cast(*part);
        let red = _mm256_mul_ps(broadcast(0.213), unpack(rgb));
        let green = _mm256_mul_ps(broadcast(0.715), unpack(_mm256_srli_epi32::<8>(rgb)));
        let blue = _mm256_mul_ps(broadcast(0.072), unpack(_mm256_srli_epi32::<16>(rgb)));
        let brightness = _mm256_div_ps(
            _mm256_add_ps(_mm256_add_ps(red, green), blue),
            broadcast(242.),
        );
        // All products are in 0..=269. Truncate and saturate just like 'as u8'.
        let color = |c| {
            _mm256_min_epi32(
                byte,
                _mm256_cvttps_epi32(_mm256_mul_ps(brightness, broadcast(c))),
            )
        };
        let a = _mm256_and_si256(rgb, _mm256_set1_epi32(0xff000000u32 as i32));
        let rg = _mm256_or_si256(color(r), _mm256_slli_epi32::<8>(color(g)));
        let ba = _mm256_or_si256(a, _mm256_slli_epi32::<16>(color(b)));
        *part = bytemuck::cast(_mm256_or_si256(rg, ba));
    }
    scalar(tail, [r, g, b]);
}

#[cfg(test)]
mod tests {
    use super::*;
    const TINTS: [[u8; 3]; 6] = [
        [236, 238, 242],
        [120, 220, 255],
        [255, 190, 112],
        [1, 254, 0],
        [0, 7, 255],
        [16, 63, 83],
    ];

    fn compare(input: &[u8]) {
        for rgb in TINTS {
            let mut expected = input.to_vec();
            let mut actual = input.to_vec();
            scalar(&mut expected, rgb.map(f32::from));
            apply(&mut actual, rgb);
            if let Some(i) = actual.iter().zip(&expected).position(|(a, b)| a != b) {
                panic!("tint {rgb:?}, byte {i}: {} vs {}", actual[i], expected[i]);
            }
        }
    }

    #[test]
    fn keeps_alpha_and_handles_partial_batches() {
        let pixels: Vec<_> = (0..=255u8)
            .flat_map(|x| [x, x.wrapping_mul(13), 255 - x, x])
            .collect();
        for len in (0..=80).step_by(4) {
            compare(&pixels[..len]);
        }
        compare(&pixels);
        compare(&[255; 64]);
    }

    #[test]
    #[ignore = "all RGB inputs, run with optimized tests"]
    fn every_rgb_color_matches_for_presets_and_custom_tints() {
        let mut input = vec![0; 256 * 256 * 4];
        for red in 0..=255u8 {
            for (i, p) in input.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *p = [red, (i >> 8) as u8, i as u8, red.wrapping_add(i as u8)];
            }
            compare(&input);
        }
    }
}
