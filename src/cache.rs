//! Best-effort, per-user import cache. Only complete entries are published.
//! No source media or user-selected directories are modified.
use crate::{
    media::{Fps, Kind, Probe},
    pages::Pages,
};
use eframe::egui::ColorImage;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

const LIMIT: u64 = 512 * 1024 * 1024;
const MAX_ENTRY: u64 = 128 * 1024 * 1024;
const VERSION: u8 = 19;

#[derive(Serialize, Deserialize, Hash, PartialEq)]
struct Key {
    version: u8,
    fonts: [Option<SystemTime>; 2],
    path: PathBuf,
    modified: SystemTime,
    len: u64,
}
#[derive(Serialize, Deserialize)]
struct Header {
    #[serde(default)]
    matrix: Option<crate::media::Matrix>,
    key: Key,
    size: [usize; 2],
    fps: Fps,
    kind: Kind,
    length: f64,
    audio: bool,
    poster: Option<[usize; 2]>,
    pages: usize,
    effects: Vec<Vec<crate::motion::Cue>>,
}
pub struct Entry {
    key: Key,
    file: PathBuf,
}

fn write_block(out: &mut File, bytes: &[u8]) -> io::Result<()> {
    out.write_all(&(bytes.len() as u64).to_le_bytes())?;
    out.write_all(&crc32fast::hash(bytes).to_le_bytes())?;
    out.write_all(bytes)
}
fn read_block(input: &mut File, limit: u64) -> Option<Vec<u8>> {
    let mut len = [0; 8];
    let mut crc = [0; 4];
    input.read_exact(&mut len).ok()?;
    input.read_exact(&mut crc).ok()?;
    let len = u64::from_le_bytes(len);
    if len == 0 || len > limit {
        return None;
    }
    let mut bytes = vec![0; len as usize];
    input.read_exact(&mut bytes).ok()?;
    (crc32fast::hash(&bytes) == u32::from_le_bytes(crc)).then_some(bytes)
}
impl Entry {
    #[cfg(test)]
    fn new(root: &Path, path: &Path) -> Option<Self> {
        let path = path.canonicalize().ok()?;
        let meta = path.metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        Some(Self::from_stamp(
            root,
            path,
            meta.modified().ok()?,
            meta.len(),
        ))
    }
    pub fn from_stamp(root: &Path, path: PathBuf, modified: SystemTime, len: u64) -> Self {
        let mut fonts = [None; 2];
        if path.extension().is_some_and(|e| {
            matches!(
                e.to_string_lossy().to_ascii_lowercase().as_str(),
                "ppt"
                    | "pps"
                    | "pptx"
                    | "ppsx"
                    | "pptm"
                    | "ppsm"
                    | "potx"
                    | "potm"
                    | "dps"
                    | "dpt"
                    | "odp"
                    | "html"
                    | "htm"
            )
        }) {
            fonts = [
                ("SystemRoot", "Fonts"),
                ("LOCALAPPDATA", "Microsoft/Windows/Fonts"),
            ]
            .map(|(base, dir)| {
                PathBuf::from(std::env::var_os(base)?)
                    .join(dir)
                    .metadata()
                    .ok()?
                    .modified()
                    .ok()
            });
        }
        let key = Key {
            fonts,
            version: if path.extension().is_some_and(|e| {
                matches!(
                    e.to_string_lossy().to_ascii_lowercase().as_str(),
                    "mp4"
                        | "mov"
                        | "m4v"
                        | "mkv"
                        | "avi"
                        | "webm"
                        | "ts"
                        | "wmv"
                        | "mts"
                        | "m2ts"
                        | "mpg"
                        | "mpeg"
                        | "flv"
                        | "3gp"
                        | "ogv"
                )
            }) {
                VERSION + 1
            } else {
                VERSION
            },
            path,
            modified,
            len,
        };
        let mut hash = DefaultHasher::new();
        key.hash(&mut hash);
        Self {
            key,
            file: root.join(format!("import-{:016x}.vrc", hash.finish())),
        }
    }
    pub fn load(&self) -> Option<Probe> {
        let mut file = File::open(&self.file).ok()?;
        if file.metadata().ok()?.len() > MAX_ENTRY {
            return None;
        }
        let h: Header = serde_json::from_slice(&read_block(&mut file, 256 * 1024)?).ok()?;
        if h.key != self.key
            || h.pages > 10000
            || h.size.contains(&0)
            || h.fps.den == 0
            || h.fps.num == 0
        {
            return None;
        }
        let mut pages = None;
        let poster = if h.pages > 0 {
            // Restore into the same session-owned workspace used by live renders.
            // Eviction or another process cannot invalidate a running show.
            let dir = tempfile::tempdir().ok()?;
            let mut doc = Pages::cached(dir, h.pages);
            if !h.effects.is_empty() {
                if h.effects.len() != h.pages
                    || h.effects.iter().any(|v| v.is_empty() || v.len() > 256)
                {
                    return None;
                }
                doc.steps.0 = h.effects.iter().map(Vec::len).collect();
                doc.effects = h.effects;
            }
            for n in 0..h.pages {
                for step in 0..doc.steps.of(n) {
                    let png = read_block(&mut file, 32 * 1024 * 1024)?;
                    let path = doc.page_file(n, step);
                    fs::write(&path, png).ok()?;
                    if step > 0 {
                        let planes = read_block(&mut file, 32 * 1024 * 1024)?;
                        if planes.len() > 1 {
                            fs::write(path.with_extension("fx"), planes).ok()?;
                        }
                    }
                }
            }
            let image = doc.read(0).ok()?;
            pages = Some(std::sync::Arc::new(doc));
            Some(image)
        } else if let Some([w, h]) = h.poster {
            let bytes = read_block(&mut file, 16 * 1024 * 1024)?;
            if w.checked_mul(h)?.checked_mul(4)? != bytes.len() {
                return None;
            }
            let pixels = bytemuck::try_cast_vec(bytes).ok()?;
            Some(ColorImage {
                size: [w, h],
                pixels,
            })
        } else if h.kind == Kind::Music {
            None
        } else {
            return None;
        };
        Some(Probe {
            path: h.key.path,
            size: h.size,
            fps: h.fps,
            matrix: h.matrix,
            kind: h.kind,
            length: h.length,
            audio: h.audio,
            poster: poster.map(Into::into),
            pages,
        })
    }

