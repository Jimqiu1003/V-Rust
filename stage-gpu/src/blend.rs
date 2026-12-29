//! Byte-space slide crossfade. Match the scalar truncation, including
//! unchanged pixels, rather than quantizing the transition clock.
use egui::Color32;

/// Rotate a whole slide using the same inverse transform as the portable path.
/// Returns false when the caller must use the scalar implementation.
pub fn rotate_slide(
    dst: &mut egui::ColorImage,
    backdrop: &egui::ColorImage,
    src: &egui::ColorImage,
    t: f32,
    sin: f32,
    cos: f32,
) -> bool {
    let [w, h] = src.size;
    if dst.size != src.size
        || backdrop.pixels.len() != src.pixels.len()
        || w == 0
        || h == 0
        || w > 16384
        || h > 16384
        || src.pixels.len() != w * h
        || dst.pixels.len() != w * h
        || !t.is_finite()
        || t < 0.0001
        || !(-1.0..=1.0).contains(&sin)
        || !(-1.0..=1.0).contains(&cos)
    {
        return false;
    }
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") && w.is_multiple_of(8) {
        // SAFETY: Complete eight-pixel groups, checked sizes, AVX2 present.
        crate::bands(&mut dst.pixels, w, |first, rows| unsafe {
            let back = &backdrop.pixels[first * w..first * w + rows.len()];
            rotate8(rows, back, first, src, t, sin, cos)
        });
        return true;
    }
    false
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn rotate8(
    dst: &mut [Color32],
    back: &[Color32],
    first: usize,
    src: &egui::ColorImage,
    t: f32,
    sin: f32,
    cos: f32,
) {
    use std::arch::x86_64::*;
    let [w, h] = src.size;
    let (cx, cy) = ((w - 1) as f32 * 0.5, (h - 1) as f32 * 0.5);
    let scale = _mm256_set1_ps(t);
    let zero = _mm256_setzero_si256();
    let width = _mm256_set1_epi32(w as i32);
    let height = _mm256_set1_epi32(h as i32);
    // Rust round() has ties away from zero. Negative coordinates at or
    // below -0.5 must be rejected even when truncation would yield zero.
    let round = |x| {
        let i = _mm256_cvttps_epi32(x);
        let rem = _mm256_sub_ps(x, _mm256_cvtepi32_ps(i));
        let increment = _mm256_cmp_ps::<_CMP_GE_OQ>(rem, _mm256_set1_ps(0.5));
        let rounded = _mm256_sub_epi32(i, _mm256_castps_si256(increment));
        _mm256_or_si256(
            rounded,
            _mm256_castps_si256(_mm256_cmp_ps::<_CMP_LE_OQ>(x, _mm256_set1_ps(-0.5))),
        )
    };
    // Intersect each scanline with both axes of the rotated rectangle.
    // The extra fraction of a pixel absorbs floating-point error. The
    // vector mask still determines exact edge pixels and ties.
    for (i, (row, bg)) in dst
        .chunks_exact_mut(w)
        .zip(back.chunks_exact(w))
        .enumerate()
    {
        let dy = (first + i) as f32 - cy;
        let mut lo = 0.;
        let mut hi = w as f32;
        for (slope, offset, size) in [(cos, dy * sin, w), (-sin, dy * cos, h)] {
            if slope.abs() > 0.00001 {
                let center = cx - offset / slope;
                let radius = (size as f32 * t * 0.5 + 0.03125) / slope.abs();
                lo = f32::max(lo, center - radius);
                hi = f32::min(hi, center + radius);
            }
        }
        if lo > hi {
            row.copy_from_slice(bg);
            continue;
        }
        let left = (lo as usize) / 8;
        let right = (hi as usize + 1).min(w).div_ceil(8);
        row[..left * 8].copy_from_slice(&bg[..left * 8]);
        row[right * 8..].copy_from_slice(&bg[right * 8..]);
        let ys = _mm256_set1_ps(dy * sin);
        let yc = _mm256_set1_ps(dy * cos);
        for (i, pixels) in row.as_chunks_mut::<8>().0[left..right]
            .iter_mut()
            .enumerate()
        {
            let dx = _mm256_add_ps(
                _mm256_set1_ps(((i + left) * 8) as f32 - cx),
                _mm256_setr_ps(0., 1., 2., 3., 4., 5., 6., 7.),
            );
            let x = round(_mm256_add_ps(
                _mm256_set1_ps(cx),
                _mm256_div_ps(
                    _mm256_add_ps(_mm256_mul_ps(dx, _mm256_set1_ps(cos)), ys),
                    scale,
                ),
            ));
            let y = round(_mm256_add_ps(
                _mm256_set1_ps(cy),
                _mm256_div_ps(
                    _mm256_sub_ps(yc, _mm256_mul_ps(dx, _mm256_set1_ps(sin))),
                    scale,
                ),
            ));
            let valid =
                _mm256_and_si256(_mm256_cmpgt_epi32(width, x), _mm256_cmpgt_epi32(height, y));
            let mask = _mm256_andnot_si256(_mm256_cmpgt_epi32(zero, _mm256_or_si256(x, y)), valid);
            let index = _mm256_and_si256(mask, _mm256_add_epi32(_mm256_mullo_epi32(y, width), x));
            // SAFETY: Every index is either zero or y*w+x within the
            // validated image. Color32 is four bytes. Output has 8 pixels.
            unsafe {
                let values = _mm256_i32gather_epi32::<4>(src.pixels.as_ptr().cast(), index);
                if _mm256_movemask_epi8(mask) == -1 {
                    _mm256_storeu_si256(pixels.as_mut_ptr().cast(), values);
                } else {
                    let start = (left + i) * 8;
                    let original = _mm256_loadu_si256(bg[start..start + 8].as_ptr().cast());
                    let result = _mm256_blendv_epi8(original, values, mask);
                    _mm256_storeu_si256(pixels.as_mut_ptr().cast(), result);
                }
            }
        }
    }
}

