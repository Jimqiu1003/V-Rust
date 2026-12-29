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
}

impl Desk {
    fn new(lang: Lang, size: [u32; 2], ppp: f32) -> Self {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.set_language(lang);
        app.name = tr("校园艺术节 · 彩排", "Arts festival · Rehearsal").to_owned();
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
        let title = app.src(5).name.clone();
        for option in [Lang::En, Lang::Zh, lang] {
            app.set_language(option);
            assert_eq!(app.src(1).name, text::plate_name(option, 1));
            assert_eq!(app.src(5).name, title);
        }
        app.cue(1);
        for source in [1, 5, 4, 6, 2] {
            app.sheet.push(crate::cue::Cue {
                source: Some(source),
                ..Default::default()
            });
        }
        app.sheet_view = false;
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
            |ctx| self.app.draw(ctx),
        );
        assert!(!self.app.output && self.app.slides.is_none() && self.app.studio.session.is_none());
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
    fn click(&mut self, label: &str, button: PointerButton) {
        self.frame(vec![]);
        let shapes = self.frame(vec![]);
        let pos = shapes
            .iter()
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
            desk.snapshot(&dir, &format!("menu-{i}"));
            desk.click(menu, PointerButton::Primary);
        }
        desk.frame(vec![Event::PointerGone]);
        desk.snapshot(&dir, "console");
        let output_x = desk.size.x - if desk.size.x < 1060. { 262. } else { 280. } - 26.;
        desk.click_at(pos2(output_x, 17.), PointerButton::Primary);
        desk.snapshot(&dir, "output-menu");
        desk.click(out_picture(lang), PointerButton::Primary);
        assert!(desk.app.dialog == Dialog::Settings && desk.app.studio.tab == 0);
        desk.click(dp_done(lang), PointerButton::Primary);
        desk.frame(vec![]);
        let layout = crate::layout::Layout::new(desk.size.x, desk.size.y, desk.app.workspace);
        let r = layout.keys;
        let arrow = if layout.horizontal {
            let kw = ((r.width() - 460.) / 3.).clamp(74., 108.);
            pos2(r.center().x + (kw * 3. - 468.) * 0.5 + 87., r.top() + 25.)
        } else {
            let kh = ((r.height() - 166.) / 4.).clamp(32., crate::theme::KEY + 4.);
            pos2(r.right() - 23., r.top() + 29. + 3.5 * kh)
        };
        desk.click_at(arrow, PointerButton::Primary);
        desk.snapshot(&dir, "transition-menu");
        desk.click(fx_wipe(lang), PointerButton::Primary);
        assert!(desk.app.alternate && desk.app.transition.is_none());
        desk.click_at(arrow, PointerButton::Primary);
        desk.click(fx_dip(lang), PointerButton::Primary);
        assert!(!desk.app.alternate && desk.app.transition.is_none());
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
    }
}
