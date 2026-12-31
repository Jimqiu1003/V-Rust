//! Each deck owns its playhead and decoder. A take moves the prepared deck.
use crate::{
    engine::{Frame, Stream},
    media::{self, Fps, H, Kind, W},
};
use eframe::egui::{Context, TextureHandle};
use std::{path::PathBuf, time::Instant};

#[derive(Clone)]
pub struct Source {
    /// Belongs to the loaded entry. A successful relink replaces this
    /// entry, so stale job state cannot outlive it or a project change.
    pub offline: bool,
    pub matrix: Option<media::Matrix>,
    pub id: usize,
    pub size: [usize; 2],
    pub name: String,
    pub pages: Option<std::sync::Arc<crate::pages::Pages>>,
    pub camera: bool,
    pub kind: Kind,
    /// Native video frame rate; stills, titles and cameras use 30 fps.
    pub fps: Fps,
    pub path: Option<PathBuf>,
    pub poster: Option<TextureHandle>,
    pub length: f64,
    pub audio: bool,
    pub caption: String,
}
impl Source {
    pub fn label(&self, lang: crate::text::Lang) -> &'static str {
        if self.camera {
            return crate::text::src_camera(lang);
        }
        if self.pages.is_some() {
            return crate::text::src_document(lang);
        }
        match self.kind {
            Kind::Music => crate::text::src_audio(lang),
            Kind::Clip => crate::text::src_video(lang),
            Kind::Still if !self.caption.is_empty() => crate::text::src_title(lang),
            Kind::Still if self.path.is_some() => crate::text::src_image(lang),
            Kind::Still => crate::text::src_builtin(lang),
        }
    }
}
#[derive(Default)]
pub struct Deck {
    pub pinned: bool,
    pub html: Option<crate::html::Live>,
    pub office_frame: Option<TextureHandle>,
    /// Last confirmed native slide while program holds its captured image.
    pub office_page: Option<usize>,
    /// FFmpeg is repeating this source inside its own process.
    pub looped: bool,
    pub id: usize,
    pub size: [usize; 2],
    /// Playback frame rate for this deck; zero only on a bare default deck.
    pub fps: Fps,
    /// Pixel size of decoded frames. Non-16:9 clips keep their own aspect ratio.
    pub frame_size: [usize; 2],
    pub pos: f64,
    pub page: usize,
    /// Animation step within the current page, zero based.
    pub step: usize,
    pub target_page: Option<(usize, usize)>,
    pub page_thumb: Option<TextureHandle>,
    pub entry_frame: Option<TextureHandle>,
    pub previous_page: Option<(usize, TextureHandle, Option<TextureHandle>)>,
    pub auto_failed: bool,
    pub motion: Option<crate::motion::Motion>,
    pub pending: Option<crate::pages::Pending>,
    pub fit: crate::display::Fit,
    pub live: bool,
    pub playing: bool,
    pub repeat: bool,
    pub frame: Option<TextureHandle>,
    pub error: bool,
    pub dropped: u64,
    pub submitted: u64,
    pub first_ms: Option<u128>,
    pub fallback: bool,
    pub gpu_video: bool,
    pub nv12_upload: bool,
    requested: Option<Instant>,
    stream: Option<Stream>,
    upload: crate::engine::Upload,
    base: f64,
    last: Option<Instant>,
    shown: i64,
    // While draining a long backlog, submit at most one stale picture per
    // source interval. An on-time picture can always replace it immediately.
    late_slot: Option<i64>,
    pub(crate) cued_audio: Option<crate::audio::Prepared>,
    clock: Option<crate::audio::Clock>,
    start: f64,
    wait: Option<Instant>,
}
#[derive(PartialEq, Debug)]
pub enum Tick {
    Idle,
    Loop,
    End,
    Failed,
}
// WASAPI reports the playhead in callback-sized jumps. Advance the video
// playhead with wall time between updates and ease it toward the audio clock,
// keeping frame boundaries evenly spaced without letting audio drift far away.
fn follow_clock(pos: f64, dt: f64, target: f64) -> f64 {
    pos + (dt + ((target - pos) * 0.08).clamp(-0.004, 0.004)).max(0.)
}

