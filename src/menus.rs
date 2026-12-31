//! Each menu owns its ordering, current context and actions. Never dispatch by row index.
use crate::{
    Console, Dialog,
    glyph::{Icon, Icon::*},
    text::{self, tr},
    widgets::*,
};
use eframe::egui::*;

fn choose(ui: &mut Ui, icon: Icon, label: &str, tint: Color32) -> bool {
    let selected = menu_row(ui, icon, label, tint).clicked();
    if selected {
        ui.close_menu();
    }
    selected
}

fn headline(ui: &mut Ui, value: &str, tint: Color32) {
    ui.add_space(4.);
    ui.add(Label::new(RichText::new(value).strong().color(tint)).truncate())
        .on_hover_text(value);
    ui.add_space(3.);
    ui.separator();
}

impl Console {
    pub(crate) fn menu_bar(&mut self, ui: &mut Ui) {
        let lang = self.prefs.lang;
        ui.menu_button(text::menu_file(lang), |ui| self.file_menu(ui));
        ui.menu_button(text::menu_edit(lang), |ui| self.edit_menu(ui));
        ui.menu_button(text::menu_input(lang), |ui| self.input_menu(ui));
        ui.menu_button(text::menu_output(lang), |ui| self.output_menu(ui));
        ui.menu_button(text::menu_view(lang), |ui| self.view_menu(ui));
        ui.menu_button(text::menu_help(lang), |ui| self.help_menu(ui));
    }

    fn file_menu(&mut self, ui: &mut Ui) {
        let lang = self.prefs.lang;
        menu_layout(ui, 240.);
        if self.project.dirty {
            headline(
                ui,
                &format!("{} · {}", tr("未保存", "Unsaved"), self.project.name),
                WARN,
            );
        } else {
            headline(ui, &self.project.name, BLUE);
        }
        if choose(ui, Still, text::menu_new(lang), WHITE) {
            self.dialog = Dialog::New;
        }
        if choose(ui, Folder, text::menu_open(lang), WHITE) {
            self.request_open(ui.ctx());
        }
        ui.add_enabled_ui(!self.project.saving() && self.jobs.busy == 0, |ui| {
            if choose(ui, Save, text::menu_save(lang), WHITE) {
                self.save(ui.ctx());
            }
            if choose(ui, Save, text::menu_save_as(lang), WHITE) {
                self.save_as(ui.ctx());
            }
        });
        if choose(
            ui,
            Loop,
            tr("恢复最近工程…", "Recover last project…"),
            WHITE,
        ) {
            self.recover(ui.ctx());
        }
        if choose(
            ui,
            Folder,
            tr("归档工程素材…", "Archive project media…"),
            WHITE,
        ) {
            self.archive(ui.ctx());
        }
        ui.separator();
        if choose(ui, Sliders, text::menu_settings(lang), WHITE) {
            self.show_settings(0);
        }
        if choose(ui, Close, text::menu_exit(lang), RED) {
            self.dialog = Dialog::Exit;
        }
    }

    fn edit_menu(&mut self, ui: &mut Ui) {
        let lang = self.prefs.lang;
        menu_layout(ui, 214.);
        let name = self
            .catalog
            .active(self.playout.bus.preview)
            .map_or("—", |s| s.name.as_str());
        headline(ui, &format!("PVW   {name}"), GREEN);
        ui.add_enabled_ui(
            self.catalog
                .loaded()
                .iter()
                .any(|s| s.kind != crate::Kind::Music),
            |ui| {
                if choose(ui, Left, text::menu_prev(lang), WHITE) {
                    self.step(-1);
                }
                if choose(ui, Right, text::menu_next(lang), WHITE) {
                    self.step(1);
                }
            },
        );
        ui.separator();
        if choose(ui, Sliders, text::menu_input_props(lang), WHITE) {
            self.controls.focus = Some(self.playout.bus.preview);
            self.workspace.inspect = true;
        }
    }

    fn input_menu(&mut self, ui: &mut Ui) {
        let lang = self.prefs.lang;
        menu_layout(ui, 242.);
        section(ui, tr("本地素材", "Local media"));
        if choose(ui, Import, text::menu_add_media(lang), WHITE) {
            self.jobs.pick(ui.ctx(), self.prefs.lang);
        }
        if choose(ui, Title, text::menu_add_title(lang), WHITE) {
            self.dialog = Dialog::Title;
        }
        ui.separator();
        section(ui, tr("实时输入", "Live input"));
        if choose(ui, Video, text::menu_camera(lang), WHITE) {
            self.show_settings(1);
        }
    }

