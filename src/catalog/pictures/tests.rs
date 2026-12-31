use super::*;
use crate::{Fx, TakeResult, audio::Audio, controls::Action, project::Jobs};
use std::time::Instant;

fn console(ctx: &Context, limit: usize) -> Console {
    let mut app = Console::new_with_audio(ctx, Some(Audio::disconnected()));
    app.jobs = Jobs::with_budget(
        ctx,
        Budget {
            limit,
            ..Default::default()
        },
    );
    app
}

fn imported(ctx: &Context) -> Console {
    let mut app = console(ctx, 0);
    let files = tempfile::tempdir().unwrap();
    let paths = (0..3)
        .map(|i| {
            let path = files.path().join(format!("img{i}.png"));
            image::RgbaImage::from_pixel(400, 225, image::Rgba([5, 20, 100 + i, 255]))
                .save(&path)
                .unwrap();
            path
        })
        .collect();
    app.enqueue(paths);
    until(ctx, &mut app, |a| a.jobs.busy == 0);
    assert!(app.errors.is_empty());
    assert_eq!(app.catalog.pictures.tiles.len(), 3);
    // All further reads must work with the source directory gone.
    app
}

fn until(ctx: &Context, app: &mut Console, complete: impl Fn(&Console) -> bool) {
    let start = Instant::now();
    while !complete(app) {
        let _ = ctx.run(Default::default(), |ctx| {
            app.events(ctx);
            app.poll_controls(ctx);
        });
        assert!(start.elapsed() < Duration::from_secs(5), "{}", app.note);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn cold_take_never_uses_a_thumbnail_and_releasing_it_preserves_held_handles() {
    let ctx = Context::default();
    let mut app = imported(&ctx);
    app.cue(5);
    assert!(!app.ready());
    assert_eq!(app.take(Fx::Cut), TakeResult::Pending);
    assert_eq!(app.playout.bus.program, 0);
    let tile = app.catalog.thumbnail(5).unwrap().id();
    assert!(app.playout.decks[0].frame.is_none());
    until(&ctx, &mut app, |a| a.ready());
    let held = app.playout.decks[0].frame.clone().unwrap();
    assert_ne!(held.id(), tile);
    assert_eq!(held.size(), [400, 225]);
    app.cue(6);
    until(&ctx, &mut app, |a| a.ready());
    assert!(app.catalog.needs_picture(5));
    assert_eq!(held.size(), [400, 225]);
    assert_eq!(app.take(Fx::Cut), TakeResult::Executed);
    app.cue(7);
    until(&ctx, &mut app, |a| a.ready());
    assert_eq!(app.playout.bus.program, 6);
    assert!(!app.catalog.needs_picture(6));
    app.hall_draft = Some(crate::stage::Layout {
        split: true,
        posters: [Some(5); 2],
        ..app.hall
    });
    until(&ctx, &mut app, |a| !a.catalog.needs_picture(5));
    app.hall = app.hall_draft.take().unwrap();
    app.events(&ctx);
    assert_eq!(
        app.catalog.source(5).poster.as_ref().unwrap().size(),
        [400, 225]
    );
    app.hall.split = false;
    app.events(&ctx);
    assert!(app.catalog.needs_picture(5));
}

#[test]
fn cold_layer_swaps_only_after_ready_and_cannot_return_after_panic() {
    let ctx = Context::default();
    let mut app = imported(&ctx);
    app.input_action(5, Action::Overlay(0));
    until(&ctx, &mut app, |a| a.controls.layers[0].is_some());
    app.input_action(6, Action::Overlay(0));
    assert_eq!(app.controls.layers[0].as_ref().unwrap().id, 5);
    until(&ctx, &mut app, |a| {
        a.controls.layers[0].as_ref().unwrap().id == 6
    });
    assert_eq!(
        app.controls.layers[0]
            .as_ref()
            .unwrap()
            .frame
            .as_ref()
            .unwrap()
            .size(),
        [400, 225]
    );
    app.input_action(7, Action::Overlay(0));
    app.emergency();
    assert!(app.controls.loading_layer[0].is_none());
    app.events(&ctx);
    assert!(app.controls.layers[0].as_ref().is_none_or(|d| d.id != 7));
}

#[test]
fn canceled_load_cannot_replace_newer_preview_and_bad_snapshot_stays_off_air() {
    let ctx = Context::default();
    let mut app = imported(&ctx);
    app.cue(5);
    app.poll_pictures(&ctx, [None; 2], false);
    app.cue(6);
    until(&ctx, &mut app, |a| a.ready());
    assert_eq!(app.playout.decks[0].id, 6);
    assert!(app.catalog.needs_picture(5));
    app.catalog.pictures.tiles[&7]
        .data
        .file
        .set_len(10)
        .unwrap();
    app.input_action(7, Action::Take(Fx::Cut));
    until(&ctx, &mut app, |a| {
        a.catalog.get(7).is_some_and(|s| s.offline)
    });
    assert!(!app.ready());
    assert_eq!(app.playout.bus.program, 0);
    assert!(app.controls.queued.is_none());
    assert_eq!(app.errors.len(), 1);
    assert!(app.playout.decks[0].frame.is_none());
}

#[test]
fn snapshot_keeps_premultiplied_pixels_and_rejects_corruption() {
    let img = ColorImage::from_rgba_unmultiplied([2, 1], &[42, 90, 255, 120, 230, 1, 145, 0]);
    let mut snap = Snapshot::save(&img).unwrap();
    assert_eq!(snap.read().unwrap(), img);
    assert_eq!(snap.read().unwrap(), img);
    snap.file.rewind().unwrap();
    snap.file.write_all(&[0; 8]).unwrap();
    assert!(snap.read().is_err());
}

#[test]
fn full_tmp_volume_does_not_consume_the_recording_margin() {
    let g = 1024 * 1024 * 1024;
    assert!(!room_for_snapshot(g, 1));
    assert!(!room_for_snapshot(0, usize::MAX));
    assert!(room_for_snapshot(g + 8192, 8192));
}

#[test]
fn hot_reservations_follow_imports_and_automatically_return_to_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one.png");
    image::RgbImage::new(8, 4).save(&path).unwrap();
    let p = media::probe(path).unwrap();
    let budget = Budget {
        limit: 128,
        ..Default::default()
    };
    let first = budget.prepare(&p);
    assert!(matches!(first, Some(Backing::Hot(_))));
    assert!(matches!(budget.prepare(&p), Some(Backing::Cold(_))));
    drop(first);
    assert!(matches!(budget.prepare(&p), Some(Backing::Hot(_))));
    assert_eq!(budget.used.load(Relaxed), 0);
}

#[test]
#[ignore = "DXGI, 32 synthetic 1080p pictures and 180 MiB temporary storage"]
fn resident_vs_paged_d3d11() {
    use eframe::egui::{
        ClippedPrimitive, Rect,
        epaint::{Mesh, Primitive},
        pos2,
    };
    use stage_gpu::{Renderer, Surface};
    let dir = tempfile::tempdir().unwrap();
    // One-pixel detail disappears in the library thumbnail.
    let rgb = |id: u8, x: u32, y: u32| {
        [
            if (x + y).is_multiple_of(2) { 255 } else { 0 },
            id,
            255 - id,
        ]
    };
    let paths: Vec<_> = (5u8..37u8)
        .map(|id| {
            let path = dir.path().join(format!("image-{id}.png"));
            image::RgbImage::from_fn(1920, 1080, |x, y| image::Rgb(rgb(id, x, y)))
                .save(&path)
                .unwrap();
            path
        })
        .collect();

    for limit in [usize::MAX, HOT_BYTES, HOT_BYTES, usize::MAX] {
        let ctx = Context::default();
        let mut app = console(&ctx, limit);
        let mut renderer = Renderer::new().unwrap();
        let gpu = renderer.device();
        let mut target = Surface::offscreen(&gpu, [1920, 1080]).unwrap();
        let pump = |app: &mut Console, renderer: &mut Renderer| {
            let out = ctx.run(Default::default(), |ctx| app.events(ctx));
            for (id, delta) in out.textures_delta.set {
                renderer.upload(id, &delta).unwrap();
            }
            for id in out.textures_delta.free {
                renderer.free(id);
            }
        };
        pump(&mut app, &mut renderer);
        renderer.draw(&mut target, 1., Vec::new(), true).unwrap();
        target.read().unwrap();
        let start_mem = gpu.video_memory().unwrap().local;
        let t0 = Instant::now();
        app.enqueue(paths.clone());
        while app.jobs.busy > 0 {
            pump(&mut app, &mut renderer);
            assert!(t0.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(1));
        }
        let import = t0.elapsed().as_millis();
        assert!(app.errors.is_empty(), "{:?}", app.errors);
        assert_eq!(app.catalog.loaded().len(), paths.len());
        renderer.draw(&mut target, 1., Vec::new(), true).unwrap();
        target.read().unwrap();
        let local = gpu.video_memory().unwrap().local;
        let count = app.catalog.pictures.tiles.len();
        let disk: u64 = app
            .catalog
            .pictures
            .tiles
            .values()
            .map(|t| t.data.file.metadata().unwrap().len())
            .sum();
        assert_eq!(count, if limit == HOT_BYTES { 20 } else { 0 });
        let mut waits = vec![];
        let mut usage = vec![];
        let mut live_frames = vec![];
        for id in (17..37).rev().cycle().take(60) {
            let t = Instant::now();
            app.cue(id);
            while !app.ready() {
                pump(&mut app, &mut renderer);
                assert!(t.elapsed() < Duration::from_secs(5));
                if !app.ready() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            waits.push(t.elapsed().as_micros());
            let tex = app.playout.decks[0].frame.as_ref().unwrap();
            assert_eq!(tex.size(), [1920, 1080]);
            let rect = Rect::from_min_max(pos2(0., 0.), pos2(1920., 1080.));
            let mut mesh = Mesh::with_texture(tex.id());
            mesh.add_rect_with_uv(
                rect,
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                Color32::WHITE,
            );
            let draw = ClippedPrimitive {
                clip_rect: rect,
                primitive: Primitive::Mesh(mesh),
            };
            renderer.draw(&mut target, 1., vec![draw], true).unwrap();
            let out = target.read().unwrap();
            let full = ctx
                .tex_manager()
                .read()
                .allocated()
                .filter(|(_, m)| m.size == [1920, 1080])
                .count();
            assert!(
                full <= if limit == HOT_BYTES { 13 } else { 32 },
                "still holding {full} full-size textures"
            );
            if waits.len() % 10 == 0 {
                usage.push(gpu.video_memory().unwrap().local);
                live_frames.push(full);
            }
            for (i, pixel) in out.pixels.iter().enumerate() {
                let [r, g, b] = rgb(id as u8, (i % 1920) as u32, (i / 1920) as u32);
                assert_eq!(pixel.to_array(), [r, g, b, 255], "source {id} pixel {i}");
            }
        }
        waits.sort();
        println!("frames={live_frames:?} usage={usage:?}");
        println!(
            "residency gpu={:?} cold={count} import_ms={import} temp_bytes={disk} dxgi_start={start_mem} dxgi_idle={local} dxgi_end={} restore_us={waits:?}",
            gpu.name().unwrap(),
            gpu.video_memory().unwrap().local
        );
        assert!(!app.audience.active());
    }
}
