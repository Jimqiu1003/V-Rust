//! Two independent stereo buses. UI replaces receivers, never waits on WASAPI.
pub(crate) mod capture;
mod endpoints;
mod mix;
use crate::media::{Samples, sound};
use cpal::traits::{DeviceTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, unbounded};
pub(crate) use endpoints::Endpoints;
use endpoints::resolve;
use mix::{Command, Mixer};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
};

type Feed = Option<(Receiver<Samples>, Clock)>;
#[derive(Clone)]
pub struct Clock {
    samples: Arc<std::sync::atomic::AtomicU64>,
    rate: u32,
}
impl Clock {
    pub fn time(&self) -> f64 {
        self.samples.load(Relaxed) as f64 / self.rate as f64
    }
}
#[derive(Default)]
struct Tap {
    gain: AtomicU32,
    paused: AtomicBool,
    peak: [AtomicU32; 2],
}
#[derive(Default)]
struct Shared {
    taps: [Tap; 3],
    required: AtomicU32,
    fault: AtomicBool,
}
pub struct Audio {
    _stream: Option<cpal::Stream>,
    name: String,
    endpoint: Option<String>,
    tx: Sender<Command>,
    shared: Arc<Shared>,
    pub rate: u32,
    capture: Option<capture::Tap>,
    software: bool,
    pub input_gain: [f32; 2],
    pub levels: [f32; 3],
    pub mute: [bool; 3],
    pub input_mute: [bool; 2],
    pub held: [[f32; 2]; 3],
    hold_until: [[std::time::Instant; 2]; 3],
    pub selected: usize,
    pub peaks: [[f32; 2]; 3],
}
fn feed_for(path: &Path, pos: f64, rate: u32, looping: bool) -> (Receiver<Samples>, Clock) {
    (
        sound(path, pos, rate, looping),
        Clock {
            samples: Default::default(),
            rate,
        },
    )
}
/// A cued clip may start decoding sound, but it has no mixer connection.
/// The deck owns this bounded feed until TAKE or cancellation. Seeking,
/// replacing the file or changing device rate invalidates it.
pub(crate) struct Prepared {
    path: std::path::PathBuf,
    pos: f64,
    looping: bool,
    feed: (Receiver<Samples>, Clock),
}
impl Prepared {
    fn matches(&self, path: &Path, pos: f64, rate: u32, looping: bool) -> bool {
        self.path == path && self.pos == pos && self.feed.1.rate == rate && self.looping == looping
    }
}
impl Audio {
    pub fn new(target: Option<&str>) -> Self {
        Self::from_device(resolve(target))
    }

    #[cfg(test)]
    pub(crate) fn disconnected() -> Self {
        Self::from_device(None)
    }

