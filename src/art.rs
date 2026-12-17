//! Original standby plates and utility signals, generated once at startup.
use crate::media::{H, W};
use eframe::egui::{Color32, ColorImage};

pub fn plate(index: usize) -> ColorImage {
    let mut img = ColorImage::new([W, H], Color32::BLACK);
    if index == 0 {
        return img;
    }
    let bars = [
        [213, 213, 213],
        [213, 213, 0],
        [0, 213, 213],
        [0, 213, 0],
        [213, 0, 213],
        [213, 0, 0],
        [0, 0, 213],
    ];
    for x in 0..W {
        let u = x as f32 / W as f32;
        let waves = [0., 1., 2., 3., 4., 5., 6., 7., 8.]
            .map(|i| 0.56 + 0.068 * i + 0.125 * (u * 4.7 + i * 0.46).sin() - 0.19 * u);
        for y in 0..H {
            let v = y as f32 / H as f32;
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
                    if (r - 0.4).abs() < 0.002 || x.abs_diff(W / 2) < 2 || y.abs_diff(H / 2) < 2 {
                        [236; 3]
                    } else if x % 80 == 0 || y % 80 == 0 || y == H - 1 || x == W - 1 {
                        [107; 3]
                    } else {
                        [32; 3]
                    }
                }
                _ => {
                    let sun = ((u - 0.67).powi(2) * 3.16 + (v - 0.385).powi(2)).sqrt();
                    let grain = (((x * 137 + y * 7919 + x * y * 31) % 71) as f32 / 71. - 0.5) * 3.;
                    let mut c = if index == 1 {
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
                    // Lines run top to bottom, so the last one above this row
                    // renders over every earlier one. Walking backwards and
                    // stopping at the first hit gives the same pixel as
                    // evaluating all nine and keeping the last, without the
                    // eight wasted exponentials.
                    for (i, line) in waves.iter().enumerate().rev() {
                        let d = v - line;
                        if d < 0. {
                            continue;
                        }
                        let j = i as f32;
                        let rim = (-d * 18.).exp();
                        c = if index == 1 {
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
                        };
                        break;
                    }
                    c.map(|a| (a + grain) as u8)
                }
            };
            img.pixels[y * W + x] = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        }
    }
    img
}

#[cfg(test)]
mod tests {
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
