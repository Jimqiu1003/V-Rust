//! Per-thread multimedia scheduling for deadline-sensitive work. No global
//! settings, process priority or timer resolution changes.
use windows::Win32::{
    Foundation::HANDLE,
    System::Threading::{AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW},
};

/// A thread-affine guard. If MMCSS is unavailable, run at normal priority.
#[must_use]
pub struct PlaybackTask {
    handle: Option<HANDLE>,
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

impl PlaybackTask {
    pub fn enter() -> Self {
        let mut index = 0;
        // SAFETY: the task name is static and terminated. The service writes
        // only to the local index. A missing or disabled service is harmless.
        let handle =
            unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Playback"), &mut index) }
                .ok();
        Self {
            handle,
            _thread: std::marker::PhantomData,
        }
    }
    pub fn active(&self) -> bool {
        self.handle.is_some()
    }
}

impl Drop for PlaybackTask {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            // SAFETY: this guard cannot cross threads or be cloned. Revert
            // exactly one successful association on the original thread.
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(handle);
            }
        }
    }
}
