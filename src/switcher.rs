//! Primary take and grouped transition choices, plus a compact landscape row.
use crate::{
    Console, Fx,
    glyph::{Icon, Icon::*, draw},
    widgets::*,
};
use eframe::egui::*;
const KEYS: [(Icon, &str, &str, Fx); 5] = [
    (Go, "GO", "F8", Fx::Cut),
    (Cut, "CUT", "F9", Fx::Cut),
    (Fade, "FADE", "F10", Fx::Fade),
    (Dip, "Dip", "", Fx::Dip),
    (Wipe, "Wipe", "", Fx::Wipe),
];
impl Console {
    pub fn strip(&mut self, ui: &mut Ui, r: Rect) {
        fill(ui, r, 0, PANEL);
        let (x, y, w, h) = (r.left() + 10., r.top(), r.width() - 20., r.height());
        let tall = h >= 375.;
        let kh = ((h - 166.) / 4.).clamp(32., KEY + 4.);
        let title = self.transition_text();
        center(
            ui,
            rect(x, y, w, 28.),
            title,
            SMALL,
            if self.transition.is_some() { BLUE } else { DIM },
        );
        let top = y + 29.;
        for i in 0..3 {
            self.take_key(ui, rect(x, top + kh * i as f32, w, kh), i, false);
        }
        self.other(ui, rect(x, top + 3. * kh, w, kh));
        let dy = top + kh * 4. + 4.;
        if tall {
            left(
                ui,
                rect(x + 4., dy, w, 21.),
                crate::text::fx_duration(self.prefs.lang),
                SMALL,
                DIM,
            );
        }
        let py = dy + if tall { 23. } else { 0. };
        self.duration_control(ui, rect(x, py, w, 26.));
        if tall {
            for (i, n) in [250, 500, 1000].into_iter().enumerate() {
                if button(
                    ui,
                    rect(x + w * i as f32 / 3., py + 29., w / 3., 24.),
                    &n.to_string(),
                    if self.duration == n { ACCENT } else { WELL },
                    if self.duration == n { WHITE } else { DIM },
                    CAPTION,
                ) {
                    self.duration = n;
                }
            }
        }
        let rail_y = r.bottom() - 66.;
        if h >= 410. {
            left(
                ui,
                rect(x, rail_y - 24., w, 22.),
                crate::text::fx_manual(self.prefs.lang),
                SMALL,
                DIM,
            );
        }
        self.bar(ui, rect(x, rail_y, w, 28.));
        self.step_controls(ui, rect(x, r.bottom() - 33., w * 0.5, 29.));
    }
    fn transition_text(&self) -> String {
        if self.bus.locked() {
            return crate::text::fx_locked(self.prefs.lang).into();
        }
        if let Some(t) = &self.transition {
            return format!(
                "{:?}   {:.0}%",
                t.fx,
                (t.start.elapsed().as_secs_f32() * 100000. / t.ms as f32).min(100.)
            );
        }
        if self.controls.queued.is_some() {
            return crate::text::fx_wait_frame(self.prefs.lang).into();
        }
        if self.manual > 0. {
            return format!("T-Bar   {:.0}%", self.manual * 100.);
        }
        if self.ready() {
            crate::text::fx_control(self.prefs.lang).into()
        } else {
            crate::text::fx_wait_preview(self.prefs.lang).into()
        }
    }
    fn other(&mut self, ui: &mut Ui, r: Rect) {
        let b = rect(r.left(), r.top(), r.width() - 27., r.height());
        self.take_key(ui, b, if self.alternate { 4 } else { 3 }, true);
        let arrow = rect(b.right(), b.top(), 27., b.height());
        let resp = hit(ui, arrow, Sense::click())
            .on_hover_text(crate::text::fx_pick_hint(self.prefs.lang));
        let id = resp.id.with("effect");
        if resp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        #[cfg(feature = "smoke")]
        if self.smoke && std::env::var_os("VRUST_FX_CHECK").is_some() {
            ui.memory_mut(|m| m.open_popup(id));
        }
        let p = arrow.center();
        for x in [-4., 4.] {
            ui.painter()
                .line_segment([p + vec2(x, -2.), p + vec2(0., 2.)], (1.5, DIM));
        }
        popup_below_widget(ui, id, &resp, PopupCloseBehavior::CloseOnClick, |ui| {
            menu_layout(ui, 219.);
            section(ui, crate::text::tr("转场方式", "Transition"));
            for (wipe, icon, title) in [
                (false, Dip, crate::text::fx_dip(self.prefs.lang)),
                (true, Wipe, crate::text::fx_wipe(self.prefs.lang)),
            ] {
                if menu_choice(ui, icon, title, WHITE, self.alternate == wipe).clicked() {
                    self.alternate = wipe;
                }
            }
            ui.separator();
            section(ui, crate::text::fx_duration(self.prefs.lang));
            ui.horizontal(|ui| {
                for ms in [250, 500, 1000] {
                    let name = format!("{ms} {}", crate::text::tr("毫秒", "ms"));
                    if ui
                        .add_sized([69., 30.], Button::new(name).selected(self.duration == ms))
                        .clicked()
                    {
                        self.duration = ms;
                    }
                }
            });
        });
    }
    pub fn row(&mut self, ui: &mut Ui, r: Rect) {
        fill(ui, r, 0, PANEL);
        let kw = ((r.width() - 460.) / 3.).clamp(74., 108.);
        let mut x = r.center().x - (kw * 3. + 468.) * 0.5;
        let y = r.top() + 6.;
        for i in 0..3 {
            self.take_key(ui, rect(x, y, kw, 38.), i, true);
            x += kw;
        }
        self.other(ui, rect(x, y, 101., 38.));
        self.duration_control(ui, rect(x + 106., y + 6., 120., 26.));
        self.bar(ui, rect(x + 232., y + 6., 106., 28.));
        self.step_controls(ui, rect(x + 341., y + 4., 63., 29.));
    }
    fn step_controls(&mut self, ui: &mut Ui, r: Rect) {
        if button(
            ui,
            r,
            crate::text::fx_prev(self.prefs.lang),
            PANEL,
            DIM,
            12.,
        ) {
            self.step(-1);
        }
        if button(
            ui,
            r.translate(vec2(r.width(), 0.)),
            crate::text::fx_next(self.prefs.lang),
            PANEL,
            DIM,
            12.,
        ) {
            self.step(1);
        }
    }
    fn take_key(&mut self, ui: &mut Ui, b: Rect, i: usize, row: bool) {
        use crate::keys::Action;
        let (ic, name, default_key, fx) = KEYS[i];
        let name = crate::text::tr(["执行", "切换", "淡化", "浸黑", "擦除"][i], name);
        let key = [Action::Take, Action::Cut, Action::Fade]
            .get(i)
            .map(|a| self.keys.hint(*a))
            .unwrap_or_default();
        let sheet = i == 0 && self.sheet_view;
        let ready = if sheet {
            self.sheet_allowed()
        } else {
            self.can_fire()
        };
        let res = hit(ui, b, Sense::click());
        {
            let t = ui.ctx().animate_bool_with_time(
                res.id.with("take"),
                ready && res.hovered(),
                MOTION,
            );
            let base = if i == 0 && ready { SOFT } else { PANEL };
            fill(
                ui,
                b.shrink(1.),
                0,
                if ready && res.is_pointer_button_down_on() {
                    BG
                } else {
                    base.lerp_to_gamma(HOVER, t)
                },
            );
            if i == 0 && ready {
                fill(
                    ui,
                    rect(b.left(), b.top() + 4., 2., b.height() - 8.),
                    0,
                    BLUE,
                );
            }
        }
        let (face, col) = feedback(ui, &res, b, if i == 1 { WHITE } else { DIM }, ready);
        if row && i != 4 {
            fill(
                ui,
                rect(b.right() - 1., b.center().y - 9., 1., 18.),
                0,
                BORDER,
            );
        }
        if !row {
            rule(ui, b.left() + 4., b.bottom() - 1., b.width() - 8., 1.);
        }
        let b = face;
        let cy = b.center().y;
        if row && (i < 3 || b.width() < 90.) {
            draw(ui, ic, pos2(b.center().x - 18., cy), 16., col);
            center(
                ui,
                rect(b.center().x - 8., b.top(), 40., b.height()),
                name,
                13.,
                col,
            );
        } else {
            draw(ui, ic, pos2(b.left() + 19., cy), 17., col);
            left(
                ui,
                rect(
                    b.left() + 37.,
                    b.top(),
                    b.width() - if i >= 3 { 38. } else { 65. },
                    b.height(),
                ),
                name,
                14.,
                col,
            );
            right(
                ui,
                rect(b.right() - 36., b.top(), 26., b.height()),
                if key.len() <= 3 { key.as_str() } else { "…" },
                11.,
                if ready { col.gamma_multiply(0.77) } else { MID },
            );
        }
        let tip = if !ready {
            crate::text::fx_need_ready(self.prefs.lang)
        } else {
            match i {
                0 => crate::text::fx_go_hint(self.prefs.lang),
                1 => crate::text::fx_cut_hint(self.prefs.lang),
                2 => crate::text::fx_fade_hint(self.prefs.lang),
                3 => crate::text::fx_dip_hint(self.prefs.lang),
                _ => crate::text::fx_wipe_hint(self.prefs.lang),
            }
        };
        let tip = if sheet {
            format!("{} · {key}", crate::text::tr("执行节目单", "Run cue"))
        } else if !default_key.is_empty() {
            tip.replace(default_key, &key)
        } else {
            tip.into()
        };
        let res = res.on_hover_text(tip);
        if ready && res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            if i == 0 {
                self.go();
            } else {
                self.take(fx);
            }
        }
    }
    fn duration_control(&mut self, ui: &mut Ui, r: Rect) {
        let (x, y, w) = (r.left(), r.top(), r.width());
        let suffix = crate::text::tr(" 毫秒", " ms");
        let needed = text_width(ui, &format!("3000{suffix}"), BODY) + 12.;
        let side = ((w - needed) * 0.5).clamp(18., 24.);
        ui.put(
            rect(x + side, y, w - 2. * side, 26.),
            DragValue::new(&mut self.duration)
                .range(100..=3000)
                .speed(10.)
                .suffix(suffix)
                .update_while_editing(false),
        )
        .on_hover_text(crate::text::fx_ms_hint(self.prefs.lang));
        if button(ui, rect(x, y, side, 26.), "−", BG, DIM, 17.) {
            self.duration = self.duration.saturating_sub(100).max(100);
        }
        if button(ui, rect(x + w - side, y, side, 26.), "+", BG, DIM, 16.) {
            self.duration = (self.duration + 100).min(3000);
        }
    }
    fn bar(&mut self, ui: &mut Ui, r: Rect) {
        let w = r.width() - 50.;
        let y = r.center().y;
        let x = r.left() + 8.;
        fill(ui, rect(x, y - 2., w, 4.), 2, RULE);
        let res = hit(ui, r, Sense::drag())
            .on_hover_cursor(CursorIcon::ResizeHorizontal)
            .on_hover_text(crate::text::fx_drag_hint(self.prefs.lang));
        if self.ready()
            && res.dragged()
            && let Some(p) = res.interact_pointer_pos()
        {
            self.manual = ((p.x - x) / w).clamp(0., 1.);
        } else {
            if res.drag_stopped() && self.manual >= 0.96 {
                self.manual = 0.;
                self.take(Fx::Cut);
            }
            self.manual = 0.;
        }
        right(
            ui,
            rect(r.right() - 38., r.top(), 38., r.height()),
            format!("{:.0}%", self.manual * 100.),
            CAPTION,
            DIM,
        );
        fill(ui, rect(x, y - 2., w * self.manual, 4.), 2, BLUE);
        let at = pos2(x + w * self.manual, y);
        for k in 0..=10 {
            let h = if k % 5 == 0 { 5. } else { 3. };
            rule(ui, x + w * k as f32 / 10., y - 6. - h, 1., h);
        }
        let grip = Rect::from_center_size(at, vec2(12., 22.));
        fill(ui, grip, 2, if self.ready() { WHITE } else { MID });
        fill(ui, rect(at.x - 4., y, 8., 1.), 0, BG);
    }
}
