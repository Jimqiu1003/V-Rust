//! Synchronous image stripes on the Windows worker pool. The caller also
//! drains the queue, so a busy pool never blocks progress on an unstarted job.
use egui::Color32;
use std::{
    ffi::c_void,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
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
static WORKERS: LazyLock<usize> = LazyLock::new(|| {
    std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).clamp(1, 8))
});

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
    if pixels.len() < 240_000 || width == 0 || *WORKERS < 2 || !pixels.len().is_multiple_of(width) {
        f(0, pixels);
        return;
    }
    // Smaller bands let faster cores take more of a mixed P/E-core job,
    // including frames where only a small part of the image is changing.
    let rows = (pixels.len() / width).div_ceil(*WORKERS * 4);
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
        *WORKERS,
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
