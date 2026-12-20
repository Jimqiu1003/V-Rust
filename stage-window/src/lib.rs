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
}
thread_local! {static ACTIVE:Cell<Option<Guard>>=const{Cell::new(None)};}
impl Guard {
    fn safe(self) -> bool {
        let [x, y, _, _] = self.target.bounds;
        let live = info(unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) });
        live == Some(self.target) && self.target.external(control(self.root))
    }
}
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
                    ACTIVE.set(None);
                    RemoveWindowSubclass(hwnd, Some(protect), 1);
                }
                WM_SYSCOMMAND if w as u32 & 0xfff0 == SC_MINIMIZE => return 0,
                WM_DISPLAYCHANGE if !g.safe() => {
                    ShowWindow(hwnd, SW_HIDE);
                }
                WM_WINDOWPOSCHANGING if l != 0 => {
                    let p = &mut *(l as *mut WINDOWPOS);
                    if !g.safe() {
                        p.flags =
                            (p.flags & !SWP_SHOWWINDOW) | SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE;
                    } else {
                        [p.x, p.y, p.cx, p.cy] = g.rect;
                        p.flags |= SWP_NOACTIVATE;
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
        };
        if hwnd.is_null() || hwnd == root as HWND || !g.safe() {
            hide();
            return false;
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
        ACTIVE.set(Some(g));
        let [x, y, w, h] = rect;
        let mut r = RECT::default();
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let reposition = IsWindowVisible(hwnd) == 0
            || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0
            || GetWindowRect(hwnd, &mut r) == 0
            || [r.left, r.top, r.right - r.left, r.bottom - r.top] != rect;
        if reposition
            && SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_FRAMECHANGED | if visible { SWP_SHOWWINDOW } else { 0 },
            ) == 0
        {
            hide();
            return false;
        }
        if !g.safe()
            || GetWindowRect(hwnd, &mut r) == 0
            || [r.left, r.top, r.right - r.left, r.bottom - r.top] != rect
            || MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL)
                != MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL)
        {
            hide();
            return false;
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
        let side = list.into_iter().find(|s| s.external(Some(main))).unwrap();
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
