//! eframe supplies no HWND for an immediate child. On Windows it creates
//! that viewport synchronously on the caller's UI thread. Accept exactly one
//! new, hidden sibling in this scope, then use its guarded HWND until close.
use super::*;

enum Binding {
    Active(HWND),
    Creating(Vec<HWND>),
}

/// Keep this token on the UI thread across one immediate viewport call.
pub struct GlowViewport {
    root: isize,
    binding: Binding,
}

fn thread_windows() -> Option<Vec<HWND>> {
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
        // SAFETY: EnumThreadWindows is synchronous and owns the only
        // reference to this vector for the duration of enumeration.
        unsafe { (*(data as *mut Vec<HWND>)).push(hwnd) };
        1
    }
    let mut windows = Vec::new();
    // SAFETY: visit only appends to this stack-owned collection.
    let ok = unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(visit),
            &mut windows as *mut _ as LPARAM,
        )
    };
    (ok != 0).then_some(windows)
}

impl GlowViewport {
    pub fn begin(root: isize) -> Option<Self> {
        if !owned(root as HWND) {
            return None;
        }
        let binding = match ACTIVE.get() {
            Some(g) if g.root == root && !g.invalid => Binding::Active(g.hwnd),
            Some(_) => return None,
            None => Binding::Creating(thread_windows()?),
        };
        Some(Self { root, binding })
    }

    fn resolve(self) -> Option<HWND> {
        match self.binding {
            Binding::Active(hwnd) => ACTIVE
                .get()
                .filter(|g| !g.invalid && g.root == self.root && g.hwnd == hwnd)
                .map(|g| g.hwnd),
            Binding::Creating(before) => {
                if ACTIVE.get().is_some() {
                    return None;
                }
                let mut candidates = thread_windows()?.into_iter().filter(|hwnd| {
                    !before.contains(hwnd) && hidden_surface(*hwnd, self.root as HWND)
                });
                let one = candidates.next()?;
                candidates.next().is_none().then_some(one)
            }
        }
    }

    pub fn present(self, target: Screen, full: bool) -> bool {
        let root = self.root;
        if let Some(hwnd) = self.resolve() {
            place(hwnd, root, target, full, true)
        } else {
            hide();
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Hidden(HWND);
    impl Hidden {
        fn new() -> Self {
            // SAFETY: create a hidden test-only popup, destroyed on this
            // thread. No show or output placement is requested.
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    windows_sys::core::w!("STATIC"),
                    windows_sys::core::w!("V-Rust · 节目"),
                    WS_POPUP,
                    0,
                    0,
                    100,
                    100,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                )
            };
            assert!(!hwnd.is_null());
            Self(hwnd)
        }
    }
    impl Drop for Hidden {
        fn drop(&mut self) {
            // SAFETY: the test alone owns each HWND.
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn bind_only_the_new_viewport_and_ignore_translated_titles() {
        let root = Hidden::new();
        let other = Hidden::new();
        let start = || GlowViewport::begin(root.0 as isize).unwrap();
        assert!(GlowViewport::begin(0).is_none());
        assert!(!hidden_surface(root.0, root.0));
        assert!(start().resolve().is_none());
        let token = start();
        let stage = Hidden::new();
        assert_eq!(token.resolve(), Some(stage.0));
        assert_ne!(other.0, stage.0);
        // Simulate an existing binding without a real audience screen.
        ACTIVE.set(Some(Guard {
            hwnd: stage.0,
            root: root.0 as isize,
            target: Screen::default(),
            interface: None,
            rect: [0; 4],
            armed: false,
            invalid: false,
        }));
        let bound = start();
        // SAFETY: a valid UTF-16 label and hidden window owned by this test.
        unsafe {
            assert_ne!(
                SetWindowTextW(stage.0, windows_sys::core::w!("V-Rust · Program")),
                0
            );
            assert_eq!(IsWindowVisible(stage.0), 0);
        }
        assert_eq!(bound.resolve(), Some(stage.0));
        assert!(GlowViewport::begin(other.0 as isize).is_none());
        let old = start();
        ACTIVE.get().unwrap().disarm();
        assert!(old.resolve().is_none());
        assert!(GlowViewport::begin(root.0 as isize).is_none());
        ACTIVE.set(None);
    }

    #[test]
    fn reject_ambiguous_or_foreign_thread_windows() {
        let root = Hidden::new();
        let id = root.0 as isize;
        let token = GlowViewport::begin(id).unwrap();
        let _one = Hidden::new();
        let _another = Hidden::new();
        assert!(token.resolve().is_none());
        std::thread::spawn(move || {
            assert!(GlowViewport::begin(id).is_none());
            assert!(control(id).is_none());
        })
        .join()
        .unwrap();
    }
}
