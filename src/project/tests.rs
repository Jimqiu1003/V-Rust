mod documents;
mod lifecycle;
mod playout;

use super::*;
use crossbeam_channel::unbounded;
use eframe::egui::{self, Context, Modifiers, PointerButton, RawInput, Rect, pos2, vec2};
use std::thread;

fn open(app: &mut Console, ctx: &Context, show: Show, name: &str) {
    let ticket = app.authorize_open();
    app.jobs
        .send
        .send(Event::Open(ticket, Ok((show, name.into()))))
        .unwrap();
    app.events(ctx);
}

#[test]
fn menu_and_dialog_walkthrough() {
    use crate::{Dialog, text::*};
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("A long input title for layout checks".into());
    app.cue(5);
    app.sheet.push(crate::cue::Cue {
        source: Some(5),
        ..Default::default()
    });
    let render = |app: &mut Console, w: f32, h: f32| {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h))),
                ..Default::default()
            },
            |ctx| app.draw(ctx),
        )
    };
    let lang = app.prefs.lang;
    for (menu, first) in [
        (menu_file(lang), menu_new(lang)),
        (menu_edit(lang), menu_prev(lang)),
        (menu_input(lang), menu_add_media(lang)),
        (menu_output(lang), menu_screens(lang)),
        (menu_view(lang), menu_max_preview(lang)),
        (menu_help(lang), menu_keys(lang)),
    ] {
        let output = render(&mut app, 1340., 810.);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == menu && t.pos.y < 34. => {
                    Some(t.pos + vec2(4., 6.))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing menu {menu}"));
        click(&ctx, &mut app, pos.x, pos.y);
        let output = render(&mut app, 1340., 810.);
        let label = first.split("    ").next().unwrap();
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().trim()==label)),
            "{menu} / {first}"
        );
        click(&ctx, &mut app, pos.x, pos.y);
    }
    for (w, h) in [(810., 510.), (1340., 810.)] {
        for d in [
            Dialog::Settings,
            Dialog::Input,
            Dialog::Cue,
            Dialog::Preflight,
            Dialog::New,
            Dialog::Open,
            Dialog::Office,
            Dialog::OfficeCapture,
            Dialog::Html(5),
            Dialog::Restore,
            Dialog::Exit,
            Dialog::Mute,
            Dialog::Black,
            Dialog::Title,
            Dialog::Help,
            Dialog::SlideHelp,
            Dialog::Errors,
        ] {
            app.controls.inspector = Some(5);
            app.dialog = d;
            for tab in 0..if d == Dialog::Settings { 8 } else { 1 } {
                app.studio.tab = tab;
                render(&mut app, w, h);
                let out = render(&mut app, w, h);
                assert!(app.dialog == d && !app.audience.active() && !out.shapes.is_empty());
                if d == Dialog::Settings {
                    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h));
                    for label in [dp_done(lang), dp_camera(lang)] {
                        assert!(
                            out.shapes.iter().any(|s| {
                                let egui::Shape::Text(t) = &s.shape else {
                                    return false;
                                };
                                let rect = Rect::from_min_size(t.pos, t.galley.size());
                                t.galley.text().trim() == label
                                    && screen.contains_rect(rect)
                                    && s.clip_rect.contains_rect(rect)
                            }),
                            "{label} clipped on tab {tab} at {w}x{h}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn studio_viewports_and_dpi() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    for (w, h) in [
        (1366., 768.),
        (1920., 1080.),
        (1920., 1200.),
        (2560., 1440.),
        (2560., 1600.),
    ] {
        for scale in [1., 1.25, 1.5, 2.] {
            let available = vec2(w, h) / scale;
            let zoom = crate::layout::workspace_zoom(available);
            ctx.set_zoom_factor(zoom);
            let size = available / zoom;
            for inspect in [false, true] {
                app.workspace.inspect = inspect;
                let mut input = RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0., 0.), size)),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                let result = ctx.run(input, |ctx| app.draw(ctx));
                assert!(!result.shapes.is_empty());
                let d =
                    crate::layout::Layout::new(size.x.max(780.), size.y.max(490.), app.workspace);
                assert!(d.keys.width() > 100. && d.pool.width() >= 520.);
                assert_eq!(d.preview.width(), d.program.width());
                let mut panels = vec![d.keys, d.program, d.preview, d.pool];
                if d.mix_visible {
                    panels.push(d.mixer);
                }
                if let Some(r) = d.inspector {
                    panels.push(r);
                }
                for (n, r) in panels.iter().enumerate() {
                    assert!(
                        r.is_positive() && r.right() <= size.x + 0.1 && r.bottom() <= size.y + 0.1
                    );
                    assert!(panels[..n].iter().all(|other| !r.intersects(*other)));
                }
            }
        }
    }
}
#[test]
fn corrupt_recovery_preserves_older_generations() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut show = Console::new(&Context::default()).snapshot();
    for n in 1..=3 {
        show.duration = n;
        rotate(dir, &show).unwrap();
    }
    fs::write(dir.join("autosave.vrust"), b"{").unwrap();
    show.duration = 4;
    rotate(dir, &show).unwrap();
    for i in [1, 2] {
        let bytes = fs::read(dir.join(format!("autosave.{i}.vrust"))).unwrap();
        assert_eq!(
            serde_json::from_slice::<Show>(&bytes).unwrap().duration,
            3 - i
        );
    }
}
#[test]
fn archive_collision_and_rotation() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let source = dir.join("file");
    fs::write(&source, b"a").unwrap();
    let first = archive_one(dir, &source).unwrap();
    fs::write(&source, b"b").unwrap();
    let second = archive_one(dir, &source).unwrap();
    assert_ne!(first, second);
    assert_eq!(fs::read(first).unwrap(), b"a");
    assert_eq!(fs::read(second).unwrap(), b"b");
    let mut show = Console::new(&Context::default()).snapshot();
    for n in 1..=4 {
        show.duration = n;
        rotate(dir, &show).unwrap();
        rotate(dir, &show).unwrap();
    }
    for (n, name) in ["autosave.vrust", "autosave.1.vrust", "autosave.2.vrust"]
        .iter()
        .enumerate()
    {
        assert_eq!(
            serde_json::from_slice::<Show>(&fs::read(dir.join(name)).unwrap())
                .unwrap()
                .duration,
            4 - n as u32
        );
    }
}
#[test]
fn cue_reference_and_lock() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("test".into());
    app.sheet.push(crate::cue::Cue {
        source: Some(5),
        ..Default::default()
    });
    app.sheet.push(Default::default());
    assert!(!app.removable(5));
    app.cue(5);
    app.playout.last_take = Some(std::time::Instant::now());
    app.cue_go();
    assert_eq!(app.sheet.armed, 0);
    app.playout.last_take = None;
    app.cue_go();
    assert_eq!(app.sheet.armed, 1);
    app.controls.queued = Some((1, crate::Fx::Cut, std::time::Instant::now()));
    app.dialog = crate::Dialog::Settings;
    app.capturing = Some(crate::keys::Action::Take);
    frame(
        &ctx,
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::F12,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(app.playout.bus.locked() && app.controls.queued.is_none() && app.capturing.is_none());
}
#[test]
fn repeated_show_and_offline() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("A".into());
    app.add_title("B".into());
    app.preset(1);
    for n in [5, 5, 6] {
        app.sheet.push(crate::cue::Cue {
            source: Some(n),
            ..Default::default()
        });
    }
    app.reorder(5, 6);
    app.prepare_row();
    app.go();
    assert_eq!(app.sheet.armed, 1);
    app.playout.last_take = None;
    app.go();
    assert_eq!(app.sheet.armed, 2);
    assert_eq!(app.playout.bus.preview, 6);
    app.playout.last_take = None;
    app.catalog.get_mut(6).unwrap().offline = true;
    app.go();
    assert_eq!(app.playout.bus.program, 5);
    app.sheet.cues[2].page = 3;
    let snap = app.snapshot();
    assert_eq!(snap.cues[2].page, 3);
}
#[test]
fn thousand_cues_do_not_double_advance() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("甲".into());
    app.add_title("乙".into());
    app.preset(1);
    for n in 0..=1000 {
        app.sheet.push(crate::cue::Cue {
            source: Some(5 + n % 2),
            ..Default::default()
        });
    }
    app.prepare_row();
    for n in 0..1000 {
        app.playout.last_take = None;
        app.go();
        app.go();
        assert_eq!(app.sheet.armed, n + 1);
        assert_eq!(app.sheet.live, Some(n));
        assert_eq!(app.playout.bus.program, 5 + n % 2);
    }
}
#[test]
fn missing_after_import_blocks_go() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let tmp = tempfile::tempdir().unwrap();
    app.add_title("test".into());
    app.catalog
        .loaded_mut()
        .iter_mut()
        .find(|s| s.id == 5)
        .unwrap()
        .path = Some(tmp.path().join("gone.png"));
    app.cue(5);
    assert!(app.ready());
    app.preflight(&ctx);
    for _ in 0..200 {
        app.events(&ctx);
        if !app.jobs.checking {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.catalog.is_online(5));
    assert!(!app.ready());
    app.go();
    assert_ne!(app.playout.bus.program, 5);
}
#[test]
fn full_pool_draw() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    for i in 0..256 {
        app.add_title(format!("T{i}"));
    }
    assert_eq!(app.catalog.loaded().len(), 256);
    for mode in 0..3 {
        app.preset(mode);
        frame(&ctx, &mut app, vec![]);
        assert!(!app.playout.bus.locked());
    }
}
#[test]
fn guarded_take_and_batch_remove() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.toggle_plates();
    app.cue(1);
    app.add_title("甲".into());
    app.add_title("乙".into());
    app.cue(5);
    app.take(crate::Fx::Cut);
    app.take(crate::Fx::Cut);
    assert_eq!(app.playout.bus.program, 5);
    app.controls.selected.extend([5, 6]);
    app.remove_selection();
    assert_eq!(app.catalog.source(5).caption, "甲");
    assert!(!app.catalog.loaded().iter().any(|s| s.id == 6));
    for i in 0..1000 {
        app.playout.last_take = None;
        app.cue(if i % 2 == 0 { 1 } else { 5 });
        app.take(crate::Fx::Cut);
        assert_eq!(app.playout.bus.program, app.playout.decks[1].id);
        assert_eq!(app.playout.bus.preview, app.playout.decks[0].id);
    }
    app.emergency();
    app.playout.last_take = None;
    app.take(crate::Fx::Cut);
    assert_eq!(app.playout.bus.program, 5);
}
#[test]
fn long_sheet_keeps_program_and_selection() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.library.sheet_view = true;
    for i in 0..4 {
        app.add_title(format!("Input {i}"));
    }
    let program = app.playout.bus.program;
    let profile = std::env::var_os("VRUST_PROFILE_SHEET").is_some();
    for rows in [10, 100, 1000, 5000] {
        app.sheet.cues = (0..rows)
            .map(|i| crate::cue::Cue {
                source: Some(5 + i % 4),
                note: format!("Program {i}"),
                ..Default::default()
            })
            .collect();
        app.sheet.arm(rows - 1);
        frame(&ctx, &mut app, vec![]);
        if profile {
            let mut times = Vec::new();
            for _ in 0..31 {
                let t = std::time::Instant::now();
                frame(&ctx, &mut app, vec![]);
                times.push(t.elapsed().as_micros());
            }
            times.sort_unstable();
            println!(
                "sheet {rows} rows median {} us p95 {} us",
                times[15], times[29]
            );
        }
        assert_eq!(app.sheet.armed, rows - 1);
        assert_eq!(app.playout.bus.program, program);
    }
}

