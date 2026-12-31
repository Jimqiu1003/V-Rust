//! Machine profile and the thread budget derived from it.
//!
//! The console meets very different hosts: a 24-thread workstation in the
//! office, a 4-core classroom box, a laptop with a small GPU. A thread count
//! fixed to suit one starves the next, so the numbers the decoders and the
//! encoder ask for are computed here from what the machine reports.

use crate::text::tr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::thread;

/// d3d11va availability. Zero means untested, 3 means pending. Unknown is
/// read as available: a wrong yes costs one failed attempt that the decoder
/// already retries in software, while a wrong no would drop GPU decoding on a
/// machine that has it.
static ACCELERATOR: AtomicU8 = AtomicU8::new(0);

/// A common process budget, including the Windows image workers.
pub use stage_gpu::core_budget as cores;

/// Threads one FFmpeg decode may spend. Three decks, the paint thread and the
/// encoder share the machine, and the filter chain (fps, scale, setsar) works a
/// frame at a time, so it gets a single thread of its own.
///
/// The count follows the class of host rather than the raw core count. A 720p
/// decode fits in two helper threads with a wide margin, and hybrid parts
/// report more threads than they have cores: an i5-13420H shows twelve threads
/// on eight cores (four of them efficiency cores), where handing each deck
/// three threads pushes the paint loop onto the slow cores. Pure big-core hosts
/// past sixteen threads are the only ones with threads to spare.
pub fn decoder_threads() -> usize {
    decode_budget(cores())
}
pub fn decode_budget(cores: usize) -> usize {
    budget(cores).0
}

/// x264 threads. ultrafast with sliced threads stops gaining past a handful of
/// workers, so every extra one is a core the decoders and the paint thread
/// cannot use.
pub fn encoder_threads() -> usize {
    budget(cores()).1
}

/// Import workers. Each job starts an ffprobe and decodes a first frame, so
/// the count stays low enough for the paint thread and any running deck to
/// keep their cores.
pub fn import_workers() -> usize {
    (cores() / 4).clamp(1, 3)
}

/// Decoder and encoder threads for a host reporting `cores` logical
/// processors. Split out so the classes can be checked without the hardware.
fn budget(cores: usize) -> (usize, usize) {
    let decode = match cores {
        0..=4 => 1,
        5..=16 => 2,
        _ => 3,
    };
    (decode, (cores / 2).clamp(2, 4))
}

/// Whether a GPU decoder is worth trying first.
pub fn hardware_decode() -> bool {
    ACCELERATOR.load(Ordering::Relaxed) != 2
}

/// Initialize the actual D3D device; individual codecs can still fall back. Runs off the paint thread:
/// starting the process costs a few hundred milliseconds, which would land on
/// the first frame as a visible stall.
pub fn probe() {
    if ACCELERATOR
        .compare_exchange(0, 3, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    if thread::Builder::new()
        .name("ffmpeg-probe".into())
        .spawn(|| {
            let listed = crate::media::command("ffmpeg")
                .args([
                    "-hide_banner",
                    "-init_hw_device",
                    "d3d11va=stage",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=size=32x32",
                    "-frames:v",
                    "1",
                    "-f",
                    "null",
                    "-",
                ])
                .output()
                .map(|out| if out.status.success() { 1 } else { 2 })
                // Missing FFmpeg says nothing about the adapter.
                .unwrap_or(0);
            ACCELERATOR.store(listed, Ordering::Relaxed);
        })
        .is_err()
    {
        ACCELERATOR.store(0, Ordering::Relaxed);
    }
}

/// What the settings panel shows, so the operator can see what was chosen.
pub fn summary() -> String {
    let accel = match ACCELERATOR.load(Ordering::Relaxed) {
        _ if crate::media::Policy::current() == crate::media::Policy::Software => {
            tr("软件解码", "CPU decode")
        }
        0 if crate::engine::active() => tr("D3D11 · 按素材选择解码", "D3D11 · per-clip decode"),
        0 => tr("未探测", "unprobed"),
        1 => tr("D3D11 设备可用", "D3D11 ready"),
        2 => tr("软件解码", "CPU decode"),
        _ => tr("探测中", "probing"),
    };
    format!(
        "{} {} · {} · {} {}",
        cores(),
        tr("逻辑核", "cores"),
        accel,
        decoder_threads(),
        tr("线程/路", "threads per input")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_budget_follows_the_host_class() {
        // Small boxes decode on one thread; laptops and hybrid parts report
        // more threads than cores and get two; only wide hosts get three.
        assert_eq!(budget(4), (1, 2));
        assert_eq!(budget(8), (2, 4)); // i7-7700: four cores, eight threads
        assert_eq!(budget(12), (2, 4)); // i5-13420H: four fast and four slow cores
        assert_eq!(budget(24), (3, 4));
    }

    #[test]
    fn summary_reports_the_detected_core_count() {
        assert!(summary().starts_with(&format!("{} ", cores())));
    }
}
