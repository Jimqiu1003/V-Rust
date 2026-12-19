//! Two independent stereo buses. UI replaces receivers, never waits on WASAPI.
use crate::media::{BLOCK, Samples, sound};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, unbounded};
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
struct Reader {
    rx: Option<Receiver<Samples>>,
    clock: Option<Clock>,
    count: u64,
    block: Option<Samples>,
    offset: usize,
}
impl Reader {
    fn next(&mut self) -> [f32; 2] {
        if self.block.is_none() {
            self.block = self.rx.as_ref().and_then(|r| r.try_recv().ok());
            self.offset = 0;
        }
        let Some(block) = &self.block else {
            return [0.; 2];
        };
        self.count += 1;
        let pair = block[self.offset];
        self.offset += 1;
        if self.offset == BLOCK {
            self.block = None;
        }
        pair
    }
}
#[derive(Default)]
struct Shared {
    taps: [Tap; 3],
    fault: AtomicBool,
}
pub struct Audio {
    _stream: Option<cpal::Stream>,
    tx: Sender<(usize, Feed)>,
    shared: Arc<Shared>,
    pub rate: u32,
    pub tap: Receiver<Vec<f32>>,
    pub enabled: Arc<AtomicBool>,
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
impl Audio {
    pub fn new() -> Self {
        let (tx, rx) = unbounded();
        let shared = Arc::new(Shared::default());
        let (sink, tap) = crossbeam_channel::bounded(32);
        let enabled = Arc::new(AtomicBool::new(false));
        let (stream, rate) = open(rx, shared.clone(), sink, enabled.clone())
            .map_or((None, 48000), |(s, r)| (Some(s), r));
        Self {
            _stream: stream,
            tap,
            enabled,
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
        if !self.available() {
            return None;
        }
        let feed = source.map(|(p, t, looping)| feed_for(p, t, self.rate, looping));
        let clock = feed.as_ref().map(|(_, c)| c.clone());
        self.tx.send((index, feed)).ok()?;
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
    control: Receiver<(usize, Feed)>,
    shared: Arc<Shared>,
    sink: Sender<Vec<f32>>,
    enabled: Arc<AtomicBool>,
) -> Option<(cpal::Stream, u32)> {
    let device = cpal::default_host().default_output_device()?;
    let config = device.default_output_config().ok()?;
    if config.sample_format() != cpal::SampleFormat::F32 {
        return None;
    }
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    let smoke = cfg!(feature = "smoke") && std::env::args_os().any(|a| a == "--smoke");
    let mut readers = [Reader::default(), Reader::default()];
    let faults = shared.clone();
    let stream = device
        .build_output_stream(
            config.into(),
            move |data: &mut [f32], _| {
                while let Ok((i, rx)) = control.try_recv() {
                    let (stream, clock) = rx.unzip();
                    readers[i] = Reader {
                        rx: stream,
                        clock,
                        ..Default::default()
                    };
                }
                let gain = shared
                    .taps
                    .each_ref()
                    .map(|t| f32::from_bits(t.gain.load(Relaxed)));
                let paused = shared.taps.each_ref().map(|t| t.paused.load(Relaxed));
                if !enabled.load(Relaxed)
                    && readers
                        .iter()
                        .enumerate()
                        .all(|(i, r)| paused[i] || r.rx.is_none())
                {
                    data.fill(0.);
                    return;
                }
                let mut peaks = [[0_f32; 2]; 3];
                for frame in data.chunks_exact_mut(channels) {
                    let mut out = [0_f32; 2];
                    for (i, reader) in readers.iter_mut().enumerate() {
                        if paused[i] || reader.rx.is_none() {
                            continue;
                        }
                        let pair = reader.next();
                        for j in 0..2 {
                            let s = pair[j] * gain[i];
                            peaks[i][j] = peaks[i][j].max(s.abs());
                            out[j] += s;
                        }
                    }
                    frame.fill(0.);
                    for j in 0..2 {
                        let mixed = out[j] * gain[2];
                        peaks[2][j] = peaks[2][j].max(mixed.abs());
                        out[j] = mixed.clamp(-1., 1.);
                    }
                    if channels == 1 {
                        frame[0] = (out[0] + out[1]) * 0.5;
                    } else {
                        frame[..2].copy_from_slice(&out);
                    }
                }
                if enabled.load(Relaxed) && !sink.is_full() {
                    let mut samples = Vec::with_capacity(data.len() / channels * 2);
                    for f in data.chunks_exact(channels) {
                        samples.push(f[0]);
                        samples.push(f[1.min(channels - 1)]);
                    }
                    let _ = sink.try_send(samples);
                }
                if smoke {
                    data.fill(0.);
                }
                for reader in &readers {
                    if let Some(clock) = &reader.clock {
                        clock.samples.store(reader.count, Relaxed);
                    }
                }
                for (tap, pair) in shared.taps.iter().zip(peaks) {
                    for (v, p) in tap.peak.iter().zip(pair) {
                        v.fetch_max(p.to_bits(), Relaxed);
                    }
                }
            },
            move |_| faults.fault.store(true, Relaxed),
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some((stream, rate))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn starvation_outputs_silence_and_resumes() {
        let (tx, rx) = unbounded();
        let mut reader = Reader {
            rx: Some(rx),
            ..Default::default()
        };
        assert_eq!(reader.next(), [0.; 2]);
        tx.send(Box::new([[0.25, -0.5]; BLOCK])).unwrap();
        for _ in 0..BLOCK {
            assert_eq!(reader.next(), [0.25, -0.5])
        }
        assert_eq!(reader.next(), [0.; 2]);
    }
}

#[test]
#[ignore = "requires VRUST_FIXTURE with a 3 second tone"]
fn repeated_clip_pcm() {
    let file = std::path::PathBuf::from(std::env::var_os("VRUST_FIXTURE").unwrap());
    let (rx, _) = feed_for(&file, 0., 48000, true);
    let mut pcm = rx.into_iter().flat_map(|b| b.into_iter());
    for pass in 0..3 {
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
