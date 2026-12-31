//! Output geometry and a single-level operator settings panel.
use crate::{Console, Dialog, Kind, Source, encoder::Session, media::Fps, widgets::*};
use eframe::egui::*;
#[derive(Clone, Copy, Default, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Fit {
    Fill,
    #[default]
    Contain,
    Stretch,
    Tile,
    Center,
}
/// Scaling choices with their labels, resolved per language.
///
/// A function rather than a `const` array: the labels depend on the interface
/// language, which is only known at run time.
pub fn fits(lang: crate::text::Lang) -> [(Fit, &'static str, &'static str); 5] {
    use crate::text::Lang;
    match lang {
        Lang::Zh => [
            (Fit::Fill, "填充", "等比铺满，多余部分裁切"),
            (Fit::Contain, "适应", "完整显示，空白处留黑"),
            (Fit::Stretch, "拉伸", "铺满屏幕，画面可能变形"),
            (Fit::Tile, "平铺", "从左上角重复画面"),
            (Fit::Center, "居中", "保持原始尺寸，超出部分裁切"),
        ],
        Lang::En => [
            (Fit::Fill, "Fill", "Scale to fill, crop the rest"),
            (Fit::Contain, "Fit", "Show all, letterbox the rest"),
            (Fit::Stretch, "Stretch", "Fill the screen, may distort"),
            (Fit::Tile, "Tile", "Repeat from the top left"),
            (
                Fit::Center,
                "Centre",
                "Keep the original size, crop overflow",
            ),
        ],
    }
}
impl Fit {
    fn dimensions(self, output: Vec2, native: Vec2) -> Vec2 {
        let scale = output / native;
        match self {
            Self::Fill => native * scale.max_elem(),
            Self::Contain => native * scale.min_elem(),
            Self::Stretch => output,
            _ => native,
        }
    }
    pub fn paint(
        self,
        p: &Painter,
        r: Rect,
        tex: &TextureHandle,
        text: &str,
        alpha: f32,
        native: Vec2,
    ) {
        if alpha <= 0. {
            return;
        }
        let p = p.with_clip_rect(r.intersect(p.clip_rect()));
        let native = native * r.height();
        let dim = self.dimensions(r.size(), native);
        p.rect_filled(r, 0, Color32::from_black_alpha((255. * alpha) as u8));
        if self == Self::Tile {
            let step = dim.max(r.size() / 64.);
            for j in 0..(r.height() / step.y).ceil() as usize {
                for i in 0..(r.width() / step.x).ceil() as usize {
                    layer(
                        &p,
                        Rect::from_min_size(
                            r.min + vec2(i as f32 * step.x, j as f32 * step.y),
                            step,
                        ),
                        tex,
                        text,
                        alpha,
                    );
                }
            }
        } else {
            layer(
                &p,
                Rect::from_center_size(r.center(), dim),
                tex,
                text,
                alpha,
            );
        }
    }
}
#[derive(Default)]
pub struct Studio {
    pub render: crate::desktop::RenderStats,
    pub find_setting: String,
    pub fit: Fit,
    pub screens: Vec<Screen>,
    pub bench_report: Option<crate::benchmark::BenchmarkReport>,
    pub bench_running: bool,
    pub stage: Vec2,
    pub stage_pixels: Vec2,
    pub repeated: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub session: Option<Session>,
    pub(crate) last_delivery: Option<crate::encoder::Delivery>,
    pub ratio: usize,
    /// None = follow the current program source; otherwise an explicit output rate.
    pub fps: Option<Fps>,
    /// 0 = output window size, else 720/1080/1440/2160 lines.
    pub out_height: u16,
    pub tab: usize,
    pub cameras: Vec<String>,
    pub url: String,
    pub confirm: bool,
    pub result: String,
}
impl Studio {
    // Express source pixels as fractions of the physical program canvas height.
    pub fn relative(&self, size: [usize; 2]) -> Vec2 {
        let h = if self.stage_pixels.y > 0. {
            self.canvas(Rect::from_min_size(Pos2::ZERO, self.stage_pixels))
                .height()
        } else {
            720.
        };
        vec2(size[0].max(1) as f32, size[1].max(1) as f32) / h.max(1.)
    }
    pub fn canvas(&self, r: Rect) -> Rect {
        let ratio = match self.ratio {
            0 if self.stage.y > 0. => self.stage.x / self.stage.y,
            2 => 4. / 3.,
            3 => 1.6,
            4 => 21. / 9.,
            5 => 9. / 16.,
            _ => 16. / 9.,
        };
        let w = r.width().min(r.height() * ratio);
        Rect::from_center_size(r.center(), vec2(w, w / ratio))
    }
}

