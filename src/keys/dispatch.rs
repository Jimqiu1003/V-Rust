//! Operator commands are evaluated only after the global emergency latch.
use crate::{Console, Dialog, Fx, keys, text};
use eframe::egui::*;
use std::time::Instant;
impl Console {
    pub(crate) fn ordinary_hotkeys(&mut self, ctx: &Context) {
        let key = |k| {
            ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e,Event::Key{key,pressed:true,repeat:false,..} if *key==k))
            })
        };
        // A modal replaced by a close request must not capture the operator's next key.
        if self.dialog != Dialog::Help {
            self.capturing = None;
        }
        // A pending rebind swallows the next keystroke instead of acting on it.
        if let Some(a) = self.capturing {
            let pressed = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        ..
                    } => Some(*key),
                    _ => None,
                })
            });
            if let Some(k) = pressed {
                if k == Key::Escape {
                    self.capturing = None;
                    self.note = crate::text::mn_cancel_rebind(self.prefs.lang).into();
                } else {
                    let m = ctx.input(|i| i.modifiers);
                    let b = keys::Binding {
                        key: k.name().to_owned(),
                        ctrl: m.ctrl,
                        shift: m.shift,
                    };
                    if self.keys.conflicts_with(a, &b) {
                        self.capturing = None;
                        self.note = text::tr("按键已占用", "Shortcut in use").into();
                        return;
                    }
                    self.keys.set(a, b.clone());
                    self.keys.save();
                    self.note = crate::text::mn_rebound(
                        self.prefs.lang,
                        a.label(self.prefs.lang),
                        &b.text(),
                    );
                    self.capturing = None;
                }
            }
            return;
        }

        if self.dialog != Dialog::None || ctx.wants_keyboard_input() {
            return;
        }
        if self.keys.matches(keys::Action::Freeze, ctx) {
            self.playout.bus.freeze();
            if self.playout.bus.still() {
                self.pin_program();
            }
            self.note = if self.playout.bus.still() {
                crate::text::mn_panic_held(self.prefs.lang).into()
            } else {
                crate::text::mn_following(self.prefs.lang).into()
            };
            return;
        }
        if self.keys.matches(keys::Action::Recover, ctx) {
            self.recover(ctx);
            return;
        }
        if self.keys.matches(keys::Action::Archive, ctx) {
            self.archive(ctx);
            return;
        }
        if self.keys.matches(keys::Action::Present, ctx) {
            if self.office.session.is_some() {
                self.office.stop();
            } else if !self.playout.bus.locked()
                && self.dialog == Dialog::None
                && !ctx.wants_keyboard_input()
            {
                self.dialog = Dialog::Office;
            }
            return;
        }
        if self.keys.matches(keys::Action::Countdown, ctx) {
            self.countdown = if self.countdown.is_some() {
                self.note = crate::text::mn_countdown_cleared(self.prefs.lang).into();
                None
            } else {
                let total = std::env::var("VRUST_COUNTDOWN")
                    .ok()
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|s| s.is_finite() && *s > 0.)
                    .unwrap_or(300.);
                self.note = crate::text::mn_countdown_started(self.prefs.lang, total);
                Some((Instant::now(), total))
            };
            return;
        }

        let arrows = [
            Key::ArrowRight,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowUp,
        ];
        if ctx.input(|i| i.modifiers.ctrl) && arrows.iter().any(|k| key(*k)) {
            let d = if key(Key::ArrowRight) || key(Key::ArrowDown) {
                1
            } else {
                -1
            };
            self.sheet.step(d);
            self.prepare_row();
            self.note = crate::text::mn_sheet_pos(
                self.prefs.lang,
                (self.sheet.armed + 1).min(self.sheet.cues.len()),
                self.sheet.cues.len(),
            );
            return;
        }
        if key(Key::Delete) && !self.library.sheet_view {
            self.remove_selection();
            return;
        }
        if ctx.input(|i| i.modifiers.ctrl) {
            for (n, k) in [
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
                Key::Num7,
                Key::Num8,
                Key::Num9,
            ]
            .into_iter()
            .enumerate()
            {
                if key(k)
                    && let Some(s) = self.catalog.loaded().get(n)
                {
                    self.cue(s.id);
                    return;
                }
            }
        }
        if key(Key::Escape) {
            self.zoomed = None;
            self.playout.manual = 0.;
        }
        if key(Key::PageDown) || key(Key::PageUp) {
            let i = if ctx.input(|s| s.modifiers.shift) {
                0
            } else {
                1
            };
            if key(Key::PageDown) {
                self.step_forward(i, ctx);
            } else {
                self.step_back(i, ctx);
            }
        }
        if self.keys.matches(keys::Action::Take, ctx)
            || (self.library.sheet_view && key(Key::Enter))
        {
            self.go();
        } else if self.keys.matches(keys::Action::Cut, ctx) {
            self.take(Fx::Cut);
        } else if self.keys.matches(keys::Action::Fade, ctx) {
            self.take(Fx::Fade);
        }
        if key(Key::ArrowRight) {
            self.step(1);
        }
        if key(Key::ArrowLeft) {
            self.step(-1);
        }
        if key(Key::Space) {
            self.toggle(0);
        }
        if key(Key::O) && ctx.input(|i| i.modifiers.command) {
            self.jobs.pick(ctx, self.prefs.lang);
        }
        if key(Key::S) && ctx.input(|i| i.modifiers.command && !i.modifiers.alt) {
            if ctx.input(|i| i.modifiers.shift) {
                self.save_as(ctx);
            } else {
                self.save(ctx);
            }
        }
    }
}
