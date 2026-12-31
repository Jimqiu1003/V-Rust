//! Static imported pictures. Keep ordinary shows hot, archive excess
//! images as the exact premultiplied bytes we imported. A changed source
//! file can never change a later TAKE without an explicit relink.
use crate::{Console, Kind, media};
use crossbeam_channel::{Receiver, Sender, TryRecvError, TrySendError, bounded};
use eframe::egui::{Color32, ColorImage, Context, TextureHandle};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, Write},
    sync::{
        Arc, Weak,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

#[cfg(test)]
mod tests;

const HOT_BYTES: usize = 96 * 1024 * 1024;

/// Reservations travel with the reply. Stale replies, relinks, removal
/// and whole-project replacement release them through Drop.
#[derive(Clone)]
pub(crate) struct Budget {
    used: Arc<AtomicUsize>,
    limit: usize,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            used: Arc::default(),
            limit: HOT_BYTES,
        }
    }
}
pub(crate) struct Lease {
    used: Arc<AtomicUsize>,
    bytes: usize,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.used.fetch_sub(self.bytes, Relaxed);
    }
}
pub(crate) enum Backing {
    Hot(Lease),
    Cold(Arc<Snapshot>),
}
impl Budget {
    /// Executed on an import lane, never on the UI thread. A full or
    /// unwritable temp drive falls back to the original resident texture.
    pub(crate) fn prepare(&self, probe: &media::Probe) -> Option<Backing> {
        if probe.kind != Kind::Still || probe.pages.is_some() {
            return None;
        }
        let image = probe.poster.as_ref()?;
        let bytes = std::mem::size_of_val(image.pixels.as_slice());
        if self
            .used
            .try_update(Relaxed, Relaxed, |n| {
                n.checked_add(bytes).filter(|sum| *sum <= self.limit)
            })
            .is_ok()
        {
            return Some(Backing::Hot(Lease {
                used: self.used.clone(),
                bytes,
            }));
        }
        // Never spend the last GiB of the temp volume on the library.
        // This is a best-effort check, not a reservation for the recorder.
        let free = stage_window::free_bytes(&std::env::temp_dir())?;
        if !room_for_snapshot(free, bytes) {
            return None;
        }
        Snapshot::save(image)
            .ok()
            .map(|s| Backing::Cold(Arc::new(s)))
    }
}

fn room_for_snapshot(available: u64, bytes: usize) -> bool {
    available.saturating_sub(bytes as u64) >= 1024 * 1024 * 1024
}

pub(crate) struct Snapshot {
    file: File,
    size: [usize; 2],
    crc: u32,
}
impl Snapshot {
    fn save(image: &ColorImage) -> io::Result<Self> {
        let mut file = tempfile::tempfile()?;
        let bytes = bytemuck::cast_slice(&image.pixels);
        file.write_all(bytes)?;
        Ok(Self {
            file,
            size: image.size,
            crc: crc32fast::hash(bytes),
        })
    }
    // Exactly one reader per catalog. The original file has already been
    // filled completely before its handle crosses the worker channel.
    fn read(&self) -> io::Result<ColorImage> {
        let mut file = &self.file;
        file.rewind()?;
        let mut image = ColorImage::new(self.size, Color32::TRANSPARENT);
        let bytes = bytemuck::cast_slice_mut(&mut image.pixels);
        file.read_exact(bytes)?;
        if crc32fast::hash(bytes) != self.crc {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid static frame",
            ));
        }
        Ok(image)
    }
}

struct Load {
    data: Weak<Snapshot>,
    reply: Sender<io::Result<ColorImage>>,
    ctx: Context,
}
fn reader() -> Sender<Load> {
    let (tx, rx) = bounded::<Load>(16);
    // A single low-depth disk lane, created only for oversized shows.
    let _ = std::thread::Builder::new()
        .name("still-read".into())
        .spawn(move || {
            for job in rx {
                if let Some(data) = job.data.upgrade()
                    && job.reply.send(data.read()).is_ok()
                {
                    job.ctx.request_repaint();
                }
            }
        });
    tx
}

struct Tile {
    data: Arc<Snapshot>,
    thumb: TextureHandle,
    loading: Option<Receiver<io::Result<ColorImage>>>,
}
#[derive(Default)]
pub(crate) struct Pictures {
    hot: HashMap<usize, Lease>,
    tiles: HashMap<usize, Tile>,
    active: Vec<usize>,
    reader: Option<Sender<Load>>,
}

impl Pictures {
    pub(crate) fn remove(&mut self, id: usize) {
        self.hot.remove(&id);
        self.tiles.remove(&id);
        self.active.retain(|n| *n != id);
    }

