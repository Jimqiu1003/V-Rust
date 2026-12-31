//! Compare real software and MF frames after D3D11 color conversion. The
//! test owns the per-process decoder policy and must be run on its own.
use super::*;
use eframe::egui::{
    ClippedPrimitive, Rect,
    epaint::{Mesh, Primitive},
    pos2,
};
use stage_gpu::{Renderer, Surface};
use std::time::Duration;

fn next(stream: &Stream) -> Frame {
    assert!(
        matches!(stream, Stream::Composited { .. }),
        "expected a native rendering device"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    loop {
        match stream.try_recv() {
            Ok(frame) => return frame,
            Err(TryRecvError::Empty) if std::time::Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(err) => panic!("frame unavailable: {err:?}"),
        }
    }
}

fn pixels(r: &mut Renderer, target: &mut Surface, frame: VideoFrame) -> ColorImage {
    let id = TextureId::Managed(999);
    r.bind_video(id, frame).unwrap();
    let mut mesh = Mesh::with_texture(id);
    let rect = Rect::from_min_max(pos2(0., 0.), pos2(1920., 1080.));
    mesh.add_rect_with_uv(
        rect,
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        Color32::WHITE,
    );
    r.draw(
        target,
        1.,
        vec![ClippedPrimitive {
            clip_rect: rect,
            primitive: Primitive::Mesh(mesh),
        }],
        true,
    )
    .unwrap();
    target.read().unwrap()
}

#[test]
#[ignore = "D3D11 with native H.264, VRUST_FIXTURE 1080p30. Run separately"]
fn software_nv12_matches_mf_seek_loop_and_rgb_retry() {
    let mut renderer = Renderer::new().unwrap();
    let gpu = renderer.device();
    let _link = Connection::install(gpu.clone());
    let mut target = Surface::offscreen(&gpu, [1920, 1080]).unwrap();
    Policy::Software.apply();
    assert!(std::env::var_os("VRUST_FIXTURE").is_some());
    for path in ["VRUST_FIXTURE", "VRUST_FIXTURE_709"]
        .into_iter()
        .filter_map(std::env::var_os)
    {
        let p = media::probe(path.into()).unwrap();
        assert_eq!(p.size, [1920, 1080]);
        assert_eq!(p.fps.ffmpeg(), "30/1");
        let hd = p.matrix.expect("fixture must have a known YUV matrix") == Matrix::Bt709;
        let open = |at, repeat, size, matrix| {
            Stream::open(&p.path, at, repeat, size, p.fps, matrix, p.length)
        };
        let sw = open(0., false, p.size, p.matrix);
        let mut mf = Reader::open(&gpu, &p.path, [1920, 1080], hd).unwrap();
        let mut hashes = Vec::new();
        let mut mismatch = 0;
        let mut max_delta = 0;
        let frames = (p.length * 30.).round().min(90.) as usize;
        assert_eq!(frames, 90);
        for i in 0..frames {
            let Frame::Uploaded(frame) = next(&sw) else {
                panic!("software upload unavailable")
            };
            let first = pixels(&mut renderer, &mut target, frame);
            let expected = pixels(&mut renderer, &mut target, mf.read().unwrap().unwrap());
            let rgba = bytemuck::cast_slice::<_, u8>(&first.pixels);
            hashes.push(crc32fast::hash(rgba));
            if first != expected {
                for (a, b) in rgba
                    .iter()
                    .zip(bytemuck::cast_slice::<_, u8>(&expected.pixels))
                {
                    if a != b {
                        mismatch += 1;
                        max_delta = max_delta.max(a.abs_diff(*b));
                    }
                }
            }
            assert_eq!(first.size, [1920, 1080], "frame {i}");
        }
        println!(
            "matrix={:?} frames={frames} changed_bytes={mismatch} max_byte_delta={max_delta}",
            p.matrix
        );
        assert_eq!(mismatch, 0);
        drop(sw);
        drop(mf);
        for (start, looped, range) in [(1., false, 30..40), (0., true, 0..184), (1., true, 30..94)]
        {
            if looped && p.length > 3.01 {
                continue;
            }
            let stream = open(start, looped, p.size, p.matrix);
            for i in range {
                let Frame::Uploaded(frame) = next(&stream) else {
                    panic!("wrong path during seek/loop")
                };
                if i >= 30 || i == 0 {
                    let img = pixels(&mut renderer, &mut target, frame);
                    assert_eq!(
                        crc32fast::hash(bytemuck::cast_slice(&img.pixels)),
                        hashes[i % 90],
                        "index {i}"
                    );
                }
            }
        }
        // Simulate a rejected NV12 allocation without changing the size
        // or color of the fallback stream.
        let odd = open(0., false, [319, 179], p.matrix);
        let Frame::Rgb(rgb) = next(&odd) else {
            panic!("odd sizes require RGB")
        };
        assert_eq!(rgb.len(), 319 * 179 * 3);
        assert!(matches!(open(0., false, [320, 180], None), Stream::Pipe(_)));
    }
    Policy::Auto.apply();
}
