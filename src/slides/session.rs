//! The Office session associates one native controller with its source.
use crate::{Console, display, media, slides, text};
#[derive(Default)]
pub struct Office {
    pub session: Option<slides::Slides>,
    pub source: Option<usize>,
    pub alarm: bool,
}
impl Console {
    /// Start or stop Office-native playback of the armed deck.
    ///
    /// Native playback keeps animations, slide transitions, embedded video and
    /// the real fonts. Direct mode bypasses the mixer. Capture mode routes
    /// only the picture through the preview and program decks.
    pub(crate) fn toggle_slides(&mut self, capture: bool) {
        if self.playout.bus.locked() || self.office.session.is_some() || self.office.alarm {
            return;
        }
        let id = self.playout.bus.preview;
        if !self.catalog.is_deck(id) {
            self.note = crate::text::mn_not_deck(self.prefs.lang).into();
            return;
        }
        let path = match self.catalog.source(id).path.clone() {
            Some(p) => p,
            None => {
                self.note = crate::text::mn_no_path(self.prefs.lang).into();
                return;
            }
        };
        if capture
            && (self.audience.active()
                || self.studio.session.is_some()
                || id == self.playout.bus.program
                || !self.playout.decks[0].ready()
                || self.playout.manual > 0.
                || self.playout.transition.is_some())
        {
            self.note = text::tr(
                "请先关闭输出和录制，单独预览就绪的 PPT",
                "Close output and recording, preview a ready off-air PPT",
            )
            .into();
            return;
        }
        let screen = if capture {
            None
        } else {
            let list = display::scan_screens();
            let control = stage_window::control(self.audience.controller);
            let chosen = if let Ok(n) = std::env::var("VRUST_SLIDES_SCREEN") {
                n.parse::<usize>()
                    .ok()
                    .and_then(|v| v.checked_sub(1))
                    .and_then(|i| list.get(i).copied())
            } else {
                self.audience
                    .target()
                    .or_else(|| display::preferred_screen(&list, control))
            };
            let Some(target) = chosen.filter(|t| list.contains(t) && t.external(control)) else {
                self.note = text::out_missing(self.prefs.lang).into();
                return;
            };
            Some(target)
        };
        match slides::Slides::open(
            &path,
            screen,
            self.playout.decks[0].page + 1,
            self.controls.repeat.contains(&id),
            capture.then(|| media::fit_within(self.playout.decks[0].size, media::decode_max())),
            self.prefs.lang,
        ) {
            Ok(host) => {
                self.office.session = Some(host);
                self.office.source = Some(id);
                self.note = crate::text::mn_slides_started(self.prefs.lang).into();
            }
            Err(e) => {
                self.note = crate::text::mn_slides_failed(self.prefs.lang, &e.to_string());
            }
        }
    }
    /// Send a page command to the live deck when it owns the given input.
    pub(crate) fn slides_move(&mut self, id: usize, forward: bool, slide: Option<usize>) -> bool {
        if self.playout.bus.locked() {
            return true;
        }
        if self.office.source != Some(id) {
            return false;
        }
        let Some(host) = &mut self.office.session else {
            return false;
        };
        match slide {
            Some(n) => host.goto(n),
            None if forward => host.next(),
            None => host.prev(),
        }
        true
    }
}

impl Office {
    pub(crate) fn stop(&mut self) {
        if let Some(host) = &mut self.session {
            host.stop();
        }
    }
    pub(crate) fn label(&self) -> Option<String> {
        use text::tr;
        if self.alarm {
            return Some(
                tr(
                    "Office 未确认退出 · 检查大屏",
                    "Office exit unknown · check stage",
                )
                .into(),
            );
        }
        self.session.as_ref().map(|h| {
            if h.stopping.is_some() {
                tr("Office 停止中 · 核查大屏", "Stopping Office · check stage").into()
            } else if h.stale() {
                tr(
                    "Office 无响应 · 检查大屏",
                    "Office not responding · check stage",
                )
                .into()
            } else if let Some(w) = &h.warning {
                format!("Office · {}", w.chars().take(48).collect::<String>())
            } else if let Some(c) = &h.capture {
                if c.ready() && h.total > 0 {
                    format!(
                        "{} {}/{}",
                        tr("Office 合成 · 仅画面", "Office mix · video only"),
                        h.page,
                        h.total
                    )
                } else {
                    tr("等待放映画面", "Waiting for slideshow").into()
                }
            } else if h.pending() > 0 {
                format!("Office · {} {}", tr("等待执行", "Pending"), h.pending())
            } else if h.total == 0 {
                tr("Office 启动中", "Starting Office").into()
            } else {
                format!(
                    "{} {}/{}",
                    tr("Office 直出 · 不录制", "Office direct · excluded"),
                    h.page,
                    h.total
                )
            }
        })
    }
}
