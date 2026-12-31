use super::*;
use egui::{
    ClippedPrimitive, Color32, Rect, TextureOptions,
    epaint::{ImageDelta, Mesh, Primitive},
    pos2,
};

#[test]
fn adapter_choice_respects_battery_and_explicit_system_mode() {
    assert!(!prefer_high_performance(None, false));
    assert!(prefer_high_performance(None, true));
    assert!(!prefer_high_performance(Some("system"), true));
    assert!(prefer_high_performance(Some("high"), false));
    assert!(!prefer_high_performance(Some("unexpected"), false));
}

fn quad(id: u64, clip: f32, alpha: u8) -> ClippedPrimitive {
    let mut mesh = Mesh::with_texture(TextureId::Managed(id));
    let r = Rect::from_min_max(pos2(0., 0.), pos2(64., 36.));
    mesh.add_rect_with_uv(
        r,
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        Color32::WHITE.gamma_multiply(f32::from(alpha) / 255.),
    );
    ClippedPrimitive {
        clip_rect: Rect::from_min_max(pos2(0., 0.), pos2(clip, 36.)),
        primitive: Primitive::Mesh(mesh),
    }
}

#[test]
fn invalid_or_skipped_draws_do_not_poison_the_next_scene() {
    let mut r = Renderer::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
    let mut screen = Surface::offscreen(&r.device(), [16, 16]).unwrap();
    let id = TextureId::Managed(1);
    r.upload(
        id,
        &ImageDelta::full(
            ColorImage::new([2, 2], Color32::RED),
            TextureOptions::LINEAR,
        ),
    )
    .unwrap();
    let valid = || vec![quad(1, 16., 255)];
    assert!(r.draw(&mut screen, 1., valid(), false).unwrap());
    let first = screen.read().unwrap().pixels;
    for _ in 0..3 {
        assert!(!r.draw(&mut screen, 1., valid(), false).unwrap());
        assert!(
            r.draw(
                &mut screen,
                1.,
                vec![quad(1, 16., 255), quad(2, 16., 255)],
                false
            )
            .is_err()
        );
        assert!(r.draw(&mut screen, f32::NAN, valid(), false).is_err());
        assert!(!r.draw(&mut screen, 1., valid(), false).unwrap());
        assert_eq!(screen.read().unwrap().pixels, first);
        assert!(r.draw(&mut screen, 1., valid(), true).unwrap());
    }
    r.upload(
        id,
        &ImageDelta::full(
            ColorImage::new([2, 2], Color32::BLUE),
            TextureOptions::LINEAR,
        ),
    )
    .unwrap();
    assert!(r.draw(&mut screen, 1., valid(), false).unwrap());
    assert_ne!(screen.read().unwrap().pixels, first);
}

#[test]
fn deferred_capture_survives_redraw_resize_and_worker_handoff() {
    let mut r = Renderer::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
    let mut screen = Surface::offscreen(&r.device(), [63, 35]).unwrap();
    let mut spare = None;
    for (size, color) in [
        ([63, 35], Color32::RED),
        ([63, 35], Color32::GREEN),
        ([64, 36], Color32::BLUE),
        ([59, 33], Color32::WHITE),
    ] {
        screen.resize(size).unwrap();
        r.upload(
            TextureId::Managed(1),
            &ImageDelta::full(ColorImage::new([3, 3], color), TextureOptions::LINEAR),
        )
        .unwrap();
        r.draw(&mut screen, 1., vec![quad(1, 42., 179)], true)
            .unwrap();
        let snapshot = screen.enqueue_readback(spare).unwrap();
        let expected = screen.read().unwrap();
        r.draw(&mut screen, 1., Vec::new(), true).unwrap();
        assert_ne!(screen.read().unwrap().pixels, expected.pixels);
        spare = Some(
            std::thread::spawn(move || {
                assert_eq!(snapshot.size(), expected.size);
                let mut bytes = Vec::new();
                let expected: &[u8] = bytemuck::cast_slice(&expected.pixels);
                for _ in 0..2 {
                    snapshot
                        .with_rgba(&mut bytes, |pixels| {
                            assert_eq!(pixels, expected);
                            assert!(snapshot.with_rgba(&mut Vec::new(), |_| ()).is_err());
                        })
                        .unwrap();
                }
                snapshot
            })
            .join()
            .unwrap(),
        );
    }
}

