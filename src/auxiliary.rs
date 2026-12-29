//! Secondary output window and modal prompts.
use crate::{Console, Dialog, widgets::*};
use eframe::egui::*;
impl Console {
    /// Arm a fresh output session. A deliberate open/move must never show the
    /// identify card: only a later, unexpected monitor change does.
    pub fn arm_output(&mut self) {
        self.out_device = None;
        self.identify = false;
        self.armed = true;
        self.monitor_settle = Some(std::time::Instant::now());
    }

    pub fn open_display(&mut self, requested: Option<crate::display::Screen>) -> bool {
        let list = crate::display::scan_screens();
        let control = stage_window::control(self.control_hwnd);
        let target = requested.or_else(|| crate::display::preferred_screen(&list, control));
        self.studio.screens = list;
        let Some(target) =
            target.filter(|s| self.studio.screens.contains(s) && s.external(control))
        else {
            self.note = crate::text::out_missing(self.prefs.lang).into();
            return false;
        };
        self.arm_output();
        self.output_target = Some(target);
        self.output = true;
        self.full = true;
        true
    }

    pub fn close_output(&mut self) {
        stage_window::hide();
        self.output_target = None;
        if let Some(session) = &mut self.studio.session {
            session.finish();
        }
        self.output = false;
        self.full = false;
        self.out_device = None;
        self.monitor_settle = None;
        self.identify = false;
        self.armed = true;
    }

    /// Handle monitor_size reports from the output window. A short settle
    /// window absorbs the move/fullscreen transition; a real replacement after
    /// that still disarms and shows the identify card.
    pub fn observe_output_monitor(&mut self, key: (f32, f32), now: std::time::Instant) {
        if self
            .monitor_settle
            .is_some_and(|t| now.saturating_duration_since(t) < std::time::Duration::from_secs(2))
        {
            self.out_device = Some(key);
            return;
        }
        self.monitor_settle = None;
        match self.out_device {
            None => self.out_device = Some(key),
            Some(old) if old != key => {
                self.out_device = Some(key);
                self.armed = false;
                self.identify = true;
                self.note = crate::text::out_changed(self.prefs.lang).into();
            }
            _ => {}
        }
    }

