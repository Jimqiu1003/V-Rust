//! No audience window or playback device. Render the record-only child on a D3D11 offscreen surface.
use super::*;
use crate::{Fx, TakeResult};
use std::path::PathBuf;
use std::thread;
fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("VRUST_AUDIT_DIR").unwrap())
}
fn target(name: &str) -> PathBuf {
    let path = home().join(name);
    assert!(!path.exists(), "use a fresh test directory");
    path
}
struct Offscreen {
    ctx: Context,
    views: Rc<RefCell<Children>>,
    app: Console,
    gpu: Renderer,
    surface: Surface,
    link: Connection,
    readbacks: capture::Readbacks,
}
impl Offscreen {
    fn new() -> Self {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        let views = Rc::new(RefCell::new(Children::default()));
        let v = views.clone();
        Context::set_immediate_viewport_renderer(move |ctx, view| {
            assert!(
                view.ids.this == record()
                    || view.ids.this == ViewportId::from_hash_of("input-monitor")
            );
            v.borrow_mut().render(ctx, view);
        });
        let gpu = Renderer::new().unwrap();
        let link = Connection::install(gpu.device());
        // Refuse to create snapshots or test recordings in the operator profile.
        let profile = home().join("profile");
        for variable in ["APPDATA", "LOCALAPPDATA"] {
            assert_eq!(PathBuf::from(std::env::var_os(variable).unwrap()), profile);
        }
        let mut app = Console::new_with_audio(&ctx, Some(crate::audio::Audio::disconnected()));
        app.prefs.master_device = None;
        app.keys = crate::keys::Keys::default();
        assert!(
            !app.audience.active() && app.audience.target().is_none() && !app.audio.available()
        );
        let surface = Surface::offscreen(&gpu.device(), record_size()).unwrap();
        Self {
            ctx,
            views,
            app,
            gpu,
            surface,
            link,
            readbacks: Default::default(),
        }
    }
    fn draw(&mut self) {
        self.draw_with(vec![], Modifiers::NONE);
    }
    fn draw_with(&mut self, events: Vec<Event>, modifiers: Modifiers) {
        assert!(!self.app.audience.active() && self.app.audience.target().is_none());
        let mut views = self.views.borrow_mut();
        views.inputs.insert(
            ROOT,
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1340., 810.))),
                max_texture_side: Some(16384),
                events,
                modifiers,
                ..Default::default()
            },
        );
        let (raw, emergency) = views.take_root_input(&self.app.keys, self.app.audience.controller);
        drop(views);
        let root = self
            .ctx
            .run(raw, |ctx| self.app.update_with_emergency(ctx, emergency));
        let mut list = std::mem::take(&mut self.views.borrow_mut().outputs);
        list.push((ROOT, ViewportBuilder::default(), root));
        let gpu_frames = self.link.pending();
        let mut release = Vec::new();
        for (_, _, out) in &mut list {
            for (id, delta) in out.textures_delta.set.drain(..) {
                if !gpu_frames.contains_key(&id) {
                    self.gpu.upload(id, &delta).unwrap();
                }
            }
            release.append(&mut out.textures_delta.free);
        }
        for (id, f) in gpu_frames.drain() {
            self.gpu.bind_video(id, f).unwrap();
        }
        if let Some((_, _, out)) = list.into_iter().rev().find(|(id, _, _)| *id == record()) {
            let force = self
                .app
                .studio
                .session
                .as_ref()
                .is_some_and(|s| s.awaits_first_picture());
            let size = record_size().map(|n| n as usize);
            let jobs = self.ctx.tessellate(out.shapes, out.pixels_per_point);
            let active = self
                .app
                .studio
                .session
                .as_ref()
                .and_then(|s| s.capture_mode(size));
            let tx = self.app.capture_sender(size);
            let changed = self
                .gpu
                .draw(&mut self.surface, out.pixels_per_point, jobs, force)
                .unwrap();
            let replaced = self
                .readbacks
                .submit(
                    &self.surface,
                    active,
                    changed,
                    tx,
                    &mut self.app.studio.render,
                )
                .unwrap();
            if replaced {
                self.app.studio.session.as_mut().unwrap().note_replacement();
            }
        }
        for id in release {
            self.gpu.free(id)
        }
    }
    fn drive_for(&mut self, ms: u64) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(ms) {
            self.draw();
            thread::sleep(Duration::from_millis(5));
        }
    }
    fn drain(&mut self) {
        let t = Instant::now();
        while self.app.studio.session.is_some() {
            self.draw();
            thread::sleep(Duration::from_millis(10));
            assert!(t.elapsed() < Duration::from_secs(30));
        }
        assert!(
            self.app
                .studio
                .last_delivery
                .as_ref()
                .is_some_and(|d| d.complete()),
            "{}",
            self.app.studio.result
        );
    }
}
#[test]
#[ignore = "isolated profile, D3D11 and FFmpeg; run scripts/check-offscreen.ps1"]
fn audit_record_only_program_pixels_on_project_open() {
    let mut d = Offscreen::new();
    let clean = d.app.snapshot();
    d.app.toggle_plates();
    d.app.cue(2);
    assert_eq!(d.app.take(Fx::Cut), TakeResult::Executed);
    d.app.playout.bus.mute();
    d.draw();
    d.app.studio.fps = Some(crate::media::Fps::new(30, 1));
    let receive = d.app.deferred_open(clean);
    d.app.start_encoder(Some(target("program_swap.mp4")));
    d.drive_for(740);
    let before = (
        d.app.playout.bus.program,
        d.app.playout.bus.silent(),
        d.app.studio.session.is_some(),
    );
    receive();
    d.drive_for(740);
    let after = (
        d.app.playout.bus.program,
        d.app.playout.bus.silent(),
        d.app.studio.session.is_some(),
    );
    d.app.studio.session.as_mut().unwrap().finish();
    d.drain();
    println!(
        "OBSERVED D3D11 record_only before={before:?} after={after:?} result={}",
        d.app.studio.result
    );
    assert_eq!(before, (2, true, true));
    assert_eq!(
        after, before,
        "PGM/mute changed while the same encoder was running"
    );
}

