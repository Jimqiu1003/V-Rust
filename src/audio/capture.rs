//! One bounded, reusable PCM pool per recording. A block names a sample
//! interval on a monotonic time line. A full queue drops that interval only.
use crate::media::{BLOCK, Samples};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};
use std::time::{Duration, Instant};

// Keep a full four-second local spill plus startup allowance in PCM.
// At 48 kHz 512 blocks cost 1.875 MiB. Bound memory at unusual rates.
// The callback never allocates, blocks, or touches the spill file.
const BLOCKS: usize = 512;
fn capacity(rate: u32) -> usize {
    (rate as usize * BLOCKS)
        .div_ceil(48_000)
        .clamp(BLOCKS, 2048)
}

// Allow for a cold, off-thread FFmpeg start. The software clock can catch up
// inside this interval. A missing decoder still has a finite deadline.
pub(crate) const SOFTWARE_PREFILL: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(crate) struct Health {
    pub software: AtomicBool,
    pub monitor_lost: AtomicBool,
    pub dropped: AtomicU64,
    pub required: AtomicBool,
    last_active_ns: AtomicU64,
    pub starved: AtomicU64,
    pub missing: AtomicU64,
    last_us: AtomicU64,
    first_picture: OnceLock<Instant>,
    cutoff: OnceLock<Instant>,
}

pub(crate) struct Block {
    pub epoch: Instant,
    pub first: u64,
    pub len: usize,
    pub required: bool,
    pub missing: usize,
    pub pcm: Samples,
}

pub(crate) struct Input {
    armed_at: Instant,
    pub blocks: Receiver<Block>,
    recycle: Sender<Samples>,
    pub health: Arc<Health>,
}
impl Input {
    pub fn first_picture(&self, at: Instant) {
        let _ = self.health.first_picture.set(at);
    }

    /// An audible cue may already have been muted while waiting for the
    /// first picture. Its pre-roll must not invalidate a silent recording.
    pub fn expected_since(&self, first: Instant) -> bool {
        let last = self.health.last_active_ns.load(Relaxed);
        self.health.required.load(Relaxed)
            || (last != 0 && self.armed_at + Duration::from_nanos(last) > first)
    }

    pub fn release(&self, block: Block) {
        let _ = self.recycle.try_send(block.pcm);
    }
}

#[derive(Clone)]
pub(crate) struct Tap {
    start: Instant,
    tx: Sender<Block>,
    free: Receiver<Samples>,
    pub health: Arc<Health>,
}
impl Tap {
    #[cfg(test)]
    pub fn new() -> (Self, Input) {
        Self::with_rate(48_000)
    }

    pub fn with_rate(rate: u32) -> (Self, Input) {
        let count = capacity(rate);
        let (tx, blocks) = bounded(count);
        let (recycle, free) = bounded(count);
        for _ in 0..count {
            recycle.try_send(Box::new([[0.; 2]; BLOCK])).unwrap();
        }
        let health: Arc<Health> = Arc::default();
        let armed_at = Instant::now();
        (
            Self {
                start: armed_at,
                tx,
                free,
                health: health.clone(),
            },
            Input {
                armed_at,
                blocks,
                recycle,
                health,
            },
        )
    }

    pub fn expect(&self, required: bool) {
        if self.health.cutoff.get().is_some() {
            return;
        }
        if self.health.required.swap(required, Relaxed) && !required {
            self.health
                .last_active_ns
                .store(self.start.elapsed().as_nanos().max(1) as u64, Relaxed);
        }
    }

    pub(crate) fn first_picture_at(&self) -> Option<Instant> {
        self.health.first_picture.get().copied()
    }

    pub fn stop_at(&self, cutoff: Instant) {
        let _ = self.health.cutoff.set(cutoff);
    }

    pub fn stalled(&self) -> bool {
        let last = self.health.last_us.load(Relaxed);
        (self.start.elapsed().as_micros() as u64).saturating_sub(last) > 400_000
    }

    pub fn producer(&self) -> Producer {
        Producer {
            tap: self.clone(),
            epoch: None,
            next: 0,
            rate: 0,
        }
    }
}

pub(crate) struct Producer {
    tap: Tap,
    epoch: Option<Instant>,
    next: u64,
    rate: u32,
}

impl Producer {
    /// Keep a sample counter between callbacks instead of converting scheduler
    /// jitter into inserted/deleted samples. Re-anchor after large discontinuities.
    pub fn begin(&mut self, now: Instant, rate: u32) {
        self.rate = rate;
        self.tap
            .health
            .last_us
            .store(self.tap.start.elapsed().as_micros() as u64, Relaxed);
        let epoch = self.epoch.get_or_insert(now);
        let expected = *epoch + Duration::from_secs_f64(self.next as f64 / rate as f64);
        if expected.max(now) - expected.min(now) > Duration::from_millis(50) {
            *epoch = now;
            self.next = 0;
        }
    }

