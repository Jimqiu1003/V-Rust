//! Time in the recording is measured from the first captured program picture.
//! All counters are stereo sample frames, not interleaved scalar values.
use crate::audio::capture::{Block, Input, SOFTWARE_PREFILL, sample_offset};
use crate::media::Fps;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

pub(crate) fn frame_count(elapsed: Duration, fps: Fps) -> u64 {
    let denominator = u128::from(fps.den) * 1_000_000_000;
    ((elapsed.as_nanos() * u128::from(fps.num) + denominator / 2) / denominator)
        .clamp(1, u128::from(u64::MAX)) as u64
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AudioReport {
    pub rate: u32,
    pub software: bool,
    pub monitor_lost: bool,
    pub required: bool,
    pub expected_samples: u64,
    pub decoded_samples: u64,
    pub decoder_gap_samples: u64,
    pub capture_gap_samples: u64,
    pub dropped_samples: u64,
    pub preroll_samples: u64,
    pub late_samples: u64,
    pub end_padding_samples: u64,
}

impl AudioReport {
    /// Silence supplied by an actual decoder is valid audio. A missing input,
    /// or more than the small allowance for startup and an incomplete final
    /// device block, must never be reported as a successful audio track.
    pub fn complete(&self) -> bool {
        !self.required
            || (self.rate > 0
                && self.decoded_samples > 0
                && self.expected_samples
                    == self.decoded_samples + self.decoder_gap_samples + self.capture_gap_samples
                && self.decoder_gap_samples <= u64::from(self.rate) / 10
                && self.capture_gap_samples <= u64::from(self.rate) / 20
                && (self.dropped_samples == 0 || self.capture_gap_samples == 0))
    }

    pub fn missing_ms(&self) -> u64 {
        (self.decoder_gap_samples + self.capture_gap_samples) * 1000 / u64::from(self.rate.max(1))
    }
}

pub(super) struct Timeline {
    input: Input,
    clock: Instant,
    held: Option<(Block, usize)>,
    next: u64,
    report: AudioReport,
}

impl Timeline {
    pub fn new(input: Input, clock: Instant, rate: u32) -> Self {
        input.first_picture(clock);
        Self {
            input,
            clock,
            held: None,
            next: 0,
            report: AudioReport {
                rate,
                ..Default::default()
            },
        }
    }

    fn position(&self, block: &Block) -> i128 {
        sample_offset(block.epoch, self.clock, self.report.rate) + i128::from(block.first)
    }

    fn gap(&mut self, frames: u64, required: bool) {
        if required {
            self.report.expected_samples += frames;
            self.report.capture_gap_samples += frames;
            self.input.health.missing.fetch_add(frames, Relaxed);
        }
    }

    /// Fill just this frame's time interval. A late block can no longer move
    /// the sound of one cue into the next cue. A packet straddling zero or
    /// a frame boundary contributes only its overlapping sample range.
    pub fn fill(&mut self, out: &mut [f32], stop: Option<u64>) {
        out.fill(0.);
        let first = self.next;
        self.next += out.len() as u64 / 2;
        let end = stop.unwrap_or(self.next).clamp(first, self.next);
        self.report.end_padding_samples += self.next - end;
        let mut cursor = first;
        let grace = if self.input.health.software.load(Relaxed) {
            SOFTWARE_PREFILL + Duration::from_millis(50)
        } else {
            Duration::from_millis(30)
        };
        let deadline =
            self.clock + Duration::from_secs_f64(end as f64 / self.report.rate as f64) + grace;
        while cursor < end {
            let needed = self.input.health.required.load(Relaxed);
            let block = self.held.take().or_else(|| {
                let packet = if needed {
                    self.input.blocks.recv_deadline(deadline).ok()
                } else {
                    self.input.blocks.try_recv().ok()
                };
                packet.map(|b| (b, 0))
            });
            let Some((block, mut offset)) = block else {
                self.gap(end - cursor, needed);
                break;
            };
            let start = self.position(&block);
            let at = start + offset as i128;
            if at > i128::from(cursor) {
                let until = at.min(i128::from(end)) as u64;
                self.gap(until - cursor, needed || block.required);
                cursor = until;
            } else if at < i128::from(cursor) {
                let skipped = (i128::from(cursor) - at).min((block.len - offset) as i128) as usize;
                let before = (-at).clamp(0, skipped as i128) as usize;
                self.report.preroll_samples += before as u64;
                self.report.late_samples += (skipped - before) as u64;
                offset += skipped;
            }
            let n = (block.len - offset).min((end - cursor) as usize);
            let out_offset = (cursor - first) as usize * 2;
            let source = &block.pcm[offset..offset + n];
            out[out_offset..out_offset + n * 2].copy_from_slice(source.as_flattened());
            if block.required {
                // A short decode always leaves an empty tail in this block.
                let valid = (block.len - block.missing).saturating_sub(offset).min(n);
                self.report.expected_samples += n as u64;
                self.report.decoded_samples += valid as u64;
                self.report.decoder_gap_samples += (n - valid) as u64;
            }
            offset += n;
            cursor += n as u64;
            if offset == block.len {
                self.input.release(block);
            } else {
                self.held = Some((block, offset));
            }
        }
    }

    pub fn finish(mut self) -> AudioReport {
        let health = &self.input.health;
        self.report.software = health.software.load(Relaxed);
        self.report.monitor_lost = health.monitor_lost.load(Relaxed);
        self.report.required =
            self.report.expected_samples != 0 || self.input.expected_since(self.clock);
        self.report.dropped_samples = health.dropped.load(Relaxed);
        self.report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::capture::{Tap, elapsed_samples};
    use crate::media::BLOCK;

    #[test]
    fn one_epoch_trims_preroll_and_does_not_move_the_pulse() {
        let frame = Instant::now() + Duration::from_millis(200);
        for lead in [0, 20] {
            let (tap, input) = Tap::new();
            tap.expect(true);
            let mut writer = tap.producer();
            writer.begin(frame - Duration::from_millis(lead * 10), 48_000);
            for n in 0..lead + 25 {
                let sample = if n == lead + 10 { 1. } else { 0. };
                writer.send(&[[sample; 2]; BLOCK], true, 0);
            }
            let mut track = Timeline::new(input, frame, 48_000);
            let mut out = vec![0.; 48_000 / 2];
            for chunk in out.chunks_mut(3202) {
                track.fill(chunk, None);
            }
            assert_eq!(out.iter().position(|v| *v == 1.), Some(9600));
            let report = track.finish();
            assert!(report.complete());
            assert_eq!(report.preroll_samples, lead * 480);
            assert_eq!(report.decoded_samples, 12_000);
        }
    }

    #[test]
    fn fractional_epoch_rounding_cannot_lose_the_last_sample() {
        let (tap, input) = Tap::new();
        tap.expect(true);
        let epoch = Instant::now();
        // 12 microseconds is just over half a 48 kHz sample. Each interval
        // rounds up when measured from the picture. Their sum only rounds once.
        let first = epoch + Duration::from_micros(12);
        let mut track = Timeline::new(input, first, 48_000);
        let mut producer = tap.producer();
        producer.begin(epoch, 48_000);
        tap.stop_at(first + Duration::from_micros(12));
        producer.send(&[[0.25; 2]; BLOCK], true, 0);
        let mut out = [0.; 4];
        track.fill(&mut out, Some(1));
        assert_eq!(out, [0.25, 0.25, 0., 0.]);
        let report = track.finish();
        assert_eq!(report.capture_gap_samples, 0);
        assert_eq!(report.decoded_samples, 1);
        assert!(report.complete());
    }

    #[test]
    fn partial_preroll_gap_late_block_and_stop_keep_sample_positions() {
        let (tap, input) = Tap::new();
        tap.expect(true);
        let frame = Instant::now() + Duration::from_millis(10);
        let mut first = tap.producer();
        first.begin(frame - Duration::from_millis(5), 48_000);
        first.send(&[[1.; 2]; BLOCK], true, 0);
        let mut second = tap.producer();
        second.begin(frame + Duration::from_millis(10), 48_000);
        second.send(&[[2.; 2]; BLOCK], true, 0);
        let mut track = Timeline::new(input, frame, 48_000);
        let mut out = vec![0.; BLOCK * 4];
        track.fill(&mut out, Some(720));
        assert_eq!(out[0..480], [1.; 480]);
        assert_eq!(out[480..960], [0.; 480]);
        assert_eq!(out[960..1440], [2.; 480]);
        assert_eq!(out[1440..], [0.; 480]);
        let report = track.finish();
        assert_eq!(report.preroll_samples, 240);
        assert_eq!(report.capture_gap_samples, 240);
        assert_eq!(report.end_padding_samples, 240);
        assert_eq!(report.decoded_samples, 480);
    }

    #[test]
    fn delayed_blocks_are_discarded_instead_of_slipping_into_the_next_slot() {
        let (tap, input) = Tap::new();
        let now = Instant::now();
        let mut writer = tap.producer();
        writer.begin(now, 48_000);
        let mut track = Timeline::new(input, now, 48_000);
        let mut out = [0.; 960];
        track.fill(&mut out, None);
        writer.send(&[[1.; 2]; BLOCK], true, 0);
        writer.send(&[[2.; 2]; BLOCK], true, 0);
        track.fill(&mut out, None);
        assert_eq!(out, [2.; 960]);
        assert_eq!(track.finish().late_samples, 480);
    }

    #[test]
    fn mute_before_first_picture_excludes_pre_roll_but_a_missing_cue_after_start_fails() {
        let (tap, input) = Tap::new();
        tap.expect(true);
        tap.expect(false);
        let clock = Instant::now();
        let mut track = Timeline::new(input, clock + Duration::from_millis(1), 48_000);
        track.fill(&mut [0.; BLOCK * 2], None);
        let report = track.finish();
        assert!(!report.required && report.complete());

        let (tap, input) = Tap::new();
        tap.expect(true);
        tap.expect(false);
        let report = Timeline::new(input, clock - Duration::from_millis(10), 48_000).finish();
        assert!(report.required && !report.complete());
    }

    #[test]
    fn missing_expected_pcm_fails_but_intentional_silence_is_valid() {
        for (required, missing, valid) in
            [(false, BLOCK, true), (true, BLOCK, false), (true, 0, true)]
        {
            let (tap, input) = Tap::new();
            tap.expect(required);
            let zero = Instant::now();
            let mut writer = tap.producer();
            writer.begin(zero, 48_000);
            writer.send(&[[0.; 2]; BLOCK], required, missing);
            let mut track = Timeline::new(input, zero, 48_000);
            track.fill(&mut [0.; BLOCK * 2], None);
            assert_eq!(track.finish().complete(), valid);
        }
    }

    #[test]
    fn rates_and_long_runs_have_one_stop_boundary() {
        for fps in [
            Fps::new(25, 1),
            Fps::new(30000, 1001),
            Fps::default(),
            Fps::new(60000, 1001),
        ] {
            for seconds in [1, 60, 8 * 3600] {
                let elapsed = Duration::from_secs(seconds);
                assert_eq!(
                    frame_count(elapsed, fps),
                    (seconds as f64 * fps.as_f64()).round() as u64
                );
                assert_eq!(elapsed_samples(elapsed, 48000), seconds * 48000);
            }
        }
    }
}
