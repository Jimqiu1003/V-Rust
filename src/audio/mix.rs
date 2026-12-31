//! One mixer implementation for the device and the silent recording clock.
//! No OS endpoint is opened by the software path.
use super::{Clock, Feed, Shared, capture};
use crate::media::{BLOCK, Samples};
use crossbeam_channel::{Receiver, TryRecvError};
use std::sync::{Arc, atomic::Ordering::Relaxed};
use std::time::{Duration, Instant};

pub(super) enum Command {
    Route(usize, Feed),
    Capture(Option<capture::Producer>),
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
    /// The dedicated software clock can run several ticks back-to-back after
    /// a cold decoder starts. Wait for the *next* block as well as the first
    /// during catch-up. WASAPI never calls this or waits on the decoder.
    fn prepare_software_block(&mut self, at: Instant) {
        if self.block.is_some() {
            return;
        }
        let Some(rx) = &self.rx else { return };
        // Bound steady-state jitter per worker tick and total lag per stream.
        // A disconnected source returns immediately and is reported as a gap.
        let mut deadline = at + capture::SOFTWARE_PREFILL;
        if self.count != 0 {
            deadline = deadline.min(Instant::now() + Duration::from_millis(20));
        }
        self.block = rx.recv_deadline(deadline).ok();
        self.offset = 0;
    }

    /// The caller initializes the output to silence. An empty decoder costs
    /// one nonblocking receive per chunk rather than one receive per sample.
    fn add(&mut self, out: &mut [[f32; 2]], gain: f32, peak: &mut [f32; 2]) -> usize {
        let mut rest = out;
        while !rest.is_empty() {
            if self.block.is_none() {
                self.block = self.rx.as_ref().and_then(|rx| rx.try_recv().ok());
                self.offset = 0;
            }
            let Some(block) = &self.block else { break };
            let n = rest.len().min(BLOCK - self.offset);
            for (dst, src) in rest.iter_mut().zip(&block[self.offset..self.offset + n]) {
                for j in 0..2 {
                    let sample = src[j] * gain;
                    peak[j] = peak[j].max(sample.abs());
                    dst[j] += sample;
                }
            }
            self.offset += n;
            self.count += n as u64;
            rest = &mut rest[n..];
            if self.offset == BLOCK {
                self.block = None;
            }
        }
        rest.len()
    }
}

pub(super) struct Mixer {
    shared: Arc<Shared>,
    control: Receiver<Command>,
    readers: [Reader; 2],
    capture: Option<capture::Producer>,
    rate: u32,
}
impl Mixer {
    pub(super) fn new(control: Receiver<Command>, shared: Arc<Shared>, rate: u32) -> Self {
        Self {
            shared,
            control,
            rate,
            readers: Default::default(),
            capture: None,
        }
    }

