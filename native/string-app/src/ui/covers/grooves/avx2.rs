//! Eight pixels per step. Follow the scalar operations in grooves.rs in
//! the same order, including the double precision radius and the check
//! for highlights close enough to an integer to require the exact path.
use super::{GUARD, SIDE, coordinate, light};
use std::arch::x86_64::*;

const _: () = assert!(SIDE % 8 == 0);

#[target_feature(enable = "avx2")]
fn radii(x: __m256, y2: __m256d) -> __m256 {
    // The square root is the only step that needs double precision.
    let half = |a: __m128| {
        let x = _mm256_cvtps_pd(a);
        _mm256_cvtpd_ps(_mm256_sqrt_pd(_mm256_add_pd(_mm256_mul_pd(x, x), y2)))
    };
    let left = half(_mm256_castps256_ps128(x));
    let right = half(_mm256_extractf128_ps::<1>(x));
    _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(left), right)
}

#[target_feature(enable = "avx2")]
fn gain(r: __m256) -> __m256 {
    let v = |n| _mm256_set1_ps(n);
    let one = v(1.);
    let scaled = _mm256_mul_ps(r, v(49.));
    let frac = _mm256_sub_ps(scaled, _mm256_floor_ps(scaled));
    let groove = _mm256_andnot_ps(v(-0.), _mm256_sub_ps(frac, v(0.78)));
    let line = _mm256_sub_ps(one, _mm256_min_ps(one, _mm256_div_ps(groove, v(0.17))));
    let base = _mm256_sub_ps(one, _mm256_mul_ps(v(0.13), line));
    let edge = _mm256_div_ps(_mm256_sub_ps(r, v(0.65)), v(0.35));
    let edge = _mm256_min_ps(one, _mm256_max_ps(v(0.), edge));
    let dark = _mm256_mul_ps(_mm256_mul_ps(v(0.22), edge), edge);
    _mm256_mul_ps(base, _mm256_sub_ps(one, dark))
}

#[target_feature(enable = "avx2")]
fn highlight(x: __m256, y: __m256) -> __m256 {
    let v = |n| _mm256_set1_ps(n);
    let xx = _mm256_mul_ps(x, x);
    let yy = _mm256_mul_ps(y, y);
    let a = _mm256_mul_ps(_mm256_sub_ps(xx, yy), v(0.4f32.cos()));
    let b = _mm256_mul_ps(_mm256_mul_ps(_mm256_add_ps(x, x), y), v(0.4f32.sin()));
    let h = _mm256_div_ps(_mm256_add_ps(a, b), _mm256_add_ps(xx, yy));
    let h = _mm256_max_ps(v(0.), h);
    let h2 = _mm256_mul_ps(h, h);
    _mm256_mul_ps(_mm256_mul_ps(h2, h2), v(7.))
}

#[target_feature(enable = "avx2")]
fn channel(input: __m256i, g: __m256, h: __m256) -> (__m256i, __m256) {
    let byte = _mm256_set1_epi32(255);
    let raw = _mm256_cvtepi32_ps(_mm256_and_si256(input, byte));
    let c = _mm256_add_ps(_mm256_mul_ps(raw, g), h);
    let integer = _mm256_round_ps::<{ _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC }>(c);
    let distance = _mm256_andnot_ps(_mm256_set1_ps(-0.), _mm256_sub_ps(c, integer));
    // Nonnegative, finite intensities. Like "as u8", truncate and cap at 255.
    let rgb = _mm256_min_epi32(_mm256_cvttps_epi32(c), byte);
    (rgb, distance)
}

#[target_feature(enable = "avx2")]
pub(super) fn apply(pixels: &mut [u8]) {
    let coordinates: [f32; SIDE] = std::array::from_fn(coordinate);
    for (row, &y) in pixels.chunks_exact_mut(SIDE * 4).zip(&coordinates) {
        let fy = _mm256_set1_ps(y);
        let y2 = _mm256_set1_pd(f64::from(y) * f64::from(y));
        for (chunk, xs) in row
            .as_chunks_mut::<32>()
            .0
            .iter_mut()
            .zip(coordinates.as_chunks::<8>().0)
        {
            let x: __m256 = bytemuck::cast(*xs);
            let g = gain(radii(x, y2));
            let h = highlight(x, fy);
            let bytes = *chunk;
            let packed: __m256i = bytemuck::cast(bytes);
            let (r, dr) = channel(packed, g, h);
            let (green, dg) = channel(_mm256_srli_epi32::<8>(packed), g, h);
            let (b, db) = channel(_mm256_srli_epi32::<16>(packed), g, h);
            let a = _mm256_and_si256(packed, _mm256_set1_epi32(0xff000000u32 as i32));
            let rg = _mm256_or_si256(r, _mm256_slli_epi32::<8>(green));
            let ba = _mm256_or_si256(a, _mm256_slli_epi32::<16>(b));
            *chunk = bytemuck::cast(_mm256_or_si256(rg, ba));

            let distance = _mm256_min_ps(dr, _mm256_min_ps(dg, db));
            let near = _mm256_cmp_ps::<_CMP_LT_OQ>(distance, _mm256_set1_ps(GUARD));
            let lit = _mm256_cmp_ps::<_CMP_GT_OQ>(h, _mm256_setzero_ps());
            let mut mask = _mm256_movemask_ps(_mm256_and_ps(near, lit));
            while mask != 0 {
                let i = mask.trailing_zeros() as usize;
                let p = i * 4;
                let input = [bytes[p], bytes[p + 1], bytes[p + 2]];
                chunk[p..p + 3].copy_from_slice(&light(input, xs[i], y));
                mask &= mask - 1;
            }
        }
    }
}
