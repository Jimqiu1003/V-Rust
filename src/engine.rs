//! Shared by preview, program, standby and all four overlay decks.
//! An egui handle gives a GPU frame exactly the same lifetime as a still.
use crate::media::{self, Fps, Matrix, Policy};
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};
use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureId};
use stage_gpu::{Device, Reader, VideoFrame};
use std::sync::Arc;
use std::{cell::RefCell, collections::HashMap, path::Path, thread};

#[derive(Default)]
struct Link {
    device: Option<Device>,
    pending: HashMap<TextureId, VideoFrame>,
}
thread_local! {static LINK:RefCell<Link>=RefCell::default();}
pub struct Connection;
impl Connection {
    pub fn install(device: Device) -> Self {
        LINK.with_borrow_mut(|link| link.device = Some(device));
        Self
    }
    pub fn drain(&self) -> HashMap<TextureId, VideoFrame> {
        LINK.with_borrow_mut(|link| std::mem::take(&mut link.pending))
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        LINK.with_borrow_mut(|link| *link = Link::default());
    }
}
pub fn active() -> bool {
    LINK.with_borrow(|link| link.device.is_some())
}

/// Keep one CPU upload buffer per active RGB decoder. Never overwrite a
/// texture delta still owned by egui or a frame held by another viewport.
#[derive(Default)]
pub struct Upload(Option<Arc<ColorImage>>);
impl Upload {
    fn prepare(&mut self, size: [usize; 2], rgb: &[u8]) -> Arc<ColorImage> {
        if let Some(buffer) = self.0.as_mut()
            && let Some(image) = Arc::get_mut(buffer)
            && image.size == size
        {
            stage_gpu::expand_rgb(&mut image.pixels, rgb);
            return buffer.clone();
        }
        let image = Arc::new(ColorImage::from_rgb(size, rgb));
        self.0 = (image.pixels.len() <= 4096 * 2160).then(|| image.clone());
        image
    }
}

pub enum Frame {
    Gpu(VideoFrame),
    Rgb(media::Rgb),
}
impl Frame {
    pub fn publish(
        self,
        ctx: &Context,
        slot: &mut Option<TextureHandle>,
        size: [usize; 2],
        upload: &mut Upload,
    ) {
        match self {
            Frame::Gpu(frame) => {
                // No placeholder pixels are drawn. Native textures replace
                // this allocation before any viewport consumes the mesh.
                let handle = slot.get_or_insert_with(|| {
                    media::texture(ctx, ColorImage::new([1, 1], Color32::BLACK))
                });
                LINK.with_borrow_mut(|link| link.pending.insert(handle.id(), frame));
            }
            Frame::Rgb(rgb) => {
                let image = upload.prepare(size, &rgb);
                if let Some(f) = slot {
                    f.set(image, eframe::egui::TextureOptions::LINEAR);
                } else {
                    *slot = Some(ctx.load_texture(
                        "source",
                        image,
                        eframe::egui::TextureOptions::LINEAR,
                    ))
                }
            }
        }
    }
}