/// Forty real-time wraps. Verify the resulting program independently with
/// check-sync.py, which decodes both tones as well as the flash timestamps.
#[test]
#[ignore = "isolated profile, D3D11 and FFmpeg; run scripts/check-offscreen.ps1 -LoopCheck"]
fn audit_continuous_loop() {
    let mut d = Offscreen::new();
    let clip = home().join("loop-source.mp4");
    let cfg = crate::benchmark::BenchConfig {
        fps: crate::media::Fps::new(30, 1),
        height: 1080,
        seconds: 120.,
        clip: clip.clone(),
        record: target("loop.mp4"),
        result: target("loop.json"),
        input: Some(clip),
        playback_only: false,
        keep_recording: true,
    };
    let id = d.app.catalog.next_id();
    d.app.controls.repeat.insert(id);
    d.app.init_benchmark(&d.ctx, cfg);
    let start = Instant::now();
    let mut memory = Vec::new();
    while !d.app.exit {
        d.draw();
        let seconds = start.elapsed().as_secs();
        if seconds >= (memory.len() as u64 + 1) * 5 {
            let usage = d.gpu.device().video_memory();
            memory.push([
                seconds,
                usage.map_or(0, |m| m.local),
                usage.map_or(0, |m| m.nonlocal),
            ]);
        }
        thread::sleep(Duration::from_millis(3));
        assert!(seconds < 175);
    }
    std::fs::write(
        target("loop-dxgi.json"),
        serde_json::to_vec(&memory).unwrap(),
    )
    .unwrap();
    let r: crate::benchmark::BenchmarkReport =
        serde_json::from_slice(&std::fs::read(home().join("loop.json")).unwrap()).unwrap();
    let deck = &d.app.playout.decks[1];
    assert!(deck.id == id && deck.looped && deck.repeat);
    let recording = r.recording.unwrap();
    assert!(r.encoder_ok && recording.complete() && recording.audio.software);
    println!(
        "loop gpu={} nv12={} submitted={} dropped={} repeats={} frames={}",
        r.gpu_video,
        r.nv12_upload,
        r.submitted,
        r.dropped,
        r.encoder_repeats,
        recording.written_frames
    );
    assert_eq!(recording.written_frames, 3600);
}

