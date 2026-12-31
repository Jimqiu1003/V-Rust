//! Win32 host boundary. Only manage the program window on this UI thread.
use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::Threading::GetCurrentThreadId,
    UI::{Input::KeyboardAndMouse::VK_F12, Shell::*, WindowsAndMessaging::*},
};
mod display;
mod glow;
use display::Interface;
pub use display::{Screen, control, screens};
pub use glow::GlowViewport;

/// Quota-aware space available to this process on the actual target volume.
/// Workers call this before writing optional, disposable image snapshots.
pub fn free_bytes(directory: &std::path::Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = directory.as_os_str().encode_wide().collect();
    if wide.contains(&0) || !directory.is_absolute() {
        return None;
    }
    wide.push(0);
    let mut available = 0;
    // SAFETY: the path is NUL terminated, the first output is a valid u64
    // and Windows permits null for the unused volume totals.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            null_mut(),
            null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

#[test]
fn free_space_is_queried_on_the_explicit_volume() {
    assert!(free_bytes(&std::env::temp_dir()).is_some());
    assert!(free_bytes(std::path::Path::new(".")).is_none());
    assert!(free_bytes(std::path::Path::new("C:\\broken\0path")).is_none());
}

fn owned(hwnd: HWND) -> bool {
    // SAFETY: user32 validates the opaque HWND, including stale handles.
    !hwnd.is_null() && unsafe { GetWindowThreadProcessId(hwnd, null_mut()) == GetCurrentThreadId() }
}
fn hidden_surface(hwnd: HWND, root: HWND) -> bool {
    if hwnd == root || !owned(hwnd) || !owned(root) {
        return false;
    }
    // SAFETY: both HWNDs belong to this UI thread. Only a new hidden,
    // top-level winit viewport can become a program surface.
    unsafe {
        let class = GetClassLongW(root, GCW_ATOM);
        class != 0
            && GetClassLongW(hwnd, GCW_ATOM) == class
            && GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CHILD == 0
            && IsWindowVisible(hwnd) == 0
    }
}
#[derive(Clone, Copy)]
struct Guard {
    hwnd: HWND,
    root: isize,
    target: Screen,
    interface: Option<Interface>,
    rect: [i32; 4],
    armed: bool,
    invalid: bool,
}
thread_local! {
    static ACTIVE: Cell<Option<Guard>> = const { Cell::new(None) };
    static PENDING_F12: Cell<Option<isize>> = const { Cell::new(None) };
}

/// eframe dispatches immediate stage input only after the control UI has
/// acted. If the non-activating stage nevertheless receives F12, deliver it
/// to that same application's next control pass before a queued TAKE.
pub fn take_emergency(root: isize) -> bool {
    if PENDING_F12.get() != Some(root) {
        return false;
    }
    PENDING_F12.set(None);
    true
}

/// Sticky across an automatic reconnect and unexpected viewport destruction.
/// Only an explicit teardown acknowledges the fault.
pub fn lost(root: isize) -> bool {
    ACTIVE.get().is_some_and(|g| g.invalid || g.root != root)
}

impl Guard {
    fn placed(self) -> bool {
        let mut r = RECT::default();
        self.safe()
            && unsafe { GetWindowRect(self.hwnd, &mut r) != 0 }
            && [r.left, r.top, r.right - r.left, r.bottom - r.top] == self.rect
            && control(self.hwnd as isize) == Some(self.target)
    }
    fn disarm(self) {
        ACTIVE.set(Some(Self {
            invalid: true,
            armed: false,
            ..self
        }));
        unsafe {
            KillTimer(self.hwnd, WATCH);
        }
    }
    fn invalidate(self) {
        self.disarm();
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }
    fn safe(self) -> bool {
        if self.invalid {
            return false;
        }
        self.target.live(self.root)
    }
    fn recheck(self) {
        if !self.safe() || Interface::changed(self.interface, Interface::read(self.target)) {
            self.invalidate();
        }
    }
}
const WATCH: usize = 0x56525354;
unsafe extern "system" fn protect(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: installed only on our own thread's stage window. WM_WINDOWPOSCHANGING
    // supplies a writable WINDOWPOS for the duration of this callback.
    unsafe {
        if let Some(g) = ACTIVE.get().filter(|g| g.hwnd == hwnd) {
            match msg {
                WM_NCDESTROY => {
                    KillTimer(hwnd, WATCH);
                    // A normal close already removed the subclass in hide().
                    // Preserve the fault but never use a destroyed HWND again.
                    ACTIVE.set(Some(Guard {
                        hwnd: null_mut(),
                        armed: false,
                        invalid: true,
                        ..g
                    }));
                    RemoveWindowSubclass(hwnd, Some(protect), 1);
                }
                WM_SYSCOMMAND if w as u32 & 0xfff0 == SC_MINIMIZE => return 0,
                WM_KEYDOWN | WM_SYSKEYDOWN if w == VK_F12 as WPARAM && owned(g.root as HWND) => {
                    PENDING_F12.set(Some(g.root));
                    InvalidateRect(g.root as HWND, null(), 0);
                    return 0;
                }
                WM_DISPLAYCHANGE => g.recheck(),
                WM_POWERBROADCAST
                    if matches!(
                        w as u32,
                        PBT_APMRESUMEAUTOMATIC
                            | PBT_APMRESUMECRITICAL
                            | PBT_APMRESUMESUSPEND
                            | PBT_APMRESUMESTANDBY
                    ) =>
                {
                    g.recheck()
                }
                // USB and other unrelated devices also trigger this message.
                // Only check it if the driver supplied a monitor interface.
                WM_DEVICECHANGE if w as u32 == DBT_DEVNODES_CHANGED && g.interface.is_some() => {
                    g.recheck()
                }
                // The console may stop repainting when minimized. Keep this
                // check on the stage HWND and never take keyboard focus.
                WM_TIMER if w == WATCH => {
                    if g.armed {
                        if !g.safe() {
                            g.invalidate();
                        } else {
                            if IsIconic(hwnd) != 0 {
                                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                            }
                            if !g.placed()
                                || (IsWindowVisible(hwnd) == 0
                                    || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST
                                        == 0)
                                    && SetWindowPos(
                                        hwnd,
                                        HWND_TOPMOST,
                                        0,
                                        0,
                                        0,
                                        0,
                                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                                    ) == 0
                            {
                                g.invalidate();
                            }
                        }
                    }
                    return 0;
                }
                WM_WINDOWPOSCHANGING if l != 0 => {
                    let p = &mut *(l as *mut WINDOWPOS);
                    if !g.safe() {
                        // Latch the fault even if Windows reconnects before the next tick.
                        // Do not call ShowWindow recursively during placement.
                        g.disarm();
                        p.flags =
                            (p.flags & !SWP_SHOWWINDOW) | SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE;
                    } else {
                        [p.x, p.y, p.cx, p.cy] = g.rect;
                        p.flags |= SWP_NOACTIVATE;
                        if !g.armed {
                            p.flags &= !SWP_SHOWWINDOW;
                        }
                        if p.flags & SWP_NOZORDER == 0 {
                            p.hwndInsertAfter = HWND_TOPMOST;
                        }
                    }
                    return 0;
                }
                _ => {}
            }
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
pub fn hide() {
    if let Some(g) = ACTIVE.take()
        && !g.hwnd.is_null()
    {
        // SAFETY: WM_NCDESTROY clears the HWND. Handles never cross threads.
        unsafe {
            KillTimer(g.hwnd, WATCH);
            ShowWindow(g.hwnd, SW_HIDE);
            RemoveWindowSubclass(g.hwnd, Some(protect), 1);
        }
    }
}
/// Present the HWND held by the native renderer. Once bound, a different
/// window can only be admitted after the previous session has ended.
pub fn present(window: isize, root: isize, target: Screen, full: bool) -> bool {
    place(window as HWND, root, target, full, true)
}
fn place(hwnd: HWND, root: isize, target: Screen, full: bool, visible: bool) -> bool {
    let [x, y, w, h] = target.bounds;
    let rect = if full {
        target.bounds
    } else {
        [x + w / 8, y + h / 8, w * 3 / 4, h * 3 / 4]
    };
    // SAFETY: opaque Win32 handles are obtained and used on the UI thread.
    unsafe {
        let mut g = Guard {
            hwnd,
            root,
            target,
            interface: None,
            rect,
            armed: false,
            invalid: false,
        };
        if hwnd == root as HWND || !owned(hwnd) || !g.safe() {
            hide();
            return false;
        }
        if let Some(old) = ACTIVE.get() {
            if old.invalid
                || old.hwnd != hwnd
                || old.root != root
                || (old.target != target && !old.safe())
            {
                hide();
                return false;
            }
            if old.target == target
                && old.rect == rect
                && old.armed == visible
                && (old.placed() || (visible && IsIconic(hwnd) != 0))
            {
                return true;
            }
            g.interface = if old.target == target {
                old.interface
            } else {
                Interface::read(target)
            };
        } else {
            if !hidden_surface(hwnd, root as HWND) {
                return false;
            }
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            SetWindowLongW(
                hwnd,
                GWL_EXSTYLE,
                ((style & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as i32,
            );
            let required = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (required | WS_EX_APPWINDOW) != required {
                return false;
            }
            let yes = 1i32;
            for key in [DWMWA_EXCLUDED_FROM_PEEK, DWMWA_DISALLOW_PEEK] {
                if DwmSetWindowAttribute(hwnd, key as u32, (&yes as *const i32).cast(), 4) < 0 {
                    return false;
                }
            }
            if SetWindowSubclass(hwnd, Some(protect), 1, 0) == 0 {
                return false;
            }
            g.interface = Interface::read(target);
        }
        // Never combine first placement with a show request. Check the
        // actual HWND bounds after Windows applies DPI and placement rules.
        if IsWindowVisible(hwnd) != 0 {
            ShowWindow(hwnd, SW_HIDE);
        }
        ACTIVE.set(Some(g));
        let [x, y, w, h] = rect;
        if SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_FRAMECHANGED,
        ) == 0
            || !g.placed()
            || ACTIVE.get().is_none_or(|a| a.invalid)
        {
            hide();
            return false;
        }
        if visible {
            ACTIVE.set(Some(Guard { armed: true, ..g }));
            if SetTimer(hwnd, WATCH, 100, None) == 0
                || SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                ) == 0
                || !g.placed()
                || ACTIVE.get().is_none_or(|a| a.invalid)
                || IsWindowVisible(hwnd) == 0
            {
                hide();
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires Windows desktop with two displays"]
    fn hidden_window_guard() {
        let list = screens();
        let main = list.iter().find(|s| s.primary).copied().unwrap();
        let side = list
            .into_iter()
            .find(|s| s.external(Some(main)))
            .expect("requires a connected extended display");
        check_hidden(main, Some(side));
    }
    #[test]
    fn hidden_rejects_primary_and_disconnected_device() {
        let main = screens().into_iter().find(|s| s.primary).unwrap();
        check_hidden(main, None);
    }
    fn check_hidden(main: Screen, side: Option<Screen>) {
        let title = "V-Rust hidden window test";
        // SAFETY: both controls are hidden and destroyed on this test thread.
        unsafe {
            let make = |text: &str| {
                let name: Vec<_> = text.encode_utf16().chain([0]).collect();
                let hwnd = CreateWindowExW(
                    0,
                    windows_sys::core::w!("STATIC"),
                    name.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    100,
                    100,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                );
                assert!(!hwnd.is_null());
                hwnd
            };
            let root = make("control");
            let child = make(title);
            assert!(!place(child, root as isize, main, true, false));
            let Some(side) = side else {
                let mut missing = main;
                missing.primary = false;
                missing.device = [9; 32];
                missing.bounds[0] += main.width();
                assert!(!place(child, root as isize, missing, true, false));
                assert_eq!(IsWindowVisible(child), 0);
                assert!(ACTIVE.get().is_none());
                // Simulate a disconnected target during a pending show.
                // Exercise the actual subclass without ever showing the HWND.
                assert_ne!(SetWindowSubclass(child, Some(protect), 1, 0), 0);
                ACTIVE.set(Some(Guard {
                    hwnd: child,
                    root: root as isize,
                    target: missing,
                    interface: None,
                    rect: missing.bounds,
                    armed: true,
                    invalid: false,
                }));
                // Only a press at the protected viewport is forwarded, once
                // to its own root. No global hook or keyboard injection.
                SendMessageW(child, WM_KEYUP, VK_F12 as WPARAM, 0);
                assert!(!take_emergency(root as isize));
                for message in [WM_KEYDOWN, WM_SYSKEYDOWN] {
                    SendMessageW(child, message, VK_F12 as WPARAM, 0);
                    assert!(!take_emergency(child as isize));
                    assert!(take_emergency(root as isize));
                    assert!(!take_emergency(root as isize));
                }
                let mut pending = WINDOWPOS {
                    hwnd: child,
                    flags: SWP_SHOWWINDOW,
                    ..Default::default()
                };
                SendMessageW(
                    child,
                    WM_WINDOWPOSCHANGING,
                    0,
                    &mut pending as *mut _ as isize,
                );
                assert_eq!(pending.flags & SWP_SHOWWINDOW, 0);
                assert_ne!(pending.flags & SWP_HIDEWINDOW, 0);
                assert!(ACTIVE.get().is_some_and(|g| g.invalid && !g.armed));
                SendMessageW(child, WM_TIMER, WATCH, 0);
                assert_eq!(IsWindowVisible(child), 0);
                assert!(lost(root as isize));
                DestroyWindow(child);
                assert!(lost(root as isize));
                assert!(ACTIVE.get().unwrap().hwnd.is_null());
                hide();
                assert!(ACTIVE.get().is_none());
                DestroyWindow(root);
                return;
            };
            assert!(place(child, root as isize, side, true, false));
            assert_eq!(control(child as isize), Some(side));
            assert_eq!(IsWindowVisible(child), 0);
            assert_ne!(
                GetWindowLongW(child, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW,
                0
            );
            // Both Peek flags are setter-only. place() requires both calls
            // to succeed before installing this guard.
            assert_eq!(ACTIVE.get().unwrap().hwnd, child);
            assert_ne!(
                GetWindowLongW(child, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE,
                0
            );
            SendMessageW(child, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
            assert_eq!(IsIconic(child), 0);
            SetWindowPos(
                child,
                null_mut(),
                0,
                0,
                300,
                200,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            assert_eq!(control(child as isize), Some(side));
            SendMessageW(child, WM_TIMER, WATCH, 0);
            assert_eq!(IsWindowVisible(child), 0);
            assert!(place(child, root as isize, side, false, false));
            assert!(ACTIVE.get().unwrap().placed());
            ACTIVE.get().unwrap().invalidate();
            assert!(!place(child, root as isize, side, false, false));
            assert!(ACTIVE.get().is_none());
            assert!(!place(
                child,
                root as isize,
                Screen {
                    device: [9; 32],
                    ..side
                },
                true,
                false
            ));
            assert_eq!(IsWindowVisible(child), 0);
            hide();
            DestroyWindow(child);
            DestroyWindow(root);
        }
    }
}