pub enum Stream {
    Pipe(media::Frames),
    Native(Receiver<Frame>),
}
impl Stream {
    pub fn open(
        path: &Path,
        at: f64,
        looped: bool,
        size: [usize; 2],
        fps: Fps,
        matrix: Option<Matrix>,
    ) -> Self {
        let device = LINK.with_borrow(|link| link.device.clone());
        let Some((gpu, matrix)) = device
            .zip(matrix)
            .filter(|_| Policy::current() != Policy::Software)
        else {
            return Self::Pipe(media::video(path, at, looped, size, fps));
        };
        let path = path.to_owned();
        let (tx, rx) = bounded(3);
        thread::spawn(move || {
            let _task = stage_gpu::PlaybackTask::enter();
            let mut resume = at;
            let mut playing = || -> Result<(), String> {
                let mut reader =
                    Reader::open(&gpu, &path, size.map(|s| s as u32), matrix == Matrix::Bt709)
                        .map_err(|e| e.to_string())?;
                let mut first = reader
                    .read()
                    .map_err(|e| e.to_string())?
                    .ok_or("no video samples")?;
                // MP4 edit lists and B-frame reorder can move the decoder's
                // time origin. Sample it once; all seeks use the same epoch.
                let origin = first.timestamp;
                let mut start = at;
                if at > 0. {
                    reader.seek(to_ticks(at)).map_err(|e| e.to_string())?;
                    first = reader
                        .read()
                        .map_err(|e| e.to_string())?
                        .ok_or("empty seek")?;
                }
                loop {
                    let mut next = Some(first);
                    let mut clock = Cadence::new(origin, start, fps);
                    while let Some(frame) = next {
                        match clock.accept(frame.timestamp)? {
                            false => {}
                            true => {
                                if tx.send(Frame::Gpu(frame)).is_err() {
                                    return Ok(());
                                }
                                resume = clock.next_seconds();
                            }
                        }
                        next = reader.read().map_err(|e| e.to_string())?;
                    }
                    if clock.count == 0 {
                        return Err("empty pass".into());
                    }
                    if !looped {
                        return Ok(());
                    }
                    start = 0.;
                    resume = 0.;
                    reader.seek(0).map_err(|e| e.to_string())?;
                    first = reader
                        .read()
                        .map_err(|e| e.to_string())?
                        .ok_or("empty loop")?;
                }
            };
            if playing().is_err() {
                // The original decoder handles codecs, MFT failures, seek
                // offsets and timestamp discontinuities the native path cannot.
                // Resume at the first unsent frame, never replay a queued frame.
                forward(media::video(&path, resume, looped, size, fps), tx)
            }
        });
        Self::Native(rx)
    }
    pub fn try_recv(&self) -> Result<Frame, TryRecvError> {
        match self {
            Self::Pipe(rx) => rx.try_recv().map(Frame::Rgb),
            Self::Native(rx) => rx.try_recv(),
        }
    }
}
fn forward(rx: media::Frames, tx: Sender<Frame>) {
    for frame in rx {
        if tx.send(Frame::Rgb(frame)).is_err() {
            break;
        }
    }
}

fn to_ticks(sec: f64) -> i64 {
    (sec * 10_000_000.).round() as i64
}
struct Cadence {
    origin: i64,
    start: f64,
    fps: Fps,
    count: u64,
}
impl Cadence {
    fn new(origin: i64, start: f64, fps: Fps) -> Self {
        Self {
            origin,
            start,
            fps,
            count: 0,
        }
    }
    fn next_seconds(&self) -> f64 {
        self.start + self.count as f64 / self.fps.as_f64()
    }
    fn accept(&mut self, pts: i64) -> Result<bool, String> {
        let t = pts.saturating_sub(self.origin);
        let delta = t.saturating_sub(to_ticks(self.next_seconds()));
        let half = to_ticks(0.5 / self.fps.as_f64());
        if self.count == 0 && delta < -half {
            return Ok(false);
        }
        if delta.unsigned_abs() > half as u64 {
            return Err("non-CFR sample".into());
        }
        self.count += 1;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_rgb_storage_is_reused_and_held_frames_remain_immutable() {
        let mut upload = Upload::default();
        let first = upload.prepare([1, 1], &[1, 2, 3]);
        let second = upload.prepare([1, 1], &[4, 5, 6]);
        assert_ne!(first.pixels.as_ptr(), second.pixels.as_ptr());
        let saved = second.pixels.as_ptr();
        drop(second);
        let third = upload.prepare([1, 1], &[7, 8, 9]);
        assert_eq!(saved, third.pixels.as_ptr());
        assert_eq!(first.pixels[0], Color32::from_rgb(1, 2, 3));
        assert_eq!(third.pixels[0], Color32::from_rgb(7, 8, 9));
        drop(third);
        let resized = upload.prepare([2, 1], &[7, 8, 9, 10, 11, 12]);
        assert_eq!(resized.pixels[1], Color32::from_rgb(10, 11, 12));
    }
    #[test]
    fn seek_discards_preroll_and_preserves_ntsc_phase() {
        let fps = Fps::new(30000, 1001);
        let mut c = Cadence::new(667333, 1.5015, fps);
        assert_eq!(c.accept(667333), Ok(false));
        for i in 45..=18000 {
            assert_eq!(c.accept(667333 + i * 10_010_000 / 30), Ok(true));
        }
        assert!(c.accept(100).is_err());
        assert_eq!(c.count, 17956);
    }
}
