//! Built-in standby plates. Their stable IDs are part of the project format.
use crate::media::{H, W};
use crate::{Kind, Source, media, text};
use eframe::egui::{Color32, ColorImage, Context};

const ORDER: [usize; 5] = [1, 4, 2, 3, 0];

/// Keep the black source immediately available, even with no visible inputs.
/// Only allocate the other full-resolution textures when a project needs them.
pub struct Plates {
    ctx: Context,
    entries: [Source; ORDER.len()],
}

impl Plates {
    pub fn new(ctx: &Context, lang: text::Lang) -> Self {
        Self {
            ctx: ctx.clone(),
            entries: ORDER.map(|id| Source {
                offline: false,
                matrix: None,
                id,
                name: text::plate_name(lang, id).to_owned(),
                camera: false,
                pages: None,
                size: [W, H],
                kind: Kind::Still,
                fps: media::Fps::default(),
                length: 0.,
                path: None,
                audio: false,
                caption: String::new(),
                poster: (id == 0).then(|| media::texture(ctx, plate(0))),
            }),
        }
    }

    pub fn black(&self) -> &Source {
        &self.entries[ORDER.len() - 1]
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Source> {
        self.entries.iter()
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, Source> {
        self.entries.iter_mut()
    }

    pub fn prepare(&mut self, id: usize) {
        if let Some(s) = self.entries.iter_mut().find(|s| s.id == id)
            && s.poster.is_none()
        {
            s.poster = Some(media::texture(&self.ctx, plate(id)));
        }
    }

    pub fn prepare_all(&mut self) {
        for id in ORDER {
            self.prepare(id);
        }
    }
}

pub fn plate(index: usize) -> ColorImage {
    if index == 0 {
        // A uniform texture is invariant under scaling. The source retains
        // its 16:9 dimensions for layout, transitions and project snapshots.
        return ColorImage::new([1, 1], Color32::BLACK);
    }
    let mut img = ColorImage::new([W, H], Color32::BLACK);
    let bars = [
        [213, 213, 213],
        [213, 213, 0],
        [0, 213, 213],
        [0, 213, 0],
        [213, 0, 213],
        [213, 0, 0],
        [0, 0, 213],
    ];
    // Column data is shared between contiguous row stripes. Test patterns
    // do not need trigonometry, and a solid black source needs no raster.
    let columns = if matches!(index, 2 | 3) {
        Vec::new()
    } else {
        (0..W)
            .map(|x| {
                let u = x as f32 / W as f32;
                [0., 1., 2., 3., 4., 5., 6., 7., 8.]
                    .map(|i| 0.56 + 0.068 * i + 0.125 * (u * 4.7 + i * 0.46).sin() - 0.19 * u)
            })
            .collect::<Vec<_>>()
    };
    stage_gpu::bands(&mut img.pixels, W, |first, rows| {
        for (offset, row) in rows.as_chunks_mut::<W>().0.iter_mut().enumerate() {
            let y = first + offset;
            let v = y as f32 / H as f32;
            for (x, pixel) in row.iter_mut().enumerate() {
                let u = x as f32 / W as f32;
                let rgb = match index {
                    2 if y < H * 7 / 10 => bars[x * 7 / W],
                    2 if y < H * 8 / 10 => {
                        if (x * 7 / W).is_multiple_of(2) {
                            bars[6 - x * 7 / W]
                        } else {
                            [20; 3]
                        }
                    }
                    2 => match x * 6 / W {
                        0 => [9, 33, 62],
                        1 => [235; 3],
                        2 => [45, 0, 70],
                        3 => [16; 3],
                        4 => [25; 3],
                        _ => [8; 3],
                    },
                    3 => {
                        let r = ((u - 0.5).powi(2) * 256. / 81. + (v - 0.5).powi(2)).sqrt();
                        if (r - 0.4).abs() < 0.002 || x.abs_diff(W / 2) < 2 || y.abs_diff(H / 2) < 2
                        {
                            [236; 3]
                        } else if x % 80 == 0 || y % 80 == 0 || y == H - 1 || x == W - 1 {
                            [107; 3]
                        } else {
                            [32; 3]
                        }
                    }
                    _ => {
                        let grain =
                            (((x * 137 + y * 7919 + x * y * 31) % 71) as f32 / 71. - 0.5) * 3.;
                        // The last wave covers all earlier waves and the sky.
                        // Skip the glow and square root under opaque foreground.
                        let c = if let Some((i, line)) = columns[x]
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|(_, line)| v >= **line)
                        {
                            let d = v - line;
                            let j = i as f32;
                            let rim = (-d * 18.).exp();
                            if index == 1 {
                                [
                                    121. - 14. * j + 74. * rim,
                                    74. - 6. * j + 30. * rim,
                                    153. - 12. * j + 28. * rim,
                                ]
                            } else {
                                [
                                    7. + 15. * rim,
                                    28. + 90. * rim + 50. * u,
                                    78. + 115. * rim + 26. * u,
                                ]
                            }
                        } else if index == 1 {
                            let sun = ((u - 0.67).powi(2) * 3.16 + (v - 0.385).powi(2)).sqrt();

                            let t = (v * 1.6 + u * 0.16).min(1.);
                            let glow = (-sun * 4.).exp();
                            if sun < 0.073 {
                                [255., 247., 206.]
                            } else {
                                [
                                    57. + 181. * t + 99. * glow,
                                    62. + 71. * t + 107. * glow,
                                    135. + 4. * t + 41. * glow,
                                ]
                            }
                        } else {
                            [8. + 13. * u, 29. + 49. * v, 58. + 86. * v]
                        };
                        c.map(|a| (a + grain) as u8)
                    }
                };
                *pixel = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            }
        }
    });
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_plates_only_allocate_black_and_titles_share_one_background() {
        let ctx = Context::default();
        let mut plates = Plates::new(&ctx, text::Lang::Zh);
        assert_eq!(plates.black().id, 0);
        assert_eq!(plates.black().size, [W, H]);
        assert_eq!(plates.black().poster.as_ref().unwrap().size(), [1, 1]);
        assert_eq!(plates.iter().filter(|s| s.poster.is_some()).count(), 1);
        plates.prepare(4);
        let title = plates
            .iter()
            .find(|s| s.id == 4)
            .unwrap()
            .poster
            .clone()
            .unwrap();
        assert_eq!(title.size(), [W, H]);
        assert_eq!(plates.iter().filter(|s| s.poster.is_some()).count(), 2);
        plates.prepare_all();
        assert_eq!(plates.iter().map(|s| s.id).collect::<Vec<_>>(), ORDER);
        for s in plates.iter() {
            let image = s.poster.as_ref().unwrap();
            if s.id != 0 {
                assert_eq!(image.size(), [W, H]);
            }
            if s.id == 4 {
                assert_eq!(image.id(), title.id());
            }
        }
    }

    #[test]
    fn standby_pixels_match_the_original_full_resolution_signals() {
        // CRC of the 0.18.9 sRGBA raster. Compare the four non-uniform signals.
        for (i, expected) in [0x334e84c0, 0x31060b2c, 0x3bcedfff, 0x81c3307c]
            .into_iter()
            .enumerate()
        {
            let image = plate(i + 1);
            assert_eq!(image.size, [W, H]);
            assert_eq!(
                crc32fast::hash(bytemuck::cast_slice(&image.pixels)),
                expected
            );
        }
    }

    /// The plate paints nine waves per column. Walking them backwards and
    /// stopping at the first hit replaced a forward loop that evaluated all
    /// nine and kept the last, so both must select the same wave for every row.
    #[test]
    fn backward_walk_selects_the_same_wave() {
        for u in [0., 0.3, 0.77] {
            let waves = [0., 1., 2., 3., 4., 5., 6., 7., 8.]
                .map(|i: f32| 0.56 + 0.068 * i + 0.125 * (u * 4.7 + i * 0.46).sin() - 0.19 * u);
            for step in 0..=720 {
                let v = step as f32 / 720.;
                let covers = |line: &f32| v - *line >= 0.;
                // The old loop painted every covering wave and kept the last.
                let mut forward = None;
                for (i, line) in waves.iter().enumerate() {
                    if covers(line) {
                        forward = Some(i);
                    }
                }
                let backward = waves.iter().enumerate().rev().find(|(_, l)| covers(l));
                assert_eq!(forward, backward.map(|(i, _)| i), "u={u} v={v}");
            }
        }
    }
}