#[test]
#[ignore = "isolated profile, D3D11 and FFmpeg; run scripts/check-offscreen.ps1"]
fn audit_missing_endpoint_benchmark() {
    let mut d = Offscreen::new();
    let cfg = crate::benchmark::BenchConfig {
        fps: crate::media::Fps::new(30, 1),
        height: 720,
        seconds: 2.0,
        clip: home().join("FHD.mp4"),
        record: target("missing_endpoint.mp4"),
        result: target("missing_endpoint.json"),
        input: Some(home().join("FHD.mp4")),
        playback_only: false,
        keep_recording: true,
    };
    d.app.init_benchmark(&d.ctx, cfg);
    let start = Instant::now();
    while !d.app.exit {
        d.draw();
        thread::sleep(Duration::from_millis(3));
        assert!(start.elapsed() < Duration::from_secs(45));
    }
    let r: crate::benchmark::BenchmarkReport =
        serde_json::from_slice(&std::fs::read(home().join("missing_endpoint.json")).unwrap())
            .unwrap();
    let device = d.app.audio.available();
    let source = d.app.catalog.source(5).audio;
    assert!(source && !device && !d.app.playout.bus.silent());
    println!(
        "OBSERVED source_audio={source} device={device} muted={} complete={} grade={} frames={} dropped={} repeats={} bytes={}",
        d.app.playout.bus.silent(),
        r.encoder_ok,
        r.grade,
        r.submitted,
        r.dropped,
        r.encoder_repeats,
        r.recorded_bytes
    );
    let recording = r.recording.expect("delivery must be reported");
    assert!(
        r.encoder_ok
            && recording.complete()
            && recording.audio.required
            && recording.audio.software
    );
    assert!(!r.grade.starts_with('A'), "monitor was offline");
    assert!(recording.written_frames >= 58);
    assert!(d.app.studio.render.readback_reuses > 0);
}

fn keypress(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn start_bars(d: &mut Offscreen, name: &str) -> Instant {
    d.app.toggle_plates();
    d.app.cue(2);
    assert_eq!(d.app.take(Fx::Cut), TakeResult::Executed);
    d.draw();
    d.app.studio.fps = Some(crate::media::Fps::new(30, 1));
    let timer = Instant::now();
    d.app.start_encoder(Some(target(name)));
    d.drive_for(600);
    assert_eq!(d.app.playout.bus.program, 2);
    assert!(!d.app.playout.bus.dark() && !d.app.playout.bus.silent());
    timer
}

#[test]
#[ignore = "isolated profile, D3D11 and FFmpeg; run scripts/check-offscreen.ps1"]
fn audit_record_only_recovery_key() {
    let mut d = Offscreen::new();
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("V-Rust");
    assert!(dir.starts_with(home().join("profile")));
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create_new(dir.join("autosave.vrust")).unwrap();
    serde_json::to_writer(file, &d.app.snapshot()).unwrap();
    let _ = start_bars(&mut d, "recovery_key.mp4");
    d.app.playout.bus.mute();
    d.draw();
    assert!(d.app.playout.bus.silent());
    let mods = Modifiers {
        ctrl: true,
        command: true,
        shift: true,
        ..Default::default()
    };
    d.draw_with(vec![keypress(Key::R, mods)], mods);
    d.drive_for(600);
    let state = (
        d.app.playout.bus.program,
        d.app.playout.bus.silent(),
        d.app.studio.session.is_some(),
    );
    d.app.studio.session.as_mut().unwrap().finish();
    d.drain();
    println!(
        "OBSERVED D3D11 Ctrl+Shift+R before=(2, true, true) after={state:?} name={} result={}",
        d.app.project.name, d.app.studio.result
    );
    assert_eq!(
        state,
        (2, true, true),
        "Recovery must not replace an active recording's program"
    );
}

#[test]
#[ignore = "isolated profile, D3D11 and FFmpeg; run scripts/check-offscreen.ps1"]
fn audit_record_only_f12_across_views() {
    let mut d = Offscreen::new();
    let timer = start_bars(&mut d, "panic_key.mp4");
    d.app.input_action(2, crate::controls::Action::Monitor);
    d.draw();
    assert_eq!(d.app.controls.solo, Some(2));
    let view = ViewportId::from_hash_of("input-monitor");
    let mut raw = RawInput {
        viewport_id: view,
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 360.))),
        events: vec![keypress(Key::F12, Modifiers::NONE)],
        focused: true,
        ..Default::default()
    };
    raw.viewports
        .entry(view)
        .or_default()
        .native_pixels_per_point = Some(1.);
    d.views.borrow_mut().inputs.insert(view, raw);
    let t1 = timer.elapsed().as_millis();
    d.drive_for(600);
    assert!(!d.views.borrow().inputs.contains_key(&view));
    let gate = |app: &Console| {
        (
            app.playout.bus.locked(),
            app.playout.bus.dark(),
            app.playout.bus.silent(),
        )
    };
    let child = gate(&d.app);
    let t2 = timer.elapsed().as_millis();
    d.draw_with(vec![keypress(Key::F12, Modifiers::NONE)], Modifiers::NONE);
    d.drive_for(600);
    let root = gate(&d.app);
    d.app.studio.session.as_mut().unwrap().finish();
    d.drain();
    println!(
        "OBSERVED D3D11 record_only F12 child_at={t1}ms child={child:?} root_at={t2}ms root={root:?} result={}",
        d.app.studio.result
    );
    assert_eq!(root, (true, true, true));
    assert_eq!(
        child, root,
        "The recorded program should black out when the monitor gets F12"
    );
}
