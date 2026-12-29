//! Byte-space slide crossfade. Match the scalar truncation, including
//! unchanged pixels, rather than quantizing the transition clock.
use egui::Color32;

pub fn crossfade(dst: &mut [Color32], src: &[Color32], t: f32) {
    assert_eq!(dst.len(), src.len());
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 is available and slice lengths match.
        unsafe { blend8(dst, src, t) };
        return;
    }
    scalar(dst, src, t);
}
fn scalar(dst: &mut [Color32], src: &[Color32], t: f32) {
    for (a, &b) in dst.iter_mut().zip(src) {
        if *a != b {
            let mix = |x: u8, y: u8| (x as f32 * (1. - t) + y as f32 * t) as u8;
            *a = Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()));
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blend8(dst: &mut [Color32], src: &[Color32], t: f32) {
    use std::arch::x86_64::*;
    let (blocks, tail) = dst.as_chunks_mut::<8>();
    let (other, rest) = src.as_chunks::<8>();
    let fa = _mm256_set1_ps(1. - t);
    let fb = _mm256_set1_ps(t);
    let mask = _mm256_set1_epi32(255);
    for (a, b) in blocks.iter_mut().zip(other) {
        // SAFETY: each block contains exactly 8 four-byte RGBA pixels.
        // Unaligned loads and store stay inside the block.
        unsafe {
            let x = _mm256_loadu_si256(a.as_ptr().cast());
            let y = _mm256_loadu_si256(b.as_ptr().cast());
            let channel = |u, v| {
                let p = _mm256_cvtepi32_ps(_mm256_and_si256(u, mask));
                let q = _mm256_cvtepi32_ps(_mm256_and_si256(v, mask));
                _mm256_cvttps_epi32(_mm256_add_ps(_mm256_mul_ps(p, fa), _mm256_mul_ps(q, fb)))
            };
            let r = channel(x, y);
            let g = channel(_mm256_srli_epi32::<8>(x), _mm256_srli_epi32::<8>(y));
            let blue = channel(_mm256_srli_epi32::<16>(x), _mm256_srli_epi32::<16>(y));
            let rgb = _mm256_or_si256(
                _mm256_or_si256(r, _mm256_slli_epi32::<8>(g)),
                _mm256_or_si256(_mm256_slli_epi32::<16>(blue), _mm256_set1_epi32(-16777216)),
            );
            _mm256_storeu_si256(
                a.as_mut_ptr().cast(),
                _mm256_blendv_epi8(rgb, x, _mm256_cmpeq_epi32(x, y)),
            );
        }
    }
    scalar(tail, rest, t);
}

#[test]
fn matches_scalar_and_tail() {
    let a: Vec<_> = (0..65539)
        .map(|i| Color32::from_rgb(i as u8, (i / 256) as u8, 100))
        .collect();
    let b: Vec<_> = a
        .iter()
        .map(|p| Color32::from_rgb(p.g(), p.r(), 100))
        .collect();
    for i in 0..=17 {
        let t = i as f32 / 17.;
        let mut expected = a.clone();
        let mut got = a.clone();
        scalar(&mut expected, &b, t);
        crossfade(&mut got, &b, t);
        assert_eq!(got, expected);
    }
}