    pub fn save(&self, p: &Probe) -> io::Result<()> {
        let root = self.file.parent().unwrap();
        let pages = p.pages.as_ref().map_or(0, |doc| doc.count);
        if pages > 10000
            || p.path != self.key.path
            || p.pages.as_ref().is_some_and(|doc| {
                doc.wait_render().is_err() || (0..doc.count).any(|n| doc.partial(n))
            })
        {
            return Ok(());
        }
        let meta = p.path.metadata()?;
        if meta.len() != self.key.len || meta.modified()? != self.key.modified {
            return Ok(());
        }
        fs::create_dir_all(root)?;
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        let out = tmp.as_file_mut();
        let header = Header {
            key: Key {
                path: p.path.clone(),
                ..self.key
            },
            size: p.size,
            fps: p.fps,
            matrix: p.matrix,
            kind: p.kind,
            length: p.length,
            audio: p.audio,
            poster: p.poster.as_ref().map(|i| i.size),
            pages,
            effects: p
                .pages
                .as_ref()
                .map(|d| d.effects.clone())
                .unwrap_or_default(),
        };
        write_block(out, &serde_json::to_vec(&header)?)?;
        if let Some(doc) = &p.pages {
            let mut total = 0;
            for n in 0..pages {
                for step in 0..doc.steps.of(n) {
                    let path = doc.page_file(n, step);
                    let size = path.metadata()?.len();
                    total += size + 12;
                    if size > 32 * 1024 * 1024 || total + 256 * 1024 > MAX_ENTRY {
                        return Ok(());
                    }
                    write_block(out, &fs::read(&path)?)?;
                    if step > 0 {
                        let layers = path.with_extension("fx");
                        let data = if layers.is_file() {
                            fs::read(layers)?
                        } else {
                            vec![0]
                        };
                        total += data.len() as u64 + 12;
                        if total + 256 * 1024 > MAX_ENTRY {
                            return Ok(());
                        }
                        write_block(out, &data)?;
                    }
                }
            }
        } else if let Some(image) = &p.poster {
            // Preserve the exact premultiplied sRGBA disk format without
            // a second full-size byte buffer.
            write_block(out, bytemuck::cast_slice(&image.pixels))?;
        }
        let added = tmp.as_file().metadata()?.len();
        tmp.persist(&self.file)?;
        // Avoid O(n²) directory walks during a batch. Rescan on first write
        // and whenever our conservative free-space estimate runs out.
        static SPACE: std::sync::Mutex<Option<(PathBuf, u64)>> = std::sync::Mutex::new(None);
        if let Ok(mut space) = SPACE.lock() {
            if let Some((dir, left)) = space.as_mut()
                && dir == root
                && *left >= added
            {
                *left -= added;
            } else {
                *space = Some((root.to_owned(), trim(root)));
            }
        }
        Ok(())
    }
}