fn frame(ctx: &Context, app: &mut Console, events: Vec<egui::Event>) {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1340., 810.))),
        events,
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| {
        app.update_console(ctx);
    });
}
fn click(ctx: &Context, app: &mut Console, x: f32, y: f32) {
    let pos = pos2(x, y);
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}
fn drag(ctx: &Context, app: &mut Console, start: egui::Pos2, end: egui::Pos2) {
    frame(ctx, app, vec![egui::Event::PointerMoved(start)]);
    let btn = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(ctx, app, vec![btn(start, true)]);
    frame(ctx, app, vec![egui::Event::PointerMoved(end)]);
    frame(ctx, app, vec![btn(end, false)]);
    frame(ctx, app, vec![]);
}
#[test]
fn manual_take_ignores_clicks_early_release_and_emergency() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.toggle_plates();
    app.cue(1);
    frame(&ctx, &mut app, vec![]);
    let d = crate::layout::Layout::new(1340., 810., app.workspace);
    let rail = crate::switcher::Switcher::new(d.keys, d.horizontal).rail();
    let left = rail.left_center() + vec2(8., 0.);
    let right = rail.right_center() - vec2(8., 0.);
    click(&ctx, &mut app, right.x, right.y);
    assert_eq!(app.playout.bus.program, 0);
    drag(&ctx, &mut app, left, rail.center());
    assert_eq!((app.playout.bus.program, app.playout.manual), (0, 0.));
    drag(&ctx, &mut app, left, right);
    assert_eq!((app.playout.bus.program, app.playout.manual), (1, 0.));
    app.playout.last_take = None;
    app.cue(2);
    frame(&ctx, &mut app, vec![]);
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(left), press(left, true)],
    );
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(right)]);
    assert!(app.playout.manual >= 0.96);
    frame(
        &ctx,
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::F12,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    frame(&ctx, &mut app, vec![press(right, false)]);
    assert!(app.playout.bus.locked() && app.playout.bus.dark() && app.playout.bus.silent());
    assert_eq!((app.playout.bus.program, app.playout.manual), (1, 0.));
    let safety = crate::toolbar::SafetyBar::new(1340.);
    for target in [safety.black, safety.mute] {
        click(&ctx, &mut app, target.center().x, target.center().y);
        assert!(app.dialog == crate::Dialog::None && app.playout.bus.locked());
    }
}

