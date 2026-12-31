//! Workspace toolbar and compact status indicators.
use crate::{
    Console, Dialog,
    desk_key::{DeskKey, Tone, picker},
    glyph::{Icon::*, draw, tool},
    widgets::*,
};
use eframe::egui::*;
/// Share the exact hit rectangles with the pointer-driven gallery.
pub(crate) struct SafetyBar {
    pub output: Rect,
    pub picker: Rect,
    pub black: Rect,
    pub mute: Rect,
    pub emergency: Rect,
}

impl SafetyBar {
    pub fn new(width: f32) -> Self {
        let compact = width < 930.;
        let (output, toggle, panic) = if compact {
            (116., 78., 102.)
        } else {
            (124., 92., 108.)
        };
        let mut end = width - 8.;
        let mut slot = |len, gap| {
            let r = rect(end - len, 3., len, 28.);
            end -= len + gap;
            r
        };
        let emergency = slot(panic, if compact { 6. } else { 10. });
        let mute = slot(toggle, 4.);
        let black = slot(toggle, if compact { 6. } else { 10. });
        let picker = slot(28., 2.);
        let output = slot(output, 0.);
        Self {
            output,
            picker,
            black,
            mute,
            emergency,
        }
    }
}

impl Console {
    pub fn top(&mut self, ui: &mut Ui, w: f32) {
        let bar = SafetyBar::new(w);
        let h = crate::layout::header_height(w);
        fill(ui, rect(0., 0., w, h), 0, BG);
        rule(ui, 0., h - 1., w, 1.);
        image(ui.painter(), rect(8., 4., 26., 26.), self.mark.id(), 1.);
        let menu_start = if w < 900. {
            39.
        } else {
            left(ui, rect(38., 0., 52., 34.), "V-Rust", TITLE, WHITE);
            94.
        };
        let menu_end = ui
            .scope_builder(
                UiBuilder::new().max_rect(rect(
                    menu_start,
                    2.,
                    bar.output.left() - menu_start - 4.,
                    31.,
                )),
                |ui| {
                    ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    ui.spacing_mut().item_spacing.x = 2.;
                    if w < 900. {
                        ui.spacing_mut().button_padding.x = 5.;
                    }
                    ui.horizontal(|ui| {
                        self.menu_bar(ui);
                        ui.cursor().min.x
                    })
                    .inner
                },
            )
            .inner;

        // Only the project identity wraps on small screens. No second row of
        // controls competes with the media pool, cue sheet or safety strip.
        let (start, end, y, bh) = if h > 35. {
            (8., w - 8., 33., h - 34.)
        } else {
            (menu_end + 10., bar.output.left() - 10., 0., 34.)
        };
        let room = (end - start).max(0.);
        let title = if let Some(label) = self.office.label() {
            label
        } else if self.playout.bus.locked() {
            if room < 195. {
                crate::text::fx_locked(self.prefs.lang).into()
            } else {
                crate::text::sos_locked(self.prefs.lang).into()
            }
        } else {
            let mode = if self.library.sheet_view {
                crate::text::tr("节目单控制", "Cue GO")
            } else {
                crate::text::tr("素材控制", "Pool GO")
            };
            let state = if self.project.saving() {
                crate::text::tr("保存中", "Saving")
            } else {
                mode
            };
            format!(
                "{}{}   ·   {state}",
                if self.project.dirty { "● " } else { "" },
                self.project.name
            )
        };
        let width = room.min(text_width(ui, &title, 14.) + 6.);
        let tx = ((w - width) * 0.5).clamp(start, (end - width).max(start));
        let area = rect(tx, y, width, bh);
        if width > 0. {
            fitted(
                ui,
                area,
                &title,
                14.,
                if self.playout.bus.locked() || self.office.alarm {
                    RED
                } else {
                    WHITE
                },
                Align2::CENTER_CENTER,
            );
            ui.interact(area, ui.id().with("project-identity"), Sense::hover())
                .on_hover_text(&title);
        }
        self.safety_bar(ui, bar);
    }