#[test]
fn adjacent_textured_quads_keep_clipping_blend_order_and_fractional_dpi() {
    let mut r = Renderer::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
    for key in [1, 2] {
        r.upload(
            TextureId::Managed(key),
            &ImageDelta::full(
                ColorImage::new([1, 1], Color32::WHITE),
                TextureOptions::LINEAR,
            ),
        )
        .unwrap();
    }
    for scale in [1., 1.25, 2.] {
        let mut target = Surface::offscreen(&r.device(), [128, 72]).unwrap();
        let jobs = |distinct: bool| {
            let mut list = Vec::new();
            for i in 0..4 {
                let mut m = Mesh::with_texture(TextureId::Managed(if distinct && i % 2 == 1 {
                    2
                } else {
                    1
                }));
                let mut b = Rect::from_min_max(pos2(3. + i as f32 * 6., 3.), pos2(41., 33.));
                let mut clip = b.expand(1.);
                if i == 3 {
                    clip.max.x = 25.;
                    b.max.x = 55.;
                }
                let color = [
                    Color32::RED,
                    Color32::GREEN.gamma_multiply(0.45),
                    Color32::BLUE.gamma_multiply(0.2),
                    Color32::WHITE,
                ][i];
                m.add_rect_with_uv(b, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), color);
                list.push(ClippedPrimitive {
                    clip_rect: clip,
                    primitive: Primitive::Mesh(m),
                });
            }
            list
        };
        r.draw(&mut target, scale, jobs(true), true).unwrap();
        let reference = target.read().unwrap();
        assert_eq!(r.batch_count(), 4);
        r.draw(&mut target, scale, jobs(false), true).unwrap();
        let combined = target.read().unwrap();
        assert_eq!(r.batch_count(), 2);
        assert_eq!(reference.pixels, combined.pixels);
        assert_eq!(
            combined[((23. * scale) as usize, (8. * scale) as usize)],
            Color32::WHITE
        );
        assert_eq!(
            combined[((48. * scale) as usize, (8. * scale) as usize)],
            Color32::BLACK
        );
    }
}

#[test]
fn geometry_is_local_to_the_view_and_rebinds_fresh_pixels() {
    let mut r = Renderer::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
    let mut pgm = Surface::offscreen(&r.device(), [64, 36]).unwrap();
    let mut ui = Surface::offscreen(&r.device(), [96, 54]).unwrap();
    let upload = |r: &mut Renderer, id, color| {
        r.upload(
            TextureId::Managed(id),
            &ImageDelta::full(ColorImage::new([2, 2], color), TextureOptions::LINEAR),
        )
        .unwrap();
    };
    upload(&mut r, 1, Color32::RED);
    upload(&mut r, 2, Color32::BLUE);
    let layers = || vec![quad(1, 64., 255), quad(2, 32., 128)];
    r.draw(&mut pgm, 1., layers(), false).unwrap();
    assert!(!pgm.reused_geometry());
    let frozen = pgm.read().unwrap();
    for i in 0..24 {
        let shade = Color32::from_rgb(i * 10, 255 - i * 8, i * 3);
        upload(&mut r, 1, shade);
        r.draw(&mut ui, 1.5, vec![quad(2, i as f32 + 3., 255)], false)
            .unwrap();
        assert!(!ui.reused_geometry());
        assert!(r.draw(&mut pgm, 1., layers(), false).unwrap());
        assert!(pgm.reused_geometry());
        assert_eq!(r.batch_count(), 2);
        let frame = pgm.read().unwrap();
        assert_eq!(frame[(51, 28)], shade);
        let mut fresh = Surface::offscreen(&r.device(), [64, 36]).unwrap();
        r.draw(&mut fresh, 1., layers(), true).unwrap();
        assert_eq!(fresh.read().unwrap().pixels, frame.pixels);
    }
    assert_eq!(frozen[(51, 28)], Color32::RED);
    assert!(!r.draw(&mut pgm, 1., layers(), false).unwrap());
    assert!(r.draw(&mut pgm, 1., layers(), true).unwrap());
    assert!(pgm.reused_geometry());
    for (id, clip, alpha, scale) in [
        (1, 18., 128, 1.),
        (2, 18., 128, 1.),
        (2, 18., 255, 1.),
        (2, 17., 255, 1.),
        (2, 17., 255, 1.25),
    ] {
        assert!(
            r.draw(&mut pgm, scale, vec![quad(id, clip, alpha)], false)
                .unwrap()
        );
        assert!(!pgm.reused_geometry());
    }
    pgm.resize([96, 54]).unwrap();
    r.draw(&mut pgm, 1.25, vec![quad(2, 17., 255)], false)
        .unwrap();
    assert!(!pgm.reused_geometry());
    assert_eq!(pgm.read().unwrap()[(32, 18)], Color32::BLACK);
}