#[test]
fn pointer_only_at_boundaries() {
    use egui::{CursorIcon, Event::PointerMoved};
    for (w, h) in [(780., 490.), (1340., 810.), (1584., 660.)] {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        let d = crate::layout::Layout::new(w, h, app.workspace);
        let mut sample = |pos| {
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(w, h))),
                    events: vec![PointerMoved(pos)],
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            );
            (
                out.platform_output.cursor_icon,
                out.shapes
                    .iter()
                    .filter(|s| matches!(s.shape, egui::Shape::Path(_)))
                    .count(),
            )
        };
        sample(d.preview.center());
        let idle = sample(d.preview.center());
        assert_eq!(idle.0, CursorIcon::Default);
        for pt in [
            pos2(d.preview.right(), d.preview.center().y),
            pos2(230., d.pool.top()),
            pos2(d.mixer.left(), d.mixer.center().y),
        ] {
            let hover = sample(pt);
            assert_eq!(hover.0, CursorIcon::None);
            assert_eq!(hover.1, idle.1 + 4);
            assert_eq!(sample(d.preview.center()), idle);
        }
    }
}
#[test]
fn drag_splitters_and_restore() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let layout = |a: &Console| crate::layout::Layout::new(1340., 810., a.workspace);
    frame(&ctx, &mut app, vec![]);
    let orig = layout(&app);
    drag(
        &ctx,
        &mut app,
        pos2(350., orig.pool.top()),
        pos2(350., 400.),
    );
    assert_eq!(layout(&app).pool.top(), 400.);
    drag(
        &ctx,
        &mut app,
        pos2(orig.preview.right(), 170.),
        pos2(442., 170.),
    );
    assert_eq!(layout(&app).preview.width(), 442.);
    drag(
        &ctx,
        &mut app,
        pos2(orig.mixer.left(), 624.),
        pos2(900., 624.),
    );
    assert!((layout(&app).mixer.left() - 900.).abs() < 2.);
    click(&ctx, &mut app, 350., 400.);
    click(&ctx, &mut app, 350., 400.);
    assert_eq!(layout(&app).pool.top(), orig.pool.top());
    assert_eq!(layout(&app).preview.width(), 442.);
}
#[test]
#[ignore = "requires local video fixture (VRUST_FIXTURE)"]
fn real_seek_and_page_burst() {
    let ctx = Context::default();
    let _ = ctx.run(
        egui::RawInput {
            max_texture_side: Some(8192),
            ..Default::default()
        },
        |_| {},
    );
    let mut app = Console::new(&ctx);
    let video = std::env::var("VRUST_FIXTURE").expect("set VRUST_FIXTURE to a local video fixture");
    let video = PathBuf::from(video);
    let pdf = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo.pdf");
    for _ in 0..2 {
        let start = Instant::now();
        app.enqueue(vec![video.clone(), pdf.clone()]);
        while app.jobs.busy > 0 {
            app.events(&ctx);
            assert!(start.elapsed().as_secs() < 60);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            app.catalog.loaded().iter().all(|s| !s.offline),
            "{:?}",
            app.errors
        );
        println!("video + PDF {:?}", start.elapsed());
    }
    app.cue(6);
    let first = app.playout.decks[0].frame.as_ref().unwrap().id();
    app.step_forward(0, &ctx);
    app.step_forward(0, &ctx);
    assert!(!app.ready());
    let start = Instant::now();
    while app.playout.decks[0].pending.is_some() {
        assert_eq!(app.playout.decks[0].frame.as_ref().unwrap().id(), first);
        app.poll_pages(&ctx);
        assert!(start.elapsed().as_secs() < 10);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(app.playout.decks[0].page, 2);
    app.jump(0, 0, &ctx);
    assert_eq!(app.playout.decks[0].frame.as_ref().unwrap().id(), first);
    app.cue(5);
    for i in 0..2 {
        let start = Instant::now();
        while !app.playout.decks[0].ready() {
            app.tick(&ctx);
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(Duration::from_millis(5));
        }
        if i == 1 {
            app.take(crate::Fx::Cut);
        }
        let tex = app.playout.decks[i].frame.as_ref().unwrap().id();
        app.seek(i, 1., false);
        assert_eq!(app.playout.decks[i].frame.as_ref().unwrap().id(), tex);
        assert!(!app.playout.decks[i].ready());
    }
}

#[test]
#[ignore = "requires VRUST_FIXTURE"]
fn go_from_zero_manual_take_from_preview() {
    for (scripted, resume) in [(true, false), (false, false), (true, true)] {
        let ctx = Context::default();
        let _ = ctx.run(
            eframe::egui::RawInput {
                max_texture_side: Some(8192),
                ..Default::default()
            },
            |_| {},
        );
        let mut app = Console::new(&ctx);
        app.prefs.resume = None;
        if resume {
            app.controls.resume.insert(5, true);
        }
        app.enqueue(vec![PathBuf::from(
            std::env::var_os("VRUST_FIXTURE").unwrap(),
        )]);
        let t = Instant::now();
        while app.jobs.busy > 0 {
            app.events(&ctx);
            assert!(t.elapsed().as_secs() < 12);
            std::thread::sleep(Duration::from_millis(3));
        }
        app.sheet.push(crate::cue::Cue {
            source: Some(5),
            ..Default::default()
        });
        app.prepare_row();
        for at in [0., 1.5] {
            if at > 0. {
                app.seek(0, at, false);
            }
            while !app.playout.decks[0].ready() {
                app.tick(&ctx);
                assert!(t.elapsed().as_secs() < 15);
                std::thread::sleep(Duration::from_millis(3));
            }
        }
        if resume {
            app.add_title("other".into());
            app.cue(6);
            app.prepare_row();
            while !app.playout.decks[0].ready() {
                app.tick(&ctx);
                assert!(t.elapsed().as_secs() < 15);
                std::thread::sleep(Duration::from_millis(3));
            }
        }
        if scripted {
            app.cue_go();
        } else {
            app.take(crate::Fx::Cut);
        }
        assert_eq!(app.playout.bus.program, 5);
        assert_eq!(
            app.playout.decks[1].pos,
            if scripted && !resume { 0. } else { 1.5 }
        );
        assert!(app.playout.decks[1].ready());
    }
}
#[test]
fn pristine_project_opens_without_discard_dialog() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    assert!(!app.confirm_open());
    assert!(matches!(app.dialog, crate::Dialog::None));
    app.jobs.busy = 1;
    assert!(app.confirm_open());
    assert!(matches!(app.dialog, crate::Dialog::Open));
    app.dialog = crate::Dialog::None;
    app.jobs.busy = 0;
    app.project.dirty = true;
    assert!(app.confirm_open());
    assert!(matches!(app.dialog, crate::Dialog::Open));
}
#[test]
fn no_implicit_primary_fallback() {
    use crate::display::{Screen, preferred_screen};
    let main = Screen {
        bounds: [0, 0, 1920, 1080],
        primary: true,
        device: [1; 32],
    };
    let right = Screen {
        bounds: [1920, 0, 1920, 1080],
        primary: false,
        device: [2; 32],
    };
    assert_eq!(preferred_screen(&[], Some(main)), None);
    assert_eq!(preferred_screen(&[main], Some(main)), None);
    assert_eq!(preferred_screen(&[main, right], Some(right)), None);
    assert_eq!(preferred_screen(&[main, right], None), None);
    assert_eq!(preferred_screen(&[main, right], Some(main)), Some(right));
}
#[test]
fn intentional_output_move_skips_identify_card() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    assert!(!app.open_display(None));
    assert!(!app.audience.active() && app.audience.target().is_none());
    app.arm_output();
    assert!(app.audience.confirmed() && !app.audience.identifying());
    app.close_output();
    assert!(!app.audience.active() && app.audience.confirmed() && !app.audience.identifying());
    app.arm_output();
    assert!(app.audience.confirmed() && !app.audience.identifying());
}
#[test]
fn output_fps_follows_program_or_explicit_choice() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.toggle_plates();
    app.cue(1);
    let _ = app.take(crate::Fx::Cut);
    assert_eq!(app.output_fps(), crate::media::Fps::new(30, 1));
    app.catalog
        .loaded_mut()
        .iter_mut()
        .find(|s| s.id == 1)
        .unwrap()
        .fps = crate::media::Fps::new(30000, 1001);
    assert_eq!(app.output_fps(), crate::media::Fps::new(30000, 1001));
    app.studio.fps = Some(crate::media::Fps::new(50, 1));
    assert_eq!(app.output_fps(), crate::media::Fps::new(50, 1));
    app.studio.fps = None;
    app.catalog
        .loaded_mut()
        .iter_mut()
        .find(|s| s.id == 1)
        .unwrap()
        .fps = crate::media::Fps::new(25, 1);
    assert_eq!(app.output_fps(), crate::media::Fps::new(25, 1));
}
#[test]
fn empty_pool_and_builtin_removal() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    assert!(app.catalog.loaded().is_empty());
    app.step(1);
    app.toggle_plates();
    app.cue(1);
    frame(&ctx, &mut app, vec![]);
    frame(
        &ctx,
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::Delete,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(!app.catalog.is_online(1));
    app.cue(4);
    app.take(crate::Fx::Cut);
    app.audience.simulated = true;
    assert!(!app.removable(4));
    app.audience.simulated = false;
    app.toggle_plates();
    assert!(app.catalog.loaded().is_empty());
    assert_eq!(app.playout.bus.program, 0);
    let show = app.snapshot();
    app.toggle_plates();
    open(&mut app, &ctx, show, "empty");
    assert!(app.catalog.loaded().is_empty());
}
#[test]
fn remove_preview_via_grid_and_list() {
    for rows in [false, true] {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("keep.txt");
        fs::write(&path, b"keep").unwrap();
        app.add_title("测试".into());
        app.catalog
            .loaded_mut()
            .iter_mut()
            .find(|s| s.id == 5)
            .unwrap()
            .path = Some(path.clone());
        app.cue(5);
        app.library.rows = rows;
        let pgm = app.playout.bus.program;
        frame(&ctx, &mut app, vec![]);
        let pool = crate::layout::Layout::new(1340., 810., app.workspace).pool;
        let cw = (pool.width() - 26.) / 5.;
        let y = pool.top() + 44. + (cw - 26.) * 9. / 16. + 79. - 51.;
        if rows {
            click(&ctx, &mut app, pool.right() - 48., pool.top() + 63.);
        } else {
            click(&ctx, &mut app, 26., y + 12.);
        }
        assert!(
            !app.catalog.loaded().iter().any(|s| s.id == 5),
            "rows={rows}"
        );
        assert_eq!(app.playout.bus.preview, 0);
        assert_eq!(app.playout.bus.program, pgm);
        assert_eq!(fs::read(path).unwrap(), b"keep");
    }
}
#[test]
fn removal_protects_stage_and_pending_commands() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("stage".into());
    app.cue(5);
    app.audience.simulated = true;
    app.controls.preview_out = true;
    app.remove_selection();
    assert_eq!(app.playout.bus.preview, 5);
    app.audience.simulated = false;
    app.controls.queued = Some((5, crate::Fx::Cut, Instant::now()));
    app.input_action(5, crate::controls::Action::Remove);
    assert!(app.controls.queued.is_some());
    app.controls.queued = None;
    app.remove_selection();
    assert!(!app.catalog.is_online(5));
}
#[test]
fn prioritize_pending_without_arming_it() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.enqueue(
        (0..10)
            .map(|i| PathBuf::from(format!("pending-{i}.jpg")))
            .collect(),
    );
    app.jobs.active[0] = crate::hardware::import_workers().max(2);
    frame(&ctx, &mut app, vec![]);
    let pool = crate::layout::Layout::new(1340., 810., app.workspace).pool;
    click(&ctx, &mut app, pool.left() + 50., pool.top() + 72.);
    assert_eq!(app.jobs.priority, Some(5));
    assert!(!app.catalog.is_online(5));
    assert_eq!((app.playout.bus.program, app.playout.bus.preview), (0, 0));
    app.jobs.priority = Some(14);
    app.jobs.visible_pending = vec![10];
    let (tx, rx) = unbounded();
    app.jobs.worker = tx;
    for id in [14, 13, 12, 10, 5] {
        app.jobs.active[0] = crate::hardware::import_workers().max(2) - 1;
        app.jobs.dispatch([Some(13), Some(12)], false);
        assert_eq!(rx.try_recv().unwrap().id, id);
    }
}