    pub fn stage(&mut self, ctx: &Context) {
        let target = self.output_target.filter(|_| self.output);
        if self.output && target.is_none() {
            self.close_output();
            self.note = crate::text::out_missing(self.prefs.lang).into();
            return;
        }
        if !self.output && self.studio.session.is_none() {
            self.studio.stage_pixels = Vec2::ZERO;
            return;
        }
        // Invisible until the native guard has verified both the physical
        // destination and the console. Recording alone never opens a display.
        let title = format!(
            "{} [{}-{}]",
            crate::text::out_title(self.prefs.lang),
            std::process::id(),
            target.is_some()
        );
        let size = target.map_or([1920., 1080.], |s| [s.width() as f32, s.height() as f32]);
        let ppp = ctx.pixels_per_point();
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of(if target.is_some() {
                "program"
            } else {
                "record-only"
            }),
            ViewportBuilder::default()
                .with_title(&title)
                .with_visible(false)
                .with_active(false)
                .with_taskbar(false)
                .with_decorations(false)
                .with_minimize_button(false)
                .with_inner_size([size[0] / ppp, size[1] / ppp]),
            |out, _| {
                if out.input(|i| i.viewport().close_requested()) {
                    if self.studio.session.is_some() {
                        out.send_viewport_cmd(ViewportCommand::CancelClose);
                        self.dialog = Dialog::Settings;
                        self.studio.tab = 2;
                    } else {
                        self.close_output();
                    }
                }
                if out.input(|i| i.key_pressed(Key::F12))
                    || self.keys.matches(crate::keys::Action::Emergency, out)
                {
                    self.emergency();
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                if !self.bus.locked()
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
                    let index = usize::from(!self.controls.preview_out);
                    if forward {
                        self.step_forward(index, out)
                    } else {
                        self.step_back(index, out)
                    }
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                if self.studio.session.is_none() && out.input(|i| i.key_pressed(Key::Escape)) {
                    self.full = false;
                }
                CentralPanel::default()
                    .frame(Frame::NONE.fill(BLACK))
                    .show(out, |ui| {
                        let r = ui.max_rect();
                        self.studio.stage = r.size();
                        self.studio.stage_pixels = r.size() * out.pixels_per_point();
                        // A changed monitor footprint after an intentional
                        // open/move settles still demands confirmation.
                        if target.is_some()
                            && let Some(size) = out.input(|i| i.viewport().monitor_size)
                        {
                            self.observe_output_monitor(
                                (size.x, size.y),
                                std::time::Instant::now(),
                            );
                        }
                        if self.bus.dark() {
                            ui.painter().rect_filled(r, 0, BLACK);
                        } else if self.identify {
                            ui.painter().rect_filled(r, 0, BLACK);
                            let w = r.width();
                            let h = r.height();
                            center(
                                ui,
                                r.shrink2(vec2(0., 90.)),
                                if self.controls.preview_out {
                                    crate::text::out_identify_pvw(self.prefs.lang)
                                } else {
                                    crate::text::out_identify_pgm(self.prefs.lang)
                                },
                                46.,
                                WHITE,
                            );
                            center(
                                ui,
                                r,
                                format!(
                                    "{:.0} × {:.0}",
                                    w * out.pixels_per_point(),
                                    h * out.pixels_per_point()
                                ),
                                26.,
                                DIM,
                            );
                            center(
                                ui,
                                r.shrink2(vec2(0., -90.)),
                                crate::text::out_identify_ask(self.prefs.lang),
                                22.,
                                GREEN,
                            );
                            ui.painter().rect_stroke(
                                r.shrink(24.),
                                0,
                                Stroke::new(4_f32, GREEN),
                                StrokeKind::Inside,
                            );
                        } else if !self.armed && !self.controls.preview_out {
                            ui.painter().rect_filled(r, 0, BLACK);
                            center(ui, r, crate::text::out_unarmed(self.prefs.lang), 28., RED);
                        } else if self.controls.preview_out {
                            if !self.bus.dark()
                                && let Some(tex) = self.decks[0].picture()
                            {
                                let d = &self.decks[0];
                                d.fit.paint(
                                    ui.painter(),
                                    self.studio.canvas(r),
                                    tex,
                                    &self.src(d.id).caption,
                                    1.,
                                    self.studio.relative(d.size),
                                );
                            }
                        } else {
                            self.program(ui.painter(), r);
                        }
                        if out.input(|i| i.key_pressed(Key::Enter))
                            && self.identify
                            && !self.bus.dark()
                        {
                            self.identify = false;
                            self.armed = true;
                            self.note = crate::text::out_armed(self.prefs.lang).into();
                        }
                        self.capture_stage(ui);
                        if self.studio.session.is_none()
                            && hit(ui, r, Sense::click()).double_clicked()
                        {
                            self.full = !self.full;
                        }
                        if self.full {
                            out.set_cursor_icon(CursorIcon::None);
                        }
                    });
            },
        );
        // The native host verifies and presents only after the program draw
        // has succeeded. Glow renders synchronously inside the call above.
        if !crate::engine::active()
            && let Some(screen) = target
            && self.output
            && !stage_window::present(&title, self.control_hwnd, screen, self.full)
        {
            self.close_output();
            self.note = crate::text::out_missing(self.prefs.lang).into();
        }
    }
}

