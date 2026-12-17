//! Output geometry and a single-level operator settings panel.
use crate::{Console, Dialog, Kind, Source, encoder::Session, widgets::*};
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
    pub fit: Fit,
    pub screens: Vec<Screen>,
    pub destination: Option<[i32; 4]>,
    pub stage: Vec2,
    pub stage_pixels: Vec2,
    pub repeated: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub session: Option<Session>,
    pub ratio: usize,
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
impl Console {
    pub fn settings(&mut self, ctx: &Context) {
        let modal = Modal::new(Id::new("studio"))
            .frame(Frame::window(&ctx.style()).fill(PANEL).inner_margin(14))
            .show(ctx, |ui| {
                let lang = crate::text::current();
                ui.set_width(662.);
                ui.spacing_mut().item_spacing = vec2(8., 7.);
                ui.horizontal(|ui| {
                    ui.heading(crate::text::dp_settings(lang));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(crate::text::dp_done(lang)).clicked() {
                            self.dialog = Dialog::None;
                        }
                    });
                });
                ui.add_space(10.);
                ui.separator();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(142.);
                        ui.set_min_height(246.);
                        for (i, t) in [
                            crate::text::dp_screens(lang),
                            crate::text::dp_camera(lang),
                            crate::text::dp_record(lang),
                            crate::text::dp_slides_keys(lang),
                        ]
                        .iter()
                        .enumerate()
                        {
                            let selected = self.studio.tab == i;
                            if ui
                                .add_sized(
                                    [136., 38.],
                                    Button::new(*t)
                                        .fill(if selected { SOFT } else { PANEL })
                                        .stroke(Stroke::NONE),
                                )
                                .clicked()
                            {
                                self.studio.tab = i;
                                self.studio.confirm = false;
                            }
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_width(491.);
                        ScrollArea::vertical()
                            .id_salt(("settings", self.studio.tab))
                            .max_height((ctx.screen_rect().height() - 128.).clamp(220., 460.))
                            .show(ui, |ui| {
                                ui.add_space(8.);
                                match self.studio.tab {
                                    0 => {
                                        ui.strong(crate::text::tr("视频解码", "Video decoding"));
                                        ui.horizontal(|ui| {
                                            use crate::{media::Policy, text::tr};
                                            ui.label(tr("新载入视频", "New videos"));
                                            for (policy, label) in [
                                                (Policy::Auto, tr("自动回退", "Auto retry")),
                                                (Policy::Hardware, tr("硬件优先", "Prefer GPU")),
                                                (Policy::Software, tr("软件", "CPU")),
                                            ] {
                                                if ui
                                                    .selectable_value(
                                                        &mut self.prefs.decode,
                                                        policy,
                                                        label,
                                                    )
                                                    .changed()
                                                {
                                                    policy.apply();
                                                    self.prefs.save();
                                                }
                                            }
                                        });
                                        ui.small(crate::hardware::summary());
                                        use crate::text::tr;
                                        let d = &self.decks[1];
                                        if d.decoded() > 0 {
                                            ui.small(format!(
                                                "{}   {} {}   {} {}   {} {}   {} ms",
                                                tr("节目", "PGM"),
                                                tr("解码", "Read"),
                                                d.decoded(),
                                                tr("提交", "Submitted"),
                                                d.submitted,
                                                tr("跳帧", "Skipped"),
                                                d.dropped,
                                                d.first_ms.unwrap_or_default()
                                            ));
                                        }
                                        ui.separator();
                                        ui.horizontal(|ui| {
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
                                        ui.horizontal(|ui| {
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
                                                if ui
                                                    .selectable_label(self.studio.ratio == i, *t)
                                                    .clicked()
                                                {
                                                    self.studio.ratio = i;
                                                }
                                            }
                                        });
                                        ui.small(crate::text::dp_ratio_note(lang));
                                        ui.add_space(14.);
                                        ui.separator();
                                        ui.add_space(10.);
                                        ui.strong(crate::text::dp_fit(lang));
                                        ui.add_space(6.);
                                        for (i, title) in [
                                            crate::text::dp_fit_preview(lang),
                                            crate::text::dp_fit_program(lang),
                                            crate::text::dp_fit_default(lang),
                                        ]
                                        .iter()
                                        .enumerate()
                                        {
                                            ui.horizontal(|ui| {
                                                ui.add_sized([96., 28.], Label::new(*title));
                                                let mode = if i == 2 {
                                                    &mut self.studio.fit
                                                } else {
                                                    &mut self.decks[i].fit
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
                                    1 => {
                                        ui.strong(crate::text::dp_devices(lang));
                                        if ui.button(crate::text::dp_refresh(lang)).clicked() {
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
                                                        crate::text::dp_no_ffmpeg(
                                                            crate::text::current(),
                                                        )
                                                        .into(),
                                                    ));
                                                };
                                                let names: Vec<String> =
                                                    String::from_utf8_lossy(&output.stderr)
                                                        .lines()
                                                        .filter(|l| l.contains("(video)"))
                                                        .filter_map(|l| {
                                                            l.split('"').nth(1).map(str::to_string)
                                                        })
                                                        .collect();
                                                Some(if names.is_empty() {
                                                    crate::project::Event::Note(
                                                        crate::text::dp_no_device(
                                                            crate::text::current(),
                                                        )
                                                        .into(),
                                                    )
                                                } else {
                                                    crate::project::Event::Devices(names)
                                                })
                                            });
                                        }
                                        ui.small(crate::text::dp_device_note(lang));
                                        if self.studio.cameras.is_empty() {
                                            ui.label(crate::text::dp_device_empty(lang));
                                        }
                                        ScrollArea::vertical().max_height(177.).show(ui, |ui| {
                                            for name in self.studio.cameras.clone() {
                                                if ui.button(&name).clicked() {
                                                    let id = self.next;
                                                    self.next += 1;
                                                    self.sources.push(Source {
                                                        id,
                                                        name,
                                                        camera: true,
                                                        pages: None,
                                                        size: [1280, 720],
                                                        path: None,
                                                        kind: Kind::Still,
                                                        poster: None,
                                                        length: 0.,
                                                        audio: false,
                                                        caption: String::new(),
                                                    });
                                                    self.order.push(id);
                                                    self.cue(id);
                                                    self.dialog = Dialog::None;
                                                }
                                            }
                                        });
                                    }
                                    2 => self.broadcast_controls(ui),
                                    _ => {
                                        ui.strong(crate::text::dp_slides(lang));
                                        ui.label(crate::text::dp_slides_note(lang));
                                        ui.small(crate::text::dp_slides_limits(lang));
                                        ui.add_space(12.);
                                        use crate::keys::Action;
                                        let bindings = [Action::Take, Action::Cut, Action::Fade]
                                            .map(|a| self.keys.hint(a))
                                            .join(" / ");
                                        for (a, b) in [
                                            ("Page Up / Down", crate::text::dp_pgm_page(lang)),
                                            (
                                                "Shift + Page Up / Down",
                                                crate::text::dp_pvw_page(lang),
                                            ),
                                            (
                                                bindings.as_str(),
                                                crate::text::tr(
                                                    "执行 / 切换 / 淡化",
                                                    "GO / Cut / Fade",
                                                ),
                                            ),
                                            ("F12", crate::text::ka_emergency(lang)),
                                        ] {
                                            ui.horizontal(|ui| {
                                                ui.add_sized([192., 27.], Label::new(a));
                                                ui.label(b);
                                            });
                                        }
                                    }
                                }
                            });
                    });
                });
            });
        if modal.should_close() {
            self.dialog = Dialog::None;
        }
    }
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

