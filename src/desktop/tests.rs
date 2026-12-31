use super::*;
use crate::{
    Fx, TakeResult,
    controls::Action as InputAction,
    encoder::Session,
    keys::{Action, Binding, Keys},
};

fn key_event(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers,
    }
}

fn pressed(key: Key) -> Event {
    key_event(key, true, Modifiers::NONE)
}

fn input(id: ViewportId, events: Vec<Event>) -> RawInput {
    let mut raw = RawInput {
        viewport_id: id,
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1340., 810.))),
        events,
        focused: true,
        ..Default::default()
    };
    raw.viewports.entry(id).or_default().native_pixels_per_point = Some(1.);
    raw
}

fn console(ctx: &Context) -> Console {
    let mut app = Console::new_with_audio(ctx, Some(crate::Audio::disconnected()));
    app.keys = Keys::default();
    app.add_title("PGM".into());
    app.add_title("PVW".into());
    app.cue(5);
    assert_eq!(app.take(Fx::Cut), TakeResult::Executed);
    app.playout.last_take = None;
    app.cue(6);
    assert_eq!((app.playout.bus.program, app.playout.bus.preview), (5, 6));
    app
}

fn assert_emergency(app: &Console) {
    assert!(app.playout.bus.locked() && app.playout.bus.dark() && app.playout.bus.silent());
    assert_eq!(app.playout.manual, 0.);
    assert!(app.capturing.is_none());
    assert_eq!(app.playout.bus.program, 5);
}

#[test]
fn focused_solo_beats_root_cut_on_both_hosts_and_escape_still_closes() {
    for aggregate in [false, true] {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        let views = Rc::new(RefCell::new(Children::default()));
        let children = Rc::downgrade(&views);
        let solo = ViewportId::from_hash_of("input-monitor");
        Context::set_immediate_viewport_renderer(move |ctx, view| {
            assert_eq!(view.ids.this, solo);
            children.upgrade().unwrap().borrow_mut().render(ctx, view);
        });
        let mut app = console(&ctx);
        app.input_action(5, InputAction::Monitor);
        assert_eq!(app.controls.solo, Some(5));
        let frame = |app: &mut Console, root, child| {
            assert!(!app.audience.active() && app.studio.session.is_none());
            let mut queue = views.borrow_mut();
            queue.outputs.clear();
            queue.inputs.insert(solo, input(solo, child));
            let (raw, emergency) = if aggregate {
                queue.inputs.insert(ROOT, input(ROOT, root));
                queue.take_root_input(&app.keys, app.audience.controller)
            } else {
                // eframe delivers the focused window's events only to its
                // immediate callback. The root has no child RawInput.
                (input(ROOT, root), false)
            };
            drop(queue);
            let _ = ctx.run(raw, |ctx| app.update_with_emergency(ctx, emergency));
            let views = views.borrow();
            let out = &views.outputs.last().expect("monitor was rendered").2;
            out.shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Mesh(_)))
        };
        assert!(frame(&mut app, vec![], vec![]));
        assert!(app.can_fire());
        assert!(!frame(
            &mut app,
            vec![pressed(Key::F9)],
            vec![pressed(Key::F12)]
        ));
        assert_emergency(&app);
        frame(&mut app, vec![], vec![pressed(Key::Escape)]);
        assert!(app.controls.solo.is_none());
    }
}

#[test]
fn root_and_stage_emergency_cancel_rebinding_and_suppress_the_picture() {
    for id in [ROOT, stage(), record()] {
        let ctx = Context::default();
        let mut app = console(&ctx);
        app.dialog = crate::Dialog::Help;
        app.capturing = Some(Action::Cut);
        app.playout.manual = 0.6;
        let raw = input(id, vec![pressed(Key::F12)]);
        let out = ctx.run(raw, |ctx| {
            if id == ROOT {
                app.update_console(ctx);
            } else {
                app.stage_viewport(ctx);
            }
        });
        assert_emergency(&app);
        if id != ROOT {
            assert!(
                !out.shapes
                    .iter()
                    .any(|s| matches!(&s.shape, Shape::Mesh(_) | Shape::Text(_)))
            );
        }
    }
}