impl Console {
    pub fn dialogs(&mut self, ctx: &Context) {
        use crate::{glyph::Icon, text::tr};
        let d = self.dialog;
        if matches!(d, Dialog::Cue | Dialog::Preflight) {
            use crate::{
                cue::{End, Trigger},
                text::tr,
            };
            let mut close = false;
            let response = Modal::new(Id::new("show-review")).show(ctx, |ui| {
                ui.set_width(if d == Dialog::Cue { 456. } else { 520. });
                ui.spacing_mut().item_spacing.y = 7.;
                if d == Dialog::Cue {
                    panel_title(ui, Icon::List, tr("编辑节目", "Edit cue"), BLUE);
                    if let Some(row) = self.sheet.current().cloned() {
                        let src = row
                            .source
                            .and_then(|id| self.sources.iter().find(|s| s.id == id));
                        let pages = src.and_then(|s| s.pages.as_ref().map(|p| p.count));
                        let timed = src.is_some_and(|s| s.length > 0.);
                        if let Some(s) = src {
                            ui.add(Label::new(RichText::new(&s.name).strong()).truncate())
                                .on_hover_text(&s.name);
                        }
                        let c = &mut self.sheet.cues[self.sheet.armed];
                        ui.add(
                            TextEdit::singleline(&mut c.note)
                                .desired_width(ui.available_width())
                                .hint_text(tr("备注", "Notes"))
                                .char_limit(160),
                        );
                        if let Some(count) = pages {
                            ui.horizontal(|ui| {
                                ui.label(tr("起始页", "Start page"));
                                c.page = c.page.max(1);
                                ui.add(DragValue::new(&mut c.page).range(1..=count));
                            });
                        }
                        section(ui, tr("执行方式", "Trigger"));
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(
                                &mut c.trigger,
                                Trigger::Manual,
                                tr("手动执行", "Manual GO"),
                            );
                            ui.selectable_value(
                                &mut c.trigger,
                                Trigger::FollowPrevious,
                                tr("跟随上条视频", "Follow previous video"),
                            );
                        });
                        ui.small(tr(
                            "仅在上条视频保持末帧且本条预监就绪时跟随。",
                            "Requires Hold last and a ready preview.",
                        ));
                        if timed {
                            section(ui, tr("播放结束后", "At end"));
                            ui.horizontal_wrapped(|ui| {
                                for (v, label) in [
                                    (End::HoldLast, tr("保持末帧", "Hold last")),
                                    (End::Loop, tr("循环", "Loop")),
                                    (End::Stop, tr("回到首帧", "Rewind")),
                                    (End::Return, tr("返回上一输入", "Return")),
                                ] {
                                    ui.selectable_value(&mut c.end, v, label);
                                }
                            });
                        }
                    }
                } else {
                    panel_title(ui, Icon::Alert, tr("彩排检查", "Rehearsal checks"), WARN);
                    surface().show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(format!(
                            "{} · {}",
                            self.stage_label(),
                            if self.audio.available() {
                                "WASAPI"
                            } else {
                                tr("音频不可用", "Audio unavailable")
                            }
                        ));
                        if self.jobs.checking {
                            ui.label(tr("正在核对文件路径…", "Checking media paths…"));
                        }
                        if let Some(t) = self.office_label() {
                            ui.colored_label(WARN, t);
                        }
                        if self.bus.silent() {
                            ui.colored_label(WARN, tr("主输出静音", "Master muted"));
                        }
                        if self.bus.dark() {
                            ui.colored_label(WARN, tr("黑场", "Blackout"));
                        }
                        ui.label(format!(
                            "{} {}   ·   {} {}",
                            tr("输入", "Inputs"),
                            self.sources.len(),
                            tr("加载中", "Loading"),
                            self.jobs.busy
                        ));
                    });
                    section(ui, tr("素材与节目单", "Inputs and cues"));
                    ScrollArea::vertical()
                        .max_height((ctx.screen_rect().height() - 328.).clamp(68., 260.))
                        .show(ui, |ui| {
                            for s in &self.sources {
                                if self.jobs.offline.contains(&s.id)
                                    || self.decks.iter().any(|d| d.id == s.id && d.error)
                                {
                                    ui.colored_label(
                                        RED,
                                        format!(
                                            "{} · {}",
                                            s.name,
                                            tr("离线或解码中断", "Offline / decode failure")
                                        ),
                                    );
                                }
                            }
                            for (i, c) in self.sheet.cues.iter().enumerate() {
                                if let Some(id) = c.source
                                    && (!self.available_input(id)
                                        || c.page > 0
                                            && self
                                                .src(id)
                                                .pages
                                                .as_ref()
                                                .is_none_or(|p| c.page > p.count))
                                {
                                    ui.colored_label(
                                        WARN,
                                        format!(
                                            "#{} · {}",
                                            i + 1,
                                            tr("检查输入和页码", "Check source and page")
                                        ),
                                    );
                                }
                            }
                            for msg in &self.errors {
                                ui.colored_label(WARN, msg);
                            }
                        });
                    ui.small(tr(
                        "请现场确认实际投屏与声音。",
                        "Verify the physical screen and speakers.",
                    ));
                }
                close = footer(ui, tr("完成", "Done"));
            });
            if close || response.should_close() {
                self.dialog = Dialog::None;
                if d == Dialog::Cue {
                    self.prepare_row();
                }
            }
            return;
        }
        if d == Dialog::Input {
            let Some(id) = self.controls.inspector else {
                self.dialog = Dialog::None;
                return;
            };
            let mut done = false;
            let modal = Modal::new(Id::new("input-options")).show(ctx, |ui| {
                ui.set_width(462.);
                let s = self.src(id);
                panel_title(
                    ui,
                    Icon::Sliders,
                    crate::text::dlg_input_settings(self.prefs.lang),
                    BLUE,
                );
                surface().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(Label::new(RichText::new(&s.name).strong()).truncate())
                        .on_hover_text(&s.name);
                    ui.small(s.label(self.prefs.lang));
                    if let Some(path) = &s.path {
                        ui.add(
                            Label::new(
                                RichText::new(path.display().to_string()).small().color(DIM),
                            )
                            .truncate(),
                        )
                        .on_hover_text(path.display().to_string());
                    }
                });
                ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 240.).clamp(150., 420.))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 7.;
                        self.properties(ui, id);
                    });
                done = footer(ui, crate::text::dlg_done(self.prefs.lang));
            });
            if done || modal.should_close() {
                self.dialog = Dialog::None;
                self.controls.inspector = None;
            }
            return;
        }
        if d == Dialog::Settings {
            self.settings(ctx);
            return;
        }
        if d == Dialog::None {
            return;
        }
        let mut confirm = false;
        let modal = Modal::new(Id::new("confirm")).show(ctx, |ui| {
            let (width,icon,accent)=match d{
                Dialog::Help=>(542.,Icon::Keyboard,BLUE),
                Dialog::SlideHelp=>(548.,Icon::Pool,BLUE),
                Dialog::Title=>(440.,Icon::Title,BLUE),
                Dialog::Errors=>(526.,Icon::Alert,WARN),
                Dialog::OfficeCapture|Dialog::Office|Dialog::Html(_)=>(492.,Icon::Screen,WARN),
                Dialog::Mute=>(398.,Icon::Mute,WARN),
                Dialog::Black=>(398.,Icon::Dark,WARN),
                Dialog::Restore=>(456.,Icon::Alert,RED),
                Dialog::Exit=>(412.,Icon::Close,RED),
                _=>(428.,Icon::Folder,BLUE)};
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y=6.;
            let body=match d {
                Dialog::Html(_) => crate::text::tr("播放 HTML 原生动画？","Play native HTML animations?"),
                Dialog::OfficeCapture => crate::text::tr("仅捕获画面，声音仍由 Office 播放。启动可能短暂全屏，请先隔离观众屏。核对预览后再 TAKE。继续？","Video only. Office audio plays separately. Launch may briefly fill a screen. Isolate audience displays and check preview before TAKE. Continue?"),
                Dialog::Office => crate::text::tr("Office 直出不进入节目合成、录制或直播。F12 只能请求退出，需检查大屏和声音。确认启动？","Office bypasses mixing, recording and streaming. F12 requests exit only. Check the stage and audio. Start?"),
                Dialog::New => crate::text::dlg_new_body(self.prefs.lang),
                Dialog::Open => crate::text::dlg_open_body(self.prefs.lang),
                Dialog::Exit => crate::text::dlg_exit_body(self.prefs.lang),
                Dialog::Restore if self.office_alarm=>crate::text::tr("确认已手动检查并关闭 Office 直出，解除应急？","Verify Office is closed before releasing panic."),Dialog::Restore => crate::text::dlg_restore_body(self.prefs.lang),
                Dialog::Mute => crate::text::dlg_mute_body(self.prefs.lang),
                Dialog::Black => crate::text::dlg_black_body(self.prefs.lang),
                Dialog::Title => crate::text::dlg_add_title(self.prefs.lang),
                Dialog::SlideHelp=>crate::text::menu_slide_help(self.prefs.lang),
                Dialog::Help => crate::text::dlg_keys_help(self.prefs.lang),
                Dialog::Errors => crate::text::dlg_import_errors(self.prefs.lang),
                _ => "",
            };
            let header=match d {
                Dialog::New=>tr("新建工程","New project"), Dialog::Open=>tr("打开工程","Open project"),
                Dialog::Exit=>tr("退出 V-Rust","Quit V-Rust"), Dialog::Mute=>tr("主输出静音","Master mute"),
                Dialog::Black=>tr("节目黑场","Blackout"),Dialog::Restore=>tr("解除应急锁","Release emergency lock"),
                Dialog::Office=>tr("Office 直出","Direct Office output"),Dialog::OfficeCapture=>tr("捕获放映画面","Capture slideshow"),_=>body};
            panel_title(ui,icon,header,accent);
            if header!=body {surface().show(ui,|ui|{ui.set_min_width(ui.available_width());ui.label(body);});}
            ui.add_space(4.);
            if let Dialog::Html(id)=d && id==self.decks[0].id {
                if let Some(path)=&self.src(id).path{ui.add(Label::new(RichText::new(path.display().to_string()).small()).truncate()).on_hover_text(path.display().to_string());}
                ui.label(crate::text::tr("动态放映会运行本地脚本和配套资源，网页静音。请只信任来源可靠的课件。本次工程中再次选择该素材会沿用此选择。","Live playback runs local scripts and assets with audio muted. Only enable trusted decks. This choice lasts for the current project session."));
            }
            if d==Dialog::SlideHelp {
                ScrollArea::vertical().max_height((ctx.screen_rect().height()-164.).clamp(200.,465.)).show(ui,|ui|{
                for (title,body) in [
                    (tr("01    导入与预监","01    Prepare"),crate::text::dp_slides_note(self.prefs.lang)),
                    (tr("02    上屏与翻页","02    Present"),tr("切换到节目后用 Page Up / Page Down 翻页。按住 Shift 只翻预监。点击页码可直接跳转。","Take to program. Page Up / Down changes program, Shift targets preview. Edit the page number to jump.")),
                    (tr("03    动画与录制","03    Animation and recording"),tr("内置 PPT 与动态 HTML 画面可录制。网页声音关闭。Office 独立窗口不进入录制和推流。","Built-in slides and muted Live HTML enter recording. Direct Office playback bypasses recording and streaming.")),
                    (tr("紧急处理","Emergency"),tr("F12 使节目黑场并静音。原生放映时必须核对大屏和声音。","F12 blacks and mutes program. Verify external video and sound during native playback."))] {
                        surface().show(ui,|ui|{ui.set_min_width(ui.available_width());ui.colored_label(if title==tr("紧急处理","Emergency"){WARN}else{BLUE},title);ui.label(body);});
                    }
                });}
            if d == Dialog::Help {
                ScrollArea::vertical().max_height((ctx.screen_rect().height()-184.).clamp(180.,500.)).show(ui,|ui|{
                ui.spacing_mut().item_spacing.y=7.;
                ui.collapsing(crate::text::tr("操作速查","Quick reference"),|ui|{
                ui.label(crate::text::dlg_help_body(self.prefs.lang).replace("F8",&self.keys.hint(crate::keys::Action::Take)).replace("F9",&self.keys.hint(crate::keys::Action::Cut)).replace("F10",&self.keys.hint(crate::keys::Action::Fade)));
                });ui.add_space(8.);
                ui.separator();
                ui.label(crate::text::dlg_rebind_hint(self.prefs.lang));
                let mut rebind = None;
                for a in crate::keys::Action::ALL {
                    ui.horizontal(|ui| {
                        ui.add_sized([150., 22.], Label::new(a.label(self.prefs.lang)));
                        let text = match self.capturing {
                            Some(c) if c == a => {
                                crate::text::dlg_waiting_key(self.prefs.lang).to_owned()
                            }
                            _ => self.keys.get(a).map(|b| b.text()).unwrap_or_default(),
                        };
                            ui.add_sized([168., 26.], Label::new(RichText::new(text).monospace().color(BLUE)));
                        if ui
                            .add_sized([70.,26.],Button::new(crate::text::dlg_rebind(self.prefs.lang)))
                            .clicked()
                        {
                            rebind = Some(a);
                        }
                    });
                }
                if let Some(a) = rebind {
                    self.capturing = Some(a);
                }
                let clashes = self.keys.conflicts();
                if !clashes.is_empty() {
                    ui.add_space(6.);
                    for (a, b) in clashes {
                        ui.colored_label(
                            crate::widgets::RED,
                            crate::text::clash(
                                self.prefs.lang,
                                a.label(self.prefs.lang),
                                b.label(self.prefs.lang),
                            ),
                        );
                    }
                }
                ui.add_space(8.);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(crate::text::lang_switch(self.prefs.lang));
                    if ui.button(self.prefs.lang.label()).clicked() {
                        self.prefs.lang = self.prefs.lang.toggle();
                        self.prefs.save();
                        crate::text::set_current(self.prefs.lang);
                    }
                });
            });}
            if d == Dialog::Errors {
                if self.errors.is_empty(){ui.weak(tr("没有导入错误","No import errors"));}
                ScrollArea::vertical().max_height(240.).show(ui, |ui| {
                    for msg in &self.errors {
                        ui.separator();ui.add(Label::new(msg).wrap());
                    }
                });
            }
            if d == Dialog::Title {
                ui.add(
                    TextEdit::singleline(&mut self.title)
                        .hint_text(crate::text::dlg_title_hint(self.prefs.lang))
                        .char_limit(48)
                    .desired_width(ui.available_width()),
                );
            }
            ui.add_space(6.);ui.separator();
            ui.horizontal(|ui| {ui.spacing_mut().button_padding=vec2(16.,8.);
                if ui.button(if matches!(d,Dialog::Html(_)){crate::text::tr("仅静态预览","Static only")}else{crate::text::dlg_close(self.prefs.lang)}).clicked() {
                    if let Dialog::Html(id)=d{self.remember_html(id,None);}
                    self.dialog = Dialog::None;
                }
                if !matches!(d,Dialog::Help|Dialog::SlideHelp)
                && ui
                    .add(Button::new(if matches!(d,Dialog::Html(_)){crate::text::tr("信任并播放动画","Trust and play")}else if d == Dialog::Errors {
                            crate::text::dlg_clear_log(self.prefs.lang)
                        } else {
                    crate::text::dlg_confirm(self.prefs.lang)
                }).fill(if accent==RED{TALLY_PGM}else{ACCENT}))
                        .clicked()
                {
                    confirm = true;
                }
            });
        });
        if modal.should_close() {
            self.dialog = Dialog::None;
        }
        if confirm {
            self.dialog = Dialog::None;
            match d {
                Dialog::Exit => {
                    self.request_exit(ctx);
                }
                Dialog::New => {
                    if self.output
                        || self.jobs.busy != 0
                        || self.bus.locked()
                        || self.studio.session.is_some()
                    {
                        self.note = crate::text::dlg_need_idle(self.prefs.lang).into();
                    } else {
                        self.new_show(ctx);
                    }
                }
                Dialog::Open => self.jobs.open(ctx),
                Dialog::Title => {
                    if !self.title.trim().is_empty() {
                        let title = std::mem::take(&mut self.title);
                        self.add_title(title);
                    }
                }
                Dialog::Mute => self.bus.mute(),
                Dialog::Black => self.bus.black(),
                Dialog::Html(id) => self.start_html(id, ctx),
                Dialog::Office | Dialog::OfficeCapture => {
                    self.toggle_slides(d == Dialog::OfficeCapture)
                }
                Dialog::Restore => {
                    if self.slides.is_none() {
                        self.office_alarm = false;
                        self.bus.restore();
                    } else {
                        self.stop_office();
                    }
                }
                Dialog::Errors => self.errors.clear(),
                _ => {}
            }
        }
    }
}
