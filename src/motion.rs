//! Short, bounded animation between two rendered document states.
use eframe::egui::{ColorImage, Context, TextureHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    #[default]
    Cut,
    Left,
    Right,
    Top,
    Bottom,
    Horizontal,
    Vertical,
    Dissolve,
    Fade,
    Barnx,
    Barny,
    Wipeup,
    Wipedown,
    Wipeleft,
    Wiperight,
    Wheel,
    Spin,
    Zoom,
    Move,
    Stripsdownleft,
    Comb,
    Combvertical,
    Closex,
    Closey,
}
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Cue {
    pub effect: Effect,
    pub ms: u16,
    pub auto: bool,
    pub spokes: u8,
}
impl Cue {
    pub fn parse(raw: &str) -> Option<Self> {
        use serde::Deserialize;
        let mut parts = raw.split(':');
        let effect = Effect::deserialize(serde::de::value::StrDeserializer::<
            serde::de::value::Error,
        >::new(parts.next()?))
        .ok()?;
        let ms = parts.next()?.parse().ok()?;
        let auto = match parts.next()? {
            "0" => false,
            "1" => true,
            _ => return None,
        };
        let spokes = parts.next()?.parse().ok()?;
        ((16..=10000).contains(&ms) && (1..=32).contains(&spokes) && parts.next().is_none())
            .then_some(Self {
                effect,
                ms,
                auto,
                spokes,
            })
    }
}
pub struct Motion {
    scene: Option<crate::planes::Scene>,
    from: ColorImage,
    to: ColorImage,
    cue: Cue,
    bounds: [usize; 4],
    start: Instant,
    last: Option<Instant>,
}
impl Motion {
    pub fn new(
        from: ColorImage,
        to: ColorImage,
        cue: Cue,
        scene: Option<crate::planes::Scene>,
    ) -> Self {
        if scene.is_some() {
            return Self {
                scene,
                from,
                to,
                cue,
                bounds: [0; 4],
                start: Instant::now(),
                last: None,
            };
        }
        let [w, h] = to.size;
        let mut bounds = [w, h, 0, 0];
        for (i, (a, b)) in from.pixels.iter().zip(&to.pixels).enumerate() {
            if a != b {
                let (x, y) = (i % w, i / w);
                bounds = [
                    bounds[0].min(x),
                    bounds[1].min(y),
                    bounds[2].max(x + 1),
                    bounds[3].max(y + 1),
                ];
            }
        }
        if bounds[2] == 0
            || matches!(
                cue.effect,
                Effect::Wheel | Effect::Closex | Effect::Closey | Effect::Spin
            )
        {
            bounds = [0, 0, w, h];
        }
        Self {
            scene: None,
            from,
            to,
            cue,
            bounds,
            start: Instant::now(),
            last: None,
        }
    }
    #[cfg(test)]
    pub(crate) fn midpoint(&self) -> ColorImage {
        self.sample(0.5)
    }
    fn sample(&self, t: f32) -> ColorImage {
        if t <= 0. {
            return self.from.clone();
        }
        if t >= 1. {
            return self.to.clone();
        }
        if let Some(scene) = &self.scene {
            return scene.sample(t * scene.duration as f32);
        }
        let mut frame = self.from.clone();
        let [w, h] = frame.size;
        let [l, u, r, d] = self.bounds;
        let (bw, bh) = ((r - l) as f32, (d - u) as f32);
        let (cx, cy) = (l as f32 + bw / 2., u as f32 + bh / 2.);
        let fx = self.cue.effect;
        // The WPS horizontal comb uses twenty alternating bands. Copy runs
        // even when the source and target share the same background color.
        if matches!(fx, Effect::Comb | Effect::Combvertical) {
            let shift =
                ((if fx == Effect::Comb { w } else { h }) as f32 * (1. - t)).round() as usize;
            for y in 0..h {
                if fx == Effect::Comb {
                    let (to, from) = if y * 20 / h % 2 == 0 {
                        (shift, 0)
                    } else {
                        (0, shift)
                    };
                    let n = w - shift;
                    frame.pixels[y * w + to..y * w + to + n]
                        .copy_from_slice(&self.to.pixels[y * w + from..y * w + from + n]);
                } else {
                    for x in 0..w {
                        let sy = if x * 20 / w % 2 == 0 {
                            y.checked_sub(shift)
                        } else {
                            Some(y + shift)
                        };
                        if let Some(sy) = sy.filter(|&v| v < h) {
                            frame[(x, y)] = self.to[(x, sy)];
                        }
                    }
                }
            }
            return frame;
        }
        if matches!(fx, Effect::Spin | Effect::Zoom) {
            let (sin, cos) = (if fx == Effect::Zoom {
                0.
            } else {
                // Newsflash unwinds from a half-turn as the incoming slide grows.
                (1. - t) * std::f32::consts::PI
            })
            .sin_cos();
            let radius = (bw.hypot(bh) * t * 0.5).ceil();
            for y in (cy - radius) as usize..h.min((cy + radius) as usize) {
                for x in (cx - radius) as usize..w.min((cx + radius) as usize) {
                    let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                    let sx = (cx + (dx * cos + dy * sin) / t).round() as isize;
                    let sy = (cy + (dy * cos - dx * sin) / t).round() as isize;
                    if sx >= l as isize && sy >= u as isize && sx < r as isize && sy < d as isize {
                        let src = sy as usize * w + sx as usize;
                        frame.pixels[y * w + x] = self.to.pixels[src];
                    }
                }
            }
            return frame;
        }
        let dx = ((1. - t) * if fx == Effect::Left { r } else { w - l } as f32).round() as usize;
        let dy = ((1. - t) * if fx == Effect::Top { d } else { h - u } as f32).round() as usize;
        let (px, py) = ((w / 10).max(1), (h / 10).max(1));
        for (i, (&a, &b)) in self.from.pixels.iter().zip(&self.to.pixels).enumerate() {
            if a == b {
                continue;
            }
            let (x, y) = (i % w, i / w);
            let dest = match fx {
                Effect::Barnx if (x as f32 - cx).abs() <= bw * t * 0.5 => i,
                Effect::Barny if (y as f32 - cy).abs() <= bh * t * 0.5 => i,
                Effect::Closex if (x as f32 + 0.5 - cx).abs() >= bw * (1. - t) * 0.5 => i,
                Effect::Closey if (y as f32 + 0.5 - cy).abs() >= bh * (1. - t) * 0.5 => i,
                Effect::Wipeleft if (r - x) as f32 <= bw * t => i,
                Effect::Wiperight if ((x - l) as f32) < bw * t => i,
                Effect::Wipeup if (d - y) as f32 <= bh * t => i,
                Effect::Wipedown if ((y - u) as f32) < bh * t => i,
                Effect::Stripsdownleft
                    if strips_down_left((x - l) as f32 / bw, (y - u) as f32 / bh) <= t =>
                {
                    i
                }
                Effect::Wheel
                    // WPS aligns diagonal spokes with the corners of the slide.
                    if ((((x as f32 - cx) / bw).atan2((cy - y as f32) / bh) / std::f32::consts::TAU)
                        * self.cue.spokes.max(1) as f32)
                        .rem_euclid(1.)
                        < t =>
                {
                    i
                }
                Effect::Left if x >= dx => i - dx,
                Effect::Right if x + dx < w => i + dx,
                Effect::Top if y >= dy => i - dy * w,
                Effect::Bottom if y + dy < h => i + dy * w,
                Effect::Horizontal if ((y % py) as f32) < t * py as f32 => i,
                Effect::Vertical if ((x % px) as f32) < t * px as f32 => i,
                Effect::Dissolve
                    if ((x / 5 + (y / 5) * w) as u32).wrapping_mul(2654435761) >> 24
                        < (t * 256.) as u32 =>
                {
                    i
                }
                Effect::Fade => {
                    let blend = |a: u8, b: u8| (a as f32 * (1. - t) + b as f32 * t) as u8;
                    frame.pixels[i] = eframe::egui::Color32::from_rgb(
                        blend(a.r(), b.r()),
                        blend(a.g(), b.g()),
                        blend(a.b(), b.b()),
                    );
                    continue;
                }
                _ => continue,
            };
            frame.pixels[dest] = b;
        }
        frame
    }
    pub fn tick(&mut self, ctx: &Context, frame: &mut Option<TextureHandle>) -> bool {
        let t = self.start.elapsed().as_secs_f32() * 1000.
            / self
                .scene
                .as_ref()
                .map_or(self.cue.ms.max(16) as f32, |s| s.duration as f32);
        if t >= 1. {
            *frame = Some(crate::media::texture(
                ctx,
                std::mem::replace(
                    &mut self.to,
                    ColorImage::new([0, 0], eframe::egui::Color32::BLACK),
                ),
            ));
            return true;
        }
        if self
            .last
            .is_none_or(|last| last.elapsed() >= Duration::from_millis(30))
        {
            *frame = Some(crate::media::texture(ctx, self.sample(t)));
            self.last = Some(Instant::now());
        }
        ctx.request_repaint_after(Duration::from_millis(16));
        false
    }
}

