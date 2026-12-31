//! Shared by preview, program, standby and all four overlay decks.
//! An egui handle gives a GPU frame exactly the same lifetime as a still.
use crate::media::{self, Fps, Matrix, Policy};
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};
use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureId};
use stage_gpu::{Device, Reader, VideoFrame};
use std::sync::Arc;
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    thread,
};

#[derive(Default)]
struct Link {
    device: Option<Device>,
    pending: HashMap<TextureId, VideoFrame>,
}
thread_local! {static LINK:RefCell<Link>=RefCell::default();}
pub struct Connection(HashMap<TextureId, VideoFrame>);
impl Connection {
    pub fn install(device: Device) -> Self {
        LINK.with_borrow_mut(|link| link.device = Some(device));
        Self(HashMap::new())
    }
    /// Swap two small maps rather than reallocating a hash table on every frame.
    pub fn pending(&mut self) -> &mut HashMap<TextureId, VideoFrame> {
        self.0.clear();
        LINK.with_borrow_mut(|link| std::mem::swap(&mut self.0, &mut link.pending));
        &mut self.0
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

// DXGI's budget applies to the process. Only trim optional caches and
// newly opened queues. Never resize a playing stream or reduce resolution.
fn tight(memory: Option<stage_gpu::VideoMemory>) -> bool {
    memory.is_some_and(|m| m.budget > 0 && m.local >= m.budget - m.budget / 20 * 3)
}

pub fn memory_pressure() -> bool {
    LINK.with_borrow(|link| tight(link.device.as_ref().and_then(Device::video_memory)))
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
        let image = Arc::new(media::rgb_image(size, rgb));
        self.0 = (image.pixels.len() <= 4096 * 2160).then(|| image.clone());
        image
    }
}

pub enum Frame {
    Gpu(VideoFrame),
    Uploaded(VideoFrame),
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
            Frame::Gpu(frame) | Frame::Uploaded(frame) => {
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

// The GPU queue can afford more NV12 frames than the RGB recovery path.
// Never let an extra GPU slot grow the CPU pool on a late decoder failure.
fn queue_depths(
    size: [usize; 2],
    fps: Fps,
    policy: Policy,
    memory: Option<stage_gpu::VideoMemory>,
) -> (usize, usize) {
    if tight(memory) {
        return (1, 1);
    }
    if policy == Policy::Software {
        let depth = media::rgb_capacity(size);
        return (depth, depth);
    }
    let rgb = media::lookahead(size, fps);
    let Some(m) = memory.filter(|m| m.budget != 0 && rgb == 1) else {
        return (rgb, rgb);
    };
    // Keep the other half of measured headroom for decoder surfaces, the
    // displayed image and transitions. Three DCI 4K NV12 pictures fit in 40 MiB.
    let spare = (m.budget - m.budget / 20 * 3).saturating_sub(m.local);
    let bytes = (size[0] as u64)
        .saturating_mul(size[1] as u64)
        .saturating_mul(3)
        .div_ceil(2)
        .max(1);
    let slots = ((spare / 2).min(40 << 20) / bytes).clamp(1, 3);
    (slots as usize, rgb)
}

pub enum Stream {
    Pipe(media::Frames),
    Composited {
        frames: Receiver<Frame>,
        retry: media::Frames,
    },
}
impl Stream {
    pub fn open(
        path: &Path,
        at: f64,
        looped: bool,
        size: [usize; 2],
        fps: Fps,
        matrix: Option<Matrix>,
        duration: f64,
    ) -> Self {
        let device = LINK.with_borrow(|link| link.device.clone());
        let Some((gpu, matrix)) = device.zip(matrix) else {
            return Self::Pipe(media::video(path, at, looped, size, fps));
        };
        let policy = Policy::current();
        let (slots, rgb) = queue_depths(size, fps, policy, gpu.video_memory());
        let (tx, frames) = bounded(slots);
        let (fallback, retry) = bounded(rgb);
        let decoder = Decoder {
            gpu,
            path: path.to_owned(),
            size,
            fps,
            looped,
            duration,
            hd: matrix == Matrix::Bt709,
            tx,
        };
        thread::spawn(move || decoder.run(at, policy, fallback));
        Self::Composited { frames, retry }
    }
    pub fn try_recv(&self) -> Result<Frame, TryRecvError> {
        match self {
            Self::Pipe(rx) => rx.try_recv().map(Frame::Rgb),
            Self::Composited { frames, retry } => match frames.try_recv() {
                // A merely empty native queue is not an end-of-stream. Drain
                // every accepted native frame before exposing the RGB tail.
                Err(TryRecvError::Disconnected) => retry.try_recv().map(Frame::Rgb),
                other => other,
            },
        }
    }
}
/// One worker owns both decoder attempts and the ordered handover.
/// Changing preferences affects the next cue, never a playing deck's retry.
struct Decoder {
    gpu: Device,
    path: PathBuf,
    size: [usize; 2],
    fps: Fps,
    looped: bool,
    duration: f64,
    hd: bool,
    tx: Sender<Frame>,
}

impl Decoder {
    fn dimensions(&self) -> [u32; 2] {
        self.size.map(|v| v as u32)
    }

    fn run(self, at: f64, policy: Policy, fallback: Sender<media::Rgb>) {
        let _task = stage_gpu::PlaybackTask::enter();
        let mut resume = at;
        let result = match policy {
            Policy::Software => self.uploaded(&mut resume),
            _ => self.native(&mut resume),
        };
        if result.is_err() {
            // Both readers release their leases and child before retrying
            // on this worker. Resume at the first unsent frame.
            drop(self.tx);
            media::resume_video(
                &self.path,
                resume,
                self.looped,
                self.size,
                self.fps,
                policy,
                |frame| fallback.send(frame).is_ok(),
            );
        }
    }

    /// Manual software mode only uses D3D11 for conversion and compositing.
    fn uploaded(&self, resume: &mut f64) -> Result<(), String> {
        let at = *resume;
        let mut textures = stage_gpu::Nv12::new(&self.gpu, self.dimensions(), self.hd)
            .map_err(|e| e.to_string())?;
        let mut pipe = media::nv12_pipe(&self.path, at, self.looped, self.size, self.fps)
            .ok_or("NV12 decoder unavailable")?;
        let mut bytes = vec![0; self.size[0] * self.size[1] * 3 / 2];
        let mut uploaded = 0_u64;
        while pipe.read_exact(&mut bytes).is_ok() {
            let frame = textures
                .upload(&bytes, to_ticks(*resume))
                .map_err(|e| e.to_string())?;
            if self.tx.send(Frame::Uploaded(frame)).is_err() {
                return Ok(());
            }
            uploaded += 1;
            *resume = after_frame(at, uploaded, self.fps, self.looped, self.duration);
        }
        if uploaded == 0 || self.looped {
            Err("incomplete NV12 stream".into())
        } else {
            Ok(())
        }
    }

    fn native(&self, resume: &mut f64) -> Result<(), String> {
        let at = *resume;
        let mut reader = Reader::open(&self.gpu, &self.path, self.dimensions(), self.hd)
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
            let mut clock = Cadence::new(origin, start, self.fps);
            while let Some(frame) = next {
                match clock.accept(frame.timestamp)? {
                    false => {}
                    true => {
                        if self.tx.send(Frame::Gpu(frame)).is_err() {
                            return Ok(());
                        }
                        *resume = clock.next_seconds();
                    }
                }
                next = reader.read().map_err(|e| e.to_string())?;
            }
            if clock.count == 0 {
                return Err("empty pass".into());
            }
            if !self.looped {
                return Ok(());
            }
            start = 0.;
            *resume = 0.;
            reader.seek(0).map_err(|e| e.to_string())?;
            first = reader
                .read()
                .map_err(|e| e.to_string())?
                .ok_or("empty loop")?;
        }
    }
}

fn after_frame(start: f64, count: u64, fps: Fps, looped: bool, duration: f64) -> f64 {
    let t = start + count as f64 / fps.as_f64();
    if looped && duration > 0. {
        t.rem_euclid(duration)
    } else {
        t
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
mod verify;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rgb_retry_continues_after_the_last_uploaded_frame() {
        let rate = Fps::new(30000, 1001);
        assert!((after_frame(1., 30, rate, false, 2.) - 2.001).abs() < 1e-9);
        assert!((after_frame(1., 30, rate, true, 2.) - 0.001).abs() < 1e-9);
        assert!((after_frame(0., 30000, rate, false, 0.) - 1001.).abs() < 1e-9);
    }

    #[test]
    fn dxgi_budget_reduces_prefetch_only_when_measured() {
        let sample = |local, budget| {
            Some(stage_gpu::VideoMemory {
                local,
                budget,
                nonlocal: 0,
            })
        };
        assert!(!tight(None));
        assert!(!tight(sample(100, 0)));
        assert!(!tight(sample(84, 100)));
        assert!(tight(sample(85, 100)));
        assert!(tight(sample(101, 100)));
    }

    #[test]
    fn native_uhd_lookahead_scales_with_headroom_without_growing_rgb() {
        let gb = 1024 << 20;
        let fps = Fps::default();
        let sample = |used| {
            Some(stage_gpu::VideoMemory {
                local: used,
                nonlocal: 0,
                budget: gb,
            })
        };
        let depth = |size, mode, mem| queue_depths(size, fps, mode, mem);
        let uhd = [3840, 2160];
        assert_eq!(depth(uhd, Policy::Auto, None), (1, 1));
        assert_eq!(depth(uhd, Policy::Auto, Some(Default::default())), (1, 1));
        assert_eq!(depth(uhd, Policy::Auto, sample(0)), (3, 1));
        assert_eq!(depth(uhd, Policy::Hardware, sample(810 << 20)), (2, 1));
        assert_eq!(depth(uhd, Policy::Auto, sample(849 << 20)), (1, 1));
        assert_eq!(depth(uhd, Policy::Software, sample(0)), (1, 1));
        assert_eq!(depth([4096, 2160], Policy::Auto, sample(0)), (3, 1));
        assert_eq!(depth([8192, 4320], Policy::Auto, sample(0)), (1, 1));
        assert_eq!(depth([usize::MAX; 2], Policy::Auto, sample(0)), (1, 1));
        assert_eq!(depth([1920, 1080], Policy::Auto, sample(0)), (2, 2));
        assert_eq!(depth([1920, 1080], Policy::Software, sample(gb)), (1, 1));
    }

    #[test]
    fn fallback_waits_for_native_eof_and_stays_bounded_on_cancel() {
        // Use two distinguishable CPU pixels for the transport test. Device
        // conversion is independently exercised by engine::verify.
        let (main, frames) = bounded(3);
        let (tail, retry) = bounded(1);
        let stream = Stream::Composited { frames, retry };
        let mut late = media::Rgb::test_pixel();
        late.fallback = true;
        assert!(tail.try_send(late).is_ok());
        assert!(tail.try_send(media::Rgb::test_pixel()).is_err());
        assert!(matches!(stream.try_recv(), Err(TryRecvError::Empty)));
        assert!(main.send(Frame::Rgb(media::Rgb::test_pixel())).is_ok());
        drop(main);
        assert!(matches!(stream.try_recv(),Ok(Frame::Rgb(p)) if !p.fallback));
        assert!(matches!(stream.try_recv(),Ok(Frame::Rgb(p)) if p.fallback));
        assert!(matches!(stream.try_recv(), Err(TryRecvError::Empty)));
        assert!(tail.try_send(media::Rgb::test_pixel()).is_ok());
        drop(stream);
        assert!(matches!(
            tail.try_send(media::Rgb::test_pixel()),
            Err(crossbeam_channel::TrySendError::Disconnected(_))
        ));
    }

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
