//! A streaming Matroska subset for one ffmpeg stdin. No seeking, files or
//! second audio connection. Every known-length cluster contains one raw RGBA or NV12
//! frame and exactly its span of stereo PCM. See RFC 9559 and Matroska's
//! V_UNCOMPRESSED / A_PCM/FLOAT/IEEE mappings.
use super::media::Fps;
use stage_gpu::ReadbackFormat;
use std::io::{self, Write};

fn width(len: usize) -> usize {
    // An all-ones payload is EBML's unknown-length marker, not a size.
    (1..=8)
        .find(|n| (len as u64) < (1_u64 << (7 * n)) - 1)
        .unwrap()
}

fn size(dst: &mut Vec<u8>, len: usize) {
    let n = width(len);
    let marked = (len as u64) | (1_u64 << (7 * n));
    dst.extend_from_slice(&marked.to_be_bytes()[8 - n..]);
}

fn element(dst: &mut Vec<u8>, id: &[u8], bytes: &[u8]) {
    dst.extend_from_slice(id);
    size(dst, bytes.len());
    dst.extend_from_slice(bytes);
}

fn uint(dst: &mut Vec<u8>, id: &[u8], n: u64) {
    let start = (n.leading_zeros() as usize / 8).min(7);
    element(dst, id, &n.to_be_bytes()[start..]);
}

fn group(dst: &mut Vec<u8>, id: &[u8], fill: impl FnOnce(&mut Vec<u8>)) {
    let mut buf = Vec::new();
    fill(&mut buf);
    element(dst, id, &buf);
}

fn track(dst: &mut Vec<u8>, number: u64, codec: &[u8]) {
    uint(dst, &[0xd7], number);
    uint(dst, &[0x73, 0xc5], number);
    uint(dst, &[0x83], number); // Track 1 is video (1), track 2 is audio (2).
    uint(dst, &[0x9c], 0);
    element(dst, &[0x86], codec);
}

fn header([w, h]: [usize; 2], rate: u32, fps: Fps, format: ReadbackFormat) -> Vec<u8> {
    let mut buf = Vec::with_capacity(256);
    group(&mut buf, &[0x1a, 0x45, 0xdf, 0xa3], |d| {
        uint(d, &[0x42, 0x86], 1);
        uint(d, &[0x42, 0xf7], 1);
        uint(d, &[0x42, 0xf2], 4);
        uint(d, &[0x42, 0xf3], 8);
        element(d, &[0x42, 0x82], b"matroska");
        uint(d, &[0x42, 0x87], 4);
        uint(d, &[0x42, 0x85], 2);
    });
    // Unknown-length Segment. This also works across the 4 GiB boundary.
    buf.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0xff]);
    group(&mut buf, &[0x15, 0x49, 0xa9, 0x66], |d| {
        uint(d, &[0x2a, 0xd7, 0xb1], 1000); // 1 microsecond per tick
        element(d, &[0x4d, 0x80], b"V-Rust");
        element(d, &[0x57, 0x41], b"V-Rust");
    });
    group(&mut buf, &[0x16, 0x54, 0xae, 0x6b], |tracks| {
        group(tracks, &[0xae], |d| {
            track(d, 1, b"V_UNCOMPRESSED");
            let duration =
                (u64::from(fps.den) * 1_000_000_000 + u64::from(fps.num / 2)) / u64::from(fps.num);
            uint(d, &[0x23, 0xe3, 0x83], duration);
            group(d, &[0xe0], |v| {
                uint(v, &[0xb0], w as u64);
                uint(v, &[0xba], h as u64);
                let fourcc = match format {
                    ReadbackFormat::Rgba => b"RGBA",
                    ReadbackFormat::Nv12 => b"NV12",
                };
                element(v, &[0x2e, 0xb5, 0x24], fourcc);
            });
        });
        group(tracks, &[0xae], |d| {
            track(d, 2, b"A_PCM/FLOAT/IEEE");
            group(d, &[0xe1], |a| {
                uint(a, &[0x9f], 2);
                element(a, &[0xb5], &f64::from(rate).to_be_bytes());
                uint(a, &[0x62, 0x64], 32);
            });
        });
    });
    buf
}

