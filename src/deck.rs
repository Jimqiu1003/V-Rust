//! Each deck owns its playhead and decoder. A take moves the prepared deck.
use crate::media::{self, Fps, Frames, H, Kind, W};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::{path::PathBuf, time::Instant};

#[derive(Clone)]
pub struct Source {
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
    pub previous_page: Option<(usize, TextureHandle)>,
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
    requested: Option<Instant>,
    stream: Option<Frames>,
    base: f64,
    last: Option<Instant>,
    shown: i64,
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
impl Deck {
    pub fn cue(s: &Source, at: f64, playing: bool, looped: bool) -> Self {
        let requested = Some(Instant::now());
        let frame_size = if s.kind == Kind::Clip {
            media::fit_within(s.size, media::decode_max())
        } else {
            [W, H]
        };
        let fps = if s.kind == Kind::Clip {
            s.fps
        } else {
            Fps::default()
        };
        let stream = if s.camera {
            Some(media::camera(&s.name))
        } else {
            s.path
                .as_ref()
                .filter(|_| s.kind == Kind::Clip)
                .map(|p| media::video(p, at, looped, frame_size, fps))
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
        // Only accelerate when a full frame behind. Avoid waking repeatedly
        // between two WASAPI clock updates for the same frame.
        Some(if next <= self.pos {
            8
        } else {
            ((next - self.pos) * 1000.)
                .ceil()
                .clamp(frame_ms * 0.93, frame_ms) as u64
        })
    }
    pub fn decoded(&self) -> i64 {
        (self.shown + 1).max(0)
    }
    pub fn reset_clock(&mut self) {
        self.last = None;
        self.wait = None;
    }
    pub fn set_clock(&mut self, clock: Option<crate::audio::Clock>) {
        self.clock = clock;
        self.start = self.pos;
        self.reset_clock();
    }
    pub fn toggle(&mut self) {
        self.playing = !self.playing;
        self.wait = None;
        self.last = None;
    }
    pub fn tick(&mut self, ctx: &Context, length: f64) -> Tick {
        let now = Instant::now();
        if self.playing && (self.stream.is_none() || self.ready()) {
            if let Some(last) = self.last.replace(now) {
                let dt = now.duration_since(last).as_secs_f64();
                if let Some(c) = &self.clock {
                    let pos = self.start + c.time();
                    if pos > self.pos {
                        self.pos = pos;
                        self.wait = None;
                    } else if self.pos + 0.03 >= length
                        || self.wait.get_or_insert(now).elapsed().as_secs_f64() > 0.6
                    {
                        self.clock = None;
                        self.pos += dt;
                    }
                } else {
                    self.pos += dt;
                }
            }
            if self.pos >= length {
                self.playing = false;
                if self.repeat && self.looped && length > 0. {
                    // FFmpeg already wrapped inside its own process; keep the
                    // decoder alive and rewind only the clock. Restarting here
                    // cost a few hundred milliseconds of black per loop.
                    // PCM sample count is cumulative across FFmpeg passes.
                    // Shift the origin once, keeping overshoot and A/V phase.
                    self.pos = (self.pos - length).max(0.);
                    self.start -= length;
                    // The frame counters are relative to the current pass.
                    // Leaving `shown` high would make `wanted` negative and
                    // stop consuming frames, i.e. freeze on the loop point.
                    self.base = 0.;
                    self.shown = -1;
                    self.playing = true;
                    self.reset_clock();
                    return Tick::Loop;
                }
                self.pos = length;
                return if self.repeat { Tick::Loop } else { Tick::End };
            }
        }
        if let Some(rx) = &self.stream {
            let wanted = if self.live {
                self.shown + 2
            } else {
                ((self.pos - self.base) * self.fps.as_f64().max(1.)).floor() as i64
            };
            let mut latest = None;
            for _ in 0..4 {
                if self.shown >= wanted {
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
            if let Some(bytes) = latest {
                self.fallback = bytes.fallback;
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
                    let img = ColorImage::from_rgb(self.frame_size, &bytes);
                    if std::mem::take(&mut self.pinned) {
                        self.frame = None;
                    }
                    if let Some(f) = &mut self.frame {
                        f.set(img, TextureOptions::LINEAR);
                    } else {
                        self.frame = Some(media::texture(ctx, img));
                    }
                }
            }
            if self.live || self.shown < 0 {
                ctx.request_repaint_after(std::time::Duration::from_millis(12));
            }
        }
        Tick::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn music() -> Source {
        Source {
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
        assert_eq!(deck.frame_size, [960, 720]);
        assert_eq!(deck.fps, Fps::new(25, 1));
        clip.size = [1080, 1920];
        let deck = Deck::cue(&clip, 0., false, false);
        assert_eq!(deck.frame_size, [405, 720]);
    }
}