    fn safety_bar(&mut self, ui: &mut Ui, bar: SafetyBar) {
        use crate::text::{self, tr};
        let lang = self.prefs.lang;
        let checking = self.audience.identifying() || !self.audience.confirmed();
        let busy = self.studio.session.is_some();
        // The feed picker and output switch are separate hit areas. Only a
        // hairline marks the split until the pointer enters either action.
        for (a, b, height) in [
            (bar.output, bar.picker, 12.),
            (bar.picker, bar.black, 16.),
            (bar.black, bar.mute, 12.),
        ] {
            let x = (a.right() + b.left()) * 0.5;
            fill(
                ui,
                rect(x, a.center().y - height * 0.5, 1., height),
                0,
                BORDER,
            );
        }
        let (route, tint) = if !self.audience.active() {
            (text::out_show_output(lang), Tone::Tool)
        } else if checking {
            (text::out_close_output(lang), Tone::Check)
        } else if self.controls.preview_out {
            (text::out_close_preview(lang), Tone::Preview)
        } else {
            (text::out_close_output(lang), Tone::Program)
        };
        let output = DeskKey {
            icon: Some(Output),
            tone: tint,
            ..DeskKey::new(route)
        };
        let hint = if busy {
            text::out_busy(lang)
        } else if self.audience.active() && checking {
            tr(
                "屏幕待确认。此键关闭输出，右侧菜单可确认屏幕。",
                "Screen pending. Close here, or confirm in the adjacent menu.",
            )
        } else {
            text::out_toggle_hint(lang)
        };
        if output
            .show(ui, bar.output, "route")
            .on_hover_text(hint)
            .clicked()
        {
            if self.studio.session.is_some() {
                self.note = crate::text::out_busy(self.prefs.lang).into();
                self.dialog = Dialog::Settings;
                self.studio.tab = 2;
            } else if self.audience.active() {
                self.close_output();
            } else {
                self.open_display(None);
            }
        }
        let (menu, id) = picker(
            ui,
            bar.picker,
            "display",
            text::out_pick_hint(lang),
            Tone::Tool,
        );
        popup_below_widget(ui, id, &menu, PopupCloseBehavior::CloseOnClick, |ui| {
            menu_layout(ui, 248.);
            ui.label(RichText::new(self.stage_label()).strong().color(
                if self.audience.active() && checking {
                    WARN
                } else {
                    WHITE
                },
            ));
            let free = self.studio.session.is_none();
            section(ui, tr("输出内容", "Feed"));
            ui.add_enabled_ui(free, |ui| {
                for (pv, icon, name) in [
                    (false, Output, text::out_pgm(lang)),
                    (true, Screen, text::out_pvw(lang)),
                ] {
                    if menu_choice(
                        ui,
                        icon,
                        name,
                        if pv { GREEN } else { WHITE },
                        self.controls.preview_out == pv,
                    )
                    .clicked()
                    {
                        self.controls.preview_out = pv;
                        if !self.audience.active() {
                            self.open_display(None);
                        }
                    }
                }
                ui.separator();
                let full = if self.audience.full {
                    text::out_exit_full(lang)
                } else {
                    text::out_full(lang)
                };
                if menu_row(ui, Grid, full, WHITE).clicked() {
                    if !self.audience.active() {
                        self.open_display(None);
                    } else {
                        self.audience.full = !self.audience.full;
                    }
                }
                if menu_row(ui, Loop, text::out_refresh(lang), WHITE).clicked() {
                    self.note = text::out_scanning(lang).into();
                    self.jobs.run(ui.ctx(), || {
                        Some(crate::project::Event::Screens(
                            crate::display::scan_screens(),
                        ))
                    });
                }
                let mut chosen = None;
                let control = stage_window::control(self.audience.controller);
                if !self.studio.screens.is_empty() {
                    ScrollArea::vertical()
                        .id_salt("screen_list")
                        .max_height(96.)
                        .show(ui, |ui| {
                            for (index, screen) in self.studio.screens.iter().enumerate() {
                                let label = text::display_row(
                                    lang,
                                    index + 1,
                                    screen.width(),
                                    screen.height(),
                                );
                                if ui
                                    .add_enabled_ui(screen.external(control), |ui| {
                                        menu_choice(
                                            ui,
                                            Screen,
                                            &label,
                                            WHITE,
                                            self.audience.target().as_ref() == Some(screen),
                                        )
                                    })
                                    .inner
                                    .clicked()
                                {
                                    chosen = Some(*screen);
                                }
                            }
                        });
                }
                if let Some(bounds) = chosen {
                    self.open_display(Some(bounds));
                }
            });
            ui.separator();
            if menu_row(ui, Sliders, text::out_picture(lang), WHITE).clicked() {
                self.studio.tab = 0;
                self.dialog = Dialog::Settings;
            }
            let identity = if self.audience.identifying() {
                text::out_confirm(lang)
            } else {
                text::out_identify(lang)
            };
            if ui
                .add_enabled_ui(self.can_identify(), |ui| {
                    menu_row(ui, Alert, identity, WARN)
                })
                .inner
                .on_hover_text(text::out_identify_hint(lang))
                .on_disabled_hover_text(if self.playout.bus.dark() {
                    tr(
                        "请先退出黑场，再识别或确认屏幕。",
                        "Exit blackout before identifying or confirming a screen.",
                    )
                } else {
                    text::out_fixed(lang)
                })
                .clicked()
            {
                self.toggle_identify();
            }
            if !free {
                ui.small(crate::text::out_fixed(self.prefs.lang));
            }
        });
        let locked = self.playout.bus.locked();
        let black = self.playout.bus.dark();
        let muted = self.playout.bus.silent();
        let latch_hint = tr(
            "应急已锁定。请先确认恢复。",
            "Panic is latched. Confirm restore first.",
        );
        for (area, id, ic, active, title, action, hint) in [
            (
                bar.black,
                "black",
                Dark,
                black,
                text::sos_black(lang),
                if bar.black.width() < 84. {
                    tr("黑场中", "Unblack")
                } else {
                    text::sos_release_black(lang)
                },
                text::sos_black_hint(lang),
            ),
            (
                bar.mute,
                "mute",
                if muted { Mute } else { Speaker },
                muted,
                text::sos_mute(lang),
                if bar.mute.width() < 84. {
                    tr("已静音", "Unmute")
                } else {
                    text::sos_unmute(lang)
                },
                text::sos_mute_hint(lang),
            ),
        ] {
            let button = DeskKey {
                icon: Some(if locked { Lock } else { ic }),
                tone: if active { Tone::Program } else { Tone::Tool },
                enabled: !locked,
                ..DeskKey::new(if active && !locked { action } else { title })
            };
            let tip = if locked {
                latch_hint
            } else if active {
                if id == "black" {
                    tr("确认后恢复画面", "Confirm to restore the picture")
                } else {
                    tr("确认后恢复主输出声音", "Confirm to unmute the master bus")
                }
            } else {
                hint
            };
            if button.show(ui, area, id).on_hover_text(tip).clicked() && !locked {
                match (id, active) {
                    ("black", true) => self.dialog = Dialog::Black,
                    ("black", false) => self.playout.bus.black(),
                    (_, true) => self.dialog = Dialog::Mute,
                    (_, false) => self.playout.bus.mute(),
                }
            }
        }
        let emergency = DeskKey {
            icon: Some(if locked { Lock } else { Alert }),
            shortcut: if locked { "" } else { "F12" },
            tone: if locked { Tone::Latched } else { Tone::Panic },
            ..DeskKey::new(if locked {
                text::sos_restore(lang)
            } else {
                text::sos_panic(lang)
            })
        };
        let tip = if locked {
            tr(
                "确认解除应急锁，保留原来的黑场与静音设置",
                "Confirm release. Prior blackout and mute settings stay in effect.",
            )
        } else {
            text::sos_panic_hint(lang)
        };
        if emergency
            .show(ui, bar.emergency, "panic")
            .on_hover_text(tip)
            .clicked()
        {
            if locked {
                self.dialog = Dialog::Restore;
            } else {
                self.emergency();
            }
        }
    }

