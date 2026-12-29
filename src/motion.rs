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
    Pushleft,
    Pushright,
    Pushup,
    Pushdown,
    Coverleft,
    Coverright,
    Coverup,
    Coverdown,
    Pullleft,
    Pullright,
    Pullup,
    Pulldown,
    Checkx,
    Checky,
    Diamond,
    Circle,
    Plus,
    Boxin,
    Boxout,
    Wedge,
    Stripsupleft,
    Stripsupright,
    Stripsdownright,
    Randombarsx,
    Randombarsy,
    Northwest,
    Northeast,
    Southwest,
    Southeast,
}
impl Effect {
    fn slide(self) -> Option<(bool, bool, bool, bool)> {
        use Effect::*;
        if !matches!(
            self,
            Pushleft
                | Pushright
                | Pushup
                | Pushdown
                | Coverleft
                | Coverright
                | Coverup
                | Coverdown
                | Pullleft
                | Pullright
                | Pullup
                | Pulldown
        ) {
            return None;
        }
        Some((
            matches!(
                self,
                Pushup | Pushdown | Coverup | Coverdown | Pullup | Pulldown
            ),
            matches!(
                self,
                Pushleft | Pushup | Coverleft | Coverup | Pullleft | Pullup
            ),
            !matches!(self, Coverleft | Coverright | Coverup | Coverdown),
            !matches!(self, Pullleft | Pullright | Pullup | Pulldown),
        ))
    }
    pub(crate) fn mask(self, u: f32, v: f32) -> Option<f32> {
        use Effect::*;
        let (x, y) = ((u * 2. - 1.).abs(), (v * 2. - 1.).abs());
        let checker = |a: f32, b: f32| ((a * 8.) + 0.5 * ((b * 8.) as u32 % 2) as f32).fract();
        let bars = |a: f32| (((a * 128.) as u32).wrapping_mul(2654435761) >> 24) as f32 / 256.;
        Some(match self {
            Checkx => checker(u, v),
            Checky => checker(v, u),
            Diamond => (x + y) * 0.5,
            Circle => ((x * x + y * y) * 0.5).sqrt(),
            Plus => x.min(y),
            Boxout => x.max(y),
            Boxin => 1. - x.max(y),
            Wedge => (u - 0.5).atan2(0.5 - v).abs() / std::f32::consts::PI,
            Stripsupleft => strips_down_left(u, 1. - v),
            Stripsupright => strips_down_left(1. - u, 1. - v),
            Stripsdownright => strips_down_left(1. - u, v),
            Randombarsx => bars(v),
            Randombarsy => bars(u),
            _ => return None,
        })
    }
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
    scratch: Option<(f32, std::sync::Arc<ColorImage>)>,
    fade_spans: Vec<std::ops::Range<usize>>,
    scene: Option<std::sync::Arc<crate::planes::Scene>>,
    from: ColorImage,
    to: ColorImage,
    cue: Cue,
    bounds: [usize; 4],
    start: Instant,
    last: Option<Instant>,
}
impl Motion {
    // Find long unchanged runs once per transition. Scan coarse blocks to
    // bound metadata and let the vector blender handle the fringes exactly.
    fn fade_spans(a: &ColorImage, b: &ColorImage) -> Vec<std::ops::Range<usize>> {
        const BLOCK: usize = 128;
        let mut runs = Vec::new();
        let mut start = 0;
        for (i, (x, y)) in a
            .pixels
            .chunks(BLOCK)
            .zip(b.pixels.chunks(BLOCK))
            .enumerate()
        {
            let offset = i * BLOCK;
            if x == y {
                if start < offset {
                    runs.push(start..offset);
                }
                start = offset + x.len();
            }
        }
        if start < a.pixels.len() {
            runs.push(start..a.pixels.len());
        }
        runs
    }

