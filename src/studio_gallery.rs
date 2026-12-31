//! Reproducible, offline visual review. Only synthetic titles and built-in plates.
//! No audience viewport, Office host, streaming or recording is created.
use super::*;
use crate::text::{self, Lang, tr};
use std::path::Path;

struct Desk {
    ctx: Context,
    app: Console,
    renderer: stage_gpu::Renderer,
    surface: stage_gpu::Surface,
    size: Vec2,
    clock: f64,
    simulate_route: bool,
}

impl Desk {
    fn new(lang: Lang, size: [u32; 2], ppp: f32) -> Self {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.set_language(lang);
        app.project.name = tr("校园艺术节 · 彩排", "Arts festival · Rehearsal").to_owned();
        app.note = text::status_ready(lang).to_owned();
        app.toggle_plates();
        app.cue(4);
        app.take(Fx::Cut);
        app.cue(1);
        for title in [
            tr("开场倒计时", "Countdown"),
            tr("欢迎来到校园艺术节", "Welcome to the festival"),
        ] {
            app.add_title(title.to_owned());
        }
        let title = app.catalog.source(5).name.clone();
        for option in [Lang::En, Lang::Zh, lang] {
            app.set_language(option);
            assert_eq!(app.catalog.source(1).name, text::plate_name(option, 1));
            assert_eq!(app.catalog.source(5).name, title);
        }
        app.cue(1);
        for source in [1, 5, 4, 6, 2] {
            app.sheet.push(crate::cue::Cue {
                source: Some(source),
                ..Default::default()
            });
        }
        // Show a settled operator console regardless of GPU or test speed.
        app.playout.last_take = None;
        app.library.sheet_view = false;
        app.dialog = Dialog::None;
        ctx.set_pixels_per_point(ppp);
        let renderer = stage_gpu::Renderer::new().unwrap();
        let surface = stage_gpu::Surface::offscreen(&renderer.device(), size).unwrap();
        Self {
            app,
            ctx,
            renderer,
            surface,
            size: vec2(size[0] as f32, size[1] as f32) / ppp,
            clock: 0.,
            simulate_route: false,
        }
    }
    fn frame(&mut self, events: Vec<Event>) -> Vec<epaint::ClippedShape> {
        self.clock += 0.12;
        let output = self.ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.clock),
                events,
                ..Default::default()
            },
            |ctx| {
                // Render just the console's route indicators. Never invoke
                // open_display, update_console or stage in this fixture.
                if self.simulate_route {
                    assert!(!self.app.audience.active() && self.app.audience.target().is_none());
                    self.app.audience.simulated = true;
                }
                self.app.draw(ctx);
                if self.simulate_route {
                    assert!(self.app.audience.active() && self.app.audience.target().is_none());
                    self.app.audience.simulated = false;
                }
            },
        );
        assert!(
            !self.app.audience.active()
                && self.app.office.session.is_none()
                && self.app.studio.session.is_none()
        );
        for (id, delta) in output.textures_delta.set {
            self.renderer.upload(id, &delta).unwrap();
        }
        let jobs = self
            .ctx
            .tessellate(output.shapes.clone(), output.pixels_per_point);
        self.renderer
            .draw(&mut self.surface, output.pixels_per_point, jobs, true)
            .unwrap();
        for id in output.textures_delta.free {
            self.renderer.free(id);
        }
        output.shapes
    }
    fn visible_labels(&mut self) -> Vec<String> {
        self.frame(vec![]);
        self.frame(vec![])
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Text(t) if s.clip_rect.contains(t.pos + t.galley.size() * 0.5) => {
                    Some(t.galley.text().trim().to_owned())
                }
                _ => None,
            })
            .collect()
    }
    fn click(&mut self, label: &str, button: PointerButton) {
        self.frame(vec![]);
        let shapes = self.frame(vec![]);
        let pos = shapes
            .iter()
            // Prefer a dialog's action button over a matching heading.
            .rev()
            .find_map(|s| match &s.shape {
                Shape::Text(t)
                    if t.galley.text().trim() == label
                        && s.clip_rect.contains(t.pos + t.galley.size() * 0.5) =>
                {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing control {label}"));
        self.click_at(pos, button);
    }
    fn click_at(&mut self, pos: Pos2, button: PointerButton) {
        for pressed in [true, false] {
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
    }
    fn pointer(&mut self, pos: Pos2, button: PointerButton, pressed: bool) {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }

    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }
    }

    fn check_controls(&mut self, dir: &Path) {
        use PointerButton::{Primary, Secondary};
        let layout = crate::layout::Layout::new(self.size.x, self.size.y, self.app.workspace);
        let s = crate::switcher::Switcher::new(layout.keys, layout.horizontal);
        let b = crate::toolbar::SafetyBar::new(self.size.x);
        let target = s.rail();
        let start = target.left_center() + vec2(8., 0.);
        let mid = target.center();
        let end = target.right_center() - vec2(8., 0.);
        let before = self.app.playout.bus.program;
        let armed = self.app.playout.bus.preview;
        assert_ne!(before, armed);
        self.app.playout.last_take = None;
        self.frame(vec![]);
        self.frame(vec![]);
        for (area, name) in [
            (b.output, "output-hover"),
            (b.picker, "picker-hover"),
            (b.mute, "mute-hover"),
        ] {
            self.frame(vec![Event::PointerMoved(area.center())]);
            self.snapshot(dir, name);
        }
        self.pointer(b.black.center(), Primary, true);
        self.snapshot(dir, "black-down");
        self.pointer(s.bar.center(), Primary, false);
        assert!(
            !self.app.audience.active()
                && !self.app.playout.bus.dark()
                && !self.app.playout.bus.silent()
        );
        assert_eq!(self.app.playout.bus.program, before);
        self.frame(vec![Event::PointerMoved(s.takes[0].center())]);
        self.snapshot(dir, "take-hover");
        self.pointer(s.takes[0].center(), Primary, true);
        self.snapshot(dir, "take-down");
        self.pointer(s.bar.center(), Primary, false);
        assert_eq!(self.app.playout.bus.program, before);

        // Only a primary drag ending on the last detent can take a picture.
        self.click_at(end, Primary);
        self.pointer(start, Secondary, true);
        self.frame(vec![Event::PointerMoved(end)]);
        self.pointer(end, Secondary, false);
        assert_eq!(self.app.playout.bus.program, before);
        self.pointer(start, Primary, true);
        self.frame(vec![Event::PointerMoved(mid)]);
        assert!(
            (self.app.playout.manual - 0.5).abs() < 0.03,
            "{}: {}",
            dir.display(),
            self.app.playout.manual
        );
        self.snapshot(dir, "manual-half");
        self.pointer(mid, Primary, false);
        assert_eq!(self.app.playout.manual, 0.);
        self.pointer(start, Primary, true);
        self.frame(vec![Event::PointerMoved(end)]);
        assert!(self.app.playout.manual >= 0.96);
        self.key(Key::Escape);
        self.pointer(end, Primary, false);
        assert_eq!(self.app.playout.manual, 0.);
        assert_eq!(self.app.playout.bus.program, before);
        self.pointer(start, Primary, true);
        self.frame(vec![Event::PointerMoved(end)]);
        self.snapshot(dir, "manual-full");
        self.pointer(end, Primary, false);
        assert_eq!(self.app.playout.bus.program, armed);
        assert_eq!(self.app.playout.manual, 0.);
        self.app.playout.last_take = None;
        self.app.cue(4);
        self.app.playout.duration = 100;
        self.frame(vec![]);
        let minus = s.duration.left_center() + vec2(10., 0.);
        let plus = s.duration.right_center() - vec2(10., 0.);
        self.click_at(minus, Primary);
        assert_eq!(self.app.playout.duration, 100);
        self.snapshot(dir, "duration-min");
        self.click_at(plus, Primary);
        assert_eq!(self.app.playout.duration, 200);
        self.app.playout.duration = 3000;
        self.frame(vec![]);
        self.click_at(plus, Primary);
        assert_eq!(self.app.playout.duration, 3000);
        self.snapshot(dir, "duration-max");
        self.click_at(minus, Primary);
        assert_eq!(self.app.playout.duration, 2900);
        if let Some(presets) = s.presets {
            self.click_at(presets.center(), Primary);
            assert_eq!(self.app.playout.duration, 500);
        }
        self.app.playout.duration = 500;
        self.frame(vec![Event::PointerGone]);
        self.snapshot(dir, "duration-preset");
        self.app.playout.request_page(4, 1);
        self.frame(vec![]);
        self.click_at(s.takes[1].center(), Primary);
        assert_eq!(self.app.playout.bus.program, armed);
        self.snapshot(dir, "waiting");
        self.app.playout.page_request = None;
        self.frame(vec![]);
        self.click_at(s.takes[2].center(), Primary);
        assert_eq!(self.app.playout.bus.program, 4);
        let t = self.app.playout.transition.as_mut().unwrap();
        assert_eq!(t.fx, Fx::Fade);
        t.start = Instant::now() - Duration::from_millis(180);
        self.snapshot(dir, "fading");
        self.app.playout.transition = None;
        self.app.playout.last_take = None;
        self.frame(vec![Event::PointerGone]);
        self.click_at(b.black.center(), Primary);
        assert!(self.app.playout.bus.dark() && !self.app.playout.bus.silent());
        self.snapshot(dir, "black-active");
        self.click_at(b.black.center(), Primary);
        assert!(self.app.dialog == Dialog::Black && self.app.playout.bus.dark());
        self.click(tr("取消", "Cancel"), Primary);
        assert!(self.app.playout.bus.dark());
        self.frame(vec![]);
        self.click_at(b.mute.center(), Primary);
        assert!(self.app.playout.bus.silent());
        self.snapshot(dir, "muted-black");
        self.click_at(b.emergency.center(), Primary);
        assert!(self.app.playout.bus.locked());
        self.frame(vec![Event::PointerGone]);
        self.snapshot(dir, "locked");
        let pgm = self.app.playout.bus.program;
        for r in [
            b.black, b.mute, s.takes[0], s.takes[1], s.takes[2], s.takes[3],
        ] {
            self.click_at(r.center(), Primary);
            assert!(
                self.app.playout.bus.locked()
                    && self.app.dialog == Dialog::None
                    && self.app.playout.bus.program == pgm
            );
        }
        self.click_at(b.emergency.center(), Primary);
        assert!(self.app.dialog == Dialog::Restore && self.app.playout.bus.locked());
        self.click(tr("解除应急锁", "Release lock"), Primary);
        assert!(
            !self.app.playout.bus.locked()
                && self.app.playout.bus.dark()
                && self.app.playout.bus.silent()
        );
        self.frame(vec![]);
        self.click_at(b.black.center(), Primary);
        self.click(tr("退出黑场", "Show program"), Primary);
        assert!(!self.app.playout.bus.dark() && self.app.playout.bus.silent());
        self.frame(vec![Event::PointerGone]);
        self.snapshot(dir, "mute-active");
        self.click_at(b.mute.center(), Primary);
        assert!(self.app.dialog == Dialog::Mute && self.app.playout.bus.silent());
        self.click(tr("复音", "Unmute"), Primary);
        assert!(!self.app.playout.bus.silent());
        self.frame(vec![Event::PointerGone]);
        self.snapshot(dir, "restored");
        self.simulate_route = true;
        self.app.studio.stage_pixels = vec2(1920., 1080.);
        self.app.audience.test_gate(true, false);
        self.snapshot(dir, "pgm-route");
        self.app.controls.preview_out = true;
        self.snapshot(dir, "pvw-route");
        self.app.controls.preview_out = false;
        self.app.audience.test_gate(false, true);
        self.snapshot(dir, "check-route");
        self.simulate_route = false;
    }

    fn snapshot(&mut self, dir: &Path, name: &str) {
        self.frame(vec![]);
        self.frame(vec![]);
        self.frame(vec![]);
        let img = self.surface.read().unwrap();
        let file = dir.join(format!("{name}.png"));
        let rgb = image::RgbImage::from_fn(img.width() as u32, img.height() as u32, |x, y| {
            let c = img[(x as usize, y as usize)];
            image::Rgb([c.r(), c.g(), c.b()])
        });
        rgb.save(file).unwrap();
    }
}

#[test]
#[ignore = "set VRUST_UI_GALLERY to a fresh local review folder, run alone"]
fn render_studio_gallery() {
    use text::*;
    let root = PathBuf::from(std::env::var_os("VRUST_UI_GALLERY").unwrap());
    for (prefix, lang, size, ppp) in [
        ("studio", Lang::Zh, [1340, 810], 1.),
        ("compact", Lang::En, [810, 510], 1.),
        ("dpi", Lang::Zh, [2010, 1215], 1.5),
        ("english", Lang::En, [1340, 810], 1.),
        ("small", Lang::Zh, [810, 510], 1.),
    ] {
        if let Ok(only) = std::env::var("VRUST_UI_SIZES")
            && !only.split(',').any(|t| t == prefix)
        {
            continue;
        }
        let dir = root.join(prefix);
        std::fs::create_dir_all(&dir).unwrap();
        let mut desk = Desk::new(lang, size, ppp);
        desk.frame(vec![]);
        desk.frame(vec![]);
        for (i, menu) in [
            menu_file(lang),
            menu_edit(lang),
            menu_input(lang),
            menu_output(lang),
            menu_view(lang),
            menu_help(lang),
        ]
        .into_iter()
        .enumerate()
        {
            desk.click(menu, PointerButton::Primary);
            let labels = desk.visible_labels();
            if i == 0 {
                for action in [menu_open(lang), menu_save(lang), menu_save_as(lang)] {
                    let title = action.split("    ").next().unwrap();
                    assert!(
                        labels.iter().any(|label| label == title),
                        "file menu missing {title}"
                    );
                }
            } else if i == 4 {
                for action in [
                    tr("隐藏调音台", "Hide mixer"),
                    tr("显示检查器", "Show inspector"),
                    menu_hide_builtin(lang),
                ] {
                    assert!(
                        labels.iter().any(|label| label == action),
                        "view menu missing {action}"
                    );
                }
            }
            desk.snapshot(&dir, &format!("menu-{i}"));
            desk.click(menu, PointerButton::Primary);
        }
        desk.frame(vec![Event::PointerGone]);
        let labels = desk.visible_labels();
        for action in [pl_media(lang), pl_sheet(lang), menu_view(lang)] {
            assert_eq!(
                labels.iter().filter(|label| *label == action).count(),
                1,
                "duplicate or missing {action}"
            );
        }
        for action in [
            tr("设置", "Setup"),
            menu_open(lang),
            menu_settings(lang),
            tr("循环", "Loop"),
            tr("播放", "Play"),
        ] {
            assert!(
                !labels.iter().any(|label| label == action),
                "unexpected shortcut {action}"
            );
        }
        desk.snapshot(&dir, "console");
        for (action, hidden, inspector) in [
            (tr("隐藏调音台", "Hide mixer"), true, false),
            (tr("显示调音台", "Show mixer"), false, false),
            (tr("显示检查器", "Show inspector"), false, true),
            (tr("隐藏检查器", "Hide inspector"), false, false),
        ] {
            desk.click(menu_view(lang), PointerButton::Primary);
            desk.click(action, PointerButton::Primary);
            assert_eq!(
                (desk.app.workspace.hide_mix, desk.app.workspace.inspect),
                (hidden, inspector)
            );
            let bounds = crate::layout::Layout::new(desk.size.x, desk.size.y, desk.app.workspace);
            assert_eq!(bounds.inspector.is_some(), inspector);
            if !inspector {
                assert_ne!(bounds.mix_visible, hidden);
            }
        }
        desk.frame(vec![Event::PointerGone]);
        let bar = crate::toolbar::SafetyBar::new(desk.size.x);
        desk.click_at(bar.picker.center(), PointerButton::Primary);
        desk.snapshot(&dir, "output-menu");
        desk.click(out_picture(lang), PointerButton::Primary);
        assert!(desk.app.dialog == Dialog::Settings && desk.app.studio.tab == 0);
        desk.click(dp_done(lang), PointerButton::Primary);
        desk.frame(vec![]);
        let layout = crate::layout::Layout::new(desk.size.x, desk.size.y, desk.app.workspace);
        let arrow = crate::switcher::Switcher::new(layout.keys, layout.horizontal)
            .picker
            .center();
        desk.click_at(arrow, PointerButton::Primary);
        desk.snapshot(&dir, "transition-menu");
        desk.click(fx_wipe(lang), PointerButton::Primary);
        assert!(desk.app.playout.alternate && desk.app.playout.transition.is_none());
        desk.click_at(arrow, PointerButton::Primary);
        desk.click(fx_dip(lang), PointerButton::Primary);
        assert!(!desk.app.playout.alternate && desk.app.playout.transition.is_none());
        desk.click(pl_sort(lang), PointerButton::Primary);
        desk.snapshot(&dir, "sort");
        desk.click(pl_sort(lang), PointerButton::Primary);
        desk.click(tr("开场倒计时", "Countdown"), PointerButton::Secondary);
        desk.snapshot(&dir, "input-menu");
        desk.click(ctl_input_settings(lang), PointerButton::Primary);
        assert!(desk.app.dialog == Dialog::Input);
        desk.click(dlg_done(lang), PointerButton::Primary);
        assert!(desk.app.dialog == Dialog::None);
        desk.app.controls.inspector = Some(5);
        for (name, dialog) in [
            ("input", Dialog::Input),
            ("cue", Dialog::Cue),
            ("preflight", Dialog::Preflight),
            ("new", Dialog::New),
            ("open", Dialog::Open),
            ("office", Dialog::Office),
            ("capture", Dialog::OfficeCapture),
            ("html", Dialog::Html(1)),
            ("restore", Dialog::Restore),
            ("exit", Dialog::Exit),
            ("mute", Dialog::Mute),
            ("black", Dialog::Black),
            ("title", Dialog::Title),
            ("keys", Dialog::Help),
            ("slides", Dialog::SlideHelp),
            ("log", Dialog::Errors),
        ] {
            desk.app.controls.inspector = Some(5);
            desk.app.dialog = dialog;
            desk.snapshot(&dir, name);
            if dialog == Dialog::Help {
                desk.click(dlg_rebind(lang), PointerButton::Primary);
                assert!(desk.app.capturing.is_some());
                desk.click(dlg_close(lang), PointerButton::Primary);
                assert!(desk.app.capturing.is_none() && desk.app.dialog == Dialog::None);
            }
        }
        desk.app.dialog = Dialog::Settings;
        for (i, &(_, title)) in crate::display::settings_tabs(lang).iter().enumerate() {
            desk.click(title, PointerButton::Primary);
            assert_eq!(desk.app.studio.tab, i, "{prefix} {title}");
            desk.snapshot(&dir, &format!("settings-{i}"));
        }
        desk.app.studio.confirm = true;
        desk.click(dp_done(lang), PointerButton::Primary);
        assert!(desk.app.dialog == Dialog::None && !desk.app.studio.confirm);
        desk.app.preset(1);
        desk.snapshot(&dir, "event");
        desk.app.preset(2);
        desk.snapshot(&dir, "list");
        let mut controls = Desk::new(lang, size, ppp);
        controls.check_controls(&dir);
    }
}