pub fn strips_down_left(x: f32, y: f32) -> f32 {
    (1. - x + (y * 16.).floor() / 16.) * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;
    #[test]
    fn newsflash_midpoint_rotates_a_quarter_turn() {
        let from = ColorImage::new([100, 60], Color32::BLACK);
        let mut to = from.clone();
        to[(70, 30)] = Color32::WHITE;
        let m = Motion::new(
            from,
            to,
            Cue {
                effect: Effect::Spin,
                ms: 750,
                ..Default::default()
            },
            None,
        );
        let mid = m.midpoint();
        assert_eq!(mid[(50, 40)], Color32::WHITE);
        assert_eq!(mid[(40, 30)], Color32::BLACK);
    }

    #[test]
    fn intermediate_frames_and_endpoints() {
        let a = ColorImage::new([100, 60], Color32::BLACK);
        let b = ColorImage::new([100, 60], Color32::WHITE);
        for fx in [
            Effect::Left,
            Effect::Right,
            Effect::Bottom,
            Effect::Top,
            Effect::Horizontal,
            Effect::Vertical,
            Effect::Dissolve,
            Effect::Fade,
            Effect::Spin,
            Effect::Wheel,
            Effect::Barnx,
            Effect::Barny,
            Effect::Wipeleft,
            Effect::Wiperight,
            Effect::Wipeup,
            Effect::Wipedown,
            Effect::Stripsdownleft,
            Effect::Closex,
            Effect::Closey,
            Effect::Comb,
            Effect::Combvertical,
        ] {
            let m = Motion::new(
                a.clone(),
                b.clone(),
                Cue {
                    effect: fx,
                    ms: 500,
                    auto: false,
                    spokes: 8,
                },
                None,
            );
            assert_eq!(m.sample(0.), a);
            let mid = m.sample(0.5);
            if fx == Effect::Wheel {
                // Just clockwise of the top-right diagonal on a wide slide.
                assert_eq!(mid[(90, 8)], Color32::WHITE);
                assert_eq!(mid[(85, 7)], Color32::BLACK);
            }
            assert!(mid != a && mid != b);
            assert_eq!(m.sample(1.), b);
        }
    }
}
