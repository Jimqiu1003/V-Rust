//! Audience routing. Only the program feed is eligible for encoding.
//! Window identity and physical display validation belong to stage-window.
use crate::{Console, Dialog, benchmark::BenchPhase, display::Screen, text, widgets::*};
use eframe::egui::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Feed {
    Program,
    Preview,
    Identify,
    Disarmed,
}

/// The identification card and program authorization are mutually exclusive.
/// A physical fault survives closing the HWND or selecting another screen.
#[derive(Clone, Copy, PartialEq, Default)]
enum Gate {
    #[default]
    Ready,
    Identify,
    Blocked,
}
#[derive(Default)]
pub(crate) struct Audience {
    screen: Option<Screen>,
    gate: Gate,
    pub full: bool,
    pub controller: isize,
    /// Exercise route indicators and failure cases without creating an HWND.
    #[cfg(test)]
    pub simulated: bool,
}
impl Audience {
    pub fn active(&self) -> bool {
        #[cfg(test)]
        if self.simulated {
            return true;
        }
        self.screen.is_some()
    }
    pub fn target(&self) -> Option<Screen> {
        self.screen
    }
    pub fn confirmed(&self) -> bool {
        self.gate == Gate::Ready
    }
    pub fn identifying(&self) -> bool {
        self.gate == Gate::Identify
    }
    pub(super) fn select(&mut self, screen: Screen) {
        self.screen = Some(screen);
        self.full = true;
        if !self.confirmed() {
            self.gate = Gate::Identify;
        }
    }
    pub(super) fn detach(&mut self, lost: bool) {
        if lost || !self.confirmed() {
            self.gate = Gate::Blocked;
        }
        self.screen = None;
        self.full = false;
        #[cfg(test)]
        {
            self.simulated = false;
        }
    }
    pub(super) fn confirm(&mut self) {
        if self.screen.is_some() {
            self.gate = Gate::Ready;
        }
    }
    fn feed(&self, preview: bool) -> Feed {
        // A closed display never routes its last identify card or PVW to
        // a headless canvas. Only the program may enter the encoder.
        if !self.active() {
            return Feed::Program;
        }
        match self.gate {
            Gate::Blocked => Feed::Disarmed,
            Gate::Identify => Feed::Identify,
            Gate::Ready if preview => Feed::Preview,
            Gate::Ready => Feed::Program,
        }
    }
    #[cfg(test)]
    pub fn test_gate(&mut self, armed: bool, identify: bool) {
        self.gate = if identify {
            Gate::Identify
        } else if armed {
            Gate::Ready
        } else {
            Gate::Blocked
        };
    }
}

impl Console {
    pub fn arm_output(&mut self) {
        self.audience.confirm();
    }
    pub(super) fn select_target(&mut self, screen: Screen) {
        self.audience.select(screen);
    }

    pub fn open_display(&mut self, requested: Option<Screen>) -> bool {
        if self.studio.session.is_some() {
            self.note = text::out_fixed(self.prefs.lang).into();
            return false;
        }
        let list = crate::display::scan_screens();
        let control = stage_window::control(self.audience.controller);
        let target = requested.or_else(|| crate::display::preferred_screen(&list, control));
        self.studio.screens = list;
        let Some(target) =
            target.filter(|s| self.studio.screens.contains(s) && s.external(control))
        else {
            self.note = text::out_missing(self.prefs.lang).into();
            return false;
        };
        self.select_target(target);
        true
    }

    fn detach_stage(&mut self) {
        // The operator may close the display between a native failure and
        // the next paint. Closing must not forget a pending re-confirmation.
        let lost = stage_window::lost(self.audience.controller);
        stage_window::hide();
        self.audience.detach(lost);
        self.studio.stage_pixels = Vec2::ZERO;
    }

    pub fn close_output(&mut self) {
        if self.studio.session.is_some() {
            self.note = text::out_busy(self.prefs.lang).into();
            return;
        }
        self.detach_stage();
    }

    pub(crate) fn interrupt_output(&mut self) {
        if self.audience.active() {
            self.audience.gate = Gate::Blocked;
            self.note = text::out_changed(self.prefs.lang).into();
        }
        self.detach_stage();
        if let Some(session) = &mut self.studio.session {
            session.finish_interrupted();
        }
    }

    pub(crate) fn can_identify(&self) -> bool {
        !self.playout.bus.dark() && self.studio.session.is_none()
    }

    pub(crate) fn toggle_identify(&mut self) {
        if !self.can_identify() {
            return;
        }
        if self.audience.active() && self.audience.identifying() {
            self.arm_output();
            self.note = text::out_armed(self.prefs.lang).into();
        } else if self.audience.active() || self.open_display(None) {
            self.audience.gate = Gate::Identify;
        }
    }

    fn feed(&self) -> Feed {
        self.audience.feed(self.controls.preview_out)
    }

    pub(crate) fn stage_can_capture(&self) -> bool {
        self.feed() == Feed::Program
            && (!self.audience.active()
                || (self.audience.target().is_some()
                    && !stage_window::lost(self.audience.controller)))
    }

