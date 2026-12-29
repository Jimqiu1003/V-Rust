//! A raw 1080p RGB frame is over 6 MB. Give the reader and FFmpeg room to
//! overlap several blocks without queuing another frame or changing pixels.
use std::{fs::File, os::windows::io::FromRawHandle};
use windows::Win32::{Foundation::HANDLE, System::Pipes::CreatePipe};

/// Non-inheritable handles. Command duplicates only its configured writer
/// into the child. Dropping the parent writer is required to observe EOF.
pub fn decoder_pipe() -> windows::core::Result<(File, File)> {
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    // SAFETY: both out parameters are valid. On success CreatePipe gives
    // exclusive ownership of two separate handles, each adopted exactly once.
    unsafe {
        CreatePipe(&mut read, &mut write, None, 64 * 1024)?;
        Ok((
            File::from_raw_handle(read.0),
            File::from_raw_handle(write.0),
        ))
    }
}

/// FFmpeg emits packed RGB24. Keep every channel byte and insert opaque
/// alpha, including the unaligned tail on odd-width media.
pub fn expand_rgb(dst: &mut [egui::Color32], src: &[u8]) {
    assert_eq!(dst.len().checked_mul(3), Some(src.len()));
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("ssse3") {
        // SAFETY: feature checked above. Only whole 48-byte inputs and
        // the matching whole 64-byte outputs reach the SIMD kernel.
        let (blocks, tail) = src.as_chunks::<48>();
        let (ready, rest) = dst.as_chunks_mut::<16>();
        unsafe { expand_blocks(ready, blocks) };
        expand_tail(rest, tail);
        return;
    }
    expand_tail(dst, src);
}

fn expand_tail(dst: &mut [egui::Color32], src: &[u8]) {
    for (pixel, &[r, g, b]) in dst.iter_mut().zip(src.as_chunks::<3>().0) {
        *pixel = egui::Color32::from_rgb(r, g, b);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn expand_blocks(dst: &mut [[egui::Color32; 16]], src: &[[u8; 48]]) {
    use std::arch::x86_64::*;
    let mask = _mm_setr_epi8(0, 1, 2, -1, 3, 4, 5, -1, 6, 7, 8, -1, 9, 10, 11, -1);
    let alpha = _mm_set1_epi32(0xff00_0000u32 as i32);
    for (to, from) in dst.iter_mut().zip(src) {
        let input = from.as_ptr().cast::<__m128i>();
        let output: &mut [u8; 64] = bytemuck::cast_mut(to);
        let output = output.as_mut_ptr().cast::<__m128i>();
        // SAFETY: the arrays above hold exactly 3 and 4 unaligned vectors.
        // The fourth group uses the last 12 bytes of c, with no overread.
        unsafe {
            let a = _mm_loadu_si128(input);
            let b = _mm_loadu_si128(input.add(1));
            let c = _mm_loadu_si128(input.add(2));
            let groups = [
                a,
                _mm_alignr_epi8::<12>(b, a),
                _mm_alignr_epi8::<8>(c, b),
                _mm_srli_si128::<4>(c),
            ];
            for (index, group) in groups.into_iter().enumerate() {
                let rgba = _mm_or_si128(_mm_shuffle_epi8(group, mask), alpha);
                _mm_storeu_si128(output.add(index), rgba);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    #[test]
    fn unpack_rgb_preserves_every_byte_and_tail() {
        for n in 0..=257 {
            let data: Vec<u8> = (0..n * 3 + 1).map(|i| (i * 131) as u8).collect();
            let mut dst = vec![egui::Color32::TRANSPARENT; n];
            super::expand_rgb(&mut dst, &data[1..]);
            let expected = egui::ColorImage::from_rgb([n, 1], &data[1..]);
            assert_eq!(dst, expected.pixels);
            dst.fill(egui::Color32::TRANSPARENT);
            super::expand_tail(&mut dst, &data[1..]);
            assert_eq!(dst, expected.pixels);
        }
    }

    #[test]
    fn frame_spans_many_blocks_and_writer_close_produces_eof() {
        let (mut reader, mut writer) = super::decoder_pipe().unwrap();
        let frame: Vec<u8> = (0..3 * 641 * 359).map(|i| (i % 251) as u8).collect();
        std::thread::scope(|scope| {
            let sent = &frame;
            scope.spawn(move || writer.write_all(sent).unwrap());
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, frame);
        });
    }
}
