//! Object planes are decoded on the page worker, never in the UI tick.
use crate::motion::{Cue, Effect};
use eframe::egui::{Color32, ColorImage};
use std::{io::Read, path::Path};

struct Plane {
    // Fully transparent/opaque runs avoid a blend for every pixel in a
    // moving photograph. Mixed runs retain the original byte-space blend.
    runs: Vec<Vec<(usize, usize, bool)>>,
    cue: Option<Cue>,
    delay: u32,
    exit: bool,
    route: Vec<(f32, f32, f32)>,
    origin: [usize; 2],
    easing: [f32; 2],
    pixels: ColorImage,
}
pub struct Scene {
    base: ColorImage,
    planes: Vec<Plane>,
    pub duration: u32,
}
fn number(input: &mut &[u8]) -> Option<u32> {
    let mut arr = [0; 4];
    input.read_exact(&mut arr).ok()?;
    Some(u32::from_le_bytes(arr))
}
fn byte(input: &mut &[u8]) -> Option<u8> {
    let (b, tail) = input.split_first()?;
    *input = tail;
    Some(*b)
}
impl Scene {
    pub fn load(path: &Path, size: [usize; 2]) -> Option<Self> {
        if path.metadata().ok()?.len() > 32 * 1024 * 1024
            || size.iter().any(|v| *v > 1600 || *v == 0)
        {
            return None;
        }
        let buf = std::fs::read(path).ok()?;
        let mut input = buf.as_slice();
        let mut base = None;
        let mut planes = vec![];
        let mut duration = 0;
        let mut budget = 12_000_000usize;
        let mut count = 0;
        while !input.is_empty() {
            count += 1;
            if count > 25 {
                return None;
            }
            let len = byte(&mut input)? as usize;
            let (label, tail) = input.split_at_checked(len)?;
            input = tail;
            let label = std::str::from_utf8(label).ok()?;
            let cue = if label == "static" {
                None
            } else {
                Some(Cue::parse(label)?)
            };
            let delay = number(&mut input)?;
            if delay > 10000 {
                return None;
            }
            let exit = byte(&mut input)? != 0;
            let points = number(&mut input)?;
            let extra = points == 0x80000000;
            let points = if extra { 0 } else { points };
            if points > 2049 {
                return None;
            }
            let (left, top, mut easing) = if points > 0 {
                (
                    number(&mut input)?,
                    number(&mut input)?,
                    [
                        number(&mut input)? as f32 / 100000.,
                        number(&mut input)? as f32 / 100000.,
                    ],
                )
            } else {
                (
                    0,
                    0,
                    if extra {
                        [
                            number(&mut input)? as f32 / 100000.,
                            number(&mut input)? as f32 / 100000.,
                        ]
                    } else {
                        [0., 0.]
                    },
                )
            };
            if easing[0] + easing[1] > 1. {
                easing = [0., 0.];
            }
            let mut route: Vec<(f32, f32, f32)> = Vec::new();
            for _ in 0..points {
                let x = f32::from_bits(number(&mut input)?);
                let y = f32::from_bits(number(&mut input)?);
                if !x.is_finite() || !y.is_finite() || x.abs() > 25600. || y.abs() > 25600. {
                    return None;
                }
                let dist = route
                    .last()
                    .map_or(0., |(a, b, d)| d + (x - a).hypot(y - b));
                route.push((x, y, dist));
            }
            let bytes = number(&mut input)? as usize;
            let (png, tail) = input.split_at_checked(bytes)?;
            input = tail;
            let dims =
                image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png)
                    .into_dimensions()
                    .ok()?;
            let [w, h] = [dims.0 as usize, dims.1 as usize];
            if points == 0 && [w, h] != size
                || w > 4800
                || h > 4800
                || w * h > 6000000
                || left as usize + size[0] > w
                || top as usize + size[1] > h
            {
                return None;
            }
            let rgba = image::load_from_memory_with_format(png, image::ImageFormat::Png)
                .ok()?
                .into_rgba8();
            if base.is_none() {
                if cue.is_some() {
                    return None;
                }
                base = Some(ColorImage::from_rgba_unmultiplied(size, &rgba));
                continue;
            }
            if let Some(c) = cue {
                duration = duration.max(delay + u32::from(c.ms));
            }
            let (mut l, mut u, mut r, mut d) = (w, h, 0, 0);
            for (i, p) in rgba.pixels().enumerate() {
                if p[3] != 0 {
                    l = l.min(i % w);
                    u = u.min(i / w);
                    r = r.max(i % w + 1);
                    d = d.max(i / w + 1);
                }
            }
            if r == 0 {
                continue;
            }
            budget = budget.checked_sub((r - l) * (d - u))?;
            let mut pixels = ColorImage::new([r - l, d - u], Color32::TRANSPARENT);
            for y in u..d {
                let row = &rgba.as_raw()[(y * w + l) * 4..(y * w + r) * 4];
                for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
                    // GDI+ composites in byte space. egui's linear-light premultiply
                    // would brighten translucent objects during the motion only.
                    pixels[(x, y - u)] = premultiply(p[0], p[1], p[2], p[3]);
                }
            }
            for (x, y, _) in &mut route {
                *x -= left as f32;
                *y -= top as f32;
            }
            let mut plane = Plane {
                runs: vec![],
                easing,
                cue,
                delay,
                exit,
                route,
                origin: [l, u],
                pixels,
            };
            plane.prepare();
            planes.push(plane);
        }
        if duration == 0 {
            return None;
        }
        let mut base = base?;
        // Only flatten the static prefix. Later planes may occlude moving
        // objects, so their original stacking order must be preserved.
        let fixed = planes
            .iter()
            .take_while(|p| p.cue.is_none() && p.route.is_empty())
            .count();
        for plane in planes.drain(..fixed) {
            plane.paint(&mut base, 0.);
        }
        // A stationary binary mask changes only visibility, never the source
        // coordinates or opacity. Bake the two alternatives once in z order.
        // With more moving planes only the bottom layer has a fixed backdrop.
        if let Some((first, rest)) = planes.split_first_mut()
            && !first.runs.is_empty()
            && first.route.is_empty()
            && first.cue.is_some_and(|c| {
                matches!(
                    c.effect,
                    Effect::Horizontal | Effect::Vertical | Effect::Stripsdownleft
                )
            })
        {
            let [x, y] = first.origin;
            let [w, h] = first.pixels.size;
            let mut shown = base.clone();
            first.paint_runs(&mut shown, x as i32, y as i32, Effect::Cut, 1.);
            let alone = rest.iter().all(|p| p.cue.is_none() && p.route.is_empty());
            if alone {
                for plane in rest {
                    plane.paint(&mut base, 0.);
                    plane.paint(&mut shown, 0.);
                }
            }
            for row in 0..h {
                let offset = (row + y) * size[0] + x;
                let runs = &mut first.runs[row];
                for &(l, r, _) in runs.iter() {
                    first.pixels.pixels[row * w + l..row * w + r]
                        .copy_from_slice(&shown.pixels[offset + l..offset + r]);
                }
                for run in runs.iter_mut() {
                    run.2 = true;
                }
            }
            if alone {
                planes.truncate(1);
            }
        }
        Some(Self {
            base,
            planes,
            duration,
        })
    }
    #[cfg(test)]
    pub fn sample(&self, ms: f32) -> ColorImage {
        self.render(ms, None)
    }
    pub fn render(&self, ms: f32, spare: Option<ColorImage>) -> ColorImage {
        let mut out = if let Some(mut img) = spare {
            if let [p] = self.planes.as_slice()
                && p.route.is_empty()
                && p.cue.is_some_and(|c| {
                    matches!(
                        c.effect,
                        Effect::Horizontal | Effect::Vertical | Effect::Stripsdownleft
                    )
                })
            {
                let [x, y] = p.origin;
                let [w, h] = p.pixels.size;
                for row in y..y + h {
                    let start = row * self.base.width() + x;
                    img.pixels[start..start + w]
                        .copy_from_slice(&self.base.pixels[start..start + w]);
                }
            } else {
                img.pixels.copy_from_slice(&self.base.pixels);
            }
            img
        } else {
            self.base.clone()
        };
        for plane in &self.planes {
            plane.paint(&mut out, ms);
        }
        out
    }
}
fn premultiply(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let scale = |v: u8| ((v as u16 * a as u16 + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(scale(r), scale(g), scale(b), a)
}

fn ease(t: f32, [a, b]: [f32; 2]) -> f32 {
    let speed = 1. / (1. - (a + b) * 0.5);
    if t < a {
        speed * t * t / (2. * a)
    } else if t > 1. - b {
        1. - speed * (1. - t) * (1. - t) / (2. * b)
    } else {
        speed * (t - a * 0.5)
    }
}
impl Plane {
    fn prepare(&mut self) {
        let w = self.pixels.width();
        let mut remaining = 65536usize;
        for row in self.pixels.pixels.chunks_exact(w) {
            let mut runs = vec![];
            let mut start = 0;
            while start < w {
                let alpha = row[start].a();
                let mut end = start + 1;
                while end < w
                    && (row[end].a() == 0) == (alpha == 0)
                    && (row[end].a() == 255) == (alpha == 255)
                {
                    end += 1;
                }
                if alpha != 0 {
                    if remaining == 0 {
                        self.runs.clear();
                        return;
                    }
                    remaining -= 1;
                    runs.push((start, end, alpha == 255));
                }
                start = end;
            }
            self.runs.push(runs);
        }
    }
    fn paint_runs(&self, out: &mut ColorImage, left: i32, top: i32, fx: Effect, t: f32) {
        let [ow, oh] = out.size;
        let [w, h] = self.pixels.size;
        let start = (-left).max(0) as usize;
        let end = (ow as i32 - left).max(0).min(w as i32) as usize;
        if start >= end {
            return;
        }
        let mut columns = Vec::new();
        if fx == Effect::Vertical {
            let mut first = start;
            for i in start..end {
                if (((i as f32 + 0.5) / w as f32) * 10.).fract() > t {
                    if first < i {
                        columns.push((first, i));
                    }
                    first = i + 1;
                }
            }
            if first < end {
                columns.push((first, end));
            }
        } else {
            columns.push((start, end));
        }
        for py in top.max(0)..(top + h as i32).min(oh as i32) {
            let y = (py - top) as usize;
            let v = (y as f32 + 0.5) / h as f32;
            if fx == Effect::Horizontal && (v * 10.).fract() > t {
                continue;
            }
            if fx == Effect::Stripsdownleft {
                columns[0].0 = {
                    let (mut lo, mut hi) = (start, end);
                    while lo < hi {
                        let m = (lo + hi) / 2;
                        if crate::motion::strips_down_left((m as f32 + 0.5) / w as f32, v) > t {
                            lo = m + 1
                        } else {
                            hi = m
                        }
                    }
                    lo
                };
            }
            let row = &self.pixels.pixels[y * w..(y + 1) * w];
            let dst = &mut out.pixels[py as usize * ow..(py as usize + 1) * ow];
            let mut spans = columns.as_slice();
            for &(a, b, opaque) in &self.runs[y] {
                while spans.first().is_some_and(|&(_, hi)| hi <= a) {
                    spans = &spans[1..];
                }
                for &(lo, hi) in spans {
                    if lo >= b {
                        break;
                    }
                    let (l, r) = (a.max(lo), b.min(hi));
                    if l >= r {
                        continue;
                    }
                    let x = (left + l as i32) as usize;
                    let target = &mut dst[x..x + r - l];
                    if opaque {
                        target.copy_from_slice(&row[l..r]);
                        continue;
                    }
                    stage_gpu::over(target, &row[l..r]);
                }
            }
        }
    }
    fn paint(&self, out: &mut ColorImage, ms: f32) {
        let [x, y] = self.origin;
        let [w, h] = self.pixels.size;
        let [ow, oh] = out.size;
        let mut fx = Effect::Cut;
        let mut t = 1.;
        if let Some(c) = self.cue {
            fx = c.effect;
            t = ((ms - self.delay as f32) / f32::from(c.ms)).clamp(0., 1.);
            if fx == Effect::Cut {
                t = if ms >= self.delay as f32 { 1. } else { 0. };
            }
            if self.route.is_empty() && self.easing != [0., 0.] {
                t = ease(t, self.easing);
            }
            if self.exit {
                t = 1. - t;
            }
        }
        let mut offset = (0., 0.);
        if let Some(&(x, y, d)) = self.route.last() {
            let distance = d * ease(t, self.easing);
            offset = (x, y);
            for window in self.route.windows(2) {
                let (a, b, s) = window[0];
                let (c, e, end) = window[1];
                if end >= distance && end > s {
                    let f = (distance - s) / (end - s);
                    offset = (a + (c - a) * f, b + (e - b) * f);
                    break;
                }
            }
            t = 1.;
        }
        if t <= 0. {
            return;
        }
        if t >= 1. {
            fx = Effect::Cut;
        }
        let dx = match fx {
            Effect::Left | Effect::Northwest | Effect::Southwest => -((x + w) as f32),
            Effect::Right | Effect::Northeast | Effect::Southeast => ow as f32 - x as f32,
            _ => 0.,
        };
        let dy = match fx {
            Effect::Top | Effect::Northwest | Effect::Northeast => -((y + h) as f32),
            Effect::Bottom | Effect::Southwest | Effect::Southeast => oh as f32 - y as f32,
            _ => 0.,
        };
        let left = x as i32 + offset.0.round() as i32 + (dx * (1. - t)).round() as i32;
        let top = y as i32 + offset.1.round() as i32 + (dy * (1. - t)).round() as i32;
        if !self.runs.is_empty()
            && matches!(
                fx,
                Effect::Cut
                    | Effect::Move
                    | Effect::Left
                    | Effect::Right
                    | Effect::Top
                    | Effect::Bottom
                    | Effect::Horizontal
                    | Effect::Vertical
                    | Effect::Stripsdownleft
            )
        {
            self.paint_runs(out, left, top, fx, t);
            return;
        }
        let center = (w as f32 * 0.5, h as f32 * 0.5);
        let rotating = matches!(fx, Effect::Spin | Effect::Zoom);
        let angle = if fx == Effect::Spin {
            std::f32::consts::TAU * t
        } else {
            0.
        };
        let (sin, cos) = angle.sin_cos();
        let margin = if rotating {
            (center.0.hypot(center.1) * t).ceil() as i32
        } else {
            0
        };
        let (x0, x1, y0, y1) = if rotating {
            let (cx, cy) = (left + w as i32 / 2, top + h as i32 / 2);
            (cx - margin, cx + margin + 1, cy - margin, cy + margin + 1)
        } else {
            (left, left + w as i32, top, top + h as i32)
        };
        for py in y0.max(0)..y1.min(oh as i32) {
            for px in x0.max(0)..x1.min(ow as i32) {
                let (mut sx, mut sy) = (px - left, py - top);
                if rotating {
                    let (a, b) = (sx as f32 - center.0, sy as f32 - center.1);
                    sx = (center.0 + (a * cos + b * sin) / t).round() as i32;
                    sy = (center.1 + (b * cos - a * sin) / t).round() as i32;
                    if sx < 0 || sy < 0 || sx >= w as i32 || sy >= h as i32 {
                        continue;
                    }
                }
                let (sx, sy) = (sx as usize, sy as usize);
                let fg = self.pixels[(sx, sy)];
                if fg.a() == 0 {
                    continue;
                }
                let (u, v) = ((sx as f32 + 0.5) / w as f32, (sy as f32 + 0.5) / h as f32);
                let threshold = match fx {
                    Effect::Wipedown => v,
                    Effect::Wipeup => 1. - v,
                    Effect::Wiperight => u,
                    Effect::Wipeleft => 1. - u,
                    Effect::Barnx => (u * 2. - 1.).abs(),
                    Effect::Barny => (v * 2. - 1.).abs(),
                    Effect::Horizontal => (v * 10.).fract(),
                    Effect::Vertical => (u * 10.).fract(),
                    Effect::Stripsdownleft => crate::motion::strips_down_left(u, v),
                    Effect::Dissolve => {
                        (((sx / 4 + sy / 4 * w) as u32).wrapping_mul(2654435761) >> 24) as f32
                            / 256.
                    }
                    Effect::Wheel => (((u - 0.5).atan2(0.5 - v) / std::f32::consts::TAU)
                        * self.cue.unwrap().spokes as f32)
                        .rem_euclid(1.),
                    _ => fx.mask(u, v).unwrap_or(0.),
                };
                if threshold > t {
                    continue;
                }
                let dst = &mut out[(px as usize, py as usize)];
                let opacity = if fx == Effect::Fade { t } else { 1. };
                if fg.a() == 255 && opacity == 1. {
                    *dst = fg;
                    continue;
                }
                let remain = 1. - fg.a() as f32 * opacity / 255.;
                let mix = |a: u8, b: u8| (a as f32 * opacity + b as f32 * remain).round() as u8;
                *dst = Color32::from_rgb(
                    mix(fg.r(), dst.r()),
                    mix(fg.g(), dst.g()),
                    mix(fg.b(), dst.b()),
                );
            }
        }
    }
}

#[test]
fn timing_curve_matches_author_controls() {
    for (t, expected) in [(0., 0.), (0.25, 0.125), (0.5, 0.5), (0.75, 0.875), (1., 1.)] {
        assert_eq!(ease(t, [0.5, 0.5]), expected);
        assert_eq!(ease(t, [0., 0.]), t);
    }
}
#[test]
fn translucent_entrance_and_exit_match_byte_composition() {
    for exit in [false, true] {
        let plane = Plane {
            runs: vec![],
            cue: Some(Cue {
                effect: Effect::Fade,
                ms: 500,
                ..Default::default()
            }),
            delay: 0,
            exit,
            route: vec![],
            origin: [0, 0],
            easing: [0., 0.],
            pixels: ColorImage::new([1, 1], premultiply(240, 120, 60, 128)),
        };
        for (ms, r) in [(0., 0), (250., 60), (500., 120)] {
            let mut out = ColorImage::new([1, 1], Color32::BLACK);
            plane.paint(&mut out, if exit { 500. - ms } else { ms });
            assert_eq!(out[(0, 0)].r(), r);
        }
    }
}