fn block_header(dst: &mut Vec<u8>, track: u8, len: usize) {
    dst.push(0xa3); // SimpleBlock
    size(dst, len + 4);
    dst.extend_from_slice(&[0x80 | track, 0, 0, 0x80]); // zero relative time, independent
}

fn samples(frame: u64, rate: u32, fps: Fps) -> u64 {
    (u128::from(frame) * u128::from(rate) * u128::from(fps.den) / u128::from(fps.num)) as u64
}

pub(super) struct Mux<W> {
    output: W,
    fps: Fps,
    rate: u32,
    video_bytes: usize,
    frame: u64,
    buffer: Vec<u8>,
}

impl<W: Write> Mux<W> {
    #[cfg(test)]
    fn new(output: W, size: [usize; 2], rate: u32, fps: Fps) -> io::Result<Self> {
        Self::with_format(output, size, rate, fps, ReadbackFormat::Rgba)
    }

    pub fn with_format(
        mut output: W,
        [w, h]: [usize; 2],
        rate: u32,
        fps: Fps,
        format: ReadbackFormat,
    ) -> io::Result<Self> {
        if !(1..=16384).contains(&w)
            || !(1..=16384).contains(&h)
            || !(8000..=768000).contains(&rate)
            || fps.den == 0
            || !(1.0..=1000.).contains(&fps.as_f64())
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let video_bytes = match format {
            ReadbackFormat::Rgba => w * h * 4,
            ReadbackFormat::Nv12 if w.is_multiple_of(2) && h.is_multiple_of(2) => w * h * 3 / 2,
            ReadbackFormat::Nv12 => return Err(io::ErrorKind::InvalidInput.into()),
        };
        output.write_all(&header([w, h], rate, fps, format))?;
        Ok(Self {
            output,
            fps,
            rate,
            video_bytes,
            frame: 0,
            buffer: Vec::with_capacity(64),
        })
    }

    pub fn audio_len(&self) -> usize {
        let begin = samples(self.frame, self.rate, self.fps);
        let end = samples(self.frame + 1, self.rate, self.fps);
        (end - begin) as usize * 2
    }

    pub fn push(&mut self, video: &[u8], audio: &[f32]) -> io::Result<()> {
        if video.len() != self.video_bytes || audio.len() != self.audio_len() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let b = &mut self.buffer;
        b.clear();
        let us = (u128::from(self.frame) * u128::from(self.fps.den) * 1_000_000
            + u128::from(self.fps.num / 2))
            / u128::from(self.fps.num);
        let pcm: &[u8] = bytemuck::cast_slice(audio);
        let bytes = |n| 1 + width(n + 4) + 4 + n;
        // Timestamp is an 8-byte unsigned integer. Its ID and length add 2 bytes.
        b.extend_from_slice(&[0x1f, 0x43, 0xb6, 0x75]);
        size(b, 10 + bytes(video.len()) + bytes(pcm.len()));
        element(b, &[0xe7], &(us as u64).to_be_bytes());
        block_header(b, 1, video.len());
        self.output.write_all(b)?;
        self.output.write_all(video)?;
        b.clear();
        block_header(b, 2, pcm.len());
        self.output.write_all(b)?;
        self.output.write_all(pcm)?;
        self.frame += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_sizes_never_alias_unknown_length() {
        for (n, expected) in [
            (0, vec![0x80]),
            (126, vec![0xfe]),
            (127, vec![0x40, 0x7f]),
            (16382, vec![0x7f, 0xfe]),
            (16383, vec![0x20, 0x3f, 0xff]),
        ] {
            let mut bytes = Vec::new();
            size(&mut bytes, n);
            assert_eq!(bytes, expected);
        }
    }

    #[test]
    fn sample_clock_has_no_fractional_drift() {
        for rate in [44100, 48000, 96000] {
            for fps in [
                Fps::new(25, 1),
                Fps::new(30000, 1001),
                Fps::new(60000, 1001),
            ] {
                let n = u64::from(fps.num) * 60;
                assert_eq!(
                    samples(n, rate, fps),
                    60 * u64::from(fps.den) * u64::from(rate)
                );
                let last = 8 * 3600 * u64::from(fps.num) / u64::from(fps.den);
                let scaled = u128::from(last) * u128::from(rate) * u128::from(fps.den);
                assert!(
                    scaled - u128::from(samples(last, rate, fps)) * u128::from(fps.num)
                        < u128::from(fps.num)
                );
            }
        }
    }

    #[test]
    fn nv12_requires_even_size_and_exact_plane_lengths() {
        let start = |size| {
            Mux::with_format(
                Vec::new(),
                size,
                48000,
                Fps::default(),
                ReadbackFormat::Nv12,
            )
        };
        assert!(start([4, 3]).is_err());
        assert!(start([3, 4]).is_err());
        let mut w = start([4, 2]).unwrap();
        let pcm = vec![0.; w.audio_len()];
        assert!(w.push(&[0; 32], &pcm).is_err());
        assert!(w.push(&[0; 11], &pcm).is_err());
        w.push(&[0; 12], &pcm).unwrap();
        assert!(w.output.windows(4).any(|part| part == b"NV12"));
    }

    #[test]
    fn interrupted_writes_never_report_a_completed_packet() {
        let fps = Fps::new(30000, 1001);
        let size = [2, 1];
        let header_bytes = header(size, 48000, fps, ReadbackFormat::Rgba).len();
        // Trailing slice implements Write and returns WriteZero when full.
        // Cover a short header, interrupted picture, and interrupted PCM.
        for extra in [0, 3, 24, 50, 1024] {
            let mut bytes = vec![0u8; header_bytes + extra];
            let mut mux = Mux::new(bytes.as_mut_slice(), size, 48000, fps).unwrap();
            let pcm = vec![0.; mux.audio_len()];
            let err = mux.push(&[0; 8], &pcm).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::WriteZero);
            assert_eq!(mux.frame, 0);
            assert_eq!(mux.audio_len(), pcm.len());
        }
    }