    pub fn new(
        from: ColorImage,
        to: ColorImage,
        cue: Cue,
        scene: Option<std::sync::Arc<crate::planes::Scene>>,
    ) -> Self {
        if cue.effect.slide().is_some()
            || cue.effect.mask(0., 0.).is_some()
            || scene.is_some()
            || matches!(
                cue.effect,
                Effect::Fade
                    | Effect::Dissolve
                    | Effect::Wheel
                    | Effect::Comb
                    | Effect::Combvertical
                    | Effect::Closex
                    | Effect::Closey
                    | Effect::Spin
            )
        {
            let [w, h] = to.size;
            let fade_spans = if cue.effect == Effect::Fade && scene.is_none() {
                Self::fade_spans(&from, &to)
            } else {
                Vec::new()
            };
            return Self {
                scratch: None,
                fade_spans,
                scene,
                from,
                to,
                cue,
                bounds: [0, 0, w, h],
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
        if bounds[2] == 0 {
            bounds = [0, 0, w, h];
        }
        Self {
            scratch: None,
            fade_spans: Vec::new(),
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
    #[cfg(test)]
    fn sample(&self, t: f32) -> ColorImage {
        self.render(t, None)
    }
    fn shared_frame(&mut self, t: f32) -> std::sync::Arc<ColorImage> {
        // The renderer may retain an earlier texture delta. Only recycle
        // its pixel allocation once the last reader has released it.
        let spare = self.scratch.take().and_then(|(previous, v)| {
            std::sync::Arc::try_unwrap(v)
                .ok()
                .map(|img| (previous, img))
        });
        let frame = std::sync::Arc::new(self.render(t, spare));
        self.scratch = Some((t, frame.clone()));
        frame
    }
    fn render(&self, t: f32, spare: Option<(f32, ColorImage)>) -> ColorImage {
        if t <= 0. {
            return self.from.clone();
        }
        if t >= 1. {
            return self.to.clone();
        }
        if let Some(scene) = &self.scene {
            // Endpoints are exported slides and may differ from the decoded
            // plane backdrop, so only recycle a previous intermediate scene.
            return scene.render(
                t * scene.duration as f32,
                spare.and_then(|(old, img)| {
                    (old > 0. && old < 1.).then_some((old * scene.duration as f32, img))
                }),
            );
        }
        let mut prior = 0.;
        let mut frame = if let Some((previous, mut img)) = spare {
            // These reveals only add destination pixels as time advances.
            // A seek backwards must restore the original image instead.
            if previous >= 0.
                && previous <= t
                && matches!(
                    self.cue.effect,
                    Effect::Closex
                        | Effect::Closey
                        | Effect::Wheel
                        | Effect::Dissolve
                        | Effect::Comb
                )
            {
                prior = previous;
            } else if self.cue.effect.slide().is_none()
                && !matches!(
                    self.cue.effect,
                    Effect::Fade | Effect::Comb | Effect::Spin | Effect::Zoom
                )
            {
                stage_gpu::bands(&mut img.pixels, img.size[0], |y, part| {
                    let start = y * self.from.width();
                    part.copy_from_slice(&self.from.pixels[start..start + part.len()]);
                });
            }
            img
        } else {
            self.from.clone()
        };
        if self.cue.effect == Effect::Fade {
            if self.fade_spans.is_empty() {
                return frame;
            }
            stage_gpu::bands(&mut frame.pixels, frame.size[0], |y, part| {
                let i = y * self.to.width();
                let end = i + part.len();
                let first = self.fade_spans.partition_point(|r| r.end <= i);
                for span in &self.fade_spans[first..] {
                    if span.start >= end {
                        break;
                    }
                    let r = span.start.max(i)..span.end.min(end);
                    stage_gpu::crossfade_reuse(
                        &mut part[r.start - i..r.end - i],
                        &self.from.pixels[r.clone()],
                        &self.to.pixels[r],
                        t,
                    );
                }
            });
            return frame;
        }
        let [w, h] = frame.size;
        let [l, u, r, d] = self.bounds;
        let (bw, bh) = ((r - l) as f32, (d - u) as f32);
        let (cx, cy) = (l as f32 + bw / 2., u as f32 + bh / 2.);
        let fx = self.cue.effect;
        if let Some((vertical, negative, move_old, move_new)) = fx.slide() {
            let (span, rows) = if vertical { (h, 1) } else { (w, h) };
            let step = if vertical { w } else { 1 };
            let distance = (span as f32 * t).round() as usize * step;
            let len = span * step;
            for row in 0..rows {
                let range = row * len..(row + 1) * len;
                let a = &self.from.pixels[range.clone()];
                let b = &self.to.pixels[range.clone()];
                let out = &mut frame.pixels[range];
                let remaining = len - distance;
                let split = if negative { remaining } else { distance };
                let (l, r) = out.split_at_mut(split);
                let (old, new) = if negative { (l, r) } else { (r, l) };
                let x = if negative == move_old { distance } else { 0 };
                let y = if negative == move_new { 0 } else { remaining };
                old.copy_from_slice(&a[x..x + remaining]);
                new.copy_from_slice(&b[y..y + distance]);
            }
            return frame;
        }
        if matches!(fx, Effect::Closex | Effect::Closey) {
            let (n, scale) = if fx == Effect::Closex { (w, 1) } else { (h, w) };
            let edge = (0..n / 2)
                .take_while(|&i| {
                    (i as f32 + 0.5 - n as f32 / 2.).abs() >= n as f32 * (1. - t) * 0.5
                })
                .count()
                * scale;
            let previous = (0..n / 2)
                .take_while(|&i| {
                    (i as f32 + 0.5 - n as f32 / 2.).abs() >= n as f32 * (1. - prior) * 0.5
                })
                .count()
                * scale;
            for (dst, src) in frame
                .pixels
                .chunks_exact_mut(n * scale)
                .zip(self.to.pixels.chunks_exact(n * scale))
            {
                dst[previous..edge].copy_from_slice(&src[previous..edge]);
                dst[n * scale - edge..n * scale - previous]
                    .copy_from_slice(&src[n * scale - edge..n * scale - previous]);
            }
            return frame;
        }
        if fx == Effect::Wheel {
            // Both source sample coordinates and the spoke pivot refer to
            // pixel centers. An even-sized slide has no center pixel.
            let (cx, cy) = (cx - 0.5, cy - 0.5);
            // A spoke crosses a scanline at most once. Split at both
            // boundaries, then copy the covered runs. Evaluate boundary
            // pixels separately to preserve atan2 rounding at the seams.
            let count = self.cue.spokes.max(1) as f32;
            let mut slopes = Vec::new();
            for i in 0..self.cue.spokes.max(1) {
                for offset in [prior, t] {
                    let angle = (i as f32 + offset) * std::f32::consts::TAU / count;
                    slopes.push((angle.cos().is_sign_positive(), angle.tan() * bw / bh));
                }
            }
            stage_gpu::bands(&mut frame.pixels, w, |row, part| {
                let mut cuts = Vec::with_capacity(slopes.len() * 2 + 4);
                for (y, (dst, src)) in part
                    .chunks_exact_mut(w)
                    .zip(self.to.pixels[row * w..].chunks_exact(w))
                    .enumerate()
                {
                    let y = row + y;
                    cuts.clear();
                    cuts.extend([0, w / 2, (w / 2 + 1).min(w), w]);
                    let dy = cy - y as f32;
                    for &(above, slope) in &slopes {
                        if above != dy.is_sign_positive() {
                            continue;
                        }
                        let x = cx + dy * slope;
                        if x >= -1. && x <= bw + 1. {
                            let k = x.round() as usize;
                            cuts.extend([k.min(w), (k + 1).min(w)]);
                        }
                    }
                    cuts.sort_unstable();
                    for pair in cuts.windows(2) {
                        let (a, b) = (pair[0], pair[1]);
                        if a == b {
                            continue;
                        }
                        let x = (a + b - 1) / 2;
                        if (prior..t).contains(
                            &(((x as f32 - cx) / bw).atan2(dy / bh) / std::f32::consts::TAU
                                * count)
                                .rem_euclid(1.),
                        ) {
                            dst[a..b].copy_from_slice(&src[a..b]);
                        }
                    }
                }
            });
            return frame;
        }
        if fx == Effect::Dissolve {
            let start = (prior * 1200.) as usize;
            let end = (t * 1200.) as usize;
            for &cell in &dissolve_order()[start..end] {
                let (x, y) = (cell as usize % 40, cell as usize / 40);
                for row in y * h / 30..(y + 1) * h / 30 {
                    let range = row * w + x * w / 40..row * w + (x + 1) * w / 40;
                    frame.pixels[range.clone()].copy_from_slice(&self.to.pixels[range]);
                }
            }
            return frame;
        }
        // The WPS horizontal comb uses twenty alternating bands. Copy runs
        // even when the source and target share the same background color.
        if matches!(fx, Effect::Comb | Effect::Combvertical) {
            let shift =
                ((if fx == Effect::Comb { w } else { h }) as f32 * (1. - t)).round() as usize;
            if fx == Effect::Comb {
                stage_gpu::bands(&mut frame.pixels, w, |first, part| {
                    for (j, dst) in part.chunks_exact_mut(w).enumerate() {
                        let y = first + j;
                        let (to, from) = if y * 20 / h % 2 == 0 {
                            (shift, 0)
                        } else {
                            (0, shift)
                        };
                        let n = w - shift;
                        let start = if to == 0 { n } else { 0 };
                        if prior <= 0. {
                            dst[start..start + shift].copy_from_slice(
                                &self.from.pixels[y * w + start..y * w + start + shift],
                            );
                        }
                        dst[to..to + n]
                            .copy_from_slice(&self.to.pixels[y * w + from..y * w + from + n]);
                    }
                });
            } else {
                for y in 0..h {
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
            if self.bounds == [0, 0, w, h]
                && stage_gpu::rotate_slide(&mut frame, &self.from, &self.to, t, sin, cos)
            {
                return frame;
            }
            frame.pixels.copy_from_slice(&self.from.pixels);
            let (cx, cy) = (cx - 0.5, cy - 0.5);
            let radius = (bw.hypot(bh) * t * 0.5).ceil() + 1.;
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
                Effect::Wipeleft if (r - x) as f32 <= bw * t => i,
                Effect::Wiperight if ((x - l) as f32) < bw * t => i,
                Effect::Wipeup if (d - y) as f32 <= bh * t => i,
                Effect::Wipedown if ((y - u) as f32) < bh * t => i,
                Effect::Stripsdownleft
                    if strips_down_left((x - l) as f32 / bw, (y - u) as f32 / bh) <= t =>
                {
                    i
                }
                Effect::Left if x >= dx => i - dx,
                Effect::Right if x + dx < w => i + dx,
                Effect::Top if y >= dy => i - dy * w,
                Effect::Bottom if y + dy < h => i + dy * w,
                Effect::Horizontal if ((y % py) as f32) < t * py as f32 => i,
                Effect::Vertical if ((x % px) as f32) < t * px as f32 => i,
                _ if fx
                    .mask((x as f32 + 0.5) / bw, (y as f32 + 0.5) / bh)
                    .is_some_and(|v| v <= t) =>
                {
                    i
                }
                _ => continue,
            };
            frame.pixels[dest] = b;
        }
        frame
    }
    fn publish(
        &self,
        ctx: &Context,
        frame: &mut Option<TextureHandle>,
        image: std::sync::Arc<ColorImage>,
    ) {
        let options = eframe::egui::TextureOptions::LINEAR;
        // A held transition, freeze, cached page or the other monitor may
        // still read the old texture. Never update their storage in place.
        if self.last.is_some()
            && let Some(texture) = frame
            && ctx
                .tex_manager()
                .read()
                .meta(texture.id())
                .is_some_and(|meta| meta.retain_count == 1 && meta.size == image.size)
        {
            texture.set(eframe::egui::ImageData::Color(image), options);
        } else {
            *frame =
                Some(ctx.load_texture("source", eframe::egui::ImageData::Color(image), options));
        }
    }

    pub fn tick(&mut self, ctx: &Context, frame: &mut Option<TextureHandle>) -> bool {
        let duration = Duration::from_millis(
            self.scene
                .as_ref()
                .map_or(self.cue.ms.max(16) as u64, |s| s.duration as u64),
        );
        let now = Instant::now();
        let t = now.duration_since(self.start).as_secs_f32() / duration.as_secs_f32();
        if t >= 1. {
            let image = std::mem::replace(
                &mut self.to,
                ColorImage::new([0, 0], eframe::egui::Color32::BLACK),
            );
            self.publish(ctx, frame, image.into());
            return true;
        }
        if self
            .last
            .is_none_or(|last| last.elapsed() >= Duration::from_millis(15))
        {
            let image = self.shared_frame(t);
            self.publish(ctx, frame, image);
            self.last = Some(now);
        }
        // Account for work already spent on this frame and for unrelated
        // early repaints. Wake no later than the authored end of the effect.
        let next = self.last.unwrap() + Duration::from_micros(16667);
        ctx.request_repaint_after(
            next.min(self.start + duration)
                .saturating_duration_since(Instant::now()),
        );
        false
    }
}

// WPS reveals a 40 by 30 lattice in a different random order per run.
// Keep a reproducible permutation for rehearsals and scrubbing.
fn dissolve_order() -> &'static [u16; 1200] {
    static CELLS: std::sync::LazyLock<[u16; 1200]> = std::sync::LazyLock::new(|| {
        let mut order = std::array::from_fn(|i| i as u16);
        let mut seed = 0x5f4b39adu32;
        for i in (1..1200).rev() {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            order.swap(i, seed as usize % (i + 1));
        }
        order
    });
    &CELLS
}
pub fn strips_down_left(x: f32, y: f32) -> f32 {
    (1. - x + (y * 16.).floor() / 16.) * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;
    #[test]
    #[ignore = "requires VRUST_RENDER_DIR with rendered slides and effect layers"]
    fn benchmark_rendered_deck() {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let root = std::path::PathBuf::from(std::env::var_os("VRUST_RENDER_DIR").unwrap());
        let read = |stem: &str| {
            let im = image::open(root.join(format!("{stem}.png")))
                .unwrap()
                .into_rgba8();
            ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], &im)
        };
        let mut old = read("0");
        for (page, line) in std::fs::read_to_string(root.join("effects"))
            .unwrap()
            .lines()
            .enumerate()
        {
            for (step, raw) in line.split(',').enumerate() {
                let name = if step == 0 {
                    page.to_string()
                } else {
                    format!("{page}-{step}")
                };
                let to = read(&name);
                let cue = Cue::parse(raw).unwrap();
                let scene = crate::planes::Scene::load(&root.join(format!("{name}.fx")), to.size);
                let returning =
                    page == 0 && step == 0 && std::env::var_os("VRUST_MOTION_CAPTURE").is_some();
                if page == 0 && step == 0 && !returning {
                    continue;
                }
                let next = to.clone();
                let to = if returning {
                    old = read("1-1");
                    read("0-1")
                } else {
                    to
                };
                let start = Instant::now();
                let mut m = Motion::new(old, to, cue, scene.map(std::sync::Arc::new));
                let init = start.elapsed().as_micros();
                if std::env::var_os("VRUST_FULL_ANIMATION").is_some() {
                    // Visit every internal frame on a 60 Hz clock. The final
                    // endpoint is handed off by tick, not composited again.
                    let duration = m.scene.as_ref().map_or(cue.ms as u32, |s| s.duration);
                    let frames = (duration * 60).div_ceil(1000);
                    let mut times = Vec::with_capacity(frames as usize);
                    for i in 0..frames {
                        let now = Instant::now();
                        let t = (i * 1000) as f32 / (duration * 60) as f32;
                        let img = std::hint::black_box(m.shared_frame(t));
                        assert_eq!(img.size, next.size);
                        drop(img);
                        times.push(now.elapsed().as_nanos());
                    }
                    times.sort_unstable();
                    println!(
                        "TRACK {name} {:?} {init} {frames} {} {} {} {}",
                        cue.effect,
                        times.iter().sum::<u128>(),
                        times[times.len() / 2],
                        times[times.len() * 95 / 100],
                        times.last().unwrap()
                    );
                    old = next;
                    continue;
                }
                if let Some(dir) = std::env::var_os("VRUST_MOTION_CAPTURE") {
                    use std::io::Write;
                    let mut file = std::io::BufWriter::new(
                        std::fs::File::create(
                            std::path::PathBuf::from(dir).join(format!("{name}.rgb")),
                        )
                        .unwrap(),
                    );
                    let duration = m.scene.as_ref().map_or(cue.ms as u32, |s| s.duration);
                    let steps = (duration * 60).div_ceil(1000);
                    for i in 0..=steps {
                        let img = m.shared_frame(i as f32 / steps as f32);
                        assert_eq!(img.size, [1600, 900]);
                        for y in 0..180 {
                            for x in 0..320 {
                                let mut sum = [0u16; 3];
                                for j in 0..5 {
                                    for px in &img.pixels
                                        [(5 * y + j) * 1600 + 5 * x..(5 * y + j) * 1600 + 5 * x + 5]
                                    {
                                        for (s, c) in sum.iter_mut().zip(px.to_array()) {
                                            *s += c as u16;
                                        }
                                    }
                                }
                                file.write_all(&sum.map(|v| ((v + 12) / 25) as u8)).unwrap();
                            }
                        }
                    }
                    old = next;
                    continue;
                }
                let mut hash = DefaultHasher::new();
                let mut times = Vec::new();
                for i in 1..=16 {
                    let now = Instant::now();
                    let img = std::hint::black_box(m.shared_frame(i as f32 / 17.));
                    times.push(now.elapsed().as_micros());
                    img.pixels.hash(&mut hash);
                }
                times.sort_unstable();
                println!(
                    "BENCH {name} {:?} {init} {} {} {:016x}",
                    cue.effect,
                    times[8],
                    times[15],
                    hash.finish()
                );
                old = next;
            }
        }
    }
    #[test]
    fn incremental_reveals_match_fresh_frames_after_seeking() {
        for effect in [
            Effect::Closex,
            Effect::Closey,
            Effect::Wheel,
            Effect::Dissolve,
        ] {
            let mut m = Motion::new(
                ColorImage::new([125, 83], Color32::BLUE),
                ColorImage::new([125, 83], Color32::WHITE),
                Cue {
                    effect,
                    spokes: 8,
                    ..Default::default()
                },
                None,
            );
            for t in [0., 0.2, 0.3, 0.9, 0.15, 0.15, 1., 0.4] {
                assert_eq!(*m.shared_frame(t), m.sample(t));
            }
        }
    }
    #[test]
    fn sparse_fades_match_full_blends_across_stripes_and_seeks() {
        let a = ColorImage::new([991, 409], Color32::from_rgb(107, 93, 12));
        let mut b = a.clone();
        for range in [
            0..1,
            124..129,
            2300..63131,
            68001..87031,
            203001..311021,
            405318..405319,
        ] {
            b.pixels[range].fill(Color32::from_rgb(205, 13, 93));
        }
        let mut motion = Motion::new(
            a.clone(),
            b.clone(),
            Cue {
                effect: Effect::Fade,
                ..Default::default()
            },
            None,
        );
        for t in [0., 0.3, 0.6, 0.2, 1., 0.48] {
            let mut reference = a.clone();
            stage_gpu::crossfade_reuse(&mut reference.pixels, &a.pixels, &b.pixels, t);
            assert_eq!(reference, *motion.shared_frame(t));
        }
    }
    #[test]
    fn shared_frames_preserve_readers_and_reuse_released_pixels() {
        let a = ColorImage::new([64, 40], Color32::BLACK);
        let b = ColorImage::new([64, 40], Color32::WHITE);
        let mut m = Motion::new(
            a,
            b,
            Cue {
                effect: Effect::Fade,
                ..Default::default()
            },
            None,
        );
        let first = m.shared_frame(0.25);
        let second = m.shared_frame(0.5);
        let p = second.pixels.as_ptr();
        drop(second);
        let third = m.shared_frame(0.75);
        assert_eq!(p, third.pixels.as_ptr());
        assert_eq!(*first, m.sample(0.25));
        assert_eq!(*third, m.sample(0.75));
    }
    #[test]
    fn push_cover_and_pull_preserve_source_coordinates() {
        use Effect::*;
        let mut a = ColorImage::new([4, 1], Color32::BLACK);
        let mut b = a.clone();
        for i in 0..4 {
            a[(i, 0)] = Color32::from_gray(i as u8);
            b[(i, 0)] = Color32::from_gray(4 + i as u8);
        }
        for (effect, expected) in [
            (Pushleft, [2, 3, 4, 5]),
            (Pushright, [6, 7, 0, 1]),
            (Coverleft, [0, 1, 4, 5]),
            (Coverright, [6, 7, 2, 3]),
            (Pullleft, [2, 3, 6, 7]),
            (Pullright, [4, 5, 0, 1]),
        ] {
            let m = Motion::new(
                a.clone(),
                b.clone(),
                Cue {
                    effect,
                    ..Default::default()
                },
                None,
            );
            assert_eq!(
                m.midpoint()
                    .pixels
                    .iter()
                    .map(|v| v.r())
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }
    #[test]
    fn wheel_matches_scalar_reference() {
        for (w, h) in [(63, 39), (160, 90), (101, 120)] {
            for spokes in [1, 2, 3, 4, 5, 8, 32] {
                let m = Motion::new(
                    ColorImage::new([w, h], Color32::BLACK),
                    ColorImage::new([w, h], Color32::WHITE),
                    Cue {
                        effect: Effect::Wheel,
                        spokes,
                        ..Default::default()
                    },
                    None,
                );
                for t in [0.001, 0.25, 0.5, 0.71, 0.999] {
                    let img = m.sample(t);
                    for y in 0..h {
                        for x in 0..w {
                            let u = (x as f32 + 0.5 - w as f32 / 2.) / w as f32;
                            let v = (h as f32 / 2. - y as f32 - 0.5) / h as f32;
                            let shown = (u.atan2(v) / std::f32::consts::TAU * spokes as f32)
                                .rem_euclid(1.)
                                < t;
                            assert_eq!(
                                img[(x, y)] == Color32::WHITE,
                                shown,
                                "{x} {y} {spokes} {t}"
                            );
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn animation_reuses_private_textures_but_keeps_frozen_frames() {
        let ctx = Context::default();
        let mut m = Motion::new(
            ColorImage::new([20, 12], Color32::BLACK),
            ColorImage::new([20, 12], Color32::WHITE),
            Cue {
                effect: Effect::Fade,
                ms: 1000,
                ..Default::default()
            },
            None,
        );
        let mut frame = None;
        let draw = |m: &mut Motion, slot: &mut Option<TextureHandle>, millis: u64| {
            m.start = Instant::now() - Duration::from_millis(millis);
            if m.last.is_some() {
                m.last = Some(Instant::now() - Duration::from_millis(20));
            }
            let result = ctx.run(Default::default(), |ctx| {
                assert_eq!(m.tick(ctx, slot), millis >= 1000);
            });
            let id = slot.as_ref().unwrap().id();
            assert!(result.textures_delta.set.iter().any(|(i, _)| *i == id));
            id
        };
        let first = draw(&mut m, &mut frame, 100);
        assert_eq!(draw(&mut m, &mut frame, 200), first);
        let frozen = frame.clone().unwrap();
        let next = draw(&mut m, &mut frame, 300);
        assert_ne!(frozen.id(), next);
        assert_eq!(draw(&mut m, &mut frame, 1001), next);
        assert_eq!(frozen.id(), first);
    }
    #[test]
    fn newsflash_midpoint_rotates_a_quarter_turn() {
        let from = ColorImage::new([100, 60], Color32::BLACK);
        let mut to = from.clone();
        // Pixel centers are relative to (49.5, 29.5), not (50, 30).
        for y in 30..=31 {
            for x in 70..=71 {
                to[(x, y)] = Color32::WHITE;
            }
        }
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
        assert_eq!(mid[(49, 40)], Color32::WHITE);
        assert_eq!(mid[(50, 40)], Color32::BLACK);
        assert_eq!(mid[(40, 30)], Color32::BLACK);
    }

    #[test]
    fn dissolve_reveals_exactly_half_of_the_tiles_at_midpoint() {
        let m = Motion::new(
            ColorImage::new([640, 360], Color32::BLACK),
            ColorImage::new([640, 360], Color32::WHITE),
            Cue {
                effect: Effect::Dissolve,
                ..Default::default()
            },
            None,
        );
        let mid = m.midpoint();
        assert_eq!(
            mid.pixels.iter().filter(|&&c| c == Color32::WHITE).count(),
            640 * 360 / 2
        );
        for y in 0..360 {
            for x in 0..640 {
                assert_eq!(mid[(x, y)], mid[(x / 16 * 16, y / 12 * 12)]);
            }
        }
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
            Effect::Diamond,
            Effect::Circle,
            Effect::Checkx,
            Effect::Checky,
            Effect::Boxin,
            Effect::Boxout,
            Effect::Plus,
            Effect::Wedge,
            Effect::Stripsupleft,
            Effect::Stripsupright,
            Effect::Stripsdownright,
            Effect::Randombarsx,
            Effect::Randombarsy,
            Effect::Pushup,
            Effect::Pushdown,
            Effect::Coverup,
            Effect::Coverdown,
            Effect::Pullup,
            Effect::Pulldown,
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