#[test]
fn layered_pixels_clipping_reuse_and_invalidation() {
    let mut r = Renderer::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
    let mut target = Surface::offscreen(&r.device(), [64, 36]).unwrap();
    let upload = |r: &mut Renderer, id, color| {
        r.upload(
            TextureId::Managed(id),
            &ImageDelta::full(ColorImage::new([2, 2], color), TextureOptions::LINEAR),
        )
        .unwrap()
    };
    upload(&mut r, 1, Color32::RED);
    upload(&mut r, 2, Color32::BLUE);
    let layers = || vec![quad(1, 64., 255), quad(2, 32., 128)];
    assert!(r.draw(&mut target, 1., layers(), false).unwrap());
    let img = target.read().unwrap();
    let mix = img[(8, 8)];
    assert!(
        mix.r().abs_diff(127) <= 1 && mix.b().abs_diff(128) <= 1,
        "{mix:?}"
    );
    assert_eq!(img[(48, 8)], Color32::RED);
    let mut recycled = img.clone();
    let ptr = recycled.pixels.as_ptr();
    assert!(!r.draw(&mut target, 1., layers(), false).unwrap());
    upload(&mut r, 1, Color32::GREEN);
    assert!(r.draw(&mut target, 1., layers(), false).unwrap());
    assert_eq!(target.read().unwrap()[(48, 8)], Color32::GREEN);
    target.read_into(&mut recycled).unwrap();
    assert_eq!(recycled.pixels.as_ptr(), ptr);
    assert_eq!(recycled.pixels, target.read().unwrap().pixels);
    assert_eq!(img[(48, 8)], Color32::RED);
    assert!(r.draw(&mut target, 1., vec![], false).unwrap());
    assert!(
        target
            .read()
            .unwrap()
            .pixels
            .iter()
            .all(|p| *p == Color32::BLACK)
    );
    target.resize([128, 72]).unwrap();
    assert!(r.draw(&mut target, 2., layers(), false).unwrap());
    assert_eq!(target.read().unwrap()[(96, 10)], Color32::GREEN);
    target.read_into(&mut recycled).unwrap();
    assert!(recycled == target.read().unwrap());
    target.resize([63, 35]).unwrap();
    assert!(r.draw(&mut target, 1., layers(), true).unwrap());
    target.read_into(&mut recycled).unwrap();
    assert_eq!(recycled.size, [63, 35]);
    assert_eq!(recycled[(48, 34)], Color32::GREEN);
}

