//! Workspace toolbar and compact status indicators.
use crate::{
    Console, Dialog,
    glyph::{Icon::*, draw, tool},
    widgets::*,
};
use eframe::egui::*;
impl Console {
    pub fn top(&mut self, ui: &mut Ui, w: f32) {
        let compact = w < 1060.;
        let h = if ui.max_rect().height() < 590. {
            64.
        } else {
            76.
        };
        fill(ui, rect(0., 0., w, h), 0, BG);
        rule(ui, 0., 34., w, 1.);
        left(ui, rect(12., 0., 68., 34.), "V-Rust", TITLE, WHITE);
        ui.scope_builder(
            UiBuilder::new().max_rect(rect(78., 2., w - 460., 31.)),
            |ui| {
                ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                ui.spacing_mut().item_spacing.x = 2.;
                ui.horizontal(|ui| {
                    let lang = self.prefs.lang;
                    let menus = [
                        crate::text::menu_file(lang),
                        crate::text::menu_edit(lang),
                        crate::text::menu_input(lang),
                        crate::text::menu_output(lang),
                        crate::text::menu_view(lang),
                        crate::text::menu_help(lang),
                    ];
                    for (i, menu) in menus.iter().enumerate() {
                        ui.menu_button(*menu, |ui| {
                            let entries: Vec<&str> = match i {
                                0 => vec![
                                    crate::text::menu_new(lang),
                                    crate::text::menu_open(lang),
                                    crate::text::menu_save_as(lang),
                                    crate::text::menu_settings(lang),
                                    crate::text::menu_exit(lang),
                                ],
                                1 => vec![
                                    crate::text::menu_prev(lang),
                                    crate::text::menu_next(lang),
                                    crate::text::menu_input_props(lang),
                                ],
                                2 => vec![
                                    crate::text::menu_add_media(lang),
                                    crate::text::menu_add_title(lang),
                                    crate::text::menu_camera(lang),
                                ],
                                3 => vec![
                                    crate::text::menu_screens(lang),
                                    crate::text::menu_record(lang),
                                    crate::text::menu_show_output(lang),
                                    crate::text::tr("PPT 捕获合成 / 停止", "PPT capture / stop"),
                                    crate::text::tr("Office 直出 / 停止", "Office direct / stop"),
                                ],
                                4 => vec![
                                    crate::text::menu_max_preview(lang),
                                    crate::text::menu_max_program(lang),
                                    crate::text::menu_restore_view(lang),
                                    crate::text::menu_reset_ws(lang),
                                    crate::text::tr("专业工作区", "Studio"),
                                    crate::text::tr("活动工作区", "Event"),
                                    crate::text::tr("紧凑工作区", "Compact"),
                                    crate::text::tr("彩排检查", "Preflight"),
                                    if !self.sources.iter().any(|s| s.id < 5) {
                                        crate::text::menu_show_builtin(lang)
                                    } else {
                                        crate::text::menu_hide_builtin(lang)
                                    },
                                ],
                                _ => vec![
                                    crate::text::menu_keys(lang),
                                    crate::text::menu_slide_help(lang),
                                    crate::text::menu_import_log(lang),
                                ],
                            };
                            menu_layout(ui, [228., 206., 232., 254., 238., 200.][i]);
                            let icons: &[_] = match i {
                                0 => &[Still, Folder, Save, Sliders, Close],
                                1 => &[Left, Right, Sliders],
                                2 => &[Import, Title, Video],
                                3 => &[Screen, Record, Output, Pool, Start],
                                4 => &[Screen, Output, Grid, Loop, Mixer, Pool, List, Alert, Still],
                                _ => &[Keyboard, Play, List],
                            };
                            for (j, text) in entries.iter().enumerate() {
                                if matches!(
                                    (i, j),
                                    (0, 3 | 4) | (1, 2) | (2, 2) | (3, 2 | 3) | (4, 3 | 7) | (5, 2)
                                ) {
                                    ui.separator();
                                }
                                if let Some(title) = match (i, j) {
                                    (3, 3) => Some(crate::text::tr("演示文稿", "Presentation")),
                                    (4, 3) => Some(crate::text::tr("工作区", "Workspace")),
                                    _ => None,
                                } {
                                    section(ui, title);
                                }
                                let tint = match (i, j) {
                                    (0, 4) => RED,
                                    (3, 4) => WARN,
                                    _ => WHITE,
                                };
                                if menu_row(ui, icons[j], text, tint).clicked() {
                                    ui.close_menu();
                                    match (i, j) {
                                        (0, 0) => self.dialog = Dialog::New,
                                        (0, 1) => self.request_open(ui.ctx()),
                                        (0, 2) => self.save(ui.ctx()),
                                        (0, 4) => self.dialog = Dialog::Exit,
                                        (1, 0) => self.step(-1),
                                        (1, 1) => self.step(1),
                                        (1, 2) => {
                                            self.controls.focus = Some(self.bus.preview);
                                            self.workspace.inspect = true;
                                        }
                                        (2, 0) => self.jobs.pick(ui.ctx()),
                                        (2, 1) => self.dialog = Dialog::Title,
                                        (3, 2) => {
                                            if !self.output {
                                                self.open_display(None);
                                            }
                                        }
                                        (3, 3 | 4) => {
                                            if self.slides.is_some() {
                                                self.stop_office();
                                            } else if !self.bus.locked() {
                                                self.dialog = if j == 3 {
                                                    Dialog::OfficeCapture
                                                } else {
                                                    Dialog::Office
                                                };
                                            }
                                        }
                                        (4, 4..=6) => self.preset(j - 4),
                                        (4, 7) => self.preflight(ui.ctx()),
                                        (4, 8) => {
                                            self.toggle_plates();
                                        }
                                        (4, 0) | (4, 1) => self.zoomed = Some(j),
                                        (4, 2) => self.zoomed = None,
                                        (4, 3) => {
                                            self.zoomed = None;
                                            self.workspace = Default::default();
                                        }
                                        (5, 1) => self.dialog = Dialog::SlideHelp,
                                        (5, 0) => self.dialog = Dialog::Help,
                                        (5, 2) => self.dialog = Dialog::Errors,
                                        _ => {
                                            self.studio.tab = match (i, j) {
                                                (2, 2) => 1,
                                                (3, 1) => 2,

                                                _ => 0,
                                            };
                                            self.dialog = Dialog::Settings;
                                        }
                                    }
                                }
                            }
                        });
                    }
                });
            },
        );
        let y = 35.;
        let bh = h - y;
        let mut at = 6.;
        for (j, (ic, name, on)) in [
            (
                Pool,
                crate::text::panel_pool(self.prefs.lang),
                !self.sheet_view,
            ),
            (
                List,
                crate::text::panel_sheet(self.prefs.lang),
                self.sheet_view,
            ),
            (Title, crate::text::panel_title(self.prefs.lang), false),
            (Folder, crate::text::panel_open(self.prefs.lang), false),
            (Save, crate::text::panel_save(self.prefs.lang), false),
        ]
        .into_iter()
        .enumerate()
        {
            let width = (text_width(ui, name, 13.) + 39.).max(if j < 2 { 82. } else { 68. });
            if tool(
                ui,
                rect(at, y, width, bh),
                ic,
                name,
                name,
                if on { WHITE } else { DIM },
            ) {
                match j {
                    0 | 1 => {
                        self.sheet_view = j == 1;
                        self.zoomed = None;
                        if self.sheet_view {
                            self.filter = 0;
                            self.search.clear();
                        }
                    }
                    2 => self.dialog = Dialog::Title,
                    3 => self.request_open(ui.ctx()),
                    _ => self.save(ui.ctx()),
                }
            }
            if on {
                fill(ui, rect(at + 6., h - 2., width - 12., 2.), 0, BLUE);
            }
            at += width;
            fill(ui, rect(at, y + 6., 1., bh - 12.), 0, BORDER);
        }
        let mut right_start = w;
        let mix_visible =
            crate::layout::Layout::new(w, ui.max_rect().height().max(490.), self.workspace)
                .mix_visible;
        for (j, (ic, name, on)) in [
            (
                Mixer,
                crate::text::panel_mixer(self.prefs.lang),
                mix_visible,
            ),
            (
                Grid,
                crate::text::panel_inspector(self.prefs.lang),
                self.workspace.inspect,
            ),
            (Sliders, crate::text::panel_settings(self.prefs.lang), false),
        ]
        .into_iter()
        .enumerate()
        .rev()
        {
            let width = (text_width(ui, name, 13.) + 39.).max(82.);
            right_start -= width;
            let b = rect(right_start, y, width, bh);
            if tool(ui, b, ic, name, name, if on { WHITE } else { DIM }) {
                self.zoomed = None;
                match j {
                    0 => {
                        if self.workspace.inspect && !mix_visible {
                            self.workspace.inspect = false;
                            self.workspace.hide_mix = false;
                        } else {
                            self.workspace.hide_mix = !self.workspace.hide_mix;
                        }
                    }
                    1 => self.workspace.inspect = !self.workspace.inspect,
                    _ => self.dialog = Dialog::Settings,
                }
            }
            if on {
                fill(ui, rect(b.left() + 6., h - 2., width - 12., 2.), 0, BLUE);
            }
        }
        let room = (right_start - at - 12.).max(0.);
        let title = if let Some(label) = self.office_label() {
            label
        } else if self.bus.locked() {
            crate::text::sos_locked(self.prefs.lang).into()
        } else {
            format!(
                "{} · {}{}",
                if self.sheet_view {
                    crate::text::tr("节目单控制", "Cue GO")
                } else {
                    crate::text::tr("素材控制", "Pool GO")
                },
                if self.dirty { "● " } else { "" },
                self.name
            )
        };
        let width = room.min(text_width(ui, &title, 14.) + 4.);
        let tx = (w * 0.5 - width * 0.5).clamp(at + 6., (right_start - 6. - width).max(at + 6.));
        fitted(
            ui,
            rect(tx, y, width, bh),
            &title,
            14.,
            if self.bus.locked() || self.office_alarm {
                RED
            } else {
                WHITE
            },
            Align2::CENTER_CENTER,
        );
        let x = w - if compact { 243. } else { 273. };
        let size = if compact { 64. } else { 74. };
        let width = 116.;
        let ox = x - width - 14.;
        if self.output {
            fill(
                ui,
                rect(ox + 4., 32., width - 8., 2.),
                0,
                if self.controls.preview_out {
                    GREEN
                } else {
                    RED
                },
            );
        }
        if tool(
            ui,
            rect(ox, 1., width - 24., 32.),
            Output,
            if self.output && self.controls.preview_out {
                crate::text::out_close_preview(self.prefs.lang)
            } else if self.output {
                crate::text::out_close_output(self.prefs.lang)
            } else {
                crate::text::out_show_output(self.prefs.lang)
            },
            crate::text::out_toggle_hint(self.prefs.lang),
            if self.output { WHITE } else { DIM },
        ) {
            if self.studio.session.is_some() {
                self.note = crate::text::out_busy(self.prefs.lang).into();
                self.dialog = Dialog::Settings;
                self.studio.tab = 2;
            } else if self.output {
                self.close_output();
            } else {
                self.open_display(None);
            }
        }
        let arrow = rect(ox + width - 24., 1., 24., 32.);
        let menu = hit(ui, arrow, Sense::click())
            .on_hover_text(crate::text::out_pick_hint(self.prefs.lang));
        let id = menu.id.with("display");
        if menu.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        let c = arrow.center();
        for dx in [-4., 4.] {
            ui.painter().line_segment(
                [c + vec2(dx, -2.), c + vec2(0., 2.)],
                Stroke::new(1.5_f32, DIM),
            );
        }
        popup_below_widget(ui, id, &menu, PopupCloseBehavior::CloseOnClick, |ui| {
            ui.set_min_width(170.);
            let free = self.studio.session.is_none();
            for (pv, name) in [
                (false, crate::text::out_pgm(self.prefs.lang)),
                (true, crate::text::out_pvw(self.prefs.lang)),
            ] {
                if ui
                    .add_enabled(
                        free,
                        SelectableLabel::new(self.controls.preview_out == pv, name),
                    )
                    .clicked()
                {
                    self.controls.preview_out = pv;
                    if !self.output {
                        self.open_display(None);
                    }
                }
            }
            ui.separator();
            if ui
                .add_enabled(
                    free,
                    Button::new(if self.full {
                        crate::text::out_exit_full(self.prefs.lang)
                    } else {
                        crate::text::out_full(self.prefs.lang)
                    }),
                )
                .clicked()
            {
                if !self.output {
                    self.open_display(None);
                } else {
                    self.full = !self.full;
                }
            }
            if ui
                .add_enabled(free, Button::new(crate::text::out_refresh(self.prefs.lang)))
                .clicked()
            {
                self.note = crate::text::out_scanning(self.prefs.lang).into();
                self.jobs.run(ui.ctx(), || {
                    Some(crate::project::Event::Screens(
                        crate::display::scan_screens(),
                    ))
                });
            }
            let mut chosen_screen = None;
            let control = stage_window::control(self.control_hwnd);
            for (index, screen) in self.studio.screens.iter().enumerate() {
                if ui
                    .add_enabled(
                        free && screen.external(control),
                        Button::new(crate::text::display_row(
                            self.prefs.lang,
                            index + 1,
                            screen.width(),
                            screen.height(),
                        )),
                    )
                    .clicked()
                {
                    chosen_screen = Some(*screen);
                }
            }
            if let Some(bounds) = chosen_screen {
                self.open_display(Some(bounds));
            }
            if ui
                .button(crate::text::out_picture(self.prefs.lang))
                .clicked()
            {
                self.studio.tab = 0;
                self.dialog = Dialog::Settings;
            }
            if ui
                .button(if self.identify {
                    crate::text::out_confirm(self.prefs.lang)
                } else {
                    crate::text::out_identify(self.prefs.lang)
                })
                .on_hover_text(crate::text::out_identify_hint(self.prefs.lang))
                .clicked()
            {
                if !self.output && !self.open_display(None) {
                    return;
                }
                if self.identify {
                    self.identify = false;
                    self.armed = true;
                    self.note = crate::text::out_armed(self.prefs.lang).into();
                } else {
                    self.identify = true;
                    self.armed = false;
                }
            }
            if !free {
                ui.small(crate::text::out_fixed(self.prefs.lang));
            }
        });
        fill(ui, rect(x - 8., 7., 1., 20.), 0, BORDER);
        if tool(
            ui,
            rect(x, 1., size, 32.),
            Dark,
            if self.bus.dark() {
                crate::text::sos_release_black(self.prefs.lang)
            } else {
                crate::text::sos_black(self.prefs.lang)
            },
            crate::text::sos_black_hint(self.prefs.lang),
            if self.bus.dark() { RED } else { DIM },
        ) && !self.bus.locked()
        {
            if self.bus.dark() {
                self.dialog = Dialog::Black;
            } else {
                self.bus.black();
            }
        }
        if tool(
            ui,
            rect(x + size + 3., 1., size, 32.),
            if self.bus.silent() { Mute } else { Speaker },
            if self.bus.silent() {
                crate::text::sos_unmute(self.prefs.lang)
            } else {
                crate::text::sos_mute(self.prefs.lang)
            },
            crate::text::sos_mute_hint(self.prefs.lang),
            if self.bus.silent() { RED } else { DIM },
        ) && !self.bus.locked()
        {
            if self.bus.silent() {
                self.dialog = Dialog::Mute;
            } else {
                self.bus.mute();
            }
        }
        let emergency = rect(w - 106., 3., 94., 28.);
        fill(
            ui,
            emergency,
            9,
            if self.bus.locked() {
                rgb(0xbf392f)
            } else {
                rgb(0x362423)
            },
        );
        if tool(
            ui,
            emergency,
            Alert,
            if self.bus.locked() {
                crate::text::sos_restore(self.prefs.lang)
            } else {
                crate::text::sos_panic(self.prefs.lang)
            },
            crate::text::sos_panic_hint(self.prefs.lang),
            if self.bus.locked() {
                WHITE
            } else {
                rgb(0xff9386)
            },
        ) {
            if self.bus.locked() {
                self.dialog = Dialog::Restore;
            } else {
                self.emergency();
            }
        }
    }
    pub(crate) fn stage_label(&self) -> String {
        use crate::text::tr;
        let stage = self.studio.stage_pixels;
        if !self.output {
            return crate::text::out_closed(self.prefs.lang).into();
        }
        if self.office_alarm || self.slides.as_ref().is_some_and(|h| h.capture.is_none()) {
            return tr("核查 Office", "Check Office").into();
        }
        if stage.x <= 0. {
            return crate::text::out_starting(self.prefs.lang).into();
        }
        if self.bus.dark() {
            return tr("黑场", "Blackout").into();
        }
        if self.identify || !self.armed && !self.controls.preview_out {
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
        let full = w >= 1160.;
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
        if full {
            rule(ui, at, y + 5., 1., 18.);
            if tool(
                ui,
                rect(at, y, 94., 28.),
                List,
                tr("彩排检查", "Preflight"),
                tr("核对媒体和输出", "Check media and output"),
                DIM,
            ) {
                self.preflight(ui.ctx());
            }
            at += 94.;
            rule(ui, at, y + 5., 1., 18.);
            if tool(
                ui,
                rect(at, y, 38., 28.),
                Keyboard,
                "",
                crate::text::menu_keys(self.prefs.lang),
                DIM,
            ) {
                self.dialog = Dialog::Help;
            }
            at += 38.;
        }
        rule(ui, at, y + 5., 1., 18.);
        at += 12.;
        if w >= 1030. {
            left(
                ui,
                rect(at, y, 86., 28.),
                crate::text::inputs(self.prefs.lang, self.sources.len()),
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
        let msg = if self.decks[1].fallback {
            format!("CPU · {msg}")
        } else {
            msg
        };
        let msg = if !self.jobs.recovery_status.is_empty() && self.studio.session.is_none() {
            format!("{msg} · {}", self.jobs.recovery_status)
        } else {
            msg
        };
        let msg = if let Some(label) = self.office_label() {
            label
        } else if self.bus.locked() {
            crate::text::sos_forced(self.prefs.lang).into()
        } else if self.bus.dark() {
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
                    crate::text::dropped(self.prefs.lang, self.decks[1].dropped)
                ),
                12.,
                if self.decks[1].dropped > 0 { WARN } else { DIM },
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
        if button(
            ui,
            rect(x + 148., y, 118., 28.),
            if self.audio.available() {
                crate::text::tr("音频输出 ↗", "Audio out ↗")
            } else {
                crate::text::audio_missing(self.prefs.lang)
            },
            BG,
            if self.audio.available() { DIM } else { RED },
            12.,
        ) && self.dialog == Dialog::None
            && !self.bus.locked()
        {
            self.studio.tab = 5;
            self.studio.find_setting.clear();
            self.dialog = Dialog::Settings;
        }
        center(
            ui,
            rect(x + 269., y, 85., 28.),
            crate::text::dropped(self.prefs.lang, self.decks[1].dropped),
            12.,
            if self.decks[1].dropped > 0 { WARN } else { DIM },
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