    pub fn stage(&mut self, ctx: &Context) {
        let target = self.audience.target().filter(|_| self.audience.active());
        if self.audience.active()
            && (target.is_none()
                || stage_window::lost(self.audience.controller)
                || (self.studio.session.is_some() && !self.stage_can_capture()))
        {
            self.interrupt_output();
            return;
        }
        let native = crate::engine::active();
        let measure_program = native
            && self.bench_run.as_ref().is_some_and(|run| {
                run.cfg.playback_only
                    && matches!(
                        run.phase,
                        BenchPhase::Running { .. } | BenchPhase::Finishing { .. }
                    )
            });
        if !self.audience.active()
            && self.studio.session.as_ref().is_none_or(|s| s.is_stopping())
            && !measure_program
        {
            self.studio.stage_pixels = Vec2::ZERO;
            return;
        }
        let glow = if !native && self.audience.active() {
            let Some(viewport) = stage_window::GlowViewport::begin(self.audience.controller) else {
                self.interrupt_output();
                return;
            };
            Some(viewport)
        } else {
            None
        };
        let size = target.map_or([1920., 1080.], |s| [s.width() as f32, s.height() as f32]);
        let ppp = ctx.pixels_per_point();
        let mut rendered = false;
        ctx.show_viewport_immediate(
            if self.audience.active() {
                super::stage()
            } else {
                super::record()
            },
            ViewportBuilder::default()
                .with_title(text::out_title(self.prefs.lang))
                .with_visible(false)
                .with_active(false)
                .with_taskbar(false)
                .with_decorations(false)
                .with_minimize_button(false)
                .with_inner_size([size[0] / ppp, size[1] / ppp]),
            |out, _| {
                self.stage_viewport(out);
                rendered = true;
            },
        );
        // Native presentation runs after the successful D3D11 draw. Glow
        // draws synchronously inside show_viewport_immediate.
        if self.audience.active()
            && let (Some(binding), Some(screen)) = (glow, target)
            && (!rendered || !binding.present(screen, self.audience.full))
        {
            self.interrupt_output();
        }
    }

    pub(super) fn stage_viewport(&mut self, out: &Context) {
        if self.emergency_requested(out) {
            self.emergency();
            out.request_repaint_of(ViewportId::ROOT);
        }
        if out.input(|i| i.viewport().close_requested()) {
            if self.studio.session.is_some() {
                out.send_viewport_cmd(ViewportCommand::CancelClose);
                self.dialog = Dialog::Settings;
                self.studio.tab = 2;
            } else {
                self.close_output();
                return;
            }
        }
        let feed = self.feed();
        if !self.playout.bus.locked()
            && self.dialog == Dialog::None
            && let Some(forward) = out.input(|i| {
                if i.key_pressed(Key::PageDown) {
                    Some(true)
                } else if i.key_pressed(Key::PageUp) {
                    Some(false)
                } else {
                    None
                }
            })
        {
            let index = usize::from(feed != Feed::Preview);
            if forward {
                self.step_forward(index, out)
            } else {
                self.step_back(index, out)
            }
            out.request_repaint_of(ViewportId::ROOT);
        }
        if self.studio.session.is_none() && out.input(|i| i.key_pressed(Key::Escape)) {
            self.audience.full = false;
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(BLACK))
            .show(out, |ui| {
                let r = ui.max_rect();
                self.studio.stage = r.size();
                self.studio.stage_pixels = r.size() * out.pixels_per_point();
                if self.playout.bus.dark() {
                    ui.painter().rect_filled(r, 0, BLACK);
                } else {
                    match feed {
                        Feed::Program => self.program(ui.painter(), r),
                        Feed::Identify => self.identification_card(ui, r),
                        Feed::Disarmed => {
                            center(ui, r, text::out_unarmed(self.prefs.lang), 28., RED)
                        }
                        Feed::Preview => {
                            let d = &self.playout.decks[0];
                            if let Some(tex) = d.picture() {
                                d.fit.paint(
                                    ui.painter(),
                                    self.studio.canvas(r),
                                    tex,
                                    &self.catalog.source(d.id).caption,
                                    1.,
                                    self.studio.relative(d.size),
                                );
                            }
                        }
                    }
                }
                // A confirmation applies to the next paint. Never read back
                // the card in the same pass that changed the authorization.
                if feed == Feed::Program {
                    self.capture_stage(ui);
                } else if feed == Feed::Identify && out.input(|i| i.key_pressed(Key::Enter)) {
                    self.toggle_identify();
                    out.request_repaint_of(ViewportId::ROOT);
                }
                if self.studio.session.is_none() && hit(ui, r, Sense::click()).double_clicked() {
                    self.audience.full = !self.audience.full;
                }
                if self.audience.full {
                    out.set_cursor_icon(CursorIcon::None);
                }
            });
    }

    fn identification_card(&self, ui: &Ui, r: Rect) {
        let lang = self.prefs.lang;
        center(
            ui,
            r.shrink2(vec2(0., 90.)),
            if self.controls.preview_out {
                text::out_identify_pvw(lang)
            } else {
                text::out_identify_pgm(lang)
            },
            46.,
            WHITE,
        );
        let size = self.studio.stage_pixels;
        center(ui, r, format!("{:.0} × {:.0}", size.x, size.y), 26., DIM);
        center(
            ui,
            r.shrink2(vec2(0., -90.)),
            text::out_identify_ask(lang),
            22.,
            GREEN,
        );
        ui.painter().rect_stroke(
            r.shrink(24.),
            0,
            Stroke::new(4_f32, GREEN),
            StrokeKind::Inside,
        );
    }
}