#[test]
fn custom_chord_uses_press_modifiers_and_restore_keeps_manual_overrides() {
    let ctx = Context::default();
    let mut app = console(&ctx);
    app.keys.set(
        Action::Emergency,
        Binding {
            key: "E".into(),
            ctrl: true,
            shift: false,
        },
    );
    app.playout.bus.mute();
    let tap = vec![pressed(Key::E), key_event(Key::E, false, Modifiers::NONE)];
    let _ = ctx.run(input(stage(), tap), |ctx| app.stage_viewport(ctx));
    assert!(!app.playout.bus.locked());
    // The operator let go of Ctrl before this paint. The key-down still
    // carries the matching modifier although RawInput.modifiers is empty.
    let chord = key_event(Key::E, true, Modifiers::CTRL);
    let _ = ctx.run(input(stage(), vec![chord]), |ctx| app.stage_viewport(ctx));
    assert_emergency(&app);
    app.playout.bus.restore();
    assert!(!app.playout.bus.locked() && !app.playout.bus.dark() && app.playout.bus.silent());
    app.playout.bus.mute();
    app.playout.bus.black();
    let _ = ctx.run(input(ROOT, vec![pressed(Key::F12)]), |ctx| {
        app.update_console(ctx)
    });
    assert_emergency(&app);
    app.playout.bus.restore();
    assert!(!app.playout.bus.locked() && app.playout.bus.dark() && !app.playout.bus.silent());
}

// Only the egui paint callback is executed. No native viewport is created,
// no display enumeration is requested and no encoder thread is started.
fn simulated_screen(device: u16) -> crate::display::Screen {
    crate::display::Screen {
        bounds: [1920, 0, 1920, 1080],
        device: [device; 32],
        primary: false,
    }
}

fn shows(out: &FullOutput, id: TextureId) -> bool {
    out.shapes
        .iter()
        .any(|s| matches!(&s.shape, Shape::Mesh(mesh) if mesh.texture_id == id))
}

fn captures(out: &FullOutput) -> bool {
    out.shapes
        .iter()
        .any(|s| matches!(&s.shape, Shape::Callback(_)))
}

#[test]
fn logical_size_change_preserves_program_but_physical_loss_requires_confirmation() {
    let ctx = Context::default();
    let mut app = console(&ctx);
    let screen = simulated_screen(2);
    app.select_target(screen);
    let pgm = app.playout.decks[1].picture().unwrap().id();
    for root_size in [vec2(1340., 810.), vec2(780., 392.)] {
        let zoom = crate::layout::workspace_zoom(root_size);
        let mut raw = input(stage(), vec![]);
        let logical = vec2(1920., 1080.) / zoom;
        raw.viewports.get_mut(&stage()).unwrap().monitor_size = Some(logical);
        common_scale(&mut raw, 1.);
        let out = ctx.run(raw, |ctx| app.stage_viewport(ctx));
        assert!(shows(&out, pgm));
        assert!(app.audience.confirmed() && !app.audience.identifying() && app.stage_can_capture());
        assert_eq!(app.audience.target(), Some(screen));
    }
    app.interrupt_output();
    assert!(!app.audience.confirmed() && !app.audience.active() && app.audience.target().is_none());
    app.select_target(simulated_screen(3));
    assert!(app.audience.identifying() && !app.stage_can_capture());
    let card = ctx.run(input(stage(), vec![pressed(Key::Enter)]), |ctx| {
        app.stage_viewport(ctx)
    });
    assert!(!shows(&card, pgm));
    assert!(app.stage_can_capture());
    let program = ctx.run(input(stage(), vec![]), |ctx| app.stage_viewport(ctx));
    assert!(shows(&program, pgm));
}

