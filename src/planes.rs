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
struct Stripe<'a> {
    pixels: &'a mut [Color32],
    size: [usize; 2],
    first: usize,
}
impl<'a> Stripe<'a> {
    fn full(img: &'a mut ColorImage) -> Self {
        Self {
            pixels: &mut img.pixels,
            size: img.size,
            first: 0,
        }
    }
    fn end(&self) -> i32 {
        (self.first + self.pixels.len() / self.size[0]) as i32
    }
}
pub struct Scene {
    base: ColorImage,
    blinds: Option<Blinds>,
    planes: Vec<Plane>,
    pub duration: u32,
}
// Multiple synchronous vertical blinds may overlap. Each column has a
// short ordered sequence of visibility changes. Cache the exact composites
// at those boundaries, rather than blending all layers on every frame.
struct Blinds {
    thresholds: Vec<[f32; 3]>,
    middle: [ColorImage; 2],
    shown: ColorImage,
}
impl Blinds {
    fn prepare(base: &mut ColorImage, planes: &[Plane], duration: u32) -> Option<Self> {
        let [w, h] = base.size;
        if planes.len() < 2 || base.pixels.len() > 1_600_000 {
            return None;
        }
        let mut thresholds = vec![[2f32; 3]; w];
        let mut count = 0;
        for p in planes {
            if !p.route.is_empty() {
                return None;
            }
            let Some(c) = p.cue else { continue };
            if c.effect != Effect::Vertical
                || c.ms as u32 != duration
                || p.delay != 0
                || p.exit
                || p.easing != [0., 0.]
                || p.runs.is_empty()
            {
                return None;
            }
            count += 1;
            let width = p.pixels.width();
            for (i, pair) in thresholds[p.origin[0]..p.origin[0] + width]
                .iter_mut()
                .enumerate()
            {
                if pair[2] != 2. {
                    return None;
                }
                let edge = (((i as f32 + 0.5) / width as f32) * 10.).fract();
                pair[2] = edge;
                pair.sort_by(f32::total_cmp);
            }
        }
        if count < 2 {
            return None;
        }
        let mut middle = [base.clone(), base.clone()];
        let mut shown = base.clone();
        for p in planes {
            p.paint(&mut shown, duration as f32);
            if p.cue.is_none() {
                p.paint(base, 0.);
                for image in &mut middle {
                    p.paint(image, 0.);
                }
                continue;
            }
            let [x, y] = p.origin;
            let [pw, ph] = p.pixels.size;
            // Each intermediate image contains all layers that have appeared
            // by the given threshold, in authored stacking order.
            for (index, image) in middle.iter_mut().enumerate() {
                let mut ranges = Vec::new();
                let mut start = None;
                for i in 0..=pw {
                    let edge = (((i as f32 + 0.5) / pw as f32) * 10.).fract();
                    if i < pw
                        && edge <= thresholds[x + i][index]
                        && thresholds[x + i][index + 1] < 2.
                    {
                        start.get_or_insert(i);
                    } else if let Some(l) = start.take() {
                        ranges.push((l, i));
                    }
                }
                for j in y..(y + ph).min(h) {
                    for &(l, r) in &ranges {
                        let k = j * w + x;
                        let s = (j - y) * pw;
                        for &(a, b, opaque) in &p.runs[j - y] {
                            let (lo, hi) = (a.max(l), b.min(r));
                            if lo >= hi {
                                continue;
                            }
                            let dst = &mut image.pixels[k + lo..k + hi];
                            let src = &p.pixels.pixels[s + lo..s + hi];
                            if opaque {
                                dst.copy_from_slice(src);
                            } else {
                                stage_gpu::over(dst, src);
                            }
                        }
                    }
                }
            }
        }
        Some(Self {
            thresholds,
            middle,
            shown,
        })
    }
    fn paint(&self, base: &ColorImage, old: f32, t: f32, dst: &mut ColorImage) {
        let level = |pair: [f32; 3], v: f32| {
            if v <= 0. || v < pair[0] {
                0
            } else if v < pair[1] && pair[1] < 2. {
                1
            } else if v < pair[2] && pair[2] < 2. {
                2
            } else {
                3
            }
        };
        let mut spans = Vec::new();
        let mut x = 0;
        while x < self.thresholds.len() {
            let pair = self.thresholds[x];
            let n = level(pair, t);
            if n == level(pair, old) {
                x += 1;
                continue;
            }
            let start = x;
            x += 1;
            while x < self.thresholds.len()
                && level(self.thresholds[x], t) == n
                && level(self.thresholds[x], old) != n
            {
                x += 1;
            }
            spans.push((start, x, n));
        }
        let images = [base, &self.middle[0], &self.middle[1], &self.shown];
        let w = base.width();
        stage_gpu::bands(&mut dst.pixels, w, |first, part| {
            for (j, row) in part.chunks_exact_mut(w).enumerate() {
                let off = (j + first) * w;
                for &(l, r, n) in &spans {
                    row[l..r].copy_from_slice(&images[n].pixels[off + l..off + r]);
                }
            }
        });
    }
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
        // A path is flattened into linear segments. Their entire swept area
        // lies within the endpoint envelope, including off-canvas positions.
        // Bake later captions only when none of them can occlude that area.
        if let Some((moving, overlay)) = planes.split_first()
            && !moving.route.is_empty()
            && !overlay.is_empty()
            && overlay
                .iter()
                .all(|p| p.cue.is_none() && p.route.is_empty() && !moving.crosses(p))
        {
            for plane in planes.drain(1..) {
                plane.paint(&mut base, 0.);
            }
        }
        if let Some(blinds) = Blinds::prepare(&mut base, &planes, duration) {
            return Some(Self {
                base,
                blinds: Some(blinds),
                planes: Vec::new(),
                duration,
            });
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
            first.paint_runs(
                &mut Stripe::full(&mut shown),
                x as i32,
                y as i32,
                Effect::Cut,
                1.,
            );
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
            blinds: None,
            planes,
            duration,
        })
    }
    #[cfg(test)]
    pub fn sample(&self, ms: f32) -> ColorImage {
        self.render(ms, None)
    }
    pub fn render(&self, ms: f32, spare: Option<(f32, ColorImage)>) -> ColorImage {
        if let Some(blinds) = &self.blinds {
            let (old, mut out) = spare.unwrap_or_else(|| (0., self.base.clone()));
            let d = self.duration as f32;
            blinds.paint(&self.base, old / d, ms / d, &mut out);
            return out;
        }
        if let [p] = self.planes.as_slice()
            && !p.runs.is_empty()
            && (!p.route.is_empty()
                || p.cue.is_some_and(|c| {
                    matches!(
                        c.effect,
                        Effect::Bottom
                            | Effect::Top
                            | Effect::Right
                            | Effect::Left
                            | Effect::Northwest
                            | Effect::Southwest
                            | Effect::Northeast
                            | Effect::Southeast
                    )
                }))
        {
            let size = self.base.size;
            let (old, mut out) = match spare {
                Some((old, img)) => (p.placement(old, size), img),
                None => (None, self.base.clone()),
            };
            let current = p.placement(ms, size);
            stage_gpu::bands(&mut out.pixels, size[0], |first, pixels| {
                let mut band = Stripe {
                    pixels,
                    size,
                    first,
                };
                if let Some((_, _, left, top)) = old {
                    p.restore_translation(
                        &mut band,
                        &self.base,
                        (left, top),
                        current.map(|(_, _, x, y)| (x, y)),
                    );
                }
                if let Some((_, _, left, top)) = current {
                    p.paint_runs(&mut band, left, top, Effect::Cut, 1.);
                }
            });
            return out;
        }
        if self.planes.len() > 1
            || self.planes.first().is_some_and(|p| {
                !p.route.is_empty()
                    || p.cue.is_some_and(|c| {
                        matches!(
                            c.effect,
                            Effect::Bottom | Effect::Top | Effect::Left | Effect::Right
                        )
                    })
            })
        {
            let restore = spare.is_some();
            let mut out = spare
                .map(|(_, img)| img)
                .unwrap_or_else(|| self.base.clone());
            let size = out.size;
            stage_gpu::bands(&mut out.pixels, size[0], |first, pixels| {
                if restore {
                    let start = first * size[0];
                    pixels.copy_from_slice(&self.base.pixels[start..start + pixels.len()]);
                }
                let mut stripe = Stripe {
                    pixels,
                    size,
                    first,
                };
                for plane in &self.planes {
                    plane.paint_band(&mut stripe, ms);
                }
            });
            return out;
        }
        let mut out = if let Some((old, mut img)) = spare {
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
                if !p.runs.is_empty()
                    && let Some(cue) = p.cue
                    && matches!(cue.effect, Effect::Horizontal | Effect::Stripsdownleft)
                {
                    // This mask already includes the static foreground. Only the
                    // symmetric difference changes, including on reverse seeks.
                    let progress = |at: f32| {
                        let t = ((at - p.delay as f32) / f32::from(cue.ms)).clamp(0., 1.);
                        let t = if p.easing == [0., 0.] {
                            t
                        } else {
                            ease(t, p.easing)
                        };
                        if p.exit { 1. - t } else { t }
                    };
                    let (before, after) = (progress(old), progress(ms));
                    for j in 0..h {
                        let v = (j as f32 + 0.5) / h as f32;
                        let edge = |t: f32| {
                            if t <= 0. {
                                return w;
                            }
                            if t >= 1. {
                                return 0;
                            }
                            if cue.effect == Effect::Horizontal {
                                return if (v * 10.).fract() <= t { 0 } else { w };
                            }
                            let (mut lo, mut hi) = (0, w);
                            while lo < hi {
                                let mid = (lo + hi) / 2;
                                if crate::motion::strips_down_left((mid as f32 + 0.5) / w as f32, v)
                                    > t
                                {
                                    lo = mid + 1
                                } else {
                                    hi = mid;
                                }
                            }
                            lo
                        };
                        let (a, b) = (edge(before), edge(after));
                        if a == b {
                            continue;
                        }
                        let pos = (y + j) * self.base.width() + x;
                        for &(lo, hi, _) in &p.runs[j] {
                            let (l, r) = (lo.max(a.min(b)), hi.min(a.max(b)));
                            if l >= r {
                                continue;
                            }
                            let src = if a > b {
                                &p.pixels.pixels[j * w + l..j * w + r]
                            } else {
                                &self.base.pixels[pos + l..pos + r]
                            };
                            img.pixels[pos + l..pos + r].copy_from_slice(src);
                        }
                    }
                    return img;
                }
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
    fn paint_runs(&self, out: &mut Stripe<'_>, left: i32, top: i32, fx: Effect, t: f32) {
        let [ow, _] = out.size;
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
        for py in top.max(out.first as i32)..(top + h as i32).min(out.end()) {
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
            let row_start = (py as usize - out.first) * ow;
            let dst = &mut out.pixels[row_start..row_start + ow];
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
        self.paint_band(&mut Stripe::full(out), ms);
    }
    fn crosses(&self, other: &Plane) -> bool {
        let [x, y] = self.origin.map(|x| x as f32);
        let [w, h] = self.pixels.size.map(|x| x as f32);
        let [ox, oy] = other.origin.map(|x| x as f32);
        let [ow, oh] = other.pixels.size.map(|x| x as f32);
        let [l, t, r, b] = self.route.iter().fold(
            [
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            ],
            |[l, t, r, b], &(dx, dy, _)| [l.min(dx), t.min(dy), r.max(dx), b.max(dy)],
        );
        x + l - 1. < ox + ow && y + t - 1. < oy + oh && x + r + w + 1. > ox && y + b + h + 1. > oy
    }

    /// Restore the previous stamp, except where an incoming opaque span
    /// will replace it. Translucent pixels must always blend over the base.
    fn restore_translation(
        &self,
        out: &mut Stripe<'_>,
        base: &ColorImage,
        old: (i32, i32),
        current: Option<(i32, i32)>,
    ) {
        let [w, h] = self.pixels.size;
        let width = out.size[0];
        let clamp = |x: i32| x.clamp(0, width as i32) as usize;
        let (left, top) = old;
        let (l, r) = (clamp(left), clamp(left + w as i32));
        if l >= r {
            return;
        }
        for y in top.max(out.first as i32)..(top + h as i32).min(out.end()) {
            let off = (y as usize - out.first) * width;
            let row = &mut out.pixels[off..off + width];
            let src = &base.pixels[y as usize * width..(y as usize + 1) * width];
            let mut cursor = l;
            if let Some((x, t)) = current
                && let Some(runs) = self.runs.get((y - t) as usize)
            {
                for &(a, b, opaque) in runs {
                    if !opaque {
                        continue;
                    }
                    let next = clamp(x + a as i32).min(r);
                    if cursor < next {
                        row[cursor..next].copy_from_slice(&src[cursor..next]);
                    }
                    cursor = cursor.max(clamp(x + b as i32));
                    if cursor >= r {
                        break;
                    }
                }
            }
            if cursor < r {
                row[cursor..r].copy_from_slice(&src[cursor..r]);
            }
        }
    }

    fn placement(&self, ms: f32, [ow, oh]: [usize; 2]) -> Option<(Effect, f32, i32, i32)> {
        let [x, y] = self.origin;
        let [w, h] = self.pixels.size;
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
            return None;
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
        Some((fx, t, left, top))
    }

    fn paint_band(&self, out: &mut Stripe<'_>, ms: f32) {
        let [w, h] = self.pixels.size;
        let ow = out.size[0];
        let Some((fx, t, left, top)) = self.placement(ms, out.size) else {
            return;
        };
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
        let center = ((w - 1) as f32 * 0.5, (h - 1) as f32 * 0.5);
        let rotating = matches!(fx, Effect::Spin | Effect::Zoom);
        let angle = if fx == Effect::Spin {
            std::f32::consts::TAU * t
        } else {
            0.
        };
        let (sin, cos) = angle.sin_cos();
        let margin = if rotating {
            ((w as f32).hypot(h as f32) * t * 0.5).ceil() as i32 + 1
        } else {
            0
        };
        let (x0, x1, y0, y1) = if rotating {
            let (cx, cy) = (left + w as i32 / 2, top + h as i32 / 2);
            (cx - margin, cx + margin + 1, cy - margin, cy + margin + 1)
        } else {
            (left, left + w as i32, top, top + h as i32)
        };
        for py in y0.max(out.first as i32)..y1.min(out.end()) {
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
                let dst = &mut out.pixels[(py as usize - out.first) * ow + px as usize];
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
fn translated_layers_restore_exact_pixels_on_seek_and_exit() {
    let base = ColorImage::new([67, 45], Color32::from_rgb(43, 61, 93));
    for (effect, exit) in [
        (Effect::Move, false),
        (Effect::Bottom, false),
        (Effect::Northwest, true),
        (Effect::Left, true),
    ] {
        let mut p = Plane {
            runs: vec![],
            cue: Some(Cue {
                effect,
                ms: 1000,
                ..Default::default()
            }),
            delay: 50,
            exit,
            route: if effect == Effect::Move {
                vec![(-67., -16., 0.), (7., 23., 84.), (65., -9., 151.)]
            } else {
                vec![]
            },
            origin: [13, 7],
            easing: [0.3, 0.2],
            pixels: ColorImage::new([40, 33], Color32::WHITE),
        };
        for (i, c) in p.pixels.pixels.iter_mut().enumerate() {
            if i % 5 == 0 {
                *c = Color32::TRANSPARENT;
            } else if i % 7 == 0 {
                *c = premultiply(230, 110, 15, 113);
            }
        }
        p.prepare();
        if effect == Effect::Move {
            assert!(p.crosses(&p));
        }
        let scene = Scene {
            base: base.clone(),
            planes: vec![p],
            duration: 1050,
            blinds: None,
        };
        let mut spare = None;
        for ms in [
            0., 100., 390., 524., 570., 800., 960., 600., 10., 1125., 490.,
        ] {
            let mut reference = base.clone();
            scene.planes[0].paint(&mut reference, ms);
            let actual = scene.render(ms, spare.take());
            assert_eq!(reference, actual, "{effect:?} {ms}");
            spare = Some((ms, actual));
        }
    }
}

#[test]
fn overlapping_blinds_match_unflattened_planes() {
    let mut planes = vec![];
    for (x, w) in [(0, 80), (2, 40), (22, 18), (9, 64)] {
        let mut plane = Plane {
            runs: vec![],
            cue: (x != 9).then_some(Cue {
                effect: Effect::Vertical,
                ms: 500,
                ..Default::default()
            }),
            delay: 0,
            exit: false,
            route: vec![],
            origin: [x, 0],
            easing: [0., 0.],
            pixels: ColorImage::new([w, 5], premultiply(x as u8 * 10, 50, 127, 129)),
        };
        plane.prepare();
        planes.push(plane);
    }
    let original = ColorImage::new([80, 5], Color32::WHITE);
    let mut base = original.clone();
    let mask = Blinds::prepare(&mut base, &planes, 500).unwrap();
    let mut current = base.clone();
    let mut last = 0.;
    for ms in [50., 125., 330., 74., 500., 0.] {
        let mut expected = original.clone();
        for plane in &planes {
            plane.paint(&mut expected, ms);
        }
        mask.paint(&base, last, ms / 500., &mut current);
        assert_eq!(current, expected);
        last = ms / 500.;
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