pub fn over(dst: &mut [Color32], src: &[Color32]) {
    assert_eq!(dst.len(), src.len());
    #[cfg(target_arch = "x86_64")]
    if dst.len() >= 16 && std::is_x86_feature_detected!("avx2") {
        // SAFETY: Equal lengths, AVX2 available, tail handled separately.
        unsafe {
            over8(dst, src);
        }
        return;
    }
    over_scalar(dst, src);
}
fn over_scalar(dst: &mut [Color32], src: &[Color32]) {
    for (d, s) in dst.iter_mut().zip(src) {
        let remain = 255 - s.a() as u16;
        let mix = |a: u8, b: u8| a.saturating_add(((b as u16 * remain + 127) / 255) as u8);
        *d = Color32::from_rgb(mix(s.r(), d.r()), mix(s.g(), d.g()), mix(s.b(), d.b()));
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn over8(dst: &mut [Color32], src: &[Color32]) {
    use std::arch::x86_64::*;
    let (a, tail) = dst.as_chunks_mut::<8>();
    let (b, rest) = src.as_chunks::<8>();
    let z = _mm256_setzero_si256();
    let max = _mm256_set1_epi16(255);
    for (d, s) in a.iter_mut().zip(b) {
        // SAFETY: Each block comprises exactly eight four-byte Color32s.
        unsafe {
            let x = _mm256_loadu_si256(d.as_ptr().cast());
            let y = _mm256_loadu_si256(s.as_ptr().cast());
            let blend = |bg, fg| {
                let alpha = _mm256_shufflehi_epi16::<255>(_mm256_shufflelo_epi16::<255>(fg));
                let product = _mm256_mullo_epi16(bg, _mm256_sub_epi16(max, alpha));
                // Exact rounded division by 255 over [0,65025].
                let biased = _mm256_add_epi16(product, _mm256_set1_epi16(128));
                _mm256_srli_epi16::<8>(_mm256_add_epi16(biased, _mm256_srli_epi16::<8>(biased)))
            };
            let lo = blend(_mm256_unpacklo_epi8(x, z), _mm256_unpacklo_epi8(y, z));
            let hi = blend(_mm256_unpackhi_epi8(x, z), _mm256_unpackhi_epi8(y, z));
            let rgb = _mm256_adds_epu8(y, _mm256_packus_epi16(lo, hi));
            _mm256_storeu_si256(
                d.as_mut_ptr().cast(),
                _mm256_or_si256(rgb, _mm256_set1_epi32(-16777216)),
            );
        }
    }
    over_scalar(tail, rest);
}
#[test]
fn rotate_keeps_uncovered_pixels_and_rejects_invalid_angles() {
    let src = egui::ColorImage::new([128, 32], Color32::WHITE);
    let back = egui::ColorImage::new(src.size, Color32::BLUE);
    let mut dst = egui::ColorImage::new(src.size, Color32::RED);
    assert!(!rotate_slide(&mut dst, &back, &src, 0.5, f32::NAN, 1.));
    if rotate_slide(&mut dst, &back, &src, 0.5, 0., 1.) {
        for y in 0..32 {
            for x in 0..128 {
                let inside = (32..96).contains(&x) && (8..24).contains(&y);
                assert_eq!(
                    dst[(x, y)],
                    if inside {
                        Color32::WHITE
                    } else {
                        Color32::BLUE
                    }
                );
            }
        }
    }
}
#[test]
fn rotate_matches_scalar_with_odd_height() {
    let (w, h) = (160, 91);
    let mut src = egui::ColorImage::new([w, h], Color32::BLACK);
    for (i, c) in src.pixels.iter_mut().enumerate() {
        *c = Color32::from_rgb(i as u8, (i >> 8) as u8, 255);
    }
    for i in 1..100 {
        let t = i as f32 / 100.;
        let (s, c) = ((1. - t) * std::f32::consts::PI).sin_cos();
        let mut dst = egui::ColorImage::new([w, h], Color32::BLACK);
        let backdrop = dst.clone();
        dst.pixels.fill(Color32::RED);
        if !rotate_slide(&mut dst, &backdrop, &src, t, s, c) {
            return;
        }
        let (cx, cy) = (79.5, 45.);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                let a = (cx + (dx * c + dy * s) / t).round() as isize;
                let b = (cy + (dy * c - dx * s) / t).round() as isize;
                let expected = if (a as usize) < w && (b as usize) < h {
                    src[(a as usize, b as usize)]
                } else {
                    Color32::BLACK
                };
                assert_eq!(dst[(x, y)], expected, "{x},{y} {t}");
            }
        }
    }
}
#[test]
fn alpha_matches_byte_composition() {
    let mut a: Vec<_> = (0..65539).map(|i| Color32::from_gray(i as u8)).collect();
    let b: Vec<_> = (0..65539)
        .map(|i| Color32::from_rgba_premultiplied(0, 20, 167, (i / 256) as u8))
        .collect();
    let mut expected = a.clone();
    over_scalar(&mut expected, &b);
    over(&mut a, &b);
    assert_eq!(a, expected);
}
/// Update an image initialized from either endpoint or a previous frame
/// of the same fade. Pixels common to both endpoints already match.
pub fn crossfade_reuse(dst: &mut [Color32], from: &[Color32], src: &[Color32], t: f32) {
    assert_eq!(dst.len(), from.len());
    assert_eq!(dst.len(), src.len());
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 is available and slice lengths match.
        unsafe { blend8(dst, from, src, t) };
        return;
    }
    dst.copy_from_slice(from);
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
unsafe fn blend8(dst: &mut [Color32], from: &[Color32], src: &[Color32], t: f32) {
    use std::arch::x86_64::*;
    // The full image is consumed by the upload thread. Stream whole cache
    // lines without a read-for-ownership of the previous image. Small or
    // unusually aligned slices retain the normal store path.
    let align = dst.as_ptr().align_offset(64);
    let stream = dst.len() >= 32768 && align <= 15;
    let prefix = if stream { align } else { 0 };
    let (head, dst) = dst.split_at_mut(prefix);
    head.copy_from_slice(&from[..prefix]);
    scalar(head, &src[..prefix], t);
    let (from, src) = (&from[prefix..], &src[prefix..]);
    let (blocks, tail) = dst.as_chunks_mut::<8>();
    let (other, rest) = src.as_chunks::<8>();
    let fa = _mm256_set1_ps(1. - t);
    let fb = _mm256_set1_ps(t);
    let mask = _mm256_set1_epi32(255);
    let (orig, orig_tail) = from.as_chunks::<8>();
    for ((a, b), c) in blocks.iter_mut().zip(other).zip(orig) {
        // SAFETY: each block contains exactly 8 four-byte RGBA pixels.
        // Unaligned loads and store stay inside the block.
        unsafe {
            let x = _mm256_loadu_si256(c.as_ptr().cast());
            let y = _mm256_loadu_si256(b.as_ptr().cast());
            let difference = _mm256_xor_si256(x, y);
            if _mm256_testz_si256(difference, difference) != 0 {
                continue;
            }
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
            let result = _mm256_blendv_epi8(rgb, x, _mm256_cmpeq_epi32(x, y));
            if stream {
                // SAFETY: the aligned prefix starts a 64-byte line and
                // each following vector is exactly 32 bytes.
                _mm256_stream_si256(a.as_mut_ptr().cast(), result);
            } else {
                _mm256_storeu_si256(a.as_mut_ptr().cast(), result);
            }
        }
    }
    if stream {
        _mm_sfence();
    }
    tail.copy_from_slice(orig_tail);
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
        crossfade_reuse(&mut got, &a, &b, t);
        assert_eq!(got, expected);
    }
}
#[test]
fn repeated_fade_preserves_shared_regions() {
    let a = vec![Color32::from_gray(197); 80001];
    let mut b = a.clone();
    b[101..20004].fill(Color32::from_rgb(44, 55, 66));
    b[40117] = Color32::WHITE;
    let mut actual = b.clone();
    for t in [0.2, 0.65, 0.37, 0.99] {
        let mut expected = a.clone();
        scalar(&mut expected, &b, t);
        crossfade_reuse(&mut actual, &a, &b, t);
        assert_eq!(expected, actual);
    }
}