pub fn output_rate_choices() -> [Option<Fps>; 9] {
    [
        None,
        Some(Fps::new(24000, 1001)),
        Some(Fps::new(24, 1)),
        Some(Fps::new(25, 1)),
        Some(Fps::new(30000, 1001)),
        Some(Fps::new(30, 1)),
        Some(Fps::new(50, 1)),
        Some(Fps::new(60000, 1001)),
        Some(Fps::new(60, 1)),
    ]
}

pub fn nearest_output_fps(fps: Fps) -> Fps {
    let target = fps.as_f64();
    output_rate_choices()
        .into_iter()
        .flatten()
        .min_by(|a, b| {
            (a.as_f64() - target)
                .abs()
                .partial_cmp(&(b.as_f64() - target).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or_default()
}

impl Console {
    /// Program/output frame rate: explicit project preference, or nearest
    /// supported rate to the current program clip's native rate.
    pub fn output_fps(&self) -> Fps {
        if let Some(fps) = self.studio.fps {
            return fps;
        }
        let id = self.playout.bus.program;
        let fps = self.catalog.active(id).map(|s| s.fps).unwrap_or_default();
        nearest_output_fps(fps)
    }

    fn performance_panel(&mut self, ui: &mut Ui) {
        use crate::text::tr;
        panel_title(
            ui,
            crate::glyph::Icon::Clock,
            tr("性能与诊断", "Performance & diagnostics"),
            BLUE,
        );
        ui.small(crate::hardware::summary());
        let stats = &self.studio.render;
        if stats.adapter.is_empty() {
            ui.small(tr("兼容渲染 · OpenGL", "Compatibility · OpenGL"));
        } else {
            ui.small(format!("D3D11 · {}", stats.adapter));
            ui.small(format!(
                "{} {} · {} {} · {} {}",
                tr("画布绘制", "Stage draws"),
                stats.stage_draws,
                tr("复用", "Reused"),
                stats.reused,
                tr("录制回读", "Readbacks"),
                stats.readbacks
            ));
            ui.small(format!(
                "{} {:.1} ms · {} {:.1} ms · {} {:.1} ms · {} {:.1}/s",
                tr("提交", "Submit"),
                stats.draw_ms,
                tr("回读提交", "Readback submit"),
                stats.readback_ms,
                tr("控制台", "Console"),
                stats.console_ms,
                tr("画布刷新", "Canvas updates"),
                stats.fps
            ));
        }

        ui.small(format!(
            "{} {} · {} {} · {} {}",
            tr("解码线程/路", "Decoder threads/input"),
            crate::hardware::decoder_threads(),
            tr("编码线程", "Encoder threads"),
            crate::hardware::encoder_threads(),
            tr("导入并发", "Import workers"),
            crate::hardware::import_workers()
        ));
        ui.add_space(8.);
        ui.separator();
        section(ui, tr("当前节目", "Current program"));
        let d = &self.playout.decks[1];
        ui.label(format!(
            "{}: {} fps  →  {}: {} fps",
            tr("源帧率", "Source FPS"),
            d.fps.label(),
            tr("输出 / 录制", "Output / recording"),
            self.output_fps().label()
        ));
        ui.label(format!(
            "{} {}   {} {}   {} {}   {} {} ms",
            tr("解码", "Read"),
            d.decoded(),
            tr("提交", "Submitted"),
            d.submitted,
            tr("跳帧", "Skipped"),
            d.dropped,
            tr("首帧", "First frame"),
            d.first_ms.unwrap_or_default()
        ));
        ui.label(format!(
            "{}: {}",
            tr("解码状态", "Decode status"),
            if d.fallback {
                tr(
                    "软件回退（硬件首帧失败）",
                    "Software fallback (hardware first frame failed)",
                )
            } else if d.error {
                tr("解码中断", "Decode failed")
            } else {
                tr(
                    "正常（按上方解码设置）",
                    "OK (follows decode setting above)",
                )
            }
        ));
        if d.dropped > 0 {
            ui.colored_label(
                WARN,
                tr(
                    "检测到跳帧：可切换解码方式、降低录制高度或关闭其他视频源。",
                    "Frames skipped: try another decoder, lower recording height or close other video inputs.",
                ),
            );
        }
        if ui.button(tr("清零统计", "Reset stats")).clicked() {
            let d = &mut self.playout.decks[1];
            d.dropped = 0;
            d.submitted = 0;
            d.first_ms = None;
            self.studio.render.reset();
        }
        ui.add_space(8.);
        ui.separator();
        section(ui, tr("低配性能模式", "Low-end performance"));
        let changed = ui
            .checkbox(
                &mut self.prefs.low_end,
                tr(
                    "视频解码 960×540，动态 HTML 预监 15 fps",
                    "Video 960×540, live HTML preview 15 fps",
                ),
            )
            .changed();
        if changed {
            crate::media::set_low_end(self.prefs.low_end);
            self.prefs.save();
        }
        ui.small(tr(
            "视频重新加载或定位后生效。动态 HTML 保持 1080p，节目目标 30 fps。",
            "Reload or seek video to apply. Live HTML stays at 1080p with a 30 fps program target.",
        ));
        if self.playout.decks[1].streaming() {
            let d = &self.playout.decks[1];
            let mode = if d.gpu_video {
                "D3D11 · NV12"
            } else if d.nv12_upload {
                "FFmpeg CPU · NV12"
            } else {
                "FFmpeg · RGB"
            };
            ui.small(format!(
                "{} · {}×{} · {}",
                tr("当前视频", "Current video"),
                d.frame_size[0],
                d.frame_size[1],
                mode
            ));
        }
        ui.add_space(8.);
        ui.separator();
        section(ui, tr("性能测试", "Benchmark"));
        ui.small(tr(
            "以当前解码策略、低配模式、输出帧率与录制高度，运行 10 秒 1080p 测试场景（含本地录制编码）。运行时使用测试窗口与隐藏画布；请先停止当前输出/录制。",
            "Runs a 10 s 1080p scene with the current decode policy, low-end mode, output FPS and recording height, including local recording. Uses a test window and hidden canvas; stop current output/recording first.",
        ));
        let can_run = !self.studio.bench_running
            && self.jobs.busy == 0
            && !self.audience.active()
            && self.studio.session.is_none()
            && !self.playout.bus.locked();
        if ui
            .add_enabled(
                can_run,
                Button::new(if self.studio.bench_running {
                    tr("性能测试运行中…", "Benchmark running…")
                } else {
                    tr("开始性能测试（10 秒）", "Run benchmark (10 s)")
                }),
            )
            .clicked()
        {
            self.start_benchmark(ui.ctx());
        }
        if let Some(r) = &self.studio.bench_report {
            let color = if r.grade.starts_with('A') {
                GREEN
            } else if r.grade.starts_with('B') {
                BLUE
            } else if r.grade.starts_with('C') {
                WARN
            } else {
                RED
            };
            ui.add_space(4.);
            ui.colored_label(color, format!("{} · {}", tr("结论", "Result"), r.grade));
            if !r.playback_grade.is_empty() {
                ui.small(format!(
                    "{} · {}",
                    tr("播放流畅度", "Playback"),
                    r.playback_grade
                ));
            }
            if let Some(delivery) = &r.recording {
                ui.small(delivery.summary(self.prefs.lang));
            }
            if r.render.local_budget_bytes > 0 {
                let mib = |n: u64| n as f64 / 1_048_576.;
                ui.small(format!(
                    "{} {:.1} MiB   {} {:.1} MiB   {} {:.0} MiB",
                    tr("本地显存峰值", "Peak local GPU memory"),
                    mib(r.render.local_peak_bytes),
                    tr("非本地峰值", "Peak non-local"),
                    mib(r.render.nonlocal_peak_bytes),
                    tr("本地预算", "Local budget"),
                    mib(r.render.local_budget_bytes),
                ));
            }
            ui.label(format!(
                "{}: {} fps → {} fps · {}: {}p · {}: {}",
                tr("帧率", "FPS"),
                r.source_fps,
                r.output_fps,
                tr("录制高度", "Height"),
                r.output_height,
                tr("低配模式", "Low-end"),
                if r.low_end {
                    tr("开", "on")
                } else {
                    tr("关", "off")
                }
            ));
            ui.label(format!(
                "{} {}   {} {}   {} {} ({:.2}%)   {} {} ms",
                tr("读取", "Read"),
                r.frames_read,
                tr("提交", "Submitted"),
                r.submitted,
                tr("跳帧", "Skipped"),
                r.dropped,
                r.drop_percent,
                tr("首帧", "First frame"),
                r.first_ms.unwrap_or_default()
            ));
            if r.unconsumed_frames > 0 {
                ui.colored_label(
                    WARN,
                    format!(
                        "{} {}",
                        tr("估算未读取帧数", "Estimated unread frames"),
                        r.unconsumed_frames
                    ),
                );
            }
            ui.label(format!(
                "{} {}   {}: {} ({:.1} MB)",
                tr("编码复用帧", "Encoder repeats"),
                r.encoder_repeats,
                tr("录制输出", "Recording"),
                if r.encoder_ok {
                    tr("成功", "OK")
                } else {
                    tr("失败", "Failed")
                },
                r.recorded_bytes as f64 / 1_048_576.0
            ));
            if r.software_fallback {
                ui.colored_label(
                    WARN,
                    tr(
                        "本次使用软件回退（硬件首帧失败）。",
                        "Software fallback was used (hardware first frame failed).",
                    ),
                );
            }
            ui.small(format!(
                "{}: {} · {}: {}",
                tr("解码策略", "Decode policy"),
                r.decode_policy,
                tr("硬件", "Hardware"),
                r.hardware
            ));
            ui.small(&r.encoder_result);
            ui.small(tr(
                "临时测试文件已清理；结果同时保存为 benchmark.json。",
                "Temporary test files were cleaned; the result is also saved as benchmark.json.",
            ));
        }
    }

    pub fn settings(&mut self, ctx: &Context) {
        use crate::text::{self, tr};
        let lang = text::current();
        let bounds = ctx.screen_rect().size();
        let width = (bounds.x - 56.).clamp(548., 730.);
        let height = (bounds.y - 132.).clamp(170., 494.);
        let compact = width < 684. || height < 306.;
        let tabs = settings_tabs(lang);
        let modal = Modal::new(Id::new("studio"))
            .frame(Frame::window(&ctx.style()).fill(PANEL).inner_margin(14))
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(10., 7.);
                ui.horizontal(|ui| {
                    if compact {
                        ComboBox::from_id_salt("setting_sections")
                            .width(157.)
                            .selected_text(tabs[self.studio.tab].1)
                            .show_ui(ui, |ui| {
                                for (i, &(_, title)) in tabs.iter().enumerate() {
                                    if ui.selectable_label(i == self.studio.tab, title).clicked() {
                                        self.switch_settings(i);
                                    }
                                }
                            });
                    } else {
                        panel_title(
                            ui,
                            crate::glyph::Icon::Sliders,
                            text::dp_settings(lang),
                            BLUE,
                        );
                    }
                    let search = ui.add(
                        TextEdit::singleline(&mut self.studio.find_setting)
                            .desired_width((width - 348.).clamp(155., 296.))
                            .hint_text(tr(
                                "搜索设置 · HDMI / 卡顿 / 耳屏",
                                "Find · HDMI / lag / posters",
                            )),
                    );
                    if !self.studio.find_setting.is_empty() {
                        if let Some(tab) = setting_for(&self.studio.find_setting) {
                            if search.changed() {
                                self.studio.tab = tab;
                                self.studio.confirm = false;
                            }
                        } else {
                            ui.colored_label(WARN, tr("未找到", "No match"));
                        }
                        if ui
                            .small_button("×")
                            .on_hover_text(tr("清空搜索", "Clear search"))
                            .clicked()
                        {
                            self.studio.find_setting.clear();
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_sized([74., 30.], Button::new(text::dp_done(lang)).fill(ACCENT))
                            .clicked()
                        {
                            self.dialog = Dialog::None;
                        }
                    });
                });
                ui.separator();

                // Horizontal frames inherit their parent's layout. Keep the two columns
                // independent, with the navigation and the close action outside scrolling.
                ui.horizontal_top(|ui| {
                    if !compact {
                        Frame::new()
                            .fill(BG)
                            .corner_radius(7)
                            .inner_margin(6)
                            .show(ui, |ui| {
                                ui.set_width(158.);
                                ui.vertical(|ui| {
                                    ui.set_min_height(height + 14.);
                                    ui.spacing_mut().item_spacing.y = 3.;
                                    ui.spacing_mut().button_padding.x = 29.;
                                    ui.visuals_mut().widgets.inactive.weak_bg_fill =
                                        Color32::TRANSPARENT;
                                    for (i, &(icon, title)) in tabs.iter().enumerate() {
                                        if i == 3 || i == 5 {
                                            ui.separator();
                                        }
                                        let selected = self.studio.tab == i;
                                        let mut button = Button::new(title)
                                            .min_size(vec2(158., 34.))
                                            .stroke(Stroke::NONE);
                                        if selected {
                                            button = button.fill(ACCENT);
                                        }
                                        let r = ui.add(button);
                                        let c = if selected {
                                            WHITE
                                        } else if r.hovered() {
                                            BLUE
                                        } else {
                                            DIM
                                        };
                                        crate::glyph::draw(
                                            ui,
                                            icon,
                                            r.rect.left_center() + vec2(15., 0.),
                                            16.,
                                            c,
                                        );
                                        if r.clicked() {
                                            self.switch_settings(i);
                                        }
                                    }
                                });
                            });
                    }
                    surface().show(ui, |ui| {
                        ui.set_width(width - if compact { 26. } else { 206. });
                        ui.vertical(|ui| {
                            ui.set_height(height);
                            ui.spacing_mut().item_spacing.y = 7.;
                            ScrollArea::vertical()
                                .id_salt(("settings", self.studio.tab))
                                .auto_shrink([false, false])
                                .max_height(height)
                                .show(ui, |ui| {
                                    ui.add_space(2.);
                                    let tab = self.studio.tab;
                                    match tab {
                                        0 => self.picture_settings(ui),
                                        1 => self.camera_settings(ui, ctx),
                                        2 => self.broadcast_controls(ui),
                                        3 => self.slide_settings(ui),
                                        4 => self.performance_panel(ui),
                                        5 => self.audio_settings(ui),
                                        6 => self.stage_settings(ui),
                                        7 if self.resume_settings(ui) => self.prefs.save(),
                                        _ => {}
                                    }
                                    ui.add_space(6.);
                                });
                        });
                    });
                });
            });
        if modal.should_close() {
            self.dialog = Dialog::None;
        }
        if self.dialog != Dialog::Settings {
            self.studio.confirm = false;
            self.studio.find_setting.clear();
        }
    }

    fn switch_settings(&mut self, tab: usize) {
        self.studio.tab = tab;
        self.studio.confirm = false;
        self.studio.find_setting.clear();
    }

    fn picture_settings(&mut self, ui: &mut Ui) {
        use crate::{media::Policy, text::tr};
        let lang = crate::text::current();
        panel_title(
            ui,
            crate::glyph::Icon::Screen,
            crate::text::dp_screens(lang),
            BLUE,
        );
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("视频解码", "Video decoding"));
            for (policy, label) in [
                (Policy::Auto, tr("自动回退", "Auto retry")),
                (Policy::Hardware, tr("硬件优先", "Prefer GPU")),
                (Policy::Software, tr("软件", "CPU")),
            ] {
                if ui
                    .selectable_value(&mut self.prefs.decode, policy, label)
                    .changed()
                {
                    policy.apply();
                    self.prefs.save();
                }
            }
        });
        ui.small(crate::hardware::summary());
        section(ui, tr("输出与录制", "Output and recording"));
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("输出 / 录制帧率", "Output / recording FPS"));
            let selected = self
                .studio
                .fps
                .map(|f| f.label())
                .unwrap_or_else(|| tr("自动", "Auto").to_owned());
            ComboBox::from_id_salt("output_fps")
                .width(96.)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for choice in output_rate_choices() {
                        let label = match choice {
                            Some(f) => f.label(),
                            None => tr("自动（跟随节目源）", "Auto (follow program)").to_owned(),
                        };
                        ui.selectable_value(&mut self.studio.fps, choice, label);
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("录制 / 推流高度", "Recording / streaming height"));
            for (value, label) in [
                (0u16, tr("自动", "Auto")),
                (720, "720p"),
                (1080, "1080p"),
                (1440, "1440p"),
                (2160, "2160p"),
            ] {
                ui.selectable_value(&mut self.studio.out_height, value, label);
            }
        });
        ui.small(tr(
                                            "自动帧率跟随节目源，自动高度跟随输出窗口。指定高度后，宽度按画幅计算。录制过程中帧率与高度保持不变。",
                                            "Auto follows the program frame rate and output window height. Fixed heights preserve the aspect ratio. A recording keeps its starting rate and height.",
                                        ));
        ui.add_space(6.);
        let d = &self.playout.decks[1];
        if d.decoded() > 0 {
            ui.small(format!(
                "{}   {} {}   {} {}   {} {}   {} ms",
                tr("节目", "PGM"),
                tr("解码", "Read"),
                d.decoded(),
                tr("提交", "Submitted"),
                d.submitted,
                tr("漏帧", "Dropped"),
                d.dropped,
                d.first_ms.unwrap_or_default()
            ));
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(crate::text::dp_ratio(lang));
            if ui
                .button(crate::text::dp_reset(lang))
                .on_hover_text(crate::text::dp_reset_hint(lang))
                .clicked()
            {
                self.workspace = Default::default();
            }
        });
        ui.add_space(5.);
        ui.horizontal_wrapped(|ui| {
            for (i, t) in [
                crate::text::dp_follow_window(lang),
                "16:9",
                "4:3",
                "16:10",
                "21:9",
                "9:16",
            ]
            .iter()
            .enumerate()
            {
                if ui.selectable_label(self.studio.ratio == i, *t).clicked() {
                    self.studio.ratio = i;
                }
            }
        });
        ui.small(crate::text::dp_ratio_note(lang));
        ui.add_space(14.);
        ui.separator();
        ui.add_space(10.);
        section(ui, crate::text::dp_fit(lang));
        ui.add_space(6.);
        for (i, title) in [
            crate::text::dp_fit_preview(lang),
            crate::text::dp_fit_program(lang),
            crate::text::dp_fit_default(lang),
        ]
        .iter()
        .enumerate()
        {
            ui.horizontal_wrapped(|ui| {
                ui.add_sized([96., 28.], Label::new(*title));
                let mode = if i == 2 {
                    &mut self.studio.fit
                } else {
                    &mut self.playout.decks[i].fit
                };
                ComboBox::from_id_salt(i)
                    .width(87.)
                    .selected_text(fits(lang)[*mode as usize].1)
                    .show_ui(ui, |ui| {
                        for (value, label, _) in fits(lang) {
                            ui.selectable_value(mode, value, label);
                        }
                    });
                ui.small(fits(lang)[*mode as usize].2);
            });
        }
        ui.add_space(10.);
        ui.small(crate::text::dp_fit_note(lang));
    }

    fn camera_settings(&mut self, ui: &mut Ui, ctx: &Context) {
        let lang = crate::text::current();
        let refresh = ui
            .horizontal(|ui| {
                panel_title(
                    ui,
                    crate::glyph::Icon::Video,
                    crate::text::dp_devices(lang),
                    BLUE,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.button(crate::text::dp_refresh(lang)).clicked()
                })
                .inner
            })
            .inner;
        if refresh {
            self.jobs.run(ctx, || {
                let mut cmd = crate::media::command("ffmpeg");
                let Ok(output) = cmd
                    .args([
                        "-v",
                        "info",
                        "-list_devices",
                        "true",
                        "-f",
                        "dshow",
                        "-i",
                        "dummy",
                    ])
                    .stderr(std::process::Stdio::piped())
                    .output()
                else {
                    return Some(crate::project::Event::Note(
                        crate::text::dp_no_ffmpeg(crate::text::current()).into(),
                    ));
                };
                let names: Vec<String> = String::from_utf8_lossy(&output.stderr)
                    .lines()
                    .filter(|l| l.contains("(video)"))
                    .filter_map(|l| l.split('"').nth(1).map(str::to_string))
                    .collect();
                Some(if names.is_empty() {
                    crate::project::Event::Note(
                        crate::text::dp_no_device(crate::text::current()).into(),
                    )
                } else {
                    crate::project::Event::Devices(names)
                })
            });
        }
        ui.small(crate::text::dp_device_note(lang));
        if self.studio.cameras.is_empty() {
            ui.add_space(24.);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(40., 38.), Sense::hover());
                crate::glyph::draw(ui, crate::glyph::Icon::Video, r.center(), 30., DIM);
                ui.label(crate::text::dp_device_empty(lang));
            });
        }
        for name in self.studio.cameras.clone() {
            if menu_row(ui, crate::glyph::Icon::Video, &name, WHITE).clicked() {
                if !self.catalog.available() {
                    self.note = crate::text::pj_too_many(lang).into();
                    return;
                }
                let id = self.catalog.issue();
                self.catalog.append(Source {
                    offline: false,
                    matrix: None,
                    id,
                    name,
                    camera: true,
                    pages: None,
                    size: [1280, 720],
                    path: None,
                    kind: Kind::Still,
                    fps: Fps::default(),
                    poster: None,
                    length: 0.,
                    audio: false,
                    caption: String::new(),
                });
                self.cue(id);
                self.dialog = Dialog::None;
            }
        }
    }

    fn slide_settings(&mut self, ui: &mut Ui) {
        let lang = crate::text::current();
        panel_title(
            ui,
            crate::glyph::Icon::Pool,
            crate::text::dp_slides(lang),
            BLUE,
        );
        ui.label(crate::text::dp_slides_note(lang));
        ui.small(crate::text::dp_slides_limits(lang));
        ui.checkbox(
            &mut self.jobs.legacy_office,
            crate::text::tr(
                "本次允许 Office / WPS 导入旧 PPT、PPS、DPS、DPT 和 ODP",
                "Allow Office / WPS for legacy PPT, PPS, DPS, DPT and ODP this session",
            ),
        );
        ui.separator();
        section(
            ui,
            crate::text::tr("翻页与切换", "Navigation and switching"),
        );
        use crate::keys::Action;
        let bindings = [Action::Take, Action::Cut, Action::Fade]
            .map(|a| self.keys.hint(a))
            .join(" / ");
        for (a, b) in [
            ("Page Up / Down", crate::text::dp_pgm_page(lang)),
            ("Shift + Page Up / Down", crate::text::dp_pvw_page(lang)),
            (
                bindings.as_str(),
                crate::text::tr("执行 / 切换 / 淡化", "GO / Cut / Fade"),
            ),
            ("F12", crate::text::ka_emergency(lang)),
        ] {
            ui.horizontal_wrapped(|ui| {
                ui.add_sized(
                    [192., 27.],
                    Label::new(RichText::new(a).monospace().color(BLUE)),
                );
                ui.label(b);
            });
        }
    }
}

