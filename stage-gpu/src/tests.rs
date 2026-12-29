use super::*;
use egui::{
    ClippedPrimitive, Color32, Rect, TextureOptions,
    epaint::{ImageDelta, Mesh, Primitive},
    pos2,
};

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