    pub(crate) fn stage_label(&self) -> String {
        use crate::text::tr;
        let stage = self.studio.stage_pixels;
        if !self.audience.active() {
            return crate::text::out_closed(self.prefs.lang).into();
        }
        if self.office.alarm
            || self
                .office
                .session
                .as_ref()
                .is_some_and(|h| h.capture.is_none())
        {
            return tr("核查 Office", "Check Office").into();
        }
        if stage.x <= 0. {
            return crate::text::out_starting(self.prefs.lang).into();
        }
        if self.playout.bus.dark() {
            return tr("黑场", "Blackout").into();
        }
        if self.audience.identifying() || !self.audience.confirmed() {
            return tr("待确认", "Check screen").into();
        }
        format!(
            "{} {:.0}×{:.0}",
            if self.controls.preview_out {
                tr("预监", "PVW")
            } else {
                tr("节目", "PGM")
            },
            stage.x,
            stage.y
        )
    }
    pub fn status(&mut self, ui: &mut Ui, w: f32, y: f32) {
        fill(ui, rect(0., y, w, 28.), 0, BG);
        let mut at = 6.;
        let tr = crate::text::tr;
        let task = self
            .studio
            .session
            .as_ref()
            .map(|s| s.label(self.prefs.lang));
        let rw = if task.is_some() && w >= 1030. {
            176.
        } else if w < 900. {
            60.
        } else {
            108.
        };
        let name = task
            .as_deref()
            .filter(|_| w >= 1030.)
            .unwrap_or(if w < 900. {
                "REC"
            } else {
                tr("录制 / 推流", "Rec / Live")
            });
        if tool(
            ui,
            rect(at, y, rw, 28.),
            Record,
            name,
            tr("打开录制与推流控制", "Recording and streaming controls"),
            if task.is_some() { RED } else { WHITE },
        ) {
            self.studio.tab = 2;
            self.dialog = Dialog::Settings;
        }
        at += rw;
        rule(ui, at, y + 5., 1., 18.);
        at += 12.;
        if w >= 1030. {
            left(
                ui,
                rect(at, y, 86., 28.),
                crate::text::inputs(self.prefs.lang, self.catalog.loaded().len()),
                SMALL,
                DIM,
            );
            at += 88.;
        }
        let msg = if let Some(c) = self.countdown_text() {
            c
        } else if let Some(s) = &self.studio.session
            && w < 1030.
        {
            s.label(self.prefs.lang)
        } else if self.jobs.busy > 0 {
            format!(
                "{}  {}",
                crate::text::status_importing(self.prefs.lang),
                self.jobs.busy
            )
        } else {
            self.note.clone()
        };
        let external = self.stage_label();
        let msg = if self.playout.decks[1].fallback {
            format!("CPU · {msg}")
        } else {
            msg
        };
        let msg = if !self.jobs.recovery_status.is_empty() && self.studio.session.is_none() {
            format!("{msg} · {}", self.jobs.recovery_status)
        } else {
            msg
        };
        let msg = if let Some(label) = self.office.label() {
            label
        } else if self.playout.bus.locked() {
            crate::text::sos_forced(self.prefs.lang).into()
        } else if self.playout.bus.dark() {
            crate::text::forced_black(self.prefs.lang, &msg)
        } else {
            msg
        };
        if w < 1030. {
            left(ui, rect(at, y, w - at - 355., 28.), msg, SMALL, DIM);
            if !self.errors.is_empty()
                && button(
                    ui,
                    rect(w - 349., y + 2., 92., 24.),
                    &format!(
                        "{} {}",
                        crate::text::status_errors(self.prefs.lang),
                        self.errors.len()
                    ),
                    BG,
                    RED,
                    12.,
                )
            {
                self.dialog = Dialog::Errors;
            }
            right(
                ui,
                rect(w - 248., y, 232., 28.),
                format!(
                    "{}   {}",
                    external,
                    crate::text::dropped(self.prefs.lang, self.playout.decks[1].dropped)
                ),
                12.,
                if self.playout.decks[1].dropped > 0 {
                    WARN
                } else {
                    DIM
                },
            );
            return;
        }
        left(ui, rect(at, y, w - at - 615., 28.), msg, SMALL, DIM);
        if !self.errors.is_empty()
            && button(
                ui,
                rect(w - 607., y + 2., 92., 24.),
                &format!(
                    "{} {}",
                    crate::text::status_errors(self.prefs.lang),
                    self.errors.len()
                ),
                BG,
                RED,
                12.,
            )
        {
            self.dialog = Dialog::Errors;
        }
        let x = w - 496.;
        for n in [0., 147., 282., 357.] {
            fill(ui, rect(x + n, y + 6., 1., 16.), 0, BORDER);
        }
        draw(ui, Screen, pos2(x + 19., y + 14.), TITLE, DIM);
        left(ui, rect(x + 34., y, 110., 28.), external, 12., DIM);
        let audio_area = rect(x + 148., y, 118., 28.);
        center(
            ui,
            audio_area,
            if self.audio.available() {
                crate::text::tr("音频在线", "Audio online")
            } else {
                crate::text::audio_missing(self.prefs.lang)
            },
            12.,
            if self.audio.available() { DIM } else { RED },
        );
        ui.interact(audio_area, ui.id().with("monitor-status"), Sense::hover())
            .on_hover_text(tr(
                "文件 → 设置 → 音频输出",
                "File → Settings → Audio output",
            ));
        center(
            ui,
            rect(x + 269., y, 85., 28.),
            crate::text::dropped(self.prefs.lang, self.playout.decks[1].dropped),
            12.,
            if self.playout.decks[1].dropped > 0 {
                WARN
            } else {
                DIM
            },
        );
        draw(ui, Clock, pos2(x + 380., y + 14.), TITLE, DIM);
        left(
            ui,
            rect(x + 402., y, 91., 28.),
            clock(self.started.elapsed().as_secs_f64()),
            13.,
            WHITE,
        );
    }
}

#[test]
fn safety_actions_stay_separate_at_every_control_width() {
    for w in 780..=3840 {
        let b = SafetyBar::new(w as f32);
        let keys = [b.output, b.picker, b.black, b.mute, b.emergency];
        for (i, key) in keys.iter().enumerate() {
            assert!(key.width() >= 28. && key.height() >= 28.);
            assert!(key.left() >= 340. && key.right() <= w as f32 - 8.);
            assert!(keys[..i].iter().all(|other| !key.intersects(*other)));
        }
    }
}