#[test]
#[ignore = "requires local H264 1080p30 fixture and DXGI"]
fn hardware_video() {
    let mut r = Renderer::new().unwrap();
    let gpu = r.device();
    println!("adapter = {}", gpu.name().unwrap());
    let path = std::path::PathBuf::from(std::env::var_os("VRUST_FIXTURE").unwrap())
        .canonicalize()
        .unwrap();
    let mut reader = Reader::open(&gpu, &path, [1920, 1080], false).unwrap();
    let mut target = Surface::offscreen(&gpu, [1920, 1080]).unwrap();
    let mut count = 0;
    let mut origin = None;
    let start = std::time::Instant::now();
    while let Some(frame) = reader.read().unwrap() {
        origin.get_or_insert(frame.timestamp);
        if count < 3 {
            println!("pts {} hd={}", frame.timestamp, frame.hd);
        }
        r.bind_video(TextureId::Managed(2), frame).unwrap();
        r.draw(&mut target, 30., vec![quad(2, 64., 255)], false)
            .unwrap();
        if count == 0 {
            let img = target.read().unwrap();
            println!("first pixels {:?} {:?}", img[(180, 400)], img[(1400, 400)]);
            assert!(img.pixels.iter().any(|p| p.g() > 180));
            assert!(img.pixels.iter().any(|p| p.b() > 180));
        }
        count += 1;
    }
    let _ = target.read().unwrap();
    println!("{} GPU frames in {:?}", count, start.elapsed());
    assert_eq!(count, 90);
    reader.seek(10_000_000).unwrap();
    assert!(reader.read().unwrap().is_some());
    reader.seek(0).unwrap();
    assert_eq!(reader.read().unwrap().unwrap().timestamp, origin.unwrap());
}

#[test]
fn recycled_storage_is_separate_from_live_handles_and_readback() {
    let mut r = Renderer::with_driver(D3D_DRIVER_TYPE_WARP).unwrap();
    let mut target = Surface::offscreen(&r.device(), [24, 16]).unwrap();
    let upload = |r: &mut Renderer, id, color| {
        r.upload(
            TextureId::Managed(id),
            &ImageDelta::full(ColorImage::new([320, 220], color), TextureOptions::LINEAR),
        )
        .unwrap();
    };
    upload(&mut r, 1, Color32::RED);
    r.draw(&mut target, 1., vec![quad(1, 28., 255)], true)
        .unwrap();
    let first = target.enqueue_readback(None).unwrap();
    let expected = target.read().unwrap();
    let ptr = |r: &Renderer, id| match &r.textures[&TextureId::Managed(id)].image {
        Image::Rgba(tex, ..) => tex.clone(),
        _ => panic!("expected color texture"),
    };
    let one = ptr(&r, 1);
    upload(&mut r, 2, Color32::BLUE);
    assert_ne!(one, ptr(&r, 2));
    r.free(TextureId::Managed(1));
    assert!(
        r.draw(&mut target, 1., vec![quad(1, 28., 255)], true)
            .is_err()
    );
    upload(&mut r, 3, Color32::GREEN);
    assert_eq!(one, ptr(&r, 3));
    r.draw(&mut target, 1., vec![quad(3, 28., 255)], true)
        .unwrap();
    assert_ne!(target.read().unwrap().pixels, expected.pixels);
    first
        .with_rgba(&mut Vec::new(), |b| {
            assert_eq!(b, bytemuck::cast_slice::<_, u8>(&expected.pixels))
        })
        .unwrap();
    r.free(TextureId::Managed(3));
    r.spare_rgba.as_mut().unwrap().parked -= std::time::Duration::from_secs(3);
    r.draw(&mut target, 1., vec![quad(2, 28., 255)], true)
        .unwrap();
    assert!(r.spare_rgba.is_none());
}

#[test]
#[ignore = "DXGI mixed-size offscreen texture residency diagnostic"]
fn hardware_video_mixed_size_uploads() {
    let mut r = Renderer::new().unwrap();
    let gpu = r.device();
    let mut surface = Surface::offscreen(&gpu, [64, 64]).unwrap();
    let mut samples = vec![];
    for id in 1..=60 {
        let size = [[1920, 1080], [1280, 720], [1280, 960], [900, 1600]][id as usize % 4];
        let color = Color32::from_rgb(id as u8, 40, 50);
        r.upload(
            TextureId::Managed(id),
            &ImageDelta::full(ColorImage::new(size, color), TextureOptions::LINEAR),
        )
        .unwrap();
        r.draw(&mut surface, 1., vec![quad(id, 64., 255)], true)
            .unwrap();
        assert_eq!(surface.read().unwrap().pixels[0], color);
        r.free(TextureId::Managed(id));
        assert!(r.textures.is_empty());
        assert!(r.retired_bytes < RETIRED_LIMIT);
        if id % 10 == 0 {
            samples.push(gpu.video_memory().map(|m| m.local));
        }
    }
    println!("mixed sizes with batched releases {samples:?}");
}
