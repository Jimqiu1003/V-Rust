//! The UI owns all mutation. A cloned outbox always belongs to the project
//! that dispatched the work, even if a different project is active at delivery.
use super::Identity;
use super::storage::rotate;
use super::{Console, Context, OpenTicket, Path, PathBuf, Probe, Show, data_dir, media};
use crate::catalog::pictures::{Backing, Budget};
use crossbeam_channel::{Receiver, Sender, unbounded};
use std::thread;

#[derive(Clone)]
pub(super) struct Outbox {
    generation: u64,
    tx: Sender<Reply>,
}

pub struct Reply {
    generation: u64,
    event: Event,
}

impl Outbox {
    pub(super) fn send(&self, event: Event) -> Result<(), ()> {
        self.tx
            .send(Reply {
                generation: self.generation,
                event,
            })
            .map_err(|_| ())
    }
}

pub(super) struct ImportJob {
    pub(super) id: usize,
    pub(super) path: PathBuf,
    legacy_office: bool,
    out: Outbox,
}

pub enum Event {
    Missing(Vec<(usize, PathBuf)>),
    Import(Vec<PathBuf>),
    InitialScreens(Vec<crate::display::Screen>),
    Screens(Vec<crate::display::Screen>),
    Devices(Vec<String>),
    Record(PathBuf),
    Ready(usize, Result<Probe, String>, Option<Backing>),
    ImportFinished(bool),
    Open(Box<OpenTicket>, Result<(Show, Identity), String>),
    Note(String),
    Saved(u64, Identity, Box<Show>),
    SaveAborted(u64, Option<String>),
    /// Media files were copied next to the project; the payload is the folder.
    Archived(Vec<(usize, PathBuf, PathBuf)>, Vec<String>),
    Relink(usize, PathBuf),
    RecoveryAvailable(String),
    Recovery(Result<(), String>),
    Benchmark(Result<Box<crate::benchmark::BenchmarkReport>, String>),
}
pub(super) enum Disk {
    Log(String),
    CheckRecovery {
        events: Outbox,
        ctx: Context,
        initial_note: String,
    },
    Save(Box<Show>, Outbox),
}
pub struct Jobs {
    pub(super) disk: Sender<Disk>,
    pub recovery_status: String,
    pub pending: std::collections::HashMap<usize, PathBuf>,
    pub(super) send: Outbox,
    pub recv: Receiver<Reply>,
    pub(super) worker: Sender<ImportJob>,
    documents: Sender<ImportJob>,
    pub(super) standby: super::standby::Control,
    pub legacy_office: bool,
    pub checking: bool,
    pub busy: usize,
    waiting: Vec<(usize, bool)>,
    pub(super) active: [usize; 2],
    pub priority: Option<usize>,
    pub visible_pending: Vec<usize>,
}
impl Jobs {
    pub fn new(ctx: &Context) -> Self {
        Self::with_budget(ctx, Budget::default())
    }
    pub(crate) fn with_budget(ctx: &Context, budget: Budget) -> Self {
        let (tx, recv) = unbounded();
        let send = Outbox { generation: 0, tx };
        let (disk, work) = crossbeam_channel::bounded(64);
        thread::spawn(move || {
            while let Ok(job) = work.recv() {
                match job {
                    Disk::Log(msg) => Console::write_log(&msg),
                    Disk::CheckRecovery {
                        events,
                        ctx,
                        initial_note,
                    } => {
                        if Console::recovery_path().is_some()
                            && events.send(Event::RecoveryAvailable(initial_note)).is_ok()
                        {
                            ctx.request_repaint();
                        }
                    }
                    Disk::Save(show, events) => {
                        let result = data_dir()
                            .ok_or_else(|| "LOCALAPPDATA".to_owned())
                            .and_then(|dir| rotate(&dir, &show).map_err(|e| e.to_string()));
                        let _ = events.send(Event::Recovery(result));
                    }
                }
            }
        });
        let (worker, rx) = unbounded::<ImportJob>();
        let (documents, docs_rx) = unbounded::<ImportJob>();
        let (standby, warm_lane) = super::standby::pair();
        let mut warm_lane = Some(warm_lane);
        let wake = ctx.clone();
        // Each job starts an ffprobe and decodes a first frame, so one worker
        // left most of the machine idle while a folder imported. Workers share
        // the queue; every reply carries its id, so arrival order is free.
        // Share completed probes across workers. Never hold the lock while decoding.
        type CacheKey = (PathBuf, std::time::SystemTime, u64);
        let cache = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::<(
            CacheKey,
            Probe,
        )>::new()));
        // One serial Office queue keeps large decks from starving clip imports.
        for i in 0..=crate::hardware::import_workers().max(2) {
            let cache = cache.clone();
            let budget = budget.clone();
            let mut warm = warm_lane.take();
            let rx = if i == 0 { docs_rx.clone() } else { rx.clone() };
            let wake = wake.clone();
            thread::spawn(move || {
                let root = data_dir()
                    .filter(|_| std::env::var_os("VRUST_NO_IMPORT_CACHE").is_none())
                    .map(|p| p.join("import-cache"));
                while let Some(ImportJob {
                    id,
                    path,
                    legacy_office,
                    out,
                }) = match warm.as_mut() {
                    Some(lane) => lane.receive(&rx),
                    None => rx.recv().ok(),
                } {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
                    let meta = canonical
                        .metadata()
                        .ok()
                        .filter(|m| m.is_file())
                        .and_then(|m| Some((m.modified().ok()?, m.len())));
                    let key = meta.map(|(time, len)| (canonical.clone(), time, len));
                    let hit = key.as_ref().and_then(|k| {
                        cache
                            .lock()
                            .ok()?
                            .iter()
                            .find(|(stored, _)| stored == k)
                            .map(|(_, p)| p.clone())
                    });
                    let mut document_save = None;
                    let res = if let Some(probe) = hit {
                        Ok(probe)
                    } else {
                        let disk = root.as_ref().zip(meta).map(|(dir, (time, len))| {
                            crate::cache::Entry::from_stamp(dir, canonical.clone(), time, len)
                        });
                        let result = if let Some(cached) = disk.as_ref().and_then(|d| d.load()) {
                            Ok(cached)
                        } else {
                            let result = media::probe_with_legacy(path.clone(), legacy_office)
                                .map_err(|e| format!("{name} · {e}"));
                            if let (Some(entry), Ok(probe)) = (disk, &result) {
                                if probe.pages.is_some() {
                                    // Publish the first page before waiting for the renderer.
                                    document_save = Some((
                                        entry,
                                        Probe {
                                            poster: None,
                                            ..probe.clone()
                                        },
                                    ));
                                } else {
                                    let _ = entry.save(probe);
                                }
                            }
                            result
                        };
                        if let (Some(k), Ok(probe)) = (key, &result)
                            && probe
                                .poster
                                .as_ref()
                                .is_none_or(|p| p.pixels.len() <= 2_100_000)
                            && let Ok(mut entries) = cache.lock()
                        {
                            entries.retain(|(old, _)| old.0 != k.0);
                            entries.push_front((k, probe.clone()));
                            while entries.len() > 16
                                || entries.iter().filter(|(_, p)| p.pages.is_some()).count() > 2
                                || entries
                                    .iter()
                                    .filter_map(|(_, p)| p.poster.as_ref())
                                    .map(|im| im.pixels.len())
                                    .sum::<usize>()
                                    > 6_300_000
                            {
                                entries.pop_back();
                            }
                        }
                        result
                    };
                    let backing = res.as_ref().ok().and_then(|p| budget.prepare(p));
                    let pages = res.as_ref().ok().and_then(|p| p.pages.clone());
                    // Free the media slot before the texture budget can end this frame.
                    if i != 0 && out.send(Event::ImportFinished(false)).is_err() {
                        break;
                    }
                    if out.send(Event::Ready(id, res, backing)).is_err() {
                        break;
                    }
                    wake.request_repaint();
                    if let Some((entry, probe)) = document_save {
                        let _ = entry.save(&probe);
                    }
                    if let Some(p) = pages
                        && let Err(e) = p.wait_render()
                    {
                        if out.send(Event::Note(format!("{name} · {e}"))).is_err() {
                            break;
                        }
                        wake.request_repaint();
                        if let Ok(mut entries) = cache.lock() {
                            entries.retain(|(_, p)| p.path != canonical);
                        }
                    }
                    if let Some(lane) = &mut warm {
                        lane.completed();
                        if out.send(Event::ImportFinished(true)).is_err() {
                            break;
                        }
                        wake.request_repaint();
                    }
                }
            });
        }
        Self {
            send,
            recv,
            worker,
            documents,
            standby,
            legacy_office: false,
            disk,
            recovery_status: String::new(),
            pending: Default::default(),
            checking: false,
            busy: 0,
            waiting: vec![],
            active: [0; 2],
            priority: None,
            visible_pending: vec![],
        }
    }
    pub fn run(&self, ctx: &Context, f: impl FnOnce() -> Option<Event> + Send + 'static) {
        let sender = self.send.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            if let Some(ev) = f() {
                let _ = sender.send(ev);
                ctx.request_repaint();
            }
        });
    }
    pub(super) fn submit(&mut self, id: usize, path: &Path) {
        let docs = crate::slides::is_presentation(path)
            || path.extension().is_some_and(|s| {
                [
                    "html", "htm", "pdf", "pptm", "ppsm", "key", "dps", "dpt", "potx", "potm",
                ]
                .iter()
                .any(|ext| s.eq_ignore_ascii_case(ext))
            });
        self.waiting.push((id, docs));
        self.pending.insert(id, path.to_owned());
        self.busy = self.pending.len();
    }
    pub fn queued(&self, id: usize) -> bool {
        self.waiting.iter().any(|(n, _)| *n == id)
    }
    pub(super) fn dispatch(&mut self, cues: [Option<usize>; 2], on_air: bool) {
        if self.waiting.is_empty() {
            return;
        }
        let workers = crate::hardware::import_workers();
        let media_limit = if on_air {
            workers.saturating_sub(1).max(1)
        } else {
            workers.max(2)
        };
        for (lane, limit) in [media_limit, 1].into_iter().enumerate() {
            while self.active[lane] < limit {
                let next = self
                    .waiting
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, doc))| usize::from(*doc) == lane)
                    .min_by_key(|(_, (id, _))| {
                        if self.priority == Some(*id) {
                            0
                        } else if cues[0] == Some(*id) {
                            1
                        } else if cues[1] == Some(*id) {
                            2
                        } else if self.visible_pending.contains(id) {
                            3
                        } else {
                            4
                        }
                    })
                    .map(|(index, _)| index);
                let Some(index) = next else { break };
                let (id, doc) = self.waiting.remove(index);
                let jobs = if doc { &self.documents } else { &self.worker };
                if jobs
                    .send(ImportJob {
                        id,
                        path: self.pending[&id].clone(),
                        legacy_office: self.legacy_office,
                        out: self.send.clone(),
                    })
                    .is_ok()
                {
                    self.active[lane] += 1;
                } else {
                    let _ = self.send.send(Event::Ready(
                        id,
                        Err("Import worker unavailable".into()),
                        None,
                    ));
                }
            }
        }
    }
    pub fn pick(&self, ctx: &Context, lang: crate::text::Lang) {
        self.standby.picker();
        self.run(ctx, move || {
            rfd::FileDialog::new()
                .add_filter(
                    crate::text::pj_media_filter(lang),
                    &[
                        "ppt", "pptx", "pps", "ppsx", "pptm", "ppsm", "key", "dps", "dpt", "potx",
                        "potm", "html", "htm", "pdf", "mp4", "mov", "mkv", "avi", "webm", "m4v",
                        "wmv", "ts", "jpg", "jpeg", "bmp", "png", "webp", "mp3", "wav", "aac",
                        "flac", "m4a", "ogg", "opus", "odp", "tif", "tiff", "avif", "jfif", "mts",
                        "m2ts", "mpg", "mpeg", "flv", "3gp", "ogv", "aiff", "aif", "wma", "mka",
                        "ac3", "vrust",
                    ],
                )
                .add_filter("V-Rust", &["vrust"])
                .pick_files()
                .map(Event::Import)
        });
    }

    pub(super) fn begin_project(&mut self) {
        debug_assert!(self.pending.is_empty() && self.waiting.is_empty() && self.busy == 0);
        self.send.generation = self.send.generation.wrapping_add(1);
        self.checking = false;
        self.priority = None;
        self.visible_pending.clear();
        self.recovery_status.clear();
        // Keep active counts. A document worker may still be rendering pages
        // after posting Ready and must release its slot exactly once.
    }

    pub(super) fn current(&self, reply: Reply) -> Option<Event> {
        let global = matches!(
            &reply.event,
            Event::InitialScreens(_)
                | Event::Screens(_)
                | Event::Devices(_)
                | Event::Benchmark(_)
                | Event::ImportFinished(_)
        );
        (global || reply.generation == self.send.generation).then_some(reply.event)
    }
}