#[test]
#[ignore = "opt-in local import timing"]
fn batch_import_timing() {
    let dir = std::env::var_os("VRUST_BATCH_DIR").expect("set VRUST_BATCH_DIR");
    let mut files = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    files.sort();
    assert!(!files.is_empty());
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    let playing = std::env::var_os("VRUST_BATCH_PLAYBACK");
    if let Some(path) = &playing {
        app.enqueue(vec![PathBuf::from(path)]);
        let t = Instant::now();
        while app.jobs.busy > 0 {
            app.events(&ctx);
            assert!(t.elapsed().as_secs() < 30);
            thread::sleep(Duration::from_millis(2));
        }
        assert!(app.errors.is_empty());
        app.catalog.loaded_mut()[0].audio = false;
        app.controls.repeat.insert(5);
        app.cue(5);
        while !app.ready() {
            app.tick(&ctx);
            assert!(t.elapsed().as_secs() < 30);
            thread::sleep(Duration::from_millis(2));
        }
        app.take(crate::Fx::Cut);
        assert_eq!(app.playout.bus.program, 5);
    }
    let initial = app.catalog.loaded().len();
    if std::env::var_os("VRUST_BENCH_SETTLE").is_some() {
        thread::sleep(Duration::from_secs(3));
    }
    let start = Instant::now();
    app.enqueue(files.clone());
    let mut first = None;
    while app.jobs.busy > 0 {
        if playing.is_some() {
            frame(&ctx, &mut app, vec![]);
            assert_eq!(app.playout.bus.program, 5);
            assert!(!app.playout.decks[1].error && app.playout.decks[1].playing);
        } else {
            app.events(&ctx);
        }
        if app.catalog.loaded().len() > initial {
            first.get_or_insert(start.elapsed());
        }
        assert!(start.elapsed().as_secs() < 180);
        std::thread::sleep(Duration::from_millis(2));
    }
    let ready = start.elapsed();
    while app.jobs.active != [0; 2] {
        app.events(&ctx);
        assert!(start.elapsed().as_secs() < 180);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(app.errors.is_empty(), "{:?}", app.errors);
    assert_eq!(app.catalog.loaded().len(), files.len() + initial);
    if playing.is_some() {
        println!(
            "program submitted {} dropped {}",
            app.playout.decks[1].submitted, app.playout.decks[1].dropped
        );
    }
    for source in app.catalog.loaded() {
        if let Some(p) = &source.pages {
            p.wait_render().unwrap();
            p.read(p.count - 1).unwrap();
            println!("document pages {}", p.count);
        }
    }
    println!(
        "batch {} first {:?} ready {:?} complete {:?}",
        files.len(),
        first,
        ready,
        start.elapsed()
    );
}

#[test]
fn stage_status_and_direct_controls() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    frame(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, 41., 796.);
    assert!(app.dialog == crate::Dialog::Settings && app.studio.tab == 2);
    assert!(app.studio.session.is_none());
    app.audience.simulated = true;
    app.studio.stage_pixels = vec2(1920., 1080.);
    assert!(
        app.stage_label()
            .starts_with(crate::text::tr("节目", "PGM"))
    );
    app.controls.preview_out = true;
    assert!(
        app.stage_label()
            .starts_with(crate::text::tr("预监", "PVW"))
    );
    app.audience.test_gate(false, true);
    let identify = app.stage_label();
    assert!(!identify.starts_with(crate::text::tr("预监", "PVW")));
    app.emergency();
    assert_ne!(app.stage_label(), identify);
}
#[test]
fn grid_shortcuts_do_not_cue_by_accident() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.toggle_plates();
    app.cue(1);
    frame(&ctx, &mut app, vec![]);
    let d = crate::layout::Layout::new(1340., 810., app.workspace);
    let cw = (d.pool.width() - 26.) / 5.;
    let y = d.pool.top() + 44. + (cw - 26.) * 9. / 16. + 79. - 51.;
    let x = 16. + cw;
    click(&ctx, &mut app, x + 10., y + 34.);
    assert_eq!(app.controls.layers[0].as_ref().unwrap().id, 4);
    assert_eq!(app.playout.bus.preview, 1);
    click(&ctx, &mut app, x + 10., y + 34.);
    assert!(app.controls.layers[0].is_none());
    click(&ctx, &mut app, x + (cw - 12.) * 3. / 7., y + 12.);
    assert_eq!(app.playout.bus.program, 4);
    app.emergency();
    click(&ctx, &mut app, 16. + (cw - 12.) * 3. / 7., y + 12.);
    assert_eq!(app.playout.bus.program, 4);
}
#[test]
fn dual_seek_and_lock() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.toggle_plates();
    app.cue(1);
    for s in app
        .catalog
        .loaded_mut()
        .iter_mut()
        .filter(|s| s.id == 1 || s.id == 4)
    {
        s.kind = Kind::Clip;
        s.length = 100.;
    }
    app.cue(4);
    app.take(crate::Fx::Cut);
    app.cue(1);
    let d = crate::layout::Layout::new(1340., 810., app.workspace);
    frame(&ctx, &mut app, vec![]);
    for (i, r) in [d.preview, d.program].into_iter().enumerate() {
        let y = r.bottom() - 42.;
        drag(
            &ctx,
            &mut app,
            pos2(r.left() + 20., y),
            pos2(r.center().x, y),
        );
        assert!((app.playout.decks[i].pos - 50.).abs() < 0.1);
    }
    app.emergency();
    click(
        &ctx,
        &mut app,
        d.program.left() + 24.,
        d.program.bottom() - 42.,
    );
    assert!((app.playout.decks[1].pos - 50.).abs() < 0.1);
}
#[test]
fn reject_repeated_cut() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.take(crate::Fx::Cut);
    let id = app.playout.bus.program;
    app.go();
    app.take(crate::Fx::Cut);
    assert_eq!(app.playout.bus.program, id);
    app.emergency();
    app.take(crate::Fx::Fade);
    assert_eq!(app.playout.bus.program, id);
}
#[test]
fn pointer_cue_take_emergency() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.toggle_plates();
    app.cue(1);
    frame(&ctx, &mut app, vec![]);
    let top = crate::layout::Layout::new(1340., 810., app.workspace)
        .pool
        .top();
    click(&ctx, &mut app, 1005., top + 17.);
    assert!(app.library.rows);
    click(&ctx, &mut app, 970., top + 17.);
    assert!(!app.library.rows);
    click(&ctx, &mut app, 280., top + 90.);
    assert_eq!((app.playout.bus.preview, app.playout.bus.program), (4, 0));
    click(&ctx, &mut app, 668., 170.);
    assert_eq!((app.playout.bus.preview, app.playout.bus.program), (0, 4));
    click(&ctx, &mut app, 1260., 28.);
    assert!(app.playout.bus.locked() && app.playout.bus.dark() && app.playout.bus.silent());
    click(&ctx, &mut app, 668., 170.);
    assert_eq!(app.playout.bus.program, 4);
}
#[test]
fn countdown_reports_remaining_and_finish() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    assert!(app.countdown_text().is_none());
    app.countdown = Some((Instant::now(), 90.));
    let text = app.countdown_text().unwrap();
    assert!(text.starts_with("倒计时 01:"), "{text}");
    // A deadline already in the past clamps instead of underflowing.
    app.countdown = Some((Instant::now() - Duration::from_secs(120), 90.));
    assert!(app.countdown_text().unwrap().contains("时间到"));
}
#[test]
fn cue_sheet_survives_a_save_cycle() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("开场".into());
    app.add_title("闭幕".into());
    let first = app
        .catalog
        .loaded()
        .iter()
        .find(|s| !s.camera)
        .map(|s| s.id)
        .unwrap();
    app.sheet.push(crate::cue::Cue {
        source: Some(first),
        note: "暖场".into(),
        ..Default::default()
    });
    let show = app.snapshot();
    let bytes = serde_json::to_vec(&show).unwrap();
    let back: Show = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(back.cues.len(), 1);
    assert_eq!(back.cues[0].note, "暖场");
    // Stored as an entry index, not a live input id.
    assert!(back.cues[0].source.is_some());
}
#[test]
fn atomic_write_leaves_a_readable_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("autosave.vrust");
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("开场".into());
    let show = app.snapshot();
    super::write_atomic(&path, &show).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let back: Show = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(back.entries.len(), show.entries.len());
    // No temporary file is left behind.
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
#[test]
fn legacy_display_defaults() {
    let legacy = r#"{"version":1,"entries":[],"levels":[1,1,1],"duration":750}"#;
    let mut show: super::Show = serde_json::from_str(legacy).unwrap();
    assert_eq!(show.fit, crate::display::Fit::Contain);
    assert_eq!(show.ratio, 0);
    show.fit = crate::display::Fit::Fill;
    show.ratio = 4;
    let file = serde_json::to_vec(&show).unwrap();
    let restored: super::Show = serde_json::from_slice(&file).unwrap();
    assert_eq!(restored.fit, show.fit);
    assert_eq!(restored.ratio, show.ratio);
}
#[test]
fn ordered_go_and_reopen() {
    let ctx = Context::default();
    let mut app = Console::new(&ctx);
    app.add_title("开场".into());
    app.add_title("闭幕".into());
    app.cue(5);
    app.go();
    assert_eq!((app.playout.bus.program, app.playout.bus.preview), (5, 6));
    app.reorder(6, 5);
    assert_eq!(app.catalog.loaded()[0].id, 6);
    assert_eq!(app.playout.bus.program, 5);
    let show = Show {
        hall: Default::default(),
        version: 1,
        entries: vec![
            Entry::Title("1".into()),
            Entry::Builtin(0),
            Entry::Title("2".into()),
        ],
        levels: [0.4; 3],
        duration: 800,
        fit: Default::default(),
        ratio: 0,
        fps: None,
        out_height: 0,
        workspace: Default::default(),
        cues: Vec::new(),
        inputs: vec![InputOptions {
            resume: Some(true),
            gain: None,
            fit: Some(crate::display::Fit::Fill),
            muted: true,
            repeat: true,
        }],
    };
    let data = serde_json::to_vec(&show).unwrap();
    open(
        &mut app,
        &ctx,
        serde_json::from_slice(&data).unwrap(),
        "test",
    );
    assert_eq!(app.playout.bus.program, 0);
    assert_eq!(app.catalog.loaded()[1].id, 0);
    assert_eq!(app.catalog.loaded()[2].caption, "2");
    assert_eq!(app.audio.levels, [0.4; 3]);
    assert_eq!(app.playout.duration, 800);
    let first = app.catalog.loaded()[0].id;
    assert!(app.controls.muted.contains(&first));
    assert_eq!(app.controls.resume.get(&first), Some(&true));
    assert_eq!(app.snapshot().inputs[0].resume, Some(true));
    let old: InputOptions = serde_json::from_str(r#"{"muted":false,"repeat":true}"#).unwrap();
    assert_eq!(old.resume, None);
    assert!(app.controls.repeat.contains(&first));
    assert_eq!(app.controls.fit[&first], crate::display::Fit::Fill);
}
