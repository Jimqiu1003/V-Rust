//! Shared by the audience renderer and the offscreen record canvas.
//! Hold at most one not-yet-accepted picture. A full encoder queue never
//! stalls the operator thread. The encoder owns each submitted texture.
use super::{Arc, Instant, RenderStats, Result, Surface, ema};
use crate::encoder::{Capture, TimedCapture};
use crossbeam_channel::Sender;
use stage_gpu::{CapturePlan, Chroma, Readback, ReadbackFormat};

#[derive(Default)]
pub(super) struct Readbacks {
    pending: Option<(Instant, Arc<Readback>)>,
    pool: Vec<Arc<Readback>>,
    plan: Option<CapturePlan>,
}

fn slots([w, h]: [usize; 2]) -> usize {
    // Cache up to 32 MiB at standard sizes, with at least one reusable slot
    // when a single picture exceeds that. In-flight frames belong to the writer.
    (32 * 1024 * 1024 / w.saturating_mul(h).saturating_mul(4).max(1)).clamp(1, 3)
}

// When the writer holds the first few frames, keep tracking newer staging
// textures. Removing a cache reference never releases the writer's lease.
fn remember<T>(pool: &mut Vec<Arc<T>>, item: &Arc<T>, limit: usize) {
    if pool.len() >= limit {
        pool.remove(0);
    }
    pool.push(item.clone());
}

impl Readbacks {
    pub(super) fn submit(
        &mut self,
        surface: &Surface,
        mode: Option<Chroma>,
        changed: bool,
        tx: Option<Sender<TimedCapture>>,
        stats: &mut RenderStats,
    ) -> Result<bool> {
        let Some(mode) = mode else {
            self.pending = None;
            self.pool.clear();
            self.plan = None;
            return Ok(false);
        };
        let replaced = changed && self.pending.is_some();
        if changed {
            let started = Instant::now();
            // The previous pending picture may be recycled even when all
            // cached entries are in flight. Never mutate an encoder lease.
            let old = self.pending.take().map(|(_, frame)| frame);
            let spare = old
                .and_then(|frame| Arc::try_unwrap(frame).ok())
                .or_else(|| {
                    self.pool
                        .iter()
                        .position(|v| Arc::strong_count(v) == 1)
                        .and_then(|i| Arc::try_unwrap(self.pool.swap_remove(i)).ok())
                });
            let reused = spare.is_some();
            let plan = self
                .plan
                .get_or_insert_with(|| CapturePlan::new(surface, mode));
            let frame = Arc::new(plan.capture(surface, spare)?);
            let [w, h] = frame.size();
            let pixels = (w * h) as u64;
            stats.readback_payload_bytes += match frame.format() {
                ReadbackFormat::Rgba => pixels * 4,
                ReadbackFormat::Nv12 => {
                    stats.nv12_readbacks += 1;
                    pixels * 3 / 2
                }
            };
            remember(&mut self.pool, &frame, slots(frame.size()));
            self.pending = Some((started, frame));
            stats.readback_ms = ema(stats.readback_ms, started.elapsed().as_secs_f32() * 1000.);
            stats.readbacks += 1;
            stats.readback_reuses += u64::from(reused);
        }
        if let Some(tx) = tx
            && let Some((at, frame)) = &self.pending
            && tx.try_send((*at, Capture::Gpu(frame.clone()))).is_ok()
        {
            self.pending = None;
        }
        Ok(replaced)
    }
}

#[test]
fn a_slow_first_lease_does_not_prevent_reuse_of_later_readbacks() {
    let first = Arc::new(11);
    let second = Arc::new(22);
    let mut pool = vec![first.clone(), second.clone()];
    remember(&mut pool, &Arc::new(33), 2);
    assert_eq!(pool.len(), 2);
    assert_eq!(Arc::strong_count(&first), 1);
    assert_eq!(*first, 11);
    assert_eq!(Arc::try_unwrap(pool.pop().unwrap()), Ok(33));
    assert_eq!(Arc::strong_count(&second), 2);
    assert_eq!(*second, 22);
}

#[test]
fn cache_depth_tracks_frame_bytes() {
    assert_eq!(slots([1920, 1080]), 3);
    assert_eq!(slots([2560, 1440]), 2);
    assert_eq!(slots([3840, 2160]), 1);
    assert_eq!(slots([8192, 4320]), 1);
}
