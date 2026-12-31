//! Identity comes from the current Windows desktop, never UI points.
//! Adapter names can be reused after a hotplug. Check the monitor interface
//! at bind and on topology changes without enumerating devices every frame.
use super::owned;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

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
        let Some(c) = control else { return false };
        let [x, y, w, h] = self.bounds;
        let [a, b, u, v] = c.bounds;
        !self.primary
            && w > 0
            && h > 0
            && u > 0
            && v > 0
            && self.device[0] != 0
            && c.device[0] != 0
            && c.device != self.device
            && (x.saturating_add(w) <= a
                || a.saturating_add(u) <= x
                || y.saturating_add(h) <= b
                || b.saturating_add(v) <= y)
    }
    // Both snapshots come from GetMonitorInfoW. UI zoom, translated window
    // titles and egui's logical monitor dimensions have no authority here.
    pub(super) fn live(self, root: isize) -> bool {
        let [x, y, _, _] = self.bounds;
        // SAFETY: MONITOR_DEFAULTTONULL refuses to substitute another display.
        let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) };
        self.matches(info(monitor), control(root))
    }
    fn matches(self, live: Option<Screen>, control: Option<Screen>) -> bool {
        live == Some(self) && self.external(control)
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
    if !owned(hwnd) {
        return None;
    }
    // SAFETY: accept only a real window belonging to the calling UI thread.
    info(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Interface([u16; 128]);

impl Interface {
    pub(super) fn read(screen: Screen) -> Option<Self> {
        if screen.device[0] == 0 || !screen.device.contains(&0) {
            return None;
        }
        let mut active = None;
        for index in 0.. {
            let mut monitor = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // SAFETY: device is NUL-terminated, and monitor is a writable,
            // correctly sized DISPLAY_DEVICEW local to this call.
            if unsafe {
                EnumDisplayDevicesW(
                    screen.device.as_ptr(),
                    index,
                    &mut monitor,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
            } == 0
            {
                break;
            }
            if monitor.StateFlags & DISPLAY_DEVICE_ACTIVE == 0 {
                continue;
            }
            // An unknown or ambiguous physical interface cannot prove
            // continuity when Windows later reports a topology change.
            if active.is_some() || monitor.DeviceID[0] == 0 {
                return None;
            }
            active = Some(Self(monitor.DeviceID));
        }
        active
    }

    pub(super) fn changed(old: Option<Self>, current: Option<Self>) -> bool {
        old.is_none() || current != old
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
    fn physical_target_must_remain_the_same_distinct_extended_screen() {
        let root = Screen {
            primary: true,
            bounds: [0, 0, 1920, 1080],
            device: [1; 32],
        };
        let stage = Screen {
            primary: false,
            bounds: [1920, 0, 1920, 1080],
            device: [2; 32],
        };
        assert!(stage.matches(Some(stage), Some(root)));
        assert!(!stage.matches(None, Some(root)));
        assert!(!stage.matches(Some(stage), None));
        assert!(!stage.matches(Some(stage), Some(stage)));
        for changed in [
            Screen {
                device: [3; 32],
                ..stage
            },
            Screen {
                primary: true,
                ..stage
            },
            Screen {
                bounds: [1920, 0, 1600, 900],
                ..stage
            },
            Screen {
                bounds: [-1920, 0, 1920, 1080],
                ..stage
            },
        ] {
            assert!(!stage.matches(Some(changed), Some(root)));
        }
        assert!(
            !Screen {
                device: [0; 32],
                ..stage
            }
            .external(Some(root))
        );
    }

    #[test]
    fn reusing_a_display_number_does_not_authorize_a_replacement_panel() {
        let first = Some(Interface([1; 128]));
        let second = Some(Interface([2; 128]));
        assert!(!Interface::changed(first, first));
        assert!(Interface::changed(first, second));
        assert!(Interface::changed(first, None));
        assert!(Interface::changed(None, None));
        assert!(Interface::read(Screen::default()).is_none());
    }
}