    #[test]
    fn incomplete_packet_never_advances_either_track() {
        let mut w = Mux::new(Vec::new(), [1, 1], 48000, Fps::new(30000, 1001)).unwrap();
        let start = w.output.len();
        assert_eq!(w.audio_len(), 3202);
        assert!(w.push(&[0; 3], &[0.; 3202]).is_err());
        assert!(w.push(&[0; 4], &[0.; 3201]).is_err());
        assert_eq!(w.output.len(), start);
        w.push(&[1, 2, 3, 255], &[0.; 3202]).unwrap();
        assert_eq!(w.frame, 1);
        assert_eq!(w.audio_len(), 3204);
        assert!(Mux::new(Vec::new(), [0, 1], 48000, Fps::default()).is_err());
    }

    #[test]
    #[ignore = "requires local ffmpeg"]
    fn ffmpeg_reads_interleaved_pixels_and_pcm_exactly() {
        use std::process::Stdio;
        use std::thread;
        for (size, format) in [
            ([17, 9], ReadbackFormat::Rgba),
            ([20, 10], ReadbackFormat::Nv12),
        ] {
            let mut w =
                Mux::with_format(Vec::new(), size, 44100, Fps::new(60000, 1001), format).unwrap();
            let mut all_video = Vec::new();
            let mut all_audio = Vec::new();
            for i in 0..80_usize {
                let rgba = (0..w.video_bytes)
                    .map(|v| (v * 31 + i) as u8)
                    .collect::<Vec<_>>();
                let pcm = (0..w.audio_len())
                    .map(|v| ((v + 13 * i) % 255) as f32 / 256. - 0.5)
                    .collect::<Vec<_>>();
                w.push(&rgba, &pcm).unwrap();
                all_video.extend_from_slice(&rgba);
                all_audio.extend_from_slice(bytemuck::cast_slice::<f32, u8>(&pcm));
            }
            for (map, format, bytes) in
                [("0:v", "rawvideo", all_video), ("0:a", "f32le", all_audio)]
            {
                let mut proc = super::super::media::command("ffmpeg")
                    .args([
                        "-f", "matroska", "-i", "pipe:0", "-map", map, "-c", "copy", "-f", format,
                        "pipe:1",
                    ])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap();
                let mut stdin = proc.stdin.take().unwrap();
                let input = w.output.clone();
                let feed = thread::spawn(move || stdin.write_all(&input));
                let out = proc.wait_with_output().unwrap();
                feed.join().unwrap().unwrap();
                assert!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                assert_eq!(out.stdout.len(), bytes.len());
                assert!(out.stdout == bytes, "raw {format} data changed");
            }
        }
    }
}