// Delete only our own generated cache files, oldest writes first.
fn trim(root: &Path) -> u64 {
    let Ok(dir) = fs::read_dir(root) else {
        return 0;
    };
    let mut total = 0;
    let mut items = vec![];
    for entry in dir.flatten() {
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_prefix("import-")?.strip_suffix(".vrc"))
        else {
            continue;
        };
        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if let Ok(m) = entry.metadata()
            && m.is_file()
        {
            total += m.len();
            items.push((m.modified().ok(), entry.path(), m.len()));
        }
    }
    if total <= LIMIT {
        return LIMIT - total;
    }
    items.sort_unstable();
    for (_, path, len) in items {
        if fs::remove_file(path).is_ok() {
            total -= len;
        }
        if total <= LIMIT * 9 / 10 {
            break;
        }
    }
    LIMIT.saturating_sub(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn poster_roundtrip_and_stale_entries() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sample.png");
        image::RgbaImage::from_pixel(32, 16, image::Rgba([201, 23, 83, 139]))
            .save(&path)
            .unwrap();
        let p = crate::media::probe(path.clone()).unwrap();
        let entry = Entry::new(root.path(), &path).unwrap();
        entry.save(&p).unwrap();
        let hit = Entry::new(root.path(), &path).unwrap().load().unwrap();
        assert_eq!(p.poster, hit.poster);
        let queued = p.clone();
        assert!(std::sync::Arc::ptr_eq(
            p.poster.as_ref().unwrap(),
            queued.poster.as_ref().unwrap()
        ));
        let mut cache = fs::read(&entry.file).unwrap();
        *cache.last_mut().unwrap() ^= 1;
        fs::write(&entry.file, cache).unwrap();
        assert!(entry.load().is_none());
        entry.save(&p).unwrap();
        fs::write(&path, b"replaced").unwrap();
        assert!(Entry::new(root.path(), &path).unwrap().load().is_none());
        fs::remove_file(path.clone()).unwrap();
        assert!(Entry::new(root.path(), &path).is_none());
    }

    #[test]
    fn embedded_slides_keep_timing_order_pixels_and_cache() {
        use crate::motion::Effect::*;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("animation.pptx");
        fs::write(&path, include_bytes!("../tests/fixtures/clicks.zip")).unwrap();
        let p = crate::media::probe(path.clone()).unwrap();
        let entry = Entry::new(root.path(), &path).unwrap();
        entry.save(&p).unwrap();
        for probe in [p, entry.load().unwrap()] {
            let doc = probe.pages.unwrap();
            assert_eq!(
                doc.effects
                    .iter()
                    .map(|row| row.iter().map(|c| c.effect).collect::<Vec<_>>())
                    .collect::<Vec<_>>(),
                vec![vec![Cut, Left, Dissolve, Horizontal], vec![Vertical]]
            );
            for step in 0..=3 {
                let img = doc.read_step(0, step).unwrap();
                for i in 1..=3 {
                    assert_eq!(
                        img[(250 * i + 10, 150)].g(),
                        if i <= step { 0 } else { 255 }
                    );
                }
            }
        }
    }

    #[test]
    fn z_order_delays_path_and_paragraph_geometry_survive_cache() {
        use crate::planes::Scene;
        use eframe::egui::Color32;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("layers.pptx");
        fs::write(&path, include_bytes!("../tests/fixtures/layers.zip")).unwrap();
        let probe = crate::media::probe(path.clone()).unwrap();
        let entry = Entry::new(root.path(), &path).unwrap();
        entry.save(&probe).unwrap();
        for p in [probe, entry.load().unwrap()] {
            let doc = p.pages.unwrap();
            let scene =
                |step| Scene::load(&doc.page_file(0, step).with_extension("fx"), p.size).unwrap();
            // Master supplies dimensions and ink, layout supplies the offset
            // and centering, slide supplies only text and normal autofit.
            let title = doc.read(1).unwrap();
            let bounds = title
                .pixels
                .iter()
                .enumerate()
                .filter(|(_, c)| c.g() > c.r())
                .fold([1600, 900, 0, 0], |[l, t, r, b], (i, _)| {
                    [
                        l.min(i % 1600),
                        t.min(i / 1600),
                        r.max(i % 1600),
                        b.max(i / 1600),
                    ]
                });
            let [l, t, r, b] = bounds;
            assert!(
                l >= 720 && t >= 350 && r <= 1090 && b <= 445 && r > l + 240,
                "{bounds:?}"
            );
            assert!(title.pixels.contains(&Color32::from_rgb(0, 187, 66)));
            let first = scene(1);
            assert_eq!(first.duration, 1400);
            let mid = first.sample(500.);
            assert_eq!(mid[(250, 80)], Color32::RED);
            assert_eq!(mid[(325, 80)], Color32::GREEN);
            assert_eq!(mid[(450, 240)], Color32::WHITE);
            let half = first.sample(1000.)[(450, 240)];
            assert!((126..=129).contains(&half.r()) && half.b() == 255);
            let before = doc.read_step(0, 1).unwrap();
            let after = doc.read_step(0, 2).unwrap();
            let ink = |img: &ColorImage, x0, y0| {
                (y0..y0 + 44)
                    .flat_map(|y| (x0..x0 + 400).map(move |x| img[(x, y)]))
                    .filter(|p| p.r() < 100)
                    .count()
            };
            assert!(ink(&before, 100, 460) > 0 && ink(&before, 740, 460) > 0);
            assert_eq!(ink(&before, 100, 510), 0);
            assert!(ink(&after, 100, 510) > 0);
            assert_eq!(
                before.pixels[450 * 1600..500 * 1600],
                after.pixels[450 * 1600..500 * 1600]
            );
            assert_eq!(before.pixels[570 * 1600..], after.pixels[570 * 1600..]);
            let path = scene(3);
            assert_eq!(path.sample(250.)[(900, 370)], Color32::RED);
            let end = doc.read_step(0, 3).unwrap();
            assert_eq!(end[(1100, 80)], Color32::RED);
            assert_eq!(end[(700, 80)], Color32::WHITE);
            assert_eq!(path.sample(500.)[(1100, 80)], end[(1100, 80)]);
        }
    }

    #[test]
    fn cached_document_keeps_all_pages_after_eviction() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("document.pdf");
        fs::write(&path, b"fixture").unwrap();
        let dir = tempfile::tempdir().unwrap();
        for n in 0..3 {
            image::RgbImage::new(10 + n, 12)
                .save(dir.path().join(format!("{n}.png")))
                .unwrap();
        }
        let pages = Pages::cached(dir, 3);
        let p = Probe {
            matrix: None,
            path: path.canonicalize().unwrap(),
            poster: None,
            pages: Some(std::sync::Arc::new(pages)),
            kind: Kind::Still,
            size: [10, 12],
            audio: false,
            length: 0.,
            fps: Fps::default(),
        };
        let entry = Entry::new(root.path(), &path).unwrap();
        entry.save(&p).unwrap();
        let hit = entry.load().unwrap();
        fs::remove_file(&entry.file).unwrap();
        assert_eq!(hit.poster.unwrap().size, [10, 12]);
        assert_eq!(hit.pages.unwrap().read(2).unwrap().size, [12, 12]);
    }
}