#[test]
fn recording_requires_an_authorized_program_route_when_output_is_open() {
    let ctx = Context::default();
    let mut app = console(&ctx);
    app.audience.simulated = true;
    assert!(!app.stage_can_capture(), "missing destination");
    app.select_target(simulated_screen(2));
    for (armed, identify, preview, allowed) in [
        (false, false, false, false),
        (false, true, false, false),
        (true, true, false, false),
        (true, false, true, false),
        (true, false, false, true),
    ] {
        app.audience.test_gate(armed, identify);
        app.controls.preview_out = preview;
        assert_eq!(app.stage_can_capture(), allowed);
    }
}

#[test]
fn recording_rejects_identification_and_stops_before_a_non_program_frame() {
    for live in [false, true] {
        let ctx = Context::default();
        let mut app = console(&ctx);
        app.select_target(simulated_screen(2));
        app.studio.session = Some(Session::fixture(live));
        app.toggle_identify();
        assert!(app.audience.confirmed() && !app.audience.identifying() && app.stage_can_capture());
        // Even a conflicting state injected outside the menu fails closed
        // before any draw, viewport creation, or capture callback.
        app.audience.test_gate(false, true);
        app.stage(&ctx);
        assert!(!app.audience.active() && !app.audience.confirmed());
        let session = app.studio.session.as_ref().unwrap();
        assert!(session.is_stopping());
        app.stage(&ctx);
        assert_eq!(app.studio.stage_pixels, Vec2::ZERO);
    }
}

#[test]
fn recording_paint_includes_emergency_black_but_excludes_identification() {
    let ctx = Context::default();
    let mut app = console(&ctx);
    app.select_target(simulated_screen(2));
    app.studio.session = Some(Session::fixture(false));
    // Exercise the final paint boundary independently of the earlier guard.
    app.audience.test_gate(false, true);
    let card = ctx.run(input(stage(), vec![]), |ctx| app.stage_viewport(ctx));
    assert!(!captures(&card));
    assert!(app.studio.session.as_ref().unwrap().awaits_first_picture());
    app.audience.test_gate(true, false);
    let black = ctx.run(input(stage(), vec![pressed(Key::F12)]), |ctx| {
        app.stage_viewport(ctx)
    });
    assert_emergency(&app);
    assert!(captures(&black));
    assert!(!shows(&black, app.playout.decks[1].picture().unwrap().id()));
    assert!(!app.studio.session.as_ref().unwrap().is_stopping());
}

#[test]
fn record_only_captures_program_even_if_a_closed_display_used_preview() {
    let ctx = Context::default();
    let mut app = console(&ctx);
    // Text titles reuse their background. Give PVW its own texture to make
    // the two feeds distinguishable at the paint boundary.
    app.playout.decks[0].frame = Some(ctx.load_texture(
        "preview-only",
        ColorImage::new([2, 2], Color32::GREEN),
        TextureOptions::LINEAR,
    ));
    let pgm = app.playout.decks[1].picture().unwrap().id();
    let pvw = app.playout.decks[0].picture().unwrap().id();
    assert_ne!(pgm, pvw);
    app.controls.preview_out = true;
    app.select_target(simulated_screen(2));
    assert!(!app.stage_can_capture());
    let preview = ctx.run(input(stage(), vec![]), |ctx| app.stage_viewport(ctx));
    assert!(shows(&preview, pvw) && !shows(&preview, pgm));
    app.close_output();
    app.studio.session = Some(Session::fixture(false));
    assert!(app.stage_can_capture());
    let out = ctx.run(input(record(), vec![]), |ctx| app.stage_viewport(ctx));
    assert!(shows(&out, pgm) && !shows(&out, pvw));
    assert!(captures(&out));
}