    /// The callback has no allocator or blocking receive in its recording path.
    pub fn send(&mut self, mixed: &[[f32; 2]], required: bool, missing: usize) {
        let first = self.next;
        self.next += mixed.len() as u64;
        let epoch = self.epoch.expect("begin callback before sending PCM");
        // The device may keep rendering for seconds while the writer drains.
        // Never allow post-stop drops or starvation to alter this recording.
        let mut len = mixed.len();
        if let Some(&cutoff) = self.tap.health.cutoff.get() {
            // Round both offsets against the same origin as the writer.
            // Rounding (cut - epoch) on its own can lose one final sample.
            let origin = self
                .tap
                .health
                .first_picture
                .get()
                .copied()
                .unwrap_or(epoch);
            let end =
                sample_offset(cutoff, origin, self.rate) - sample_offset(epoch, origin, self.rate);
            if i128::from(first) >= end {
                return;
            }
            len = len.min((end - i128::from(first)) as usize);
        }
        let missing = missing.saturating_sub(mixed.len() - len);
        if missing > 0 {
            self.tap.health.starved.fetch_add(missing as u64, Relaxed);
        }
        let Ok(mut pcm) = self.tap.free.try_recv() else {
            self.tap.health.dropped.fetch_add(len as u64, Relaxed);
            return;
        };
        pcm[..len].copy_from_slice(&mixed[..len]);
        let _ = self.tap.tx.try_send(Block {
            epoch,
            first,
            len,
            required,
            missing,
            pcm,
        });
    }
}

pub(crate) fn elapsed_samples(elapsed: Duration, rate: u32) -> u64 {
    ((elapsed.as_nanos() * u128::from(rate) + 500_000_000) / 1_000_000_000) as u64
}

pub(crate) fn sample_offset(at: Instant, origin: Instant, rate: u32) -> i128 {
    if at >= origin {
        i128::from(elapsed_samples(at - origin, rate))
    } else {
        -i128::from(elapsed_samples(origin - at, rate))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_stop_cuts_the_last_block_and_ignores_later_overruns() {
        let (tap, input) = Tap::new();
        let mut producer = tap.producer();
        let epoch = Instant::now();
        producer.begin(epoch, 48_000);
        tap.stop_at(epoch + Duration::from_millis(5));
        tap.stop_at(epoch + Duration::from_secs(2));
        tap.expect(true);
        producer.send(&[[0.5; 2]; BLOCK], false, 240);
        for _ in 0..=BLOCKS {
            producer.send(&[[0.; 2]; BLOCK], true, BLOCK);
        }
        let last = input.blocks.try_recv().unwrap();
        assert_eq!((last.len, last.missing), (240, 0));
        assert!(input.blocks.is_empty());
        assert!(!input.expected_since(epoch));
        assert_eq!(tap.health.starved.load(Relaxed), 0);
        assert_eq!(tap.health.dropped.load(Relaxed), 0);
    }

    #[test]
    fn pcm_budget_covers_the_burst_and_is_bounded_for_extreme_device_rates() {
        for rate in [8_000, 44_100, 48_000, 96_000, 192_000] {
            assert!(capacity(rate) * BLOCK >= 5 * rate as usize);
        }
        assert_eq!(capacity(768_000), 2048);
    }

    #[test]
    fn full_pool_keeps_the_hole_and_reuses_released_storage() {
        let (tap, input) = Tap::new();
        let mut writer = tap.producer();
        let epoch = Instant::now();
        writer.begin(epoch, 48_000);
        for _ in 0..=BLOCKS {
            writer.send(&[[1., -1.]; BLOCK], true, 0);
        }
        assert_eq!(input.blocks.len(), BLOCKS);
        assert_eq!(tap.health.dropped.load(Relaxed), BLOCK as u64);
        let first = input.blocks.try_recv().unwrap();
        let ptr = first.pcm.as_ptr();
        input.release(first);
        writer.send(&[[0.25, 0.125]; 12], false, 0);
        let after = input.blocks.try_iter().last().unwrap();
        assert_eq!(after.pcm.as_ptr(), ptr);
        assert_eq!(after.first, (BLOCK + BLOCKS * BLOCK) as u64);
        assert_eq!(after.len, 12);
    }

    #[test]
    fn device_jitter_does_not_move_the_sample_clock_but_a_pause_does() {
        let (tap, input) = Tap::new();
        let mut writer = tap.producer();
        let epoch = Instant::now();
        for ms in [0, 7, 22, 700] {
            writer.begin(epoch + Duration::from_millis(ms), 48_000);
            writer.send(&[[0.; 2]; BLOCK], false, 0);
        }
        let blocks: Vec<_> = input.blocks.try_iter().collect();
        assert_eq!(blocks[2].epoch, epoch);
        assert_eq!(blocks[2].first, 960);
        assert_eq!(blocks[3].epoch, epoch + Duration::from_millis(700));
        assert_eq!(blocks[3].first, 0);
    }
}
