//! Narrow Win32 boundary. Only manage the program window on this UI thread.
use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::Threading::GetCurrentThreadId,
    UI::{Shell::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    pub bounds: [i32; 4],
    pub primary: bool,
    pub device: [u16; 32],
}
impl Screen {
    pub fn width(&self) -> i32 {
        self.bounds[2]
    }
    pub fn height(&self) -> i32 {
        self.bounds[3]
    }
    pub fn external(self, control: Option<Screen>) -> bool {
        let [x, y, w, h] = self.bounds;
        !self.primary
            && w > 0
            && h > 0
            && control.is_some_and(|c| {
                c.device != self.device && {
                    let [a, b, u, v] = c.bounds;
                    x.saturating_add(w) <= a
                        || a.saturating_add(u) <= x
                        || y.saturating_add(h) <= b
                        || b.saturating_add(v) <= y
                }
            })
    }
}
fn info(m: HMONITOR) -> Option<Screen> {
    if m.is_null() {
        return None;
    }
    let mut s = MONITORINFOEXW::default();
    s.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: the first field of MONITORINFOEXW is the required MONITORINFO.
    if unsafe { GetMonitorInfoW(m, &mut s.monitorInfo) } == 0 {
        return None;
    }
    let r = s.monitorInfo.rcMonitor;
    Some(Screen {
        bounds: [r.left, r.top, r.right - r.left, r.bottom - r.top],
        primary: s.monitorInfo.dwFlags & 1 != 0,
        device: s.szDevice,
    })
}
pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn visit(m: HMONITOR, _: HDC, _: *mut RECT, arg: LPARAM) -> i32 {
        if let Some(s) = info(m) {
            // SAFETY: EnumDisplayMonitors synchronously supplies our vector.
            unsafe {
                (*(arg as *mut Vec<Screen>)).push(s);
            }
        }
        1
    }
    let mut list = Vec::new();
    if unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(visit),
            &mut list as *mut _ as isize,
        )
    } == 0
    {
        list.clear();
    }
    list
}
pub fn control(id: isize) -> Option<Screen> {
    let hwnd = id as HWND;
    // Accept only a real window belonging to the calling UI thread.
    unsafe {
        if hwnd.is_null() || GetWindowThreadProcessId(hwnd, null_mut()) != GetCurrentThreadId() {
            return None;
        }
        info(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL))
    }
}
#[derive(Clone, Copy)]
struct Guard {
    hwnd: HWND,
    root: isize,
    target: Screen,
    rect: [i32; 4],
    armed: bool,
    invalid: bool,
}
thread_local! {static ACTIVE:Cell<Option<Guard>>=const{Cell::new(None)};}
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
        let [x, y, _, _] = self.target.bounds;
        let live = info(unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) });
        live == Some(self.target) && self.target.external(control(self.root))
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
                    ACTIVE.set(None);
                    RemoveWindowSubclass(hwnd, Some(protect), 1);
                }
                WM_SYSCOMMAND if w as u32 & 0xfff0 == SC_MINIMIZE => return 0,
                WM_DISPLAYCHANGE if !g.safe() => g.invalidate(),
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
struct Lookup<'a> {
    title: &'a [u16],
    hwnd: HWND,
}
unsafe extern "system" fn find(hwnd: HWND, l: LPARAM) -> i32 {
    // SAFETY: lookup is exclusively borrowed during EnumThreadWindows.
    unsafe {
        let q = &mut *(l as *mut Lookup<'_>);
        let mut name = [0u16; 256];
        let len = GetWindowTextW(hwnd, name.as_mut_ptr(), 256);
        if len > 0 && name[..len as usize] == *q.title {
            q.hwnd = hwnd;
            return 0;
        }
    }
    1
}
pub fn hide() {
    if let Some(g) = ACTIVE.take() {
        // SAFETY: WM_NCDESTROY also clears ACTIVE; handles never cross threads.
        unsafe {
            KillTimer(g.hwnd, WATCH);
            ShowWindow(g.hwnd, SW_HIDE);
            RemoveWindowSubclass(g.hwnd, Some(protect), 1);
        }
    }
}
pub fn present(title: &str, root: isize, target: Screen, full: bool) -> bool {
    place(title, root, target, full, true)
}
fn place(title: &str, root: isize, target: Screen, full: bool, visible: bool) -> bool {
    let [x, y, w, h] = target.bounds;
    let rect = if full {
        target.bounds
    } else {
        [x + w / 8, y + h / 8, w * 3 / 4, h * 3 / 4]
    };
    // SAFETY: opaque Win32 handles are obtained and used on the UI thread.
    unsafe {
        let mut q = Lookup {
            title: &title.encode_utf16().collect::<Vec<_>>(),
            hwnd: null_mut(),
        };
        EnumThreadWindows(GetCurrentThreadId(), Some(find), &mut q as *mut _ as isize);
        let hwnd = q.hwnd;
        let g = Guard {
            hwnd,
            root,
            target,
            rect,
            armed: false,
            invalid: false,
        };
        if hwnd.is_null() || hwnd == root as HWND || !g.safe() {
            hide();
            return false;
        }
        if let Some(old) = ACTIVE.get().filter(|o| o.hwnd == hwnd) {
            if old.invalid {
                hide();
                return false;
            }
            if old.target == target
                && old.rect == rect
                && old.root == root
                && old.armed == visible
                && (old.placed() || (visible && IsIconic(hwnd) != 0))
            {
                return true;
            }
        }
        if ACTIVE.get().is_none_or(|old| old.hwnd != hwnd) {
            hide();
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            SetWindowLongW(
                hwnd,
                GWL_EXSTYLE,
                ((style & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as i32,
            );
            let yes = 1i32;
            for key in [DWMWA_EXCLUDED_FROM_PEEK, DWMWA_DISALLOW_PEEK] {
                if DwmSetWindowAttribute(hwnd, key as u32, (&yes as *const i32).cast(), 4) < 0 {
                    return false;
                }
            }
            if SetWindowSubclass(hwnd, Some(protect), 1, 0) == 0 {
                return false;
            }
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
    fn reject_mirror_primary_console_and_unknown() {
        let primary = Screen {
            primary: true,
            bounds: [0, 0, 1920, 1080],
            device: [1; 32],
        };
        let side = Screen {
            primary: false,
            bounds: [-1920, 0, 1920, 1080],
            device: [2; 32],
        };
        assert!(!primary.external(Some(side)));
        assert!(!side.external(None));
        assert!(!side.external(Some(side)));
        assert!(
            !Screen {
                bounds: primary.bounds,
                ..side
            }
            .external(Some(primary))
        );
        assert!(side.external(Some(primary)));
    }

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
            assert!(!place(title, root as isize, main, true, false));
            let Some(side) = side else {
                let mut missing = main;
                missing.primary = false;
                missing.device = [9; 32];
                missing.bounds[0] += main.width();
                assert!(!place(title, root as isize, missing, true, false));
                assert_eq!(IsWindowVisible(child), 0);
                assert!(ACTIVE.get().is_none());
                // Simulate a disconnected target during a pending show.
                // Exercise the actual subclass without ever showing the HWND.
                assert_ne!(SetWindowSubclass(child, Some(protect), 1, 0), 0);
                ACTIVE.set(Some(Guard {
                    hwnd: child,
                    root: root as isize,
                    target: missing,
                    rect: missing.bounds,
                    armed: true,
                    invalid: false,
                }));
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
                hide();
                assert!(ACTIVE.get().is_none());
                DestroyWindow(child);
                DestroyWindow(root);
                return;
            };
            assert!(place(title, root as isize, side, true, false));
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
            assert!(place(title, root as isize, side, false, false));
            assert!(ACTIVE.get().unwrap().placed());
            ACTIVE.get().unwrap().invalidate();
            assert!(!place(title, root as isize, side, false, false));
            assert!(ACTIVE.get().is_none());
            assert!(!place(
                title,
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
