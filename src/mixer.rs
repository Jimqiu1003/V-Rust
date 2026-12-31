//! Mixer strips with stereo peak meters calibrated in dBFS.
use crate::{
    Console, Dialog,
    glyph::{Icon::*, draw, tool},
    widgets::*,
};
use eframe::egui::*;
impl Console {
    pub fn mixer(&mut self, ui: &mut Ui, r: Rect) {
        let (x, y, w) = (r.left(), r.top(), r.width());
        fill(ui, r, 0, WELL);
        fill(ui, rect(x, y, w, 35.), 0, PANEL);
        rule(ui, x, y + 35., w, 1.);
        draw(ui, Mixer, pos2(x + 19., y + 17.), 17., WHITE);
        left(
            ui,
            rect(x + 36., y, 90., 35.),
            crate::text::mx_title(self.prefs.lang),
            BODY,
            WHITE,
        );
        right(
            ui,
            rect(r.right() - 132., y, 118., 35.),
            if self.playout.bus.silent() {
                crate::text::mx_master_mute(self.prefs.lang)
            } else if self.audio.available() {
                crate::text::mx_peak(self.prefs.lang)
            } else {
                crate::text::mx_no_device(self.prefs.lang)
            },
            12.,
            if self.playout.bus.silent() || !self.audio.available() {
                RED
            } else {
                DIM
            },
        );
        let cw = w / 3.;
        let top = y + 36.;
        let base = r.bottom() - 34.;
        if r.height() < 212. {
            self.short_mixer(ui, r);
            self.bgm(ui, r);
            return;
        }
        let rail_top = top + 44.;
        let h = base - rail_top - 44.;
        for (i, (name, c)) in [
            (crate::text::tr("节目原声", "Program"), rgb(0x458cb5)),
            (crate::text::tr("背景音乐", "BGM"), rgb(0x49936f)),
            (crate::text::tr("主输出", "Master"), rgb(0xab9976)),
        ]
        .into_iter()
        .enumerate()
        {
            let x = x + i as f32 * cw;
            let mid = x + cw * 0.5;
            if i > 0 {
                rule(ui, x, top, 1., base - top);
            }
            let head = rect(x + 1., top, cw - 2., 31.);
            let header = hit(ui, head, Sense::click()).on_hover_text(if i == 2 {
                crate::text::mx_route(self.prefs.lang)
            } else {
                crate::text::mx_send(self.prefs.lang)
            });
            if header.clicked() {
                self.audio.selected = i;
            }
            if self.audio.selected == i || header.hovered() {
                fill(ui, head, 0, SOFT);
            }
            let clipped = self.audio.held[i].iter().any(|v| *v > 1.);
            fill(ui, rect(mid - 17., top + 5., 34., 2.5), 0, c);
            center(
                ui,
                rect(x, top + 9., cw, 21.),
                if clipped {
                    crate::text::mx_clip(self.prefs.lang)
                } else {
                    name
                },
                SMALL,
                if clipped { RED } else { WHITE },
            );
            rule(ui, x, top + 31., cw, 1.);
            let fx = mid - 6.;
            let meter = mid + 15.;
            for n in 0..=12 {
                let ty = rail_top + h * n as f32 / 12.;
                let major = n % 2 == 0;
                let wide = if major { 7. } else { 4. };
                fill(
                    ui,
                    rect(fx - 6. - wide, ty, wide, 1.),
                    0,
                    if major { MID } else { BORDER },
                );
                fill(ui, rect(fx + 6., ty, wide, 1.), 0, BORDER);
                if major && (h > 90. || n % 4 == 0) {
                    right(
                        ui,
                        rect(x, ty - 7., fx - x - 15., 14.),
                        format!("{}", -5 * n),
                        10.,
                        DIM,
                    );
                }
            }
            let rail = rect(fx - 2., rail_top, 4., h);
            fill(ui, rail, 2, RULE);
            let drag = hit(ui, rail.expand2(vec2(13., 9.)), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::ResizeVertical);
            if drag.double_clicked() {
                self.audio.levels[i] = 1.;
            } else if (drag.dragged() || drag.clicked())
                && let Some(p) = drag.interact_pointer_pos()
            {
                let f = ((p.y - rail_top) / h).clamp(0., 1.);
                self.audio.levels[i] = if f >= 0.997 { 0. } else { 10_f32.powf(-3. * f) };
            }
            let level = self.audio.levels[i];
            let db = 20. * level.log10();
            let ty = rail_top + h * (-db / 60.).clamp(0., 1.);
            let grip = rect(fx - 7., ty - 11., 14., 22.);
            fill(ui, grip, 2, rgb(0x77797b));
            edge(ui, grip, 2, RULE);
            for (offset, ht, col) in [
                (1., 2., 0xdddddd),
                (3., 3., 0xbcbcbd),
                (6., 4., 0x919193),
                (10., 2., 0x111112),
                (12., 4., 0xb6b6b7),
                (16., 3., 0x99999b),
                (19., 1., 0x626264),
            ] {
                fill(ui, rect(fx - 6., ty - 11. + offset, 12., ht), 0, rgb(col));
            }
            for (ch, peak) in self.audio.peaks[i].iter().enumerate() {
                let px = meter + ch as f32 * 8.;
                fill(ui, rect(px - 1., rail_top - 1., 8., h + 2.), 0, RULE);
                fill(ui, rect(px, rail_top, 6., h), 0, rgb(0x1c1d21));
                let held = self.audio.held[i][ch];
                if held > 0.001 {
                    fill(
                        ui,
                        rect(
                            px,
                            rail_top + h * (-held.log10() / 3.).clamp(0., 1.),
                            6.,
                            2.,
                        ),
                        0,
                        if held > 1. { RED } else { WHITE },
                    );
                }
                let signal = (1. + peak.log10() / 3.).clamp(0., 1.);
                for (lo, hi, c) in [
                    (0., 0.8, GREEN),
                    (0.8, 0.95, rgb(0xdcb34c)),
                    (0.95, 1., RED),
                ] {
                    let high = signal.min(hi);
                    if high > lo {
                        fill(
                            ui,
                            rect(px, rail_top + h * (1. - high), 6., h * (high - lo)),
                            0,
                            c,
                        );
                    }
                }
            }
            let num = rect(mid - 36., base - 28., 44., 19.);
            fill(ui, num, 2, rgb(0x191a1c));
            edge(ui, num, 2, RULE);
            let mut value = db.max(-60.);
            if ui
                .put(
                    num,
                    DragValue::new(&mut value)
                        .range(-60.0..=0.)
                        .fixed_decimals(1)
                        .speed(0.1)
                        .custom_formatter(|v, _| {
                            if v <= -60. {
                                "−∞".into()
                            } else {
                                format!("{v:.1}")
                            }
                        }),
                )
                .on_hover_text(crate::text::mx_gain_hint(self.prefs.lang))
                .changed()
            {
                self.audio.levels[i] = if value <= -60. {
                    0.
                } else {
                    10f32.powf(value / 20.)
                };
            }
            let muted = self.audio.mute[i] || (i == 2 && self.playout.bus.silent());
            if button(
                ui,
                rect(mid + 13., base - 28., 23., 19.),
                crate::text::tr("静", "M"),
                if muted { RED } else { BORDER },
                if muted { WHITE } else { DIM },
                12.,
            ) {
                if i == 2 {
                    if !self.playout.bus.locked() {
                        if self.playout.bus.silent() {
                            self.dialog = Dialog::Mute;
                        } else {
                            self.playout.bus.mute();
                        }
                    }
                } else {
                    self.audio.mute[i] = !self.audio.mute[i];
                }
            }
        }
        self.bgm(ui, r);
    }
    fn short_mixer(&mut self, ui: &mut Ui, r: Rect) {
        let h = (r.height() - 70.) / 3.;
        for (i, name) in [
            crate::text::tr("节目原声", "PGM"),
            crate::text::tr("背景音乐", "BGM"),
            crate::text::mx_master(self.prefs.lang),
        ]
        .iter()
        .enumerate()
        {
            let y = r.top() + 36. + h * (i as f32 + 0.5);
            let x = r.left();
            left(ui, rect(x + 12., y - 11., 58., 22.), name, SMALL, WHITE);
            let rail = rect(x + 76., y - 3., r.width() - 166., 3.);
            let response = hit(ui, rail.expand(8.), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::ResizeHorizontal);
            if response.double_clicked() {
                self.audio.levels[i] = 1.;
            } else if (response.clicked() || response.dragged())
                && let Some(p) = response.interact_pointer_pos()
            {
                let f = ((p.x - rail.left()) / rail.width()).clamp(0., 1.);
                self.audio.levels[i] = if f == 0. {
                    0.
                } else {
                    10_f32.powf(-3. * (1. - f))
                };
            }
            let level = self.audio.levels[i];
            let db = 20. * level.log10();
            let t = (1. + db / 60.).clamp(0., 1.);
            fill(ui, rail, 1, RULE);
            ui.painter()
                .circle_filled(pos2(rail.left() + rail.width() * t, y - 2.), 5., WHITE);
            let peak = self.audio.peaks[i][0].max(self.audio.peaks[i][1]);
            fill(
                ui,
                rect(
                    rail.left(),
                    y + 6.,
                    rail.width() * (1. + peak.log10() / 3.).clamp(0., 1.),
                    2.,
                ),
                1,
                GREEN,
            );
            right(
                ui,
                rect(r.right() - 83., y - 11., 42., 22.),
                if level > 0. {
                    format!("{db:.1}")
                } else {
                    "−∞".into()
                },
                12.,
                DIM,
            );
            let off = self.audio.mute[i] || (i == 2 && self.playout.bus.silent());
            if button(
                ui,
                rect(r.right() - 33., y - 10., 24., 20.),
                crate::text::tr("静", "M"),
                if off { RED } else { BORDER },
                WHITE,
                12.,
            ) {
                if i < 2 {
                    self.audio.mute[i] = !self.audio.mute[i];
                } else if !self.playout.bus.locked() {
                    if self.playout.bus.silent() {
                        self.dialog = Dialog::Mute;
                    } else {
                        self.playout.bus.mute();
                    }
                }
            }
        }
    }
    fn bgm(&mut self, ui: &mut Ui, r: Rect) {
        let (x, base, w) = (r.left(), r.bottom() - 34., r.width());
        fill(ui, rect(x, base, w, 34.), 0, PANEL);
        rule(ui, x, base, w, 1.);
        draw(ui, Note, pos2(x + 17., base + 17.), TITLE, DIM);
        let d = &self.playout.decks[2];
        let id = self.playout.pending_music.unwrap_or(d.id);
        if id == 0 {
            left(
                ui,
                rect(x + 32., base, w - 40., 34.),
                crate::text::mx_bgm_empty(self.prefs.lang),
                12.,
                MID,
            );
            return;
        }
        left(
            ui,
            rect(x + 32., base, w - 179., 34.),
            &self.catalog.source(id).name,
            12.,
            WHITE,
        );
        let tx = r.right() - 144.;
        let pending = self.playout.pending_music.is_some();
        let play = d.playing && !pending;
        let repeat = d.repeat;
        let len = self.catalog.source(id).length;
        let pos = d.pos;
        if !pending && len > 0. {
            let bar = rect(x + 6., base + 1., w - 12., 3.);
            fill(ui, bar, 0, BORDER);
            fill(
                ui,
                rect(
                    bar.left(),
                    bar.top(),
                    bar.width() * (pos / len).clamp(0., 1.) as f32,
                    3.,
                ),
                0,
                BLUE,
            );
            let seek = hit(ui, bar.expand2(vec2(0., 3.)), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::PointingHand);
            if !self.playout.bus.locked()
                && (seek.clicked() || seek.drag_stopped())
                && let Some(p) = seek.interact_pointer_pos()
            {
                self.seek(2, len * ((p.x - bar.left()) / bar.width()) as f64, play);
            }
        }
        right(
            ui,
            rect(tx, base, 71., 34.),
            if pending {
                crate::text::mx_cue(self.prefs.lang).into()
            } else {
                clock(pos)
            },
            12.,
            DIM,
        );
        if tool(
            ui,
            rect(tx + 77., base + 1., 32., 31.),
            if play { Pause } else { Play },
            "",
            crate::text::mx_play_pause(self.prefs.lang),
            WHITE,
        ) && !self.playout.bus.locked()
        {
            if pending {
                self.playout.pending_music = None;
                self.load_music(id);
            }
            self.toggle(2);
        }
        if tool(
            ui,
            rect(tx + 109., base + 1., 32., 31.),
            if pending { Close } else { Loop },
            "",
            if pending {
                crate::text::mx_unarm(self.prefs.lang)
            } else {
                crate::text::ctl_loop(self.prefs.lang)
            },
            if repeat { RED } else { DIM },
        ) {
            if pending {
                self.playout.pending_music = None;
            } else {
                self.input_action(id, crate::controls::Action::Looping);
            }
        }
    }
}