    /// Reserve a full texture or a library-only thumbnail. The thumbnail
    /// is deliberately kept outside Source so a deck cannot air it.
    pub(crate) fn attach(
        &mut self,
        ctx: &Context,
        id: usize,
        full: Arc<ColorImage>,
        backing: Option<Backing>,
        pinned: bool,
    ) -> Option<TextureHandle> {
        match backing {
            Some(Backing::Hot(lease)) => {
                self.hot.insert(id, lease);
            }
            Some(Backing::Cold(data)) => {
                let thumb = crate::resume::thumbnail(ctx, &full);
                self.tiles.insert(
                    id,
                    Tile {
                        data,
                        thumb,
                        loading: None,
                    },
                );
                if !pinned {
                    return None;
                }
                self.active.push(id);
            }
            None => {}
        }
        Some(media::texture(ctx, full))
    }
}

impl super::Catalog {
    pub fn thumbnail(&self, id: usize) -> Option<&TextureHandle> {
        self.pictures.tiles.get(&id).map(|v| &v.thumb)
    }

    pub fn needs_picture(&self, id: usize) -> bool {
        self.pictures.tiles.contains_key(&id) && self.get(id).is_some_and(|s| s.poster.is_none())
    }
}

impl Console {
    /// Current buses, overlays, both stage layouts and the next two cues
    /// form a small working set. Release everything else. Freeze, transition
    /// and already submitted frames hold independent texture handles.
    pub(crate) fn poll_pictures(
        &mut self,
        ctx: &Context,
        cues: [Option<usize>; 2],
        allow_upload: bool,
    ) -> usize {
        if self.catalog.pictures.tiles.is_empty() {
            return 0;
        }
        let wanted = [
            Some(self.playout.bus.preview),
            Some(self.playout.bus.program),
            self.hall.split.then_some(self.hall.posters[0]).flatten(),
            self.hall.split.then_some(self.hall.posters[1]).flatten(),
            self.hall_draft.and_then(|d| d.posters[0]),
            self.hall_draft.and_then(|d| d.posters[1]),
            cues[0],
            cues[1],
        ];
        let layers = self
            .controls
            .layers
            .each_ref()
            .map(|layer| layer.as_ref().map(|d| d.id));
        let next = self.controls.loading_layer.map(|p| p.map(|(id, _)| id));
        let required = wanted.into_iter().chain(layers).chain(next).flatten();
        let catalog = &mut self.catalog;
        let super::Catalog {
            pictures,
            sources,
            positions,
            ..
        } = catalog;
        pictures.active.retain(|id| {
            if required.clone().any(|n| n == *id) {
                return true;
            }
            if let Some(&i) = positions.get(id) {
                sources[i].poster = None;
            }
            if let Some(tile) = pictures.tiles.get_mut(id) {
                tile.loading = None;
            }
            false
        });
        for id in required {
            if positions.get(&id).is_some_and(|&i| !sources[i].offline)
                && pictures.tiles.contains_key(&id)
                && !pictures.active.contains(&id)
            {
                pictures.active.push(id);
            }
        }
        let mut uploaded = 0;
        for &id in &pictures.active {
            let Some(&index) = positions.get(&id) else {
                continue;
            };
            let source = &mut sources[index];
            if source.poster.is_some() || source.offline {
                continue;
            }
            let tile = pictures.tiles.get_mut(&id).unwrap();
            if tile.loading.is_none() {
                let (reply, rx) = bounded(1);
                let job = Load {
                    data: Arc::downgrade(&tile.data),
                    reply,
                    ctx: ctx.clone(),
                };
                if let Err(TrySendError::Full(_)) =
                    pictures.reader.get_or_insert_with(reader).try_send(job)
                {
                    ctx.request_repaint_after(Duration::from_millis(8));
                    continue;
                }
                tile.loading = Some(rx);
            }
            if !allow_upload || uploaded != 0 {
                ctx.request_repaint();
                continue;
            }
            match tile.loading.as_ref().unwrap().try_recv() {
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(25));
                    continue;
                }
                Ok(Ok(image)) => {
                    let tex = media::texture(ctx, image);
                    if self.playout.decks[0].id == id && self.playout.decks[0].frame.is_none() {
                        self.playout.decks[0].frame = Some(tex.clone());
                    }
                    source.poster = Some(tex);
                    uploaded += 1;
                }
                _ => {
                    source.offline = true;
                    if self.playout.decks[0].id == id {
                        self.playout.decks[0].error = true;
                    }
                    self.note = format!(
                        "{} · {}",
                        source.name,
                        crate::text::tr(
                            "无法恢复原图，请重新定位",
                            "Original image unavailable. Relink the file."
                        )
                    );
                    self.errors.push(self.note.clone());
                }
            }
            tile.loading = None;
        }
        uploaded
    }
}