pub(crate) fn settings_tabs(lang: crate::text::Lang) -> [(crate::glyph::Icon, &'static str); 8] {
    use crate::{
        glyph::Icon,
        text::{self, tr},
    };
    [
        (Icon::Screen, text::dp_screens(lang)),
        (Icon::Video, text::dp_camera(lang)),
        (Icon::Record, text::dp_record(lang)),
        (Icon::Pool, text::dp_slides_keys(lang)),
        (Icon::Clock, tr("性能", "Performance")),
        (Icon::Speaker, tr("音频输出", "Audio output")),
        (Icon::Grid, tr("舞台分区", "Stage layout")),
        (Icon::Play, tr("素材播放", "Input playback")),
    ]
}
#[test]
fn physical_canvas() {
    let stage = vec2(2560., 1440.);
    let mut studio = Studio {
        stage,
        stage_pixels: stage,
        ..Default::default()
    };
    for (i, aspect) in [16. / 9., 16. / 9., 4. / 3., 1.6, 21. / 9., 9. / 16.]
        .into_iter()
        .enumerate()
    {
        studio.ratio = i;
        let canvas = studio.canvas(Rect::from_min_size(Pos2::ZERO, stage));
        assert!((canvas.aspect_ratio() - aspect).abs() < 0.0001);
        let actual = studio.relative([853, 480]) * canvas.height();
        assert!((actual - vec2(853., 480.)).length() < 0.001);
    }
}
#[test]
fn aspect_modes() {
    let native = vec2(400., 300.);
    let out = vec2(1600., 900.);
    assert_eq!(Fit::Fill.dimensions(out, native), vec2(1600., 1200.));
    assert_eq!(Fit::Contain.dimensions(out, native), vec2(1200., 900.));
    assert_eq!(Fit::Stretch.dimensions(out, native), out);
    for mode in [Fit::Center, Fit::Tile] {
        assert_eq!(mode.dimensions(out, native), native);
    }
}

#[test]
fn output_rate_choices_cover_pal_and_ntsc() {
    assert_eq!(nearest_output_fps(Fps::new(25, 1)), Fps::new(25, 1));
    assert_eq!(
        nearest_output_fps(Fps::new(30000, 1001)),
        Fps::new(30000, 1001)
    );
    assert_eq!(nearest_output_fps(Fps::new(50, 1)), Fps::new(50, 1));
    assert_eq!(
        nearest_output_fps(Fps::new(60000, 1001)),
        Fps::new(60000, 1001)
    );
    assert_eq!(nearest_output_fps(Fps::new(24, 1)), Fps::new(24, 1));
}

/// Enumerate displays through WinForms in a short-lived helper process.
///
/// WinForms is used instead of a Win32 call because the crate forbids unsafe.
pub use stage_window::{Screen, screens as scan_screens};

pub fn preferred_screen(screens: &[Screen], control: Option<Screen>) -> Option<Screen> {
    screens.iter().copied().find(|s| s.external(control))
}

fn setting_for(query: &str) -> Option<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    [
        "屏幕 显示器 分辨率 比例 解码 画面与投屏 帧率 画幅 硬件 缩放 screen display picture resolution decode decoding aspect ratio gpu",
        "相机 摄像机 camera",
        "推流 录制 直播 recording stream live rtmp",
        "动画 翻页 放映操作 幻灯片 快捷键 ppt office wps html keys slides controls",
        "性能 卡顿 低配 卡 慢 lag performance fps",
        "音频输出 声音 没声音 无声 音响 声卡 输出设备 hdmi wasapi audio output speaker usb sound",
        "舞台 大屏 主屏 耳屏 分区 海报 三屏 led stage poster layout",
        "素材播放 记住位置 继续播放 从头开始 页码 进度 playback resume restart",
    ]
    .iter()
    .position(|keys| q.split_whitespace().all(|word| keys.contains(word)))
}
#[test]
fn hall_settings_search() {
    for (keyword, index) in [
        (" HDMI ", 5),
        ("耳屏", 6),
        ("卡顿", 4),
        ("没声音", 5),
        ("PPT", 3),
        ("从头开始", 7),
        ("解码 硬件", 0),
        ("audio HDMI", 5),
        ("wps slides", 3),
    ] {
        assert_eq!(setting_for(keyword), Some(index));
    }
    assert_eq!(setting_for("   "), None);
    assert_eq!(setting_for("hdmi slides"), None);
}