    fn output_menu(&mut self, ui: &mut Ui) {
        let lang = self.prefs.lang;
        menu_layout(ui, 266.);
        headline(
            ui,
            &self.stage_label(),
            if self.audience.active() { WARN } else { DIM },
        );
        if choose(ui, Screen, text::menu_screens(lang), WHITE) {
            self.show_settings(0);
        }
        if choose(ui, Record, text::menu_record(lang), WHITE) {
            self.show_settings(2);
        }
        ui.add_enabled_ui(
            !self.audience.active() && self.studio.session.is_none(),
            |ui| {
                if choose(ui, Output, text::menu_show_output(lang), WHITE) {
                    self.open_display(None);
                }
            },
        );
        ui.separator();
        section(ui, tr("演示文稿", "Presentation"));
        if self.office.session.is_some() {
            if choose(ui, Stop, tr("停止 Office 放映", "Stop Office show"), RED) {
                self.office.stop();
            }
        } else {
            ui.add_enabled_ui(!self.playout.bus.locked(), |ui| {
                if choose(
                    ui,
                    Pool,
                    tr("PPT 捕获合成…", "Capture presentation…"),
                    WHITE,
                ) {
                    self.dialog = Dialog::OfficeCapture;
                }
                if choose(
                    ui,
                    Output,
                    tr("Office 直出…", "Office direct output…"),
                    WARN,
                ) {
                    self.dialog = Dialog::Office;
                }
            });
        }
    }

    fn view_menu(&mut self, ui: &mut Ui) {
        let lang = self.prefs.lang;
        menu_layout(ui, 248.);
        for (index, icon, name) in [
            (0, Screen, text::menu_max_preview(lang)),
            (1, Output, text::menu_max_program(lang)),
        ] {
            if choose(
                ui,
                icon,
                name,
                if self.zoomed == Some(index) {
                    BLUE
                } else {
                    WHITE
                },
            ) {
                self.zoomed = Some(index);
            }
        }
        if choose(ui, Grid, text::menu_restore_view(lang), WHITE) {
            self.zoomed = None;
        }
        ui.separator();
        section(ui, tr("面板", "Panels"));
        let screen = ui.ctx().screen_rect();
        let mix_visible = crate::layout::Layout::new(
            screen.width().max(780.),
            screen.height().max(490.),
            self.workspace,
        )
        .mix_visible;
        let mixer = if mix_visible {
            tr("隐藏调音台", "Hide mixer")
        } else {
            tr("显示调音台", "Show mixer")
        };
        if choose(ui, Mixer, mixer, WHITE) {
            self.zoomed = None;
            if self.workspace.inspect && !mix_visible {
                self.workspace.inspect = false;
                self.workspace.hide_mix = false;
            } else {
                self.workspace.hide_mix = !self.workspace.hide_mix;
            }
        }
        let inspector = if self.workspace.inspect {
            tr("隐藏检查器", "Hide inspector")
        } else {
            tr("显示检查器", "Show inspector")
        };
        if choose(ui, Grid, inspector, WHITE) {
            self.zoomed = None;
            self.workspace.inspect = !self.workspace.inspect;
        }
        ui.separator();
        section(ui, tr("工作区", "Workspace"));
        for (preset, icon, label) in [
            (0, Mixer, tr("专业工作区", "Studio")),
            (1, Pool, tr("活动工作区", "Event")),
            (2, List, tr("紧凑工作区", "Compact")),
        ] {
            if choose(ui, icon, label, WHITE) {
                self.preset(preset);
            }
        }
        if choose(ui, Loop, text::menu_reset_ws(lang), WHITE) {
            self.zoomed = None;
            self.workspace = Default::default();
        }
        ui.separator();
        if choose(ui, Alert, tr("彩排检查", "Preflight"), WHITE) {
            self.preflight(ui.ctx());
        }
        let plates = if self.catalog.loaded().iter().any(|s| s.id < 5) {
            text::menu_hide_builtin(lang)
        } else {
            text::menu_show_builtin(lang)
        };
        if choose(ui, Still, plates, WHITE) {
            self.toggle_plates();
        }
    }

    fn help_menu(&mut self, ui: &mut Ui) {
        let lang = self.prefs.lang;
        menu_layout(ui, 216.);
        headline(ui, concat!("V-Rust   ", env!("CARGO_PKG_VERSION")), BLUE);
        if choose(ui, Keyboard, text::menu_keys(lang), WHITE) {
            self.dialog = Dialog::Help;
        }
        if choose(ui, Play, text::menu_slide_help(lang), WHITE) {
            self.dialog = Dialog::SlideHelp;
        }
        ui.separator();
        if choose(
            ui,
            List,
            text::menu_import_log(lang),
            if self.errors.is_empty() { WHITE } else { WARN },
        ) {
            self.dialog = Dialog::Errors;
        }
    }

    fn show_settings(&mut self, tab: usize) {
        self.studio.tab = tab;
        self.studio.confirm = false;
        self.studio.find_setting.clear();
        self.dialog = Dialog::Settings;
    }
}