// Source slots, not render ticks. Never sample a future slot to fill a gap.
fn due_frame(elapsed: f64, fps: f64) -> i64 {
    (elapsed * fps.max(1.)).floor() as i64
}

impl Deck {
    pub fn cue(s: &Source, at: f64, playing: bool, looped: bool) -> Self {
        let requested = Some(Instant::now());
        let frame_size = if s.kind == Kind::Clip && !s.camera {
            media::video_size(s.size)
        } else {
            [W, H]
        };
        let fps = if s.kind == Kind::Clip {
            s.fps
        } else {
            Fps::default()
        };
        let stream = if s.camera {
            Some(Stream::Pipe(media::camera(&s.name)))
        } else {
            s.path.as_ref().filter(|_| s.kind == Kind::Clip).map(|p| {
                Stream::open(
                    p,
                    at,
                    looped,
                    frame_size,
                    fps,
                    s.matrix.filter(|_| frame_size == s.size),
                    s.length,
                )
            })
        };
        let frame = if stream.is_none() {
            s.poster.clone()
        } else {
            None
        };
        Self {
            id: s.id,
            size: s.size,
            fps,
            frame_size,
            live: s.camera,
            pos: at,
            playing: playing && s.length > 0.,
            frame,
            requested,
            stream,
            // Audio playback has no in-process loop flag; Tick::Loop rebuilds
            // the BGM decoder instead of assuming FFmpeg already wrapped.
            looped: looped && !s.camera && s.kind != Kind::Music,
            base: at,
            shown: -1,
            ..Default::default()
        }
    }
    /// Whether a decoder or capture is attached.
    pub fn streaming(&self) -> bool {
        self.stream.is_some()
    }
    pub fn picture(&self) -> Option<&TextureHandle> {
        self.html
            .as_ref()
            .and_then(|h| h.texture.as_ref())
            .or(self.office_frame.as_ref())
            .or(self.frame.as_ref())
    }
    pub fn ready(&self) -> bool {
        self.pending.is_none()
            && self
                .html
                .as_ref()
                .is_none_or(|h| h.texture.is_some() && !h.failed)
            && !self.error
            && self.frame.is_some()
            && (self.stream.is_none() || self.shown >= 0)
    }
    pub fn deadline_ms(&self) -> Option<u64> {
        if self.live {
            return Some(16);
        }
        if !self.playing || self.stream.is_none() {
            return None;
        }
        let fps = self.fps.as_f64().max(1.);
        let frame_ms = 1000. / fps;
        let next = self.base + (self.shown + 1) as f64 / fps;
        // Wake at the next frame boundary. The playhead now moves smoothly
        // between WASAPI updates, so there is no need to round the wait up to a
        // whole frame (which could skip a boundary that was about to arrive).
        let wait = ((next - self.pos) * 1000.).ceil();
        Some(if wait <= 0. {
            6
        } else {
            wait.clamp(2., frame_ms) as u64
        })
    }
    pub fn decoded(&self) -> i64 {
        (self.shown + 1).max(0)
    }
    pub fn reset_clock(&mut self) {
        // A cued picture is already visible at TAKE. Count elapsed time from
        // this point, even if the next UI pass is delayed by a busy machine.
        self.last = (self.playing && self.ready()).then(Instant::now);
        self.wait = None;
    }
    pub fn set_clock(&mut self, clock: Option<crate::audio::Clock>) {
        self.clock = clock;
        self.start = self.pos;
        self.reset_clock();
    }
    pub fn toggle(&mut self) {
        self.playing = !self.playing;
        self.reset_clock();
    }
    pub fn tick(&mut self, ctx: &Context, length: f64) -> Tick {
        let now = Instant::now();
        let mut outcome = Tick::Idle;
        if self.playing && (self.stream.is_none() || self.ready()) {
            if let Some(last) = self.last.replace(now) {
                let dt = now.duration_since(last).as_secs_f64();
                if let Some(c) = &self.clock {
                    let target = self.start + c.time();
                    let error = target - self.pos;
                    if error > 0.25 {
                        // The audio clock ran far ahead (long stall): resync.
                        self.pos = target;
                        self.wait = None;
                    } else {
                        let mut next = follow_clock(self.pos, dt, target);
                        if error < -0.02
                            && (next + 0.03 >= length
                                || self.wait.get_or_insert(now).elapsed().as_secs_f64() > 0.6)
                        {
                            // The audio clock has stopped advancing (underrun or
                            // end of the clip): continue on wall time.
                            self.clock = None;
                            next = self.pos + dt;
                        } else if error >= -0.02 {
                            self.wait = None;
                        }
                        self.pos = next;
                    }
                } else {
                    self.pos += dt;
                }
            }
            if self.pos >= length {
                if self.repeat && self.looped && length > 0. {
                    // PCM and decoded frames are continuous. Keep unread tail
                    // frames in the old pass instead of relabelling them as
                    // frame zero. Drain due frames on this same UI tick.
                    let wrapped = self.pos % length;
                    let elapsed = self.pos - wrapped;
                    self.start -= elapsed;
                    self.base -= elapsed;
                    self.pos = wrapped;
                    outcome = Tick::Loop;
                } else {
                    self.playing = false;
                    self.pos = length;
                    return if self.repeat { Tick::Loop } else { Tick::End };
                }
            }
        }
        if let Some(rx) = &self.stream {
            let target = if self.live {
                self.shown + 2
            } else {
                due_frame(self.pos - self.base, self.fps.as_f64())
            };
            // Both MF and FFmpeg have bounded queues. Drain a queue plus one
            // concurrent arrival, publish once, and never wait on the UI thread.
            let mut latest = None;
            for _ in 0..4 {
                if self.shown >= target {
                    break;
                }
                match rx.try_recv() {
                    Ok(bytes) => {
                        if latest.is_some() {
                            self.dropped += 1;
                        }
                        latest = Some(bytes);
                        self.shown += 1;
                    }
                    Err(crossbeam_channel::TryRecvError::Empty) => break,
                    Err(_) => {
                        if latest.is_none()
                            && (self.live || self.shown < 0 || self.pos + 0.25 < length)
                        {
                            self.error = true;
                            self.playing = false;
                            self.stream = None;
                            return Tick::Failed;
                        }
                        break;
                    }
                }
            }
            if latest.is_some() {
                if self.playing && !self.live && self.shown < target && self.frame.is_some() {
                    if self.late_slot.replace(target) == Some(target) {
                        self.dropped += 1;
                        latest = None;
                    }
                } else {
                    self.late_slot = None;
                }
            }
            if let Some(bytes) = latest {
                self.fallback = matches!(&bytes,Frame::Rgb(rgb) if rgb.fallback);
                self.gpu_video = matches!(&bytes, Frame::Gpu(_));
                self.nv12_upload = matches!(&bytes, Frame::Uploaded(_));
                if let Some(t) = self.requested.take() {
                    self.first_ms = Some(t.elapsed().as_millis());
                }
                // Diagnostic switch for the smoke harness only: it isolates the
                // per-frame conversion and upload from the console's own cost.
                #[cfg(feature = "smoke")]
                let skip = std::env::var_os("VRUST_DROP_FRAME").is_some();
                #[cfg(not(feature = "smoke"))]
                let skip = false;
                if !skip {
                    self.submitted += 1;
                    if std::mem::take(&mut self.pinned) {
                        self.frame = None;
                    }
                    bytes.publish(ctx, &mut self.frame, self.frame_size, &mut self.upload);
                }
            }
            if self.live || self.shown < 0 {
                ctx.request_repaint_after(std::time::Duration::from_millis(12));
            }
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn music() -> Source {
        Source {
            offline: false,
            matrix: None,
            id: 5,
            size: [W, H],
            name: "bgm".into(),
            pages: None,
            camera: false,
            kind: Kind::Music,
            fps: Fps::default(),
            path: Some(PathBuf::from("bgm.mp3")),
            poster: None,
            length: 10.,
            audio: true,
            caption: String::new(),
        }
    }

    #[test]
    fn music_never_claims_an_in_process_loop() {
        let deck = Deck::cue(&music(), 0., true, true);
        assert!(!deck.looped);
        assert!(deck.stream.is_none());
    }

    #[test]
    fn video_frames_keep_the_source_aspect_ratio() {
        media::set_low_end(false);
        let mut clip = music();
        clip.kind = Kind::Clip;
        clip.path = None;
        clip.fps = Fps::new(25, 1);
        clip.size = [1440, 1080];
        let deck = Deck::cue(&clip, 0., false, false);
        assert_eq!(deck.frame_size, [1440, 1080]);
        assert_eq!(deck.fps, Fps::new(25, 1));
        clip.size = [1080, 1920];
        let deck = Deck::cue(&clip, 0., false, false);
        assert_eq!(deck.frame_size, [1080, 1920]);
        clip.size = [3840, 2160];
        assert_eq!(Deck::cue(&clip, 0., false, false).frame_size, clip.size);
    }

    #[test]
    fn smooth_clock_keeps_frame_cadence_with_block_audio_updates() {
        for hz in [30, 60] {
            let dt = 1. / hz as f64;
            let (mut pos, mut t, mut shown) = (0., 0., 0i64);
            let mut times = Vec::new();
            for _ in 0..(5 * hz) {
                t += dt;
                // WASAPI advances the reported playhead in 10 ms blocks.
                let target = (t / 0.01).floor() * 0.01;
                pos = follow_clock(pos, dt, target);
                let aim = due_frame(pos, 30.);
                if shown < aim {
                    assert_eq!(aim, shown + 1);
                    shown = aim;
                    times.push(t);
                }
            }
            assert_eq!(shown, 150);
            for pair in times.windows(2) {
                let gap = (pair[1] - pair[0]) * 1000.;
                assert!((32.5..=34.2).contains(&gap), "{hz} Hz tick: {gap:.1} ms");
            }
        }
    }

    #[test]
    fn rapid_repaints_do_not_reverse_the_playhead() {
        assert_eq!(follow_clock(1., 0.001, 0.94), 1.);
    }

    #[test]
    fn realtime_consumes_due_frames_once_and_holds_through_starvation() {
        let ctx = Context::default();
        for fps in [Fps::default(), Fps::new(60000, 1001)] {
            let (tx, rx) = crossbeam_channel::bounded(3);
            let mut deck = Deck {
                fps,
                frame_size: [1, 1],
                shown: -1,
                stream: Some(Stream::Pipe(rx)),
                ..Default::default()
            };
            let send = || tx.send(media::Rgb::test_pixel()).unwrap();
            for _ in 0..3 {
                send();
            }
            deck.tick(&ctx, 10.);
            assert_eq!((deck.shown, deck.submitted, tx.len()), (0, 1, 2));
            deck.tick(&ctx, 10.);
            assert_eq!(tx.len(), 2);
            send();
            deck.pos = 2.1 / fps.as_f64();
            deck.tick(&ctx, 10.);
            assert_eq!(
                (deck.shown, deck.submitted, deck.dropped, tx.len()),
                (2, 2, 1, 1)
            );
            deck.pos = 5.1 / fps.as_f64();
            deck.tick(&ctx, 10.);
            let held = deck.picture().unwrap().id();
            assert_eq!(deck.tick(&ctx, 10.), Tick::Idle);
            assert_eq!(deck.picture().unwrap().id(), held);
            assert_eq!((deck.shown, deck.submitted), (3, 3));
            send();
            send();
            deck.tick(&ctx, 10.);
            assert_eq!((deck.shown, deck.submitted, deck.dropped), (5, 4, 2));
        }
    }

    #[test]
    fn late_decoder_cannot_burst_upload_on_fast_repaints() {
        let ctx = Context::default();
        let (tx, rx) = crossbeam_channel::bounded(3);
        let mut deck = Deck {
            frame_size: [1, 1],
            shown: -1,
            playing: true,
            stream: Some(Stream::Pipe(rx)),
            ..Default::default()
        };
        tx.send(media::Rgb::test_pixel()).unwrap();
        deck.tick(&ctx, 10.);
        deck.pos = 0.301;
        for _ in 0..3 {
            for _ in 0..3 {
                tx.send(media::Rgb::test_pixel()).unwrap();
            }
            deck.last = None;
            deck.tick(&ctx, 10.);
        }
        // Slot 9 gets one provisional frame and then the current one.
        assert_eq!((deck.shown, deck.submitted, deck.dropped), (9, 3, 7));
        assert_eq!(deck.pos, 0.301);
    }

    #[test]
    #[ignore = "requires scripts/check.ps1 30 fps fixture"]
    fn realtime_ffmpeg_under_ten_hz_render_budget() {
        let ctx = Context::default();
        let path = PathBuf::from(std::env::var_os("VRUST_FIXTURE").unwrap());
        let mut clip = music();
        clip.path = Some(path);
        clip.kind = Kind::Clip;
        clip.size = [1920, 1080];
        let mut deck = Deck::cue(&clip, 0., false, false);
        let start = Instant::now();
        for slot in 0..=25 {
            // Model 100 ms render intervals independently of CI CPU speed.
            // Only the test waits for the fixture, never the playback loop.
            let Some(Stream::Pipe(rx)) = &deck.stream else {
                panic!("expected FFmpeg")
            };
            while rx.len() < 3 {
                assert!(start.elapsed().as_secs() < 20);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            deck.playing = true;
            deck.last = None;
            deck.pos = slot as f64 / 10. + 0.0001;
            assert_eq!(deck.tick(&ctx, 3.), Tick::Idle);
            assert_eq!(deck.shown, slot * 3);
            assert_eq!(deck.submitted, slot as u64 + 1);
        }
        assert_eq!(deck.dropped, 50);
        assert_eq!(deck.decoded(), 76);
    }

    #[test]
    #[ignore = "requires VRUST_EMBEDDED_VIDEO extracted from the presentation"]
    fn embedded_video_to_end() {
        let ctx = Context::default();
        let path = PathBuf::from(std::env::var_os("VRUST_EMBEDDED_VIDEO").unwrap());
        let p = media::probe(path.clone()).unwrap();
        println!("Video {:?} {} {:?}", p.size, p.fps.ffmpeg(), p.matrix);
        assert_eq!(p.kind, Kind::Clip);
        assert!(p.audio && p.length > 1.);
        let audio = std::thread::spawn(move || {
            let mut samples = 0usize;
            let mut peak = 0f32;
            for block in media::sound(&path, 0., 48000, false) {
                samples += block.len();
                for pair in block.iter() {
                    peak = peak.max(pair[0].abs());
                }
            }
            (samples as f64 / 48000., peak)
        });
        let mut clip = music();
        clip.kind = p.kind;
        clip.size = p.size;
        clip.fps = p.fps;
        clip.length = p.length;
        clip.path = Some(p.path);
        clip.matrix = p.matrix;
        let mut monitor = std::env::var_os("VRUST_TEST_NATIVE").map(|_| {
            let renderer = stage_gpu::Renderer::new().unwrap();
            let gpu = renderer.device();
            println!("Adapter: {}", gpu.name().unwrap());
            let surface = stage_gpu::Surface::offscreen(&gpu, p.size.map(|n| n as u32)).unwrap();
            (renderer, surface, crate::engine::Connection::install(gpu))
        });
        let mut deck = Deck::cue(&clip, 0., true, false);
        let start = Instant::now();
        let mut next = 0.;
        let mut native = 0;
        let mut worst_lag = 0;
        let captures = std::env::var_os("VRUST_VIDEO_FRAMES").map(PathBuf::from);
        let mut capture_count = 0;
        loop {
            let mut tick = Tick::Idle;
            let before = deck.submitted;
            let output = ctx.run(Default::default(), |ctx| tick = deck.tick(ctx, p.length));
            if let Some((renderer, surface, connection)) = monitor.as_mut() {
                for (id, delta) in &output.textures_delta.set {
                    renderer.upload(*id, delta).unwrap();
                }
                for (id, frame) in connection.pending().drain() {
                    renderer.bind_video(id, frame).unwrap();
                    native += 1;
                }
                if deck.submitted != before {
                    use eframe::egui::{
                        ClippedPrimitive, Color32, Rect,
                        epaint::{Mesh, Primitive},
                        pos2,
                    };
                    let rect =
                        Rect::from_min_max(pos2(0., 0.), pos2(p.size[0] as f32, p.size[1] as f32));
                    let uv = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
                    let mut mesh = Mesh::with_texture(deck.frame.as_ref().unwrap().id());
                    mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
                    let quad = ClippedPrimitive {
                        clip_rect: rect,
                        primitive: Primitive::Mesh(mesh),
                    };
                    assert!(renderer.draw(surface, 1., vec![quad], false).unwrap());
                }
                for id in &output.textures_delta.free {
                    renderer.free(*id);
                }
            }
            if deck.ready() {
                worst_lag = worst_lag.max(due_frame(deck.pos, p.fps.as_f64()) + 1 - deck.decoded());
            }
            assert_ne!(tick, Tick::Failed);
            if deck.pos >= next && deck.submitted != before {
                println!(
                    "pos {:.3} submitted {} dropped {} decoded {}",
                    deck.pos,
                    deck.submitted,
                    deck.dropped,
                    deck.decoded()
                );
                if let Some(dir) = &captures {
                    let readback;
                    let img = if let Some((_, surface, _)) = monitor.as_mut() {
                        readback = surface.read().unwrap();
                        &readback
                    } else {
                        output
                            .textures_delta
                            .set
                            .iter()
                            .find_map(|(id, delta)| match &delta.image {
                                eframe::egui::ImageData::Color(img)
                                    if *id == deck.frame.as_ref().unwrap().id() =>
                                {
                                    Some(img.as_ref())
                                }
                                _ => None,
                            })
                            .expect("missing uploaded video image")
                    };
                    assert_eq!(img.size, deck.frame_size);
                    let rgb = image::RgbImage::from_fn(480, 270, |x, y| {
                        let c = img[(
                            x as usize * img.width() / 480,
                            y as usize * img.height() / 270,
                        )];
                        image::Rgb([c.r(), c.g(), c.b()])
                    });
                    rgb.save(dir.join(format!("{:03}.png", next as u32)))
                        .unwrap();
                    capture_count += 1;
                }
                next += 15.;
            }
            if tick == Tick::End {
                break;
            }
            assert!(start.elapsed().as_secs_f64() < p.length + 30.);
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        let (duration, peak) = audio.join().unwrap();
        println!("Native frames {native}, max lag {worst_lag} frames, captures {capture_count}");
        if captures.is_some() {
            assert_eq!(capture_count, (p.length / 15.).ceil() as usize);
        }
        println!(
            "elapsed {:?} video {} audio {} peak {} submitted {} dropped {} decoded {}",
            start.elapsed(),
            p.length,
            duration,
            peak,
            deck.submitted,
            deck.dropped,
            deck.decoded()
        );
        assert!((duration - p.length).abs() < 1. && peak > 0.01);
        assert!(
            deck.submitted > p.length as u64
                && deck.decoded() as f64 / p.fps.as_f64() > p.length - 1.
        );
    }

    #[test]
    fn loop_does_not_relabel_unread_tail_frames() {
        let ctx = Context::default();
        let (tx, rx) = crossbeam_channel::bounded(3);
        let mut deck = Deck {
            frame_size: [1, 1],
            shown: -1,
            playing: true,
            looped: true,
            repeat: true,
            stream: Some(Stream::Pipe(rx)),
            ..Default::default()
        };
        for _ in 0..3 {
            tx.send(media::Rgb::test_pixel()).unwrap();
        }
        deck.tick(&ctx, 0.1);
        tx.send(media::Rgb::test_pixel()).unwrap();
        deck.pos = 0.101;
        assert_eq!(deck.tick(&ctx, 0.1), Tick::Loop);
        assert!((deck.pos - 0.001).abs() < 1e-8);
        assert_eq!(
            (deck.shown, deck.submitted, deck.dropped, tx.len()),
            (3, 2, 2, 0)
        );
        assert!(deck.ready() && deck.playing);
    }
}