    fn poll(&mut self) -> bool {
        loop {
            match self.control.try_recv() {
                Ok(Command::Route(i, feed)) => {
                    let (rx, clock) = feed.unzip();
                    self.readers[i] = Reader {
                        rx,
                        clock,
                        ..Default::default()
                    };
                }
                Ok(Command::Capture(next)) => self.capture = next,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }

    pub(super) fn output<T: cpal::SizedSample + cpal::FromSample<f32>>(
        &mut self,
        data: &mut [T],
        channels: usize,
        silent_monitor: bool,
    ) {
        if self.shared.fault.load(Relaxed)
            || !self.poll()
            || (self.capture.is_none()
                && self
                    .readers
                    .iter()
                    .zip(&self.shared.taps)
                    .all(|(reader, tap)| reader.rx.is_none() || tap.paused.load(Relaxed)))
        {
            data.fill(T::EQUILIBRIUM);
            return;
        }
        let mut rest = data.chunks_exact_mut(channels);
        self.render(Instant::now(), rest.len(), |mixed| {
            for (frame, pair) in rest.by_ref().take(mixed.len()).zip(mixed) {
                if channels == 1 {
                    frame[0] = T::from_sample((pair[0] + pair[1]) * 0.5);
                } else {
                    frame[0] = T::from_sample(pair[0]);
                    frame[1] = T::from_sample(pair[1]);
                    frame[2..].fill(T::EQUILIBRIUM);
                }
            }
        });
        if silent_monitor || self.shared.fault.load(Relaxed) {
            data.fill(T::EQUILIBRIUM);
        }
    }

    /// Offline recording consumes the same decoded inputs and gains at their
    /// nominal rate. This worker exists only for a recording without a monitor.
    pub(super) fn run_silent(mut self, mut origin: Instant) {
        let step = (self.rate as usize / 100).clamp(1, BLOCK);
        let mut cursor = 0u64;
        while self.poll() && self.capture.is_some() {
            let at = origin + Duration::from_secs_f64(cursor as f64 / self.rate as f64);
            let now = Instant::now();
            if now.saturating_duration_since(at)
                > capture::SOFTWARE_PREFILL + Duration::from_millis(100)
            {
                // Don't replay an unbounded history after sleep/resume.
                origin = now;
                cursor = 0;
                continue;
            }
            if at > now {
                std::thread::sleep(at - now);
            }
            for (reader, control) in self.readers.iter_mut().zip(&self.shared.taps) {
                if !control.paused.load(Relaxed) {
                    reader.prepare_software_block(at);
                }
            }
            self.render(at, step, |_| {});
            cursor += step as u64;
        }
    }

    fn render(&mut self, at: Instant, count: usize, mut output: impl FnMut(&[[f32; 2]])) {
        let gain = self
            .shared
            .taps
            .each_ref()
            .map(|t| f32::from_bits(t.gain.load(Relaxed)));
        let paused = self.shared.taps.each_ref().map(|t| t.paused.load(Relaxed));
        let required = self.shared.required.load(Relaxed);
        if let Some(tap) = &mut self.capture {
            tap.begin(at, self.rate);
        }
        let mut peaks = [[0_f32; 2]; 3];
        let mut scratch = [[0.; 2]; BLOCK];
        for i in (0..count).step_by(BLOCK) {
            let mixed = &mut scratch[..(count - i).min(BLOCK)];
            if i != 0 {
                mixed.fill([0.; 2]);
            }
            let mut missing = 0;
            for (bus, reader) in self.readers.iter_mut().enumerate() {
                if !paused[bus] {
                    let absent = reader.add(mixed, gain[bus], &mut peaks[bus]);
                    if required & (1 << bus) != 0 {
                        missing = missing.max(absent);
                    }
                }
            }
            for frame in &mut *mixed {
                for j in 0..2 {
                    let sample = frame[j] * gain[2];
                    peaks[2][j] = peaks[2][j].max(sample.abs());
                    frame[j] = sample.clamp(-1., 1.);
                }
            }
            if let Some(tap) = &mut self.capture {
                tap.send(mixed, required != 0, missing);
            }
            output(mixed);
        }
        for reader in &self.readers {
            if let Some(clock) = &reader.clock {
                clock.samples.store(reader.count, Relaxed);
            }
        }
        for (tap, pair) in self.shared.taps.iter().zip(peaks) {
            for (v, p) in tap.peak.iter().zip(pair) {
                v.fetch_max(p.to_bits(), Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::unbounded;

    #[test]
    fn emergency_and_source_mutes_gate_both_monitor_memory_and_recording() {
        let ctx = eframe::egui::Context::default();
        let mut app =
            crate::Console::new_with_audio(&ctx, Some(crate::audio::Audio::disconnected()));
        let mut source = app.catalog.source(0).clone();
        source.id = 5;
        source.kind = crate::media::Kind::Music;
        source.length = 5.;
        source.audio = true;
        app.playout.decks[1] = crate::deck::Deck::cue(&source, 0., true, false);
        app.catalog.append(source);
        app.playout.bus.program = 5;
        if app.playout.bus.silent() {
            app.playout.bus.mute();
        }
        app.audio.levels = [1.; 3];
        let (tap, input) = capture::Tap::new();
        app.audio.capture = Some(tap.clone());
        let (tx, rx) = unbounded();
        let mut mixer = Mixer::new(rx, app.audio.shared.clone(), 48_000);
        let (feed, data) = unbounded();
        let clock = Clock {
            samples: Default::default(),
            rate: 48_000,
        };
        tx.send(Command::Route(0, Some((data, clock)))).unwrap();
        tx.send(Command::Capture(Some(tap.producer()))).unwrap();
        for (i, sample) in [0.5, 0.125, 0., 0., 0., 0., 0.125, 0., 0.125]
            .into_iter()
            .enumerate()
        {
            match i {
                1 => {
                    app.controls.gain.insert(5, 0.25);
                }
                2 => {
                    app.controls.muted.insert(5);
                }
                3 => {
                    app.controls.muted.remove(&5);
                    app.playout.bus.mute();
                }
                4 | 7 => app.playout.bus.emergency(),
                5 | 8 => app.playout.bus.restore(),
                6 => app.playout.bus.mute(),
                _ => {}
            }
            app.sync_audio_mix();
            feed.send(Box::new([[0.5; 2]; BLOCK])).unwrap();
            let mut monitor = [1_f32; BLOCK * 2];
            mixer.output(&mut monitor, 2, false);
            let block = input.blocks.try_recv().unwrap();
            assert_eq!(block.required, sample != 0., "step {i}");
            assert_eq!(block.missing, 0);
            assert_eq!(monitor, [sample; BLOCK * 2], "step {i}");
            assert_eq!(block.pcm[0], [sample; 2], "step {i}");
        }
    }

    #[test]
    fn software_clock_uses_the_next_decoder_block_during_catch_up() {
        let (tx, rx) = crossbeam_channel::bounded(0);
        let mut reader = Reader {
            rx: Some(rx),
            ..Default::default()
        };
        let clock = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                tx.send_timeout(Box::new([[0.1; 2]; BLOCK]), Duration::from_secs(1))
                    .unwrap();
                std::thread::sleep(Duration::from_millis(2));
                tx.send_timeout(Box::new([[0.3; 2]; BLOCK]), Duration::from_secs(1))
                    .unwrap();
            });
            let mut result = vec![];
            for i in 0..2 {
                reader.prepare_software_block(clock + Duration::from_millis(i * 10));
                let mut dest = [[0.; 2]; BLOCK];
                assert_eq!(reader.add(&mut dest, 1., &mut [0.; 2]), 0);
                result.push(dest[0][0]);
            }
            assert_eq!(result, [0.1, 0.3]);
        });
        assert_eq!(reader.count, 960);
    }

    #[test]
    fn starvation_outputs_silence_and_resumes() {
        let (tx, rx) = unbounded();
        let mut reader = Reader {
            rx: Some(rx),
            ..Default::default()
        };
        let mut data = [[0.; 2]; BLOCK + 12];
        assert_eq!(reader.add(&mut data, 1., &mut [0.; 2]), BLOCK + 12);
        tx.send(Box::new([[0.25, -0.5]; BLOCK])).unwrap();
        assert_eq!(reader.add(&mut data[..9], 1., &mut [0.; 2]), 0);
        assert_eq!(reader.add(&mut data[9..], 1., &mut [0.; 2]), 12);
        assert_eq!(data[..BLOCK], [[0.25, -0.5]; BLOCK]);
        assert_eq!(data[BLOCK..], [[0.; 2]; 12]);
        assert_eq!(reader.count, BLOCK as u64);
    }

    #[test]
    fn monitor_mute_does_not_destroy_recording_and_device_fault_fails_closed() {
        let (tx, rx) = unbounded();
        let shared = Arc::new(Shared::default());
        let mut mixer = Mixer::new(rx, shared.clone(), 48000);
        for tap in &shared.taps {
            tap.gain.store(1_f32.to_bits(), Relaxed);
        }
        let (tap, input) = capture::Tap::new();
        let (feed, data) = unbounded();
        let clock = Clock {
            samples: Default::default(),
            rate: 48000,
        };
        feed.send(Box::new([[0.25, -0.5]; BLOCK])).unwrap();
        tx.send(Command::Route(0, Some((data, clock)))).unwrap();
        tx.send(Command::Capture(Some(tap.producer()))).unwrap();
        let mut monitor = [1_f32; BLOCK * 2];
        mixer.output(&mut monitor, 2, true);
        assert_eq!(monitor, [0.; BLOCK * 2]);
        assert_eq!(input.blocks.try_recv().unwrap().pcm[0], [0.25, -0.5]);
        shared.fault.store(true, Relaxed);
        monitor.fill(1.);
        mixer.output(&mut monitor, 2, false);
        assert_eq!(monitor, [0.; BLOCK * 2]);
        assert!(input.blocks.is_empty());
    }
}