/// Enumerate displays through WinForms in a short-lived helper process.
///
/// WinForms is used instead of a Win32 call because the crate forbids unsafe.
/// Bounds are physical pixels and may be negative for a display placed left of
/// or above the primary one.
/// One display as Windows reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Screen {
    /// Physical pixel rectangle; may be negative for a display left of or
    /// above the primary one.
    pub bounds: [i32; 4],
    pub primary: bool,
}

impl Screen {
    pub fn width(&self) -> i32 {
        self.bounds[2]
    }
    pub fn height(&self) -> i32 {
        self.bounds[3]
    }
}

/// Enumerate displays through WinForms in a short-lived helper process.
///
/// WinForms is used instead of a Win32 call because the crate forbids unsafe.
pub fn scan_screens() -> Vec<Screen> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("powershell.exe")
        .creation_flags(0x08000000)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.Screen]::AllScreens | ForEach-Object { $_.Bounds.X,$_.Bounds.Y,$_.Bounds.Width,$_.Bounds.Height,[int]$_.Primary -join ',' }"#,
        ])
        .output()
        .ok();
    out.map(|o| {
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter_map(|s| {
                let v: Vec<i32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                (v.len() == 5).then(|| Screen {
                    bounds: [v[0], v[1], v[2], v[3]],
                    primary: v[4] != 0,
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The display an output should go to when the operator does not pick one:
/// the first non-primary screen, else the primary one.
pub fn preferred_screen(screens: &[Screen]) -> Option<Screen> {
    screens
        .iter()
        .find(|s| !s.primary)
        .or_else(|| screens.first())
        .copied()
}
