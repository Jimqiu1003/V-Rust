//! Synchronous image stripes on the Windows worker pool. The caller also
//! drains the queue, so a busy pool never blocks progress on an unstarted job.
use egui::Color32;
use std::{
    ffi::c_void,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

type Handle = *mut c_void;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateThreadpoolWork(
        callback: unsafe extern "system" fn(Handle, Handle, Handle),
        context: Handle,
        environment: Handle,
    ) -> Handle;
    fn SubmitThreadpoolWork(work: Handle);
    fn WaitForThreadpoolWorkCallbacks(work: Handle, cancel: i32);
    fn CloseThreadpoolWork(work: Handle);
}
/// Shared by playback, import, encoding and the image kernels. Sample once per
/// process. The diagnostic override also limits work submitted to Win32.
pub fn core_budget() -> usize {
    static CORES: LazyLock<usize> = LazyLock::new(|| {
        std::env::var("VRUST_CORES")
            .ok()
            .and_then(|s| s.parse().ok())
            .filter(|n| (1..=256).contains(n))
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, usize::from))
    });
    *CORES
}

// Each call processes stripes itself. Share a bounded number of helper slots
// across concurrent page, transition and poster work. Never wait for a slot:
// if all are busy, the caller can still complete every row on its own.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

fn helpers(cores: usize, pixels: usize) -> usize {
    // Reserve a logical core for the audio/UI scheduler, cap jobs on hybrid
    // machines, and avoid dispatching a full pool to process small images.
    cores.saturating_sub(2).min(7).min(pixels / 240_000)
}

struct Slots(usize);
impl Slots {
    fn claim(limit: usize) -> Self {
        let mut active = ACTIVE.load(Ordering::Relaxed);
        while active < limit {
            match ACTIVE.compare_exchange_weak(active, limit, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return Self(limit - active),
                Err(n) => active = n,
            }
        }
        Self(0)
    }
}

impl Drop for Slots {
    fn drop(&mut self) {
        if self.0 > 0 {
            ACTIVE.fetch_sub(self.0, Ordering::Relaxed);
        }
    }
}

unsafe extern "system" fn callback<F: Fn() + Sync>(_: Handle, context: Handle, _: Handle) {
    // SAFETY: bands keeps the closure alive until all callbacks finish.
    let run = unsafe { &*context.cast::<F>() };
    run();
}
fn dispatch<F: Fn() + Sync>(run: &F, count: usize) {
    // SAFETY: the work object is private to this invocation. The shared
    // closure is Sync, contains all panics, and is never moved while pending.
    unsafe {
        let work = CreateThreadpoolWork(
            callback::<F>,
            std::ptr::from_ref(run).cast_mut().cast(),
            std::ptr::null_mut(),
        );
        if work.is_null() {
            run();
            return;
        }
        for _ in 1..count {
            SubmitThreadpoolWork(work);
        }
        run();
        WaitForThreadpoolWorkCallbacks(work, 1);
        CloseThreadpoolWork(work);
    }
}
pub fn bands(pixels: &mut [Color32], width: usize, f: impl Fn(usize, &mut [Color32]) + Sync) {
    if pixels.len() < 240_000 || width == 0 || !pixels.len().is_multiple_of(width) {
        f(0, pixels);
        return;
    }
    let slots = Slots::claim(helpers(core_budget(), pixels.len()));
    if slots.0 == 0 {
        f(0, pixels);
        return;
    }
    // Smaller bands let faster cores take more of a mixed P/E-core job,
    // including frames where only a small part of the image is changing.
    let rows = (pixels.len() / width).div_ceil((1 + slots.0) * 4);
    let queue = Mutex::new(pixels.chunks_mut(rows * width).enumerate());
    let failed = AtomicBool::new(false);
    dispatch(
        &|| {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                loop {
                    let next = queue.lock().unwrap().next();
                    let Some((band, slice)) = next else { break };
                    f(band * rows, slice);
                }
            }));
            if result.is_err() {
                failed.store(true, Ordering::Release);
            }
        },
        1 + slots.0,
    );
    assert!(!failed.load(Ordering::Acquire), "image worker failed");
}

#[test]
fn disjoint_complete_stripes() {
    let mut image = vec![Color32::BLACK; 777 * 503];
    bands(&mut image, 777, |y, p| {
        for (i, c) in p.iter_mut().enumerate() {
            *c = Color32::from_gray((y + i / 777) as u8);
        }
    });
    for (i, c) in image.iter().enumerate() {
        assert_eq!(*c, Color32::from_gray((i / 777) as u8));
    }
}

#[test]
fn workers_share_the_core_budget_and_stay_useful() {
    assert_eq!(helpers(1, 3840 * 2160), 0);
    assert_eq!(helpers(2, 1920 * 1080), 0);
    assert_eq!(helpers(4, 1920 * 1080), 2);
    assert_eq!(helpers(8, 640 * 480), 1);
    assert_eq!(helpers(24, 3840 * 2160), 7);
}