    fn from_device(device: Option<cpal::Device>) -> Self {
        let (tx, rx) = unbounded();
        let shared = Arc::new(Shared::default());
        let name = device
            .as_ref()
            .and_then(|d| d.description().ok())
            .map(|d| d.name().to_owned())
            .unwrap_or_default();
        let endpoint = device
            .as_ref()
            .and_then(|d| d.id().ok())
            .map(|d| d.to_string());
        let (stream, rate) = device
            .and_then(|d| open(d, rx, shared.clone()))
            .map_or((None, 48000), |(s, r)| (Some(s), r));
        Self {
            _stream: stream,
            name,
            endpoint,
            capture: None,
            software: false,
            tx,
            shared,
            rate,
            input_gain: [1.; 2],
            levels: [0.82, 0.65, 0.85],
            mute: [false; 3],
            input_mute: [false; 2],
            held: [[0.; 2]; 3],
            hold_until: [[std::time::Instant::now(); 2]; 3],
            selected: 2,
            peaks: [[0.; 2]; 3],
        }
    }
    pub fn available(&self) -> bool {
        self._stream.is_some() && !self.shared.fault.load(Relaxed)
    }
    pub fn route(&self, index: usize, source: Option<(&Path, f64, bool)>) -> Option<Clock> {
        self.route_prepared(index, source, None)
    }
    pub(crate) fn prepare(&self, path: &Path, pos: f64, looping: bool) -> Option<Prepared> {
        // No physical device and no recording means no need for an audio
        // process. The silent recording clock has its own cold-start budget.
        if !self.available() {
            return None;
        }
        Some(Prepared {
            path: path.to_path_buf(),
            pos,
            looping,
            feed: feed_for(path, pos, self.rate, looping),
        })
    }
    pub(crate) fn route_prepared(
        &self,
        index: usize,
        source: Option<(&Path, f64, bool)>,
        prepared: Option<Prepared>,
    ) -> Option<Clock> {
        if !self.available() && !self.software {
            return None;
        }
        let feed = source.map(|(p, t, looping)| {
            prepared
                .filter(|ready| ready.matches(p, t, self.rate, looping))
                .map(|ready| ready.feed)
                .unwrap_or_else(|| feed_for(p, t, self.rate, looping))
        });
        // The silent mixer generates sample blocks from Instant, the very
        // clock the video deck already follows. Its buffered sample count is
        // neither a device playhead nor a reason to slew the picture ahead.
        let clock = feed
            .as_ref()
            .filter(|_| !self.software)
            .map(|(_, c)| c.clone());
        self.tx.send(Command::Route(index, feed)).ok()?;
        clock
    }
    pub fn update(&mut self, paused: [bool; 2], silent: bool) {
        let now = std::time::Instant::now();
        for (i, t) in self.shared.taps.iter().enumerate() {
            let volume =
                if self.mute[i] || self.input_mute.get(i) == Some(&true) || (i == 2 && silent) {
                    0.
                } else {
                    self.levels[i] * self.input_gain.get(i).copied().unwrap_or(1.)
                };
            t.gain.store(volume.to_bits(), Relaxed);
            t.paused
                .store(paused.get(i).copied().unwrap_or(false), Relaxed);
            for (j, peak) in t.peak.iter().enumerate() {
                let v = f32::from_bits(peak.swap(0, Relaxed));
                self.peaks[i][j] = v.max(self.peaks[i][j] * 0.86);
                if v >= self.held[i][j] || now >= self.hold_until[i][j] {
                    self.held[i][j] = v;
                    self.hold_until[i][j] = now + std::time::Duration::from_millis(1200);
                }
            }
        }
    }
}
fn open(
    device: cpal::Device,
    control: Receiver<Command>,
    shared: Arc<Shared>,
) -> Option<(cpal::Stream, u32)> {
    let config = device.default_output_config().ok()?;
    use cpal::SampleFormat::*;
    macro_rules! build {
        ($t:ty) => {
            build::<$t>(device, config, control, shared)
        };
    }
    match config.sample_format() {
        F32 => build!(f32),
        I16 => build!(i16),
        I32 => build!(i32),
        U16 => build!(u16),
        F64 => build!(f64),
        _ => None,
    }
}
fn build<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: cpal::Device,
    config: cpal::SupportedStreamConfig,
    control: Receiver<Command>,
    shared: Arc<Shared>,
) -> Option<(cpal::Stream, u32)> {
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    if channels == 0 || !(8000..=768000).contains(&rate) {
        return None;
    }
    // In a benchmark the encoder still gets the real mix. Keep the test
    // signal off the physical speakers, including in portable builds.
    let silent_monitor = std::env::args_os()
        .any(|a| (cfg!(feature = "smoke") && a == "--smoke") || a == "--benchmark");
    let mut mixer = Mixer::new(control, shared.clone(), rate);
    let stream = device
        .build_output_stream(
            config.into(),
            move |data: &mut [T], _| mixer.output(data, channels, silent_monitor),
            move |_| shared.fault.store(true, Relaxed),
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some((stream, rate))
}

#[test]
#[ignore = "requires VRUST_FIXTURE with a 3 second tone"]
fn repeated_clip_pcm() {
    let file = std::path::PathBuf::from(std::env::var_os("VRUST_FIXTURE").unwrap());
    let (rx, _) = feed_for(&file, 0., 48000, true);
    let mut pcm = rx.into_iter().flat_map(|b| b.into_iter());
    for pass in 0..100 {
        let audible = pcm
            .by_ref()
            .take(3 * 48000)
            .filter(|v| v[0].abs() > 0.01)
            .count();
        assert!(
            audible > 100000,
            "pass {pass} has only {audible} audible samples"
        );
    }
}

impl crate::Console {
    /// Apply transport, input gain and effective master mute together. Recording
    /// must see the same routing on its first block as the program monitor.
    pub(crate) fn sync_audio_mix(&mut self) {
        let inputs = [self.playout.bus.program, self.playout.decks[2].id];
        self.audio.input_gain = inputs.map(|id| self.controls.gain.get(&id).copied().unwrap_or(1.));
        self.audio.input_mute = inputs.map(|id| self.controls.muted.contains(&id));
        let paused = [
            !self.playout.decks[1].playing || !self.playout.decks[1].ready(),
            !self.playout.decks[2].playing,
        ];
        let silent = self.playout.bus.silent()
            && !(self.smoke && self.studio.session.is_some() && !self.playout.bus.locked());
        self.audio.update(paused, silent);
        if let Some(tap) = &self.audio.capture {
            let gains = self
                .audio
                .shared
                .taps
                .each_ref()
                .map(|control| f32::from_bits(control.gain.load(Relaxed)));
            let mut required = 0;
            for (i, id) in inputs.into_iter().enumerate() {
                if !paused[i] && gains[i] > 0. && gains[2] > 0. && self.catalog.source(id).audio {
                    required |= 1 << i;
                }
            }
            self.audio.shared.required.store(required, Relaxed);
            tap.expect(required != 0);
        }
    }

    pub(crate) fn begin_recording_mix(&mut self, tap: capture::Tap) {
        self.audio.capture = Some(tap.clone());
        self.sync_audio_mix();
        if self.audio.available()
            && self
                .audio
                .tx
                .send(Command::Capture(Some(tap.producer())))
                .is_ok()
        {
            return;
        }
        self.software_recording_mix(tap, false);
    }

    pub(crate) fn check_recording_mix(&mut self) {
        if let Some(tap) = &self.audio.capture
            && !self.audio.software
            && (!self.audio.available() || tap.stalled())
        {
            self.software_recording_mix(tap.clone(), true);
        }
    }

    fn software_recording_mix(&mut self, tap: capture::Tap, lost: bool) {
        let start = std::time::Instant::now();
        // Pin the original endpoint. Its delayed callbacks are silenced before
        // routing is rebuilt. This path never resolves a default audio device.
        self.audio.shared.fault.store(true, Relaxed);
        if let Some(stream) = self.audio._stream.take() {
            std::thread::spawn(move || drop(stream));
        }
        tap.health.software.store(true, Relaxed);
        tap.health.monitor_lost.store(lost, Relaxed);
        let (tx, rx) = unbounded();
        self.audio.tx = tx;
        self.audio.software = true;
        for i in 1..=2 {
            let deck = &self.playout.decks[i];
            if deck.id != 0 && deck.pos < self.catalog.source(deck.id).length {
                self.route(i);
            }
        }
        let _ = self.audio.tx.send(Command::Capture(Some(tap.producer())));
        let clock = Mixer::new(rx, self.audio.shared.clone(), self.audio.rate);
        std::thread::spawn(move || clock.run_silent(start));
        self.note = crate::text::tr(
            "音频设备离线，正在用软件混音录制或推流。扬声器无声。",
            "Audio output offline. Software mix active for recording or streaming. Speakers silent.",
        ).into();
    }

    pub(crate) fn end_recording_mix(&mut self) {
        let _ = self.audio.tx.send(Command::Capture(None));
        self.audio.capture = None;
        self.audio.shared.required.store(0, Relaxed);
        if std::mem::take(&mut self.audio.software) {
            for deck in &mut self.playout.decks[1..] {
                deck.set_clock(None);
            }
        }
    }
}

#[test]
fn buffered_software_audio_never_steers_the_video_playhead() {
    let (tx, rx) = unbounded();
    let mut audio = Audio::disconnected();
    audio.software = true;
    audio.tx = tx;
    let (_input, blocks) = crossbeam_channel::bounded(2);
    let path = Path::new("synthetic.mp4");
    let prepared = Prepared {
        path: path.to_owned(),
        pos: 2.,
        looping: true,
        feed: (
            blocks,
            Clock {
                samples: Arc::new(std::sync::atomic::AtomicU64::new(4800)),
                rate: audio.rate,
            },
        ),
    };
    assert!(
        audio
            .route_prepared(0, Some((path, 2., true)), Some(prepared))
            .is_none()
    );
    let Command::Route(0, Some((_, clock))) = rx.try_recv().unwrap() else {
        panic!("software route was lost")
    };
    assert_eq!(clock.samples.load(Relaxed), 4800);
}

#[test]
fn cumulative_pcm_clock_tracks_a_hundred_video_wraps() {
    use crate::deck::{Deck, Tick};
    let ctx = eframe::egui::Context::default();
    let mut d = Deck::default();
    d.repeat = true;
    d.looped = true;
    d.playing = true;
    let samples = Arc::new(std::sync::atomic::AtomicU64::new(0));
    d.set_clock(Some(Clock {
        samples: samples.clone(),
        rate: 48000,
    }));
    for n in 0..100 {
        assert_eq!(d.tick(&ctx, 3.), Tick::Idle);
        samples.store((n * 3 + 1) * 48000, Relaxed);
        assert_eq!(d.tick(&ctx, 3.), Tick::Idle);
        assert_eq!(d.pos, 1.);
        samples.store((n + 1) * 3 * 48000, Relaxed);
        assert_eq!(d.tick(&ctx, 3.), Tick::Loop);
        assert_eq!(d.pos, 0.);
    }
}

#[test]
fn preview_audio_is_bound_to_the_exact_cued_clip_and_format() {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let audio = Audio::disconnected();
    assert!(audio.prepare(Path::new("intro.mp4"), 0., false).is_none());
    let feed = Prepared {
        path: "intro.mp4".into(),
        pos: 0.,
        looping: false,
        feed: (
            rx,
            Clock {
                rate: 48000,
                samples: Default::default(),
            },
        ),
    };
    tx.send(Box::new([[0.2; 2]; crate::media::BLOCK])).unwrap();
    assert!(feed.matches(Path::new("intro.mp4"), 0., 48000, false));
    assert!(!feed.matches(Path::new("new.mp4"), 0., 48000, false));
    assert!(!feed.matches(Path::new("intro.mp4"), 1., 48000, false));
    assert!(!feed.matches(Path::new("intro.mp4"), 0., 44100, false));
    assert!(!feed.matches(Path::new("intro.mp4"), 0., 48000, true));
    assert_eq!(feed.feed.1.time(), 0.);
    assert_eq!(feed.feed.0.len(), 1);
}