#[test]
fn desktop_coalesces_child_emergencies_and_leaves_other_events_local() {
    let mut keys = Keys::default();
    keys.set(
        Action::Emergency,
        Binding {
            key: "E".into(),
            ctrl: true,
            shift: false,
        },
    );
    let solo = ViewportId::from_hash_of("input-monitor");
    let mut children = Children::default();
    let escape = pressed(Key::Escape);
    let release = key_event(Key::F12, false, Modifiers::NONE);
    let take = pressed(Key::F9);
    let custom = key_event(Key::E, true, Modifiers::CTRL);
    let panic = key_event(Key::F12, true, Modifiers::SHIFT);
    for (id, event) in [(solo, panic.clone()), (stage(), custom), (record(), panic)] {
        children
            .inputs
            .insert(ROOT, input(ROOT, vec![take.clone()]));
        children.inputs.insert(
            id,
            input(
                id,
                vec![event, escape.clone(), release.clone(), pressed(Key::E)],
            ),
        );
        let (root, emergency) = children.take_root_input(&keys, 0);
        assert!(emergency);
        assert_eq!(root.events.as_slice(), std::slice::from_ref(&take));
        assert_eq!(
            children.inputs[&id].events,
            [escape.clone(), release.clone(), pressed(Key::E)]
        );
        children.inputs.insert(ROOT, input(ROOT, vec![]));
        assert!(!children.take_root_input(&keys, 0).1);
    }
}

#[test]
fn video_memory_samples_are_throttled_and_keep_independent_peaks() {
    let mut stats: RenderStats = serde_json::from_str("{}").unwrap();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    stats.sample_video_memory(start, || None);
    stats.sample_video_memory(at(249), || panic!("unsupported adapter polled every frame"));
    assert_eq!(stats.video_memory_samples, 0);
    stats.sample_video_memory(at(250), || {
        Some(stage_gpu::VideoMemory {
            local: 150,
            nonlocal: 5,
            budget: 200,
        })
    });
    stats.sample_video_memory(at(499), || panic!("unthrottled video memory sampling"));
    stats.sample_video_memory(at(500), || {
        Some(stage_gpu::VideoMemory {
            local: 110,
            nonlocal: 10,
            budget: 180,
        })
    });
    assert_eq!(stats.video_memory_samples, 2);
    assert_eq!(stats.local_peak_bytes, 150);
    assert_eq!(stats.nonlocal_peak_bytes, 10);
    assert_eq!(stats.local_budget_bytes, 180);
    stats.reset();
    assert_eq!(stats.video_memory_samples, 0);
    assert_eq!(stats.local_peak_bytes, 0);
    assert!(stats.last_memory_query.is_none());
}

#[test]
fn lost_display_requires_confirmation_on_a_connected_target() {
    let mut route = Audience::default();
    route.select(simulated_screen(2));
    assert!(route.active() && route.confirmed());
    route.detach(true);
    route.confirm();
    assert!(!route.active() && !route.confirmed());
    route.select(simulated_screen(3));
    assert!(route.identifying() && !route.confirmed());
    route.detach(false);
    route.select(simulated_screen(3));
    assert!(route.identifying());
    route.confirm();
    assert!(route.confirmed() && !route.identifying());
}

#[test]
fn benchmark_counts_active_scheduling_before_the_console_becomes_idle() {
    let mut stats: RenderStats = serde_json::from_str("{}").unwrap();
    assert_eq!(stats.scheduled_stage_draws, 0);
    stats.multimedia_scheduling = true;
    stats.record_submission(Duration::from_micros(1400));
    stats.record_submission(Duration::from_micros(35300));
    stats.multimedia_scheduling = false;
    stats.record_submission(Duration::from_micros(68200));
    assert_eq!(stats.scheduled_stage_draws, 2);
    assert_eq!(stats.stage_elapsed_us, [1400, 35300, 68200]);
    stats.stage_elapsed_us.resize(16_384, 0);
    stats.multimedia_scheduling = true;
    stats.record_submission(Duration::from_secs(600));
    assert_eq!(stats.stage_elapsed_us.len(), 16_384);
    assert_eq!(stats.scheduled_stage_draws, 2);
    stats.reset();
    assert_eq!(stats.scheduled_stage_draws, 0);
    assert!(stats.stage_elapsed_us.is_empty());
}
