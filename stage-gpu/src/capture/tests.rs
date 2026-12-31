use super::*;
fn upload(s: &Surface, data: &[u8]) {
    let [w, h] = s.size;
    assert_eq!(data.len(), (w * h * 4) as usize);
    // SAFETY: a full, tightly packed RGBA surface with checked pitch/length.
    unsafe {
        s.gpu.ctx.UpdateSubresource(
            s.buffer.as_ref().unwrap(),
            0,
            None,
            data.as_ptr().cast(),
            w * 4,
            0,
        );
    }
}

fn bytes(frame: &Readback) -> Vec<u8> {
    frame.with_bytes(&mut Vec::new(), <[u8]>::to_vec).unwrap()
}

#[test]
fn packed_rows_survive_reuse_and_do_not_change_the_program() {
    let gpu = Renderer::with_driver(D3D_DRIVER_TYPE_WARP)
        .unwrap()
        .device();
    let mut s = Surface::offscreen(&gpu, [132, 74]).unwrap();
    let pixels = 132 * 74;
    for mode in [Chroma::Bicubic, Chroma::Bilinear] {
        let plan = CapturePlan {
            conversion: Some(Conversion::new(&s, mode).unwrap()),
        };
        let red = [255, 0, 0, 255].repeat(pixels);
        upload(&s, &red);
        let held = plan.capture(&s, None).unwrap();
        assert!(held.with_rgba(&mut Vec::new(), |_| ()).is_err());
        let normal = s.enqueue_readback(None).unwrap();
        assert_eq!(bytes(&normal), red);
        upload(&s, &[0, 0, 0, 255].repeat(pixels));
        let black = plan.capture(&s, Some(normal)).unwrap();
        let dark = bytes(&black);
        assert_eq!(dark[..pixels], vec![16; pixels]);
        assert_eq!(dark[pixels..], vec![128; pixels / 2]);
        upload(&s, &[255, 255, 255, 255].repeat(pixels));
        let white = plan.capture(&s, Some(black)).unwrap();
        let light = bytes(&white);
        assert_eq!(light[..pixels], vec![235; pixels]);
        assert_eq!(light[pixels..], vec![128; pixels / 2]);
        let first = bytes(&held);
        assert_eq!(first[..pixels], vec![81; pixels]);
        assert_eq!(first[pixels..], [90, 240].repeat(pixels / 4));
        let original = s.enqueue_readback(Some(white)).unwrap();
        assert_eq!(original.format(), ReadbackFormat::Rgba);
        assert_eq!(bytes(&original), [255, 255, 255, 255].repeat(pixels));
        let other = Surface::offscreen(&gpu, s.size).unwrap();
        assert!(plan.capture(&other, None).is_err());
    }
    for size in [[131, 74], [130, 74], [132, 73]] {
        s.resize(size).unwrap();
        let rgba = CapturePlan::new(&s, Chroma::Bilinear)
            .capture(&s, None)
            .unwrap();
        assert_eq!(rgba.format(), ReadbackFormat::Rgba);
    }
}

#[test]
#[ignore = "D3D11 and local FFmpeg for comparison with libswscale"]
fn hardware_video_capture_matches_software_color() {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let gpu = Renderer::new().unwrap().device();
    for [w, h] in [[132, 74], [1280, 720], [1920, 1080]] {
        let s = Surface::offscreen(&gpu, [w, h]).unwrap();
        let mut seed = 0xe3d0_5a11_u32;
        let source: Vec<_> = (0..w * h * 4)
            .map(|i| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                if i % 4 == 3 { 255 } else { seed as u8 }
            })
            .collect();
        upload(&s, &source);
        let regular = s.enqueue_readback(None).unwrap();
        for (mode, flags) in [(Chroma::Bicubic, ""), (Chroma::Bilinear, ":flags=bilinear")] {
            let packed = CapturePlan::new(&s, mode).capture(&s, None).unwrap();
            assert_eq!(packed.format(), ReadbackFormat::Nv12);
            let data = bytes(&packed);
            let mut child = Command::new("ffmpeg")
                .creation_flags(0x08000000)
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "rawvideo",
                    "-pixel_format",
                    "rgba",
                    "-video_size",
                    &format!("{w}x{h}"),
                    "-i",
                    "pipe:0",
                    "-vf",
                    &format!("scale={w}:{h}{flags}"),
                    "-c:v",
                    "rawvideo",
                    "-pix_fmt",
                    "yuv420p",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(&source).unwrap();
            let expected = child.wait_with_output().unwrap();
            assert!(expected.status.success());
            let planar = expected.stdout;
            let pixels = (w * h) as usize;
            assert_eq!(planar.len(), pixels * 3 / 2);
            assert_eq!(planar.len(), data.len());
            let mut max = [0u8; 2];
            let mut total = 0u64;
            for (i, v) in data.iter().enumerate() {
                let j = if i < pixels {
                    i
                } else {
                    pixels + (i - pixels) / 2 + (i % 2) * pixels / 4
                };
                let diff = v.abs_diff(planar[j]);
                let plane = usize::from(i >= pixels);
                max[plane] = max[plane].max(diff);
                total += u64::from(diff);
            }
            let mean = total as f64 / data.len() as f64;
            println!(
                "{w}x{h} {mode:?} bytes={} max Y/UV={max:?} mean={mean:.5}",
                data.len()
            );
            assert!(max[0] <= 1 && max[1] <= 1 && mean < 0.1);
        }
        assert_eq!(bytes(&regular), source);
    }
}
