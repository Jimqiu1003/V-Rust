//! Session files contain media references and captions, never a live bus.
use crate::{
    Bus, Console, Deck, Kind, Source,
    media::{self, Probe},
};
use crossbeam_channel::{Receiver, Sender, unbounded};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};

/// Messages raised on worker threads never see the interface preference, so
/// they stay in one language, like the media and document diagnostics.
const L: crate::text::Lang = crate::text::Lang::Zh;

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

#[derive(PartialEq, Serialize, Deserialize, Clone)]
pub enum Entry {
    File(PathBuf),
    Title(String),
    Builtin(usize),
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct InputOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resume: Option<bool>,
    fit: Option<crate::display::Fit>,
    #[serde(default)]
    gain: Option<f32>,
    muted: bool,
    repeat: bool,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Show {
    #[serde(default)]
    hall: crate::stage::Layout,
    #[serde(default)]
    inputs: Vec<InputOptions>,
    version: u8,
    entries: Vec<Entry>,
    levels: [f32; 3],
    duration: u32,
    #[serde(default)]
    fit: crate::display::Fit,
    #[serde(default)]
    ratio: usize,
    #[serde(default)]
    fps: Option<crate::media::Fps>,
    #[serde(default)]
    out_height: u16,
    #[serde(default)]
    workspace: crate::layout::Workspace,
    #[serde(default)]
    cues: Vec<CueEntry>,
}
/// Persisted cue. `source` is an index into `entries`, not a live input id,
/// because ids are reissued every time a project is opened.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
struct CueEntry {
    #[serde(default)]
    page: usize,
    #[serde(default)]
    source: Option<usize>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    trigger: crate::cue::Trigger,
    #[serde(default)]
    end: crate::cue::End,
}
pub enum Event {
    Missing(Vec<(usize, PathBuf)>),
    Import(Vec<PathBuf>),
    Screens(Vec<crate::display::Screen>),
    Devices(Vec<String>),
    Record(PathBuf),
    Ready(usize, Result<Probe, String>),
    ImportFinished(bool),
    Open(Show, String),
    Note(String),
    Saved(String, Box<Show>),
    /// Media files were copied next to the project; the payload is the folder.
    Archived(Vec<(usize, PathBuf, PathBuf)>, Vec<String>),
    Relink(usize, PathBuf),
    Recovery(Result<(), String>),
    Benchmark(Result<Box<crate::benchmark::BenchmarkReport>, String>),
}
enum Disk {
    Log(String),
    Save(Box<Show>),
}
pub struct Jobs {
    disk: Sender<Disk>,
    pub recovery_status: String,
    pub pending: std::collections::HashMap<usize, PathBuf>,
    pub offline: std::collections::HashSet<usize>,
    pub send: Sender<Event>,
    pub recv: Receiver<Event>,
    worker: Sender<(usize, PathBuf, bool)>,
    documents: Sender<(usize, PathBuf, bool)>,
    pub legacy_office: bool,
    pub checking: bool,
    pub busy: usize,
    waiting: Vec<(usize, bool)>,
    active: [usize; 2],
    pub priority: Option<usize>,
    pub visible_pending: Vec<usize>,
}
impl Jobs {
    pub fn new(ctx: &Context) -> Self {
        let (send, recv) = unbounded();
        let (disk, work) = crossbeam_channel::bounded(64);
        let events = send.clone();
        thread::spawn(move || {
            while let Ok(job) = work.recv() {
                match job {
                    Disk::Log(msg) => Console::write_log(&msg),
                    Disk::Save(show) => {
                        let result = data_dir()
                            .ok_or_else(|| "LOCALAPPDATA".to_owned())
                            .and_then(|dir| rotate(&dir, &show).map_err(|e| e.to_string()));
                        let _ = events.send(Event::Recovery(result));
                    }
                }
            }
        });
        let (worker, rx) = unbounded::<(usize, PathBuf, bool)>();
        let (documents, docs_rx) = unbounded::<(usize, PathBuf, bool)>();
        let out = send.clone();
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
            let rx = if i == 0 { docs_rx.clone() } else { rx.clone() };
            let out = out.clone();
            let wake = wake.clone();
            thread::spawn(move || {
                let root = data_dir()
                    .filter(|_| std::env::var_os("VRUST_NO_IMPORT_CACHE").is_none())
                    .map(|p| p.join("import-cache"));
                if i == 0 {
                    crate::pages::prewarm();
                }
                for (id, path, legacy_office) in rx {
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
                    let pages = res.as_ref().ok().and_then(|p| p.pages.clone());
                    // Free the media slot before the texture budget can end this frame.
                    if i != 0 && out.send(Event::ImportFinished(false)).is_err() {
                        break;
                    }
                    if out.send(Event::Ready(id, res)).is_err() {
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
                    if i == 0 {
                        crate::pages::prewarm();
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
            legacy_office: false,
            disk,
            recovery_status: String::new(),
            pending: Default::default(),
            offline: Default::default(),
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
    fn submit(&mut self, id: usize, path: &Path) {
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
        self.busy += 1;
    }
    pub fn queued(&self, id: usize) -> bool {
        self.waiting.iter().any(|(n, _)| *n == id)
    }
    fn dispatch(&mut self, cues: [Option<usize>; 2], on_air: bool) {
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
                    .send((id, self.pending[&id].clone(), self.legacy_office))
                    .is_ok()
                {
                    self.active[lane] += 1;
                } else {
                    let _ = self
                        .send
                        .send(Event::Ready(id, Err("Import worker unavailable".into())));
                }
            }
        }
    }
    pub fn pick(&self, ctx: &Context) {
        self.run(ctx, || {
            rfd::FileDialog::new()
                .add_filter(
                    crate::text::pj_media_filter(L),
                    &[
                        "ppt", "pptx", "pps", "ppsx", "pptm", "ppsm", "key", "dps", "dpt", "potx",
                        "potm", "html", "htm", "pdf", "mp4", "mov", "mkv", "avi", "webm", "m4v",
                        "wmv", "ts", "jpg", "jpeg", "bmp", "png", "webp", "mp3", "wav", "aac",
                        "flac", "m4a", "ogg", "opus", "odp", "tif", "tiff", "avif", "jfif", "mts",
                        "m2ts", "mpg", "mpeg", "flv", "3gp", "ogv", "aiff", "aif", "wma", "mka",
                        "ac3",
                    ],
                )
                .pick_files()
                .map(Event::Import)
        });
    }
    pub fn open(&self, ctx: &Context) {
        self.run(ctx, || {
            let path = rfd::FileDialog::new()
                .add_filter("V-Rust", &["vrust"])
                .pick_file()?;
            let data = fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<Show>(&b).ok());
            Some(match data {
                Some(show)
                    if show.version == 1
                        && show.entries.len() <= 256
                        && show.levels.iter().all(|v| (0.0..=1.0).contains(v)) =>
                {
                    Event::Open(show, stem(&path))
                }
                _ => Event::Note(crate::text::pj_broken(L).into()),
            })
        })
    }
}
impl Console {
    /// Ask before discarding edits; a pristine project goes straight to the picker.
    pub fn request_open(&mut self, ctx: &Context) {
        if !self.confirm_open() {
            self.jobs.open(ctx);
        }
    }
    pub fn confirm_open(&mut self) -> bool {
        if !self.dirty && self.jobs.busy == 0 {
            return false;
        }
        self.dialog = crate::Dialog::Open;
        true
    }
}
fn stem(path: &std::path::Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Per-user directory for recovery data that must outlive the current save.
fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("V-Rust"))
}

/// Replace `path` without ever leaving a half-written session file behind.
fn write_atomic(path: &Path, show: &Show) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(show).map_err(std::io::Error::other)?;
    let temp = path.with_extension(format!("vrust.{}.tmp", std::process::id()));
    let mut file = fs::File::create(&temp)?;
    std::io::Write::write_all(&mut file, &bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, path)
}

fn rotate(dir: &std::path::Path, show: &Show) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    // Collect before writing. A truncated newest copy must not evict
    // either of its still readable predecessors.
    let mut previous = Vec::new();
    for (i, name) in ["autosave.vrust", "autosave.1.vrust", "autosave.2.vrust"]
        .iter()
        .enumerate()
    {
        let bytes = match fs::read(dir.join(name)) {
            Ok(data) => data,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        };
        if let Ok(old) = serde_json::from_slice::<Show>(&bytes) {
            if i == 0 && &old == show {
                return Ok(());
            }
            if &old != show && !previous.contains(&old) {
                previous.push(old);
            }
            if previous.len() == 2 {
                break;
            }
        }
    }
    for (i, snapshot) in previous.iter().enumerate().rev() {
        write_atomic(&dir.join(format!("autosave.{}.vrust", i + 1)), snapshot)?;
    }
    write_atomic(&dir.join("autosave.vrust"), show)
}
fn archive_one(dir: &std::path::Path, src: &std::path::Path) -> std::io::Result<PathBuf> {
    let mut input = fs::File::open(src)?;
    let name = src.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
    for i in 0..10000 {
        let dest = if i == 0 {
            dir.join(name)
        } else {
            dir.join(format!("{i}-{}", name.to_string_lossy()))
        };
        let mut file = match fs::File::create_new(&dest) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        if let Err(e) = std::io::copy(&mut input, &mut file).and_then(|_| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(&dest);
            return Err(e);
        }
        return Ok(dest);
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}
impl Console {
    /// Drop a recovery copy every 20 s. It never touches the operator's save.
    pub fn autosave(&mut self) {
        if self.auto_at.elapsed() < Duration::from_secs(20) {
            return;
        }
        self.auto_at = Instant::now();
        if self.smoke
            || self.jobs.busy > 0
            || !self.dirty
            || self.sources.iter().all(|s| s.id < 5) && self.sheet.cues.is_empty()
        {
            return;
        }
        if self
            .jobs
            .disk
            .try_send(Disk::Save(Box::new(self.snapshot())))
            .is_err()
        {
            self.jobs.recovery_status = crate::text::tr("恢复队列忙", "Backup queue busy").into();
        }
    }
    /// Recovery copy from a previous session, if one is readable.
    pub fn recovery_path() -> Option<PathBuf> {
        let dir = data_dir()?;
        ["autosave.vrust", "autosave.1.vrust", "autosave.2.vrust"]
            .iter()
            .map(|n| dir.join(n))
            .find(|path| {
                fs::read(path)
                    .ok()
                    .is_some_and(|b| serde_json::from_slice::<Show>(&b).is_ok())
            })
    }

    /// Load the recovery copy through the ordinary open path.
    pub fn recover(&mut self, ctx: &Context) {
        let Some(path) = Self::recovery_path() else {
            self.note = crate::text::pj_no_recovery(self.prefs.lang).into();
            return;
        };
        let Ok(bytes) = fs::read(&path) else {
            self.note = crate::text::pj_recovery_unreadable(self.prefs.lang).into();
            return;
        };
        match serde_json::from_slice::<Show>(&bytes) {
            Ok(show) => {
                let _ = self.jobs.send.send(Event::Open(
                    show,
                    crate::text::pj_recover_name(self.prefs.lang).into(),
                ));
                ctx.request_repaint();
            }
            Err(e) => self.note = crate::text::pj_recovery_invalid(self.prefs.lang, &e.to_string()),
        }
    }

    /// Append one line to the session log so现场 failures stay diagnosable.
    pub fn log(&self, msg: &str) {
        let _ = self.jobs.disk.try_send(Disk::Log(msg.into()));
    }
    fn write_log(msg: &str) {
        let Some(dir) = data_dir() else { return };
        let _ = fs::create_dir_all(&dir);
        let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("session.log"))
        else {
            return;
        };
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = std::io::Write::write_all(&mut file, format!("{secs} {msg}\n").as_bytes());
    }
}
impl Console {
    fn sort_inputs(&mut self) {
        let rank: std::collections::HashMap<_, _> = self
            .order
            .iter()
            .enumerate()
            .map(|(n, id)| (*id, n))
            .collect();
        self.sources
            .sort_by_key(|s| rank.get(&s.id).copied().unwrap_or(usize::MAX));
    }
    pub fn reorder(&mut self, from: usize, to: usize) {
        if let (Some(a), Some(b)) = (
            self.order.iter().position(|&id| id == from),
            self.order.iter().position(|&id| id == to),
        ) {
            self.order.remove(a);
            self.order.insert(b, from);
            self.sort_inputs();
        }
    }
    fn reserve_input(&mut self, id: usize) {
        let at = self
            .order
            .iter()
            .rposition(|&n| n >= 5)
            .map_or(0, |n| n + 1);
        self.order.insert(at, id);
    }
    /// Copy every referenced file into `media/` next to the chosen folder so a
    /// project can travel with its assets.
    pub fn archive(&mut self, ctx: &Context) {
        if self.jobs.busy != 0 {
            self.note = crate::text::pj_archive_busy(self.prefs.lang).into();
            return;
        }
        let files: Vec<_> = self
            .sources
            .iter()
            .filter(|s| !s.camera)
            .filter_map(|s| Some((s.id, s.path.clone()?)))
            .collect();
        if files.is_empty() {
            self.note = crate::text::pj_archive_empty(self.prefs.lang).into();
            return;
        }
        self.jobs.run(ctx, move || {
            let dir = rfd::FileDialog::new()
                .set_title(crate::text::pj_pick_dir(L))
                .pick_folder()?;
            let media = dir.join("media");
            if fs::create_dir_all(&media).is_err() {
                return Some(Event::Note(crate::text::pj_no_media_dir(L).into()));
            }
            let mut copies = Vec::new();
            let mut errors = Vec::new();
            for (id, path) in files {
                match archive_one(&media, &path) {
                    Ok(dest) => copies.push((id, path, dest)),
                    Err(e) => errors.push(format!("{} · {e}", path.display())),
                }
            }
            Some(Event::Archived(copies, errors))
        });
    }
    pub fn toggle_plates(&mut self) {
        if self.sources.iter().any(|s| s.id < 5) {
            let ids: Vec<_> = self
                .sources
                .iter()
                .filter(|s| s.id < 5)
                .map(|s| s.id)
                .collect();
            if let Some(why) = ids.iter().find_map(|&id| self.remove_block(id)) {
                self.note = why.into();
                return;
            }
            for id in ids {
                self.input_action(id, crate::controls::Action::Remove);
            }
        } else {
            if self.sources.len() + self.jobs.busy + self.plates.len() > 256 {
                self.note = crate::text::tr("输入数量超过上限", "Input limit exceeded").into();
                return;
            }
            self.sources.extend(self.plates.iter().cloned());
            self.order.extend(self.plates.iter().map(|s| s.id));
            self.filter = 0;
            self.search.clear();
            self.sheet_view = false;
        }
    }
    pub fn new_show(&mut self, ctx: &Context) {
        let show = Show {
            hall: Default::default(),
            version: 1,
            inputs: vec![],
            entries: vec![],
            levels: [1., 1., 0.85],
            duration: 750,
            fit: Default::default(),
            ratio: 0,
            fps: None,
            out_height: 0,
            workspace: Default::default(),
            cues: Vec::new(),
        };
        let _ = self
            .jobs
            .send
            .send(Event::Open(show, crate::text::pj_untitled(L).into()));
        ctx.request_repaint();
    }
    pub fn save(&self, ctx: &Context) {
        if self.jobs.busy != 0 {
            return;
        }
        let show = self.snapshot();
        self.write_show(ctx, show);
    }
    pub fn snapshot(&self) -> Show {
        Show {
            hall: self.hall.remap(|id| {
                self.sources
                    .iter()
                    .filter(|s| !s.camera)
                    .position(|s| s.id == id)
            }),
            inputs: self
                .sources
                .iter()
                .filter(|s| !s.camera)
                .map(|s| InputOptions {
                    resume: self.controls.resume.get(&s.id).copied(),
                    gain: self.controls.gain.get(&s.id).copied(),
                    fit: self.controls.fit.get(&s.id).copied(),
                    muted: self.controls.muted.contains(&s.id),
                    repeat: self.controls.repeat.contains(&s.id),
                })
                .collect(),
            version: 1,
            entries: self
                .sources
                .iter()
                .filter(|s| !s.camera)
                .map(|s| {
                    if s.id < 5 {
                        Entry::Builtin(s.id)
                    } else if let Some(path) = &s.path {
                        Entry::File(path.clone())
                    } else {
                        Entry::Title(s.caption.clone())
                    }
                })
                .collect(),
            levels: self.audio.levels,
            duration: self.duration,
            fit: self.studio.fit,
            ratio: self.studio.ratio,
            fps: self.studio.fps,
            out_height: self.studio.out_height,
            workspace: self.workspace,
            cues: self
                .sheet
                .cues
                .iter()
                .map(|c| CueEntry {
                    source: c.source.and_then(|id| {
                        self.sources
                            .iter()
                            .filter(|s| !s.camera)
                            .position(|s| s.id == id)
                    }),
                    page: c.page,
                    note: c.note.clone(),
                    trigger: c.trigger,
                    end: c.end,
                })
                .collect(),
        }
    }
    fn write_show(&self, ctx: &Context, show: Show) {
        let name = self.name.clone();
        self.jobs.run(ctx, move || {
            let path = rfd::FileDialog::new()
                .set_file_name(format!("{name}.vrust"))
                .add_filter("V-Rust", &["vrust"])
                .save_file()?;
            if path
                .extension()
                .is_none_or(|s| !s.eq_ignore_ascii_case("vrust"))
            {
                return Some(Event::Note(crate::text::pj_need_suffix(L).into()));
            }
            Some(match write_atomic(&path, &show) {
                Ok(()) => Event::Saved(stem(&path), Box::new(show)),
                Err(e) => Event::Note(crate::text::pj_save_failed(L, &e.to_string())),
            })
        })
    }
    pub fn add_title(&mut self, text: String) {
        if self.sources.len() + self.jobs.busy >= 256 {
            self.note = crate::text::pj_too_many(self.prefs.lang).into();
            return;
        }
        let id = self.next;
        self.next += 1;
        let s = Source {
            matrix: None,
            id,
            name: text.clone(),
            camera: false,
            pages: None,
            size: [1280, 720],
            kind: Kind::Still,
            fps: crate::media::Fps::default(),
            path: None,
            poster: self.src(4).poster.clone(),
            length: 0.,
            audio: false,
            caption: text,
        };
        self.reserve_input(id);
        self.sources.push(s);
        self.sort_inputs();
    }
    pub fn preflight(&mut self, ctx: &Context) {
        self.dialog = crate::Dialog::Preflight;
        if self.jobs.checking {
            return;
        }
        self.jobs.checking = true;
        let files: Vec<_> = self
            .sources
            .iter()
            .filter(|s| !s.camera)
            .filter_map(|s| Some((s.id, s.path.clone()?)))
            .collect();
        self.jobs.run(ctx, move || {
            Some(Event::Missing(
                files.into_iter().filter(|(_, p)| !p.is_file()).collect(),
            ))
        });
    }
    pub fn available_input(&self, id: usize) -> bool {
        !self.jobs.offline.contains(&id) && self.sources.iter().any(|s| s.id == id)
    }
    pub fn enqueue(&mut self, files: Vec<PathBuf>) {
        if !files.is_empty() {
            self.html_import = (files.len() == 1
                && crate::html::supported(&files[0])
                && self.sources.len() + self.jobs.busy < 256)
                .then_some((self.next, self.bus.preview));
        }
        for p in files {
            if self.sources.len() + self.jobs.busy >= 256 {
                self.note = crate::text::pj_too_many(self.prefs.lang).into();
                break;
            }
            self.jobs.submit(self.next, &p);
            self.reserve_input(self.next);
            self.next += 1;
        }
    }
    pub fn events(&mut self, ctx: &Context) {
        let started = Instant::now();
        let on_air = self.output
            || self.decks.iter().any(|d| d.playing)
            || self.studio.session.is_some()
            || self.slides.is_some();
        let mut uploads = 0;
        while let Ok(event) = self.jobs.recv.try_recv() {
            match event {
                Event::Screens(s) => {
                    self.note = if s.is_empty() {
                        crate::text::pj_no_screens(self.prefs.lang).into()
                    } else {
                        crate::text::pj_screens(self.prefs.lang, s.len())
                    };
                    self.studio.screens = s;
                }
                Event::Devices(v) => {
                    self.studio.cameras = v;
                }
                Event::Record(p) => self.start_encoder(Some(p)),
                Event::Import(paths) => self.enqueue(paths),
                Event::Note(msg) => self.note = msg,
                Event::Saved(name, show) => {
                    self.saved = Some(show);
                    self.name = name;
                    self.dirty = false;
                    self.note = crate::text::pj_saved(self.prefs.lang).into();
                }
                Event::Missing(files) => {
                    self.jobs.checking = false;
                    for (id, path) in files {
                        if self
                            .sources
                            .iter()
                            .any(|s| s.id == id && s.path.as_ref() == Some(&path))
                        {
                            self.jobs.offline.insert(id);
                            if self.controls.queued.is_some_and(|(n, _, _)| n == id) {
                                self.controls.queued = None;
                            }
                        }
                    }
                }
                Event::Recovery(result) => {
                    self.jobs.recovery_status = match result {
                        Ok(()) => crate::text::tr("恢复副本已保存", "Backup saved").into(),
                        Err(e) => {
                            self.errors.push(e);
                            crate::text::tr("恢复失败", "Backup failed").into()
                        }
                    };
                }
                Event::Benchmark(result) => {
                    self.studio.bench_running = false;
                    match result {
                        Ok(report) => {
                            self.note = format!(
                                "{} · {}",
                                crate::text::tr("性能测试完成", "Benchmark complete"),
                                report.grade
                            );
                            self.studio.bench_report = Some(*report);
                        }
                        Err(e) => {
                            self.errors.push(e.clone());
                            self.note = e;
                        }
                    }
                }
                Event::Relink(id, path) => {
                    if self.decks.iter().any(|d| d.id == id)
                        || self.controls.layers.iter().flatten().any(|d| d.id == id)
                        || self.slides_for == Some(id)
                    {
                        self.note = crate::text::ctl_release_first(self.prefs.lang).into();
                        continue;
                    }
                    if self.jobs.offline.contains(&id) && !self.jobs.pending.contains_key(&id) {
                        self.jobs.submit(id, &path);
                    }
                }
                Event::Archived(copies, errors) => {
                    let mut moved = 0;
                    for (id, from, to) in copies {
                        if let Some(s) = self
                            .sources
                            .iter_mut()
                            .find(|s| s.id == id && s.path.as_ref() == Some(&from))
                        {
                            s.path = Some(to);
                            moved += 1;
                        }
                    }
                    self.note = format!(
                        "{} · {} {}",
                        if moved > 0 {
                            crate::text::pj_repointed(self.prefs.lang, moved)
                        } else {
                            crate::text::pj_archived(self.prefs.lang, 0)
                        },
                        crate::text::tr("失败", "Failed"),
                        errors.len()
                    );
                    self.errors.extend(errors);
                }
                Event::Open(show, name) => {
                    if self.jobs.busy != 0
                        || self.bus.locked()
                        || self.output
                        || self.slides.is_some()
                    {
                        self.note = crate::text::pj_need_idle(self.prefs.lang).into();
                        continue;
                    }
                    self.standby_zero = None;
                    self.audio.route(0, None);
                    self.audio.route(1, None);
                    self.audio.levels = show.levels;
                    self.pending_music = None;
                    self.errors.clear();
                    self.workspace = show.workspace;
                    self.zoomed = None;
                    self.dirty = false;
                    self.studio.fit = show.fit;
                    self.studio.ratio = show.ratio.min(5);
                    self.studio.fps = show
                        .fps
                        .filter(|f| f.num > 0 && f.den > 0 && (1.0..=240.0).contains(&f.as_f64()));
                    self.studio.out_height =
                        if [0, 720, 1080, 1440, 2160].contains(&show.out_height) {
                            show.out_height
                        } else {
                            0
                        };
                    self.duration = show.duration.clamp(100, 3000);
                    self.bus = Bus::default();
                    self.controls = Default::default();
                    self.still = None;
                    self.transition = None;
                    self.manual = 0.;
                    self.jobs.offline.clear();
                    self.html_choices.clear();
                    self.html_import = None;
                    self.sources.clear();
                    self.order.clear();
                    self.decks = [
                        Deck::cue(self.src(0), 0., false, false),
                        Deck::cue(self.src(0), 0., false, false),
                        Deck::default(),
                    ];
                    self.bus.preview = 0;
                    self.name = name;
                    self.search.clear();
                    self.filter = 0;
                    self.note = crate::text::pj_opened(self.prefs.lang).into();
                    let mut restored = Vec::new();
                    for (index, entry) in show.entries.into_iter().enumerate() {
                        let count = restored.len();
                        let before = self.next;
                        match entry {
                            Entry::File(p) => self.enqueue(vec![p]),
                            Entry::Title(t) => self.add_title(t.chars().take(48).collect()),
                            Entry::Builtin(n) => {
                                if n < 5 && !restored.contains(&n) {
                                    self.sources.push(
                                        self.plates.iter().find(|p| p.id == n).unwrap().clone(),
                                    );
                                    restored.push(n);
                                }
                            }
                        }
                        if self.next != before {
                            restored.push(before);
                        }
                        if let (Some(&id), Some(opts)) =
                            (restored.get(count), show.inputs.get(index))
                        {
                            if let Some(resume) = opts.resume {
                                self.controls.resume.insert(id, resume);
                            }
                            if opts.muted {
                                self.controls.muted.insert(id);
                            }
                            if opts.repeat {
                                self.controls.repeat.insert(id);
                            }
                            if let Some(g) = opts.gain {
                                self.controls.gain.insert(id, g.clamp(0., 1.));
                            }
                            if let Some(fit) = opts.fit {
                                self.controls.fit.insert(id, fit);
                            }
                        }
                    }
                    self.run = None;
                    self.page_request = None;
                    self.sheet_view = false;
                    self.sheet = crate::cue::Sheet::default();
                    self.hall = show.hall.remap(|i| restored.get(i).copied());
                    self.hall_draft = None;
                    for c in show.cues {
                        self.sheet.push(crate::cue::Cue {
                            source: c.source.and_then(|i| restored.get(i).copied()),
                            page: c.page,
                            note: c.note,
                            trigger: c.trigger,
                            end: c.end,
                        });
                    }
                    self.saved = None;
                    self.order = restored;
                    if self.available_input(1) {
                        self.cue(1);
                    }
                    self.sort_inputs();
                }
                Event::ImportFinished(doc) => self.jobs.active[usize::from(doc)] -= 1,
                Event::Ready(id, result) => {
                    if self.jobs.priority == Some(id) {
                        self.jobs.priority = None;
                    }
                    if result.as_ref().is_ok_and(|p| p.poster.is_some()) {
                        uploads += 1;
                    }
                    self.jobs.busy -= 1;
                    let original = self.jobs.pending.remove(&id);
                    let preview_html = self.html_import == Some((id, self.bus.preview));
                    if self.html_import.is_some_and(|(n, _)| n == id) {
                        self.html_import = None;
                    }
                    self.html_choices.remove(&id);
                    match result {
                        Err(e) => {
                            self.note = e.clone();
                            self.errors.push(e);
                            self.log(&self.errors.last().cloned().unwrap_or_default());
                            if let Some(path) = original
                                && !self.sources.iter().any(|s| s.id == id)
                            {
                                self.jobs.offline.insert(id);
                                self.sources.push(Source {
                                    id,
                                    name: stem(&path),
                                    path: Some(path),
                                    size: [0, 0],
                                    camera: false,
                                    kind: Kind::Still,
                                    fps: crate::media::Fps::default(),
                                    matrix: None,
                                    pages: None,
                                    poster: None,
                                    length: 0.,
                                    audio: false,
                                    caption: String::new(),
                                });
                                self.sort_inputs();
                            }
                        }
                        Ok(p) => {
                            self.controls.positions.remove(&id);
                            self.jobs.offline.remove(&id);
                            self.sources.retain(|s| s.id != id);
                            self.sources.push(Source {
                                id,
                                name: stem(&p.path),
                                camera: false,
                                pages: p.pages,
                                size: p.size,
                                kind: p.kind,
                                fps: p.fps,
                                matrix: p.matrix,
                                path: Some(p.path),
                                poster: p.poster.map(|i| media::texture(ctx, i)),
                                length: p.length,
                                audio: p.audio,
                                caption: String::new(),
                            });
                            self.sort_inputs();
                            if preview_html
                                && !on_air
                                && !self.bus.locked()
                                && self.transition.is_none()
                                && self.manual == 0.
                                && self.dialog == crate::Dialog::None
                                && self.controls.queued.is_none()
                                && self.run.is_none()
                                && self.decks[0].html.is_none()
                                && self.decks[1].html.is_none()
                            {
                                self.cue(id);
                            }
                            if self.errors.is_empty() {
                                self.note = crate::text::pj_import_done(self.prefs.lang).into();
                            }
                        }
                    }
                }
            }
            if (uploads >= if on_air { 1 } else { 3 }
                || started.elapsed() >= Duration::from_millis(3))
                && !self.jobs.recv.is_empty()
            {
                ctx.request_repaint();
                break;
            }
        }
        let cues = [
            self.sheet.current().and_then(|c| c.source),
            self.sheet
                .cues
                .get(self.sheet.armed.saturating_add(1))
                .and_then(|c| c.source),
        ];
        self.jobs.dispatch(cues, on_air);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Context, Modifiers, PointerButton, RawInput, Rect, pos2, vec2};

    #[test]
    fn menu_and_dialog_walkthrough() {
        use crate::{Dialog, text::*};
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.add_title("A long input title for layout checks".into());
        app.cue(5);
        app.sheet.push(crate::cue::Cue {
            source: Some(5),
            ..Default::default()
        });
        let render = |app: &mut Console, w: f32, h: f32| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h))),
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            )
        };
        let lang = app.prefs.lang;
        for (menu, first) in [
            (menu_file(lang), menu_new(lang)),
            (menu_edit(lang), menu_prev(lang)),
            (menu_input(lang), menu_add_media(lang)),
            (menu_output(lang), menu_screens(lang)),
            (menu_view(lang), menu_max_preview(lang)),
            (menu_help(lang), menu_keys(lang)),
        ] {
            let output = render(&mut app, 1340., 810.);
            let pos = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == menu && t.pos.y < 34. => {
                        Some(t.pos + vec2(4., 6.))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing menu {menu}"));
            click(&ctx, &mut app, pos.x, pos.y);
            let output = render(&mut app, 1340., 810.);
            let label = first.split("    ").next().unwrap();
            assert!(
                output.shapes.iter().any(
                    |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().trim()==label)
                ),
                "{menu} / {first}"
            );
            click(&ctx, &mut app, pos.x, pos.y);
        }
        for (w, h) in [(810., 510.), (1340., 810.)] {
            for d in [
                Dialog::Settings,
                Dialog::Input,
                Dialog::Cue,
                Dialog::Preflight,
                Dialog::New,
                Dialog::Open,
                Dialog::Office,
                Dialog::OfficeCapture,
                Dialog::Html(5),
                Dialog::Restore,
                Dialog::Exit,
                Dialog::Mute,
                Dialog::Black,
                Dialog::Title,
                Dialog::Help,
                Dialog::SlideHelp,
                Dialog::Errors,
            ] {
                app.controls.inspector = Some(5);
                app.dialog = d;
                for tab in 0..if d == Dialog::Settings { 8 } else { 1 } {
                    app.studio.tab = tab;
                    render(&mut app, w, h);
                    let out = render(&mut app, w, h);
                    assert!(app.dialog == d && !app.output && !out.shapes.is_empty());
                    if d == Dialog::Settings {
                        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h));
                        for label in [dp_done(lang), dp_camera(lang)] {
                            assert!(
                                out.shapes.iter().any(|s| {
                                    let egui::Shape::Text(t) = &s.shape else {
                                        return false;
                                    };
                                    let rect = Rect::from_min_size(t.pos, t.galley.size());
                                    t.galley.text().trim() == label
                                        && screen.contains_rect(rect)
                                        && s.clip_rect.contains_rect(rect)
                                }),
                                "{label} clipped on tab {tab} at {w}x{h}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn studio_viewports_and_dpi() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        for (w, h) in [
            (1366., 768.),
            (1920., 1080.),
            (1920., 1200.),
            (2560., 1440.),
            (2560., 1600.),
        ] {
            for scale in [1., 1.25, 1.5, 2.] {
                let available = vec2(w, h) / scale;
                let zoom = crate::layout::workspace_zoom(available);
                ctx.set_zoom_factor(zoom);
                let size = available / zoom;
                for inspect in [false, true] {
                    app.workspace.inspect = inspect;
                    let mut input = RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0., 0.), size)),
                        ..Default::default()
                    };
                    input
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(scale);
                    let result = ctx.run(input, |ctx| app.draw(ctx));
                    assert!(!result.shapes.is_empty());
                    let d = crate::layout::Layout::new(
                        size.x.max(780.),
                        size.y.max(490.),
                        app.workspace,
                    );
                    assert!(d.keys.width() > 100. && d.pool.width() >= 520.);
                    assert_eq!(d.preview.width(), d.program.width());
                    let mut panels = vec![d.keys, d.program, d.preview, d.pool];
                    if d.mix_visible {
                        panels.push(d.mixer);
                    }
                    if let Some(r) = d.inspector {
                        panels.push(r);
                    }
                    for (n, r) in panels.iter().enumerate() {
                        assert!(
                            r.is_positive()
                                && r.right() <= size.x + 0.1
                                && r.bottom() <= size.y + 0.1
                        );
                        assert!(panels[..n].iter().all(|other| !r.intersects(*other)));
                    }
                }
            }
        }
    }
    #[test]
    fn corrupt_recovery_preserves_older_generations() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut show = Console::new(&Context::default()).snapshot();
        for n in 1..=3 {
            show.duration = n;
            rotate(dir, &show).unwrap();
        }
        fs::write(dir.join("autosave.vrust"), b"{").unwrap();
        show.duration = 4;
        rotate(dir, &show).unwrap();
        for i in [1, 2] {
            let bytes = fs::read(dir.join(format!("autosave.{i}.vrust"))).unwrap();
            assert_eq!(
                serde_json::from_slice::<Show>(&bytes).unwrap().duration,
                3 - i
            );
        }
    }
    #[test]
    fn archive_collision_and_rotation() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let source = dir.join("file");
        fs::write(&source, b"a").unwrap();
        let first = archive_one(dir, &source).unwrap();
        fs::write(&source, b"b").unwrap();
        let second = archive_one(dir, &source).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(first).unwrap(), b"a");
        assert_eq!(fs::read(second).unwrap(), b"b");
        let mut show = Console::new(&Context::default()).snapshot();
        for n in 1..=4 {
            show.duration = n;
            rotate(dir, &show).unwrap();
            rotate(dir, &show).unwrap();
        }
        for (n, name) in ["autosave.vrust", "autosave.1.vrust", "autosave.2.vrust"]
            .iter()
            .enumerate()
        {
            assert_eq!(
                serde_json::from_slice::<Show>(&fs::read(dir.join(name)).unwrap())
                    .unwrap()
                    .duration,
                4 - n as u32
            );
        }
    }
    #[test]
    fn cue_reference_and_lock() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.add_title("test".into());
        app.sheet.push(crate::cue::Cue {
            source: Some(5),
            ..Default::default()
        });
        app.sheet.push(Default::default());
        assert!(!app.removable(5));
        app.cue(5);
        app.last_take = Some(std::time::Instant::now());
        app.cue_go();
        assert_eq!(app.sheet.armed, 0);
        app.last_take = None;
        app.cue_go();
        assert_eq!(app.sheet.armed, 1);
        app.controls.queued = Some((1, crate::Fx::Cut, std::time::Instant::now()));
        app.dialog = crate::Dialog::Settings;
        app.capturing = Some(crate::keys::Action::Take);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::F12,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(app.bus.locked() && app.controls.queued.is_none() && app.capturing.is_none());
    }
    #[test]
    fn repeated_show_and_offline() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.add_title("A".into());
        app.add_title("B".into());
        app.preset(1);
        for n in [5, 5, 6] {
            app.sheet.push(crate::cue::Cue {
                source: Some(n),
                ..Default::default()
            });
        }
        app.reorder(5, 6);
        app.prepare_row();
        app.go();
        assert_eq!(app.sheet.armed, 1);
        app.last_take = None;
        app.go();
        assert_eq!(app.sheet.armed, 2);
        assert_eq!(app.bus.preview, 6);
        app.last_take = None;
        app.jobs.offline.insert(6);
        app.go();
        assert_eq!(app.bus.program, 5);
        app.sheet.cues[2].page = 3;
        let snap = app.snapshot();
        assert_eq!(snap.cues[2].page, 3);
    }
    #[test]
    fn thousand_cues_do_not_double_advance() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.add_title("甲".into());
        app.add_title("乙".into());
        app.preset(1);
        for n in 0..=1000 {
            app.sheet.push(crate::cue::Cue {
                source: Some(5 + n % 2),
                ..Default::default()
            });
        }
        app.prepare_row();
        for n in 0..1000 {
            app.last_take = None;
            app.go();
            app.go();
            assert_eq!(app.sheet.armed, n + 1);
            assert_eq!(app.sheet.live, Some(n));
            assert_eq!(app.bus.program, 5 + n % 2);
        }
    }
    #[test]
    fn missing_after_import_blocks_go() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        let tmp = tempfile::tempdir().unwrap();
        app.add_title("test".into());
        app.sources.iter_mut().find(|s| s.id == 5).unwrap().path =
            Some(tmp.path().join("gone.png"));
        app.cue(5);
        assert!(app.ready());
        app.preflight(&ctx);
        for _ in 0..200 {
            app.events(&ctx);
            if !app.jobs.checking {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.available_input(5));
        assert!(!app.ready());
        app.go();
        assert_ne!(app.bus.program, 5);
    }
    #[test]
    fn full_pool_draw() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        for i in 0..256 {
            app.add_title(format!("T{i}"));
        }
        assert_eq!(app.sources.len(), 256);
        for mode in 0..3 {
            app.preset(mode);
            frame(&ctx, &mut app, vec![]);
            assert!(!app.bus.locked());
        }
    }
    #[test]
    fn guarded_take_and_batch_remove() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.toggle_plates();
        app.cue(1);
        app.add_title("甲".into());
        app.add_title("乙".into());
        app.cue(5);
        app.take(crate::Fx::Cut);
        app.take(crate::Fx::Cut);
        assert_eq!(app.bus.program, 5);
        app.controls.selected.extend([5, 6]);
        app.remove_selection();
        assert_eq!(app.src(5).caption, "甲");
        assert!(!app.sources.iter().any(|s| s.id == 6));
        for i in 0..1000 {
            app.last_take = None;
            app.cue(if i % 2 == 0 { 1 } else { 5 });
            app.take(crate::Fx::Cut);
            assert_eq!(app.bus.program, app.decks[1].id);
            assert_eq!(app.bus.preview, app.decks[0].id);
        }
        app.emergency();
        app.last_take = None;
        app.take(crate::Fx::Cut);
        assert_eq!(app.bus.program, 5);
    }
    #[test]
    fn long_sheet_keeps_program_and_selection() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.sheet_view = true;
        for i in 0..4 {
            app.add_title(format!("Input {i}"));
        }
        let program = app.bus.program;
        let profile = std::env::var_os("VRUST_PROFILE_SHEET").is_some();
        for rows in [10, 100, 1000, 5000] {
            app.sheet.cues = (0..rows)
                .map(|i| crate::cue::Cue {
                    source: Some(5 + i % 4),
                    note: format!("Program {i}"),
                    ..Default::default()
                })
                .collect();
            app.sheet.arm(rows - 1);
            frame(&ctx, &mut app, vec![]);
            if profile {
                let mut times = Vec::new();
                for _ in 0..31 {
                    let t = std::time::Instant::now();
                    frame(&ctx, &mut app, vec![]);
                    times.push(t.elapsed().as_micros());
                }
                times.sort_unstable();
                println!(
                    "sheet {rows} rows median {} us p95 {} us",
                    times[15], times[29]
                );
            }
            assert_eq!(app.sheet.armed, rows - 1);
            assert_eq!(app.bus.program, program);
        }
    }

    fn frame(ctx: &Context, app: &mut Console, events: Vec<egui::Event>) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1340., 810.))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            app.hotkeys(ctx);
            app.draw(ctx);
        });
    }
    fn click(ctx: &Context, app: &mut Console, x: f32, y: f32) {
        let pos = pos2(x, y);
        for pressed in [true, false] {
            frame(
                ctx,
                app,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    }
    fn drag(ctx: &Context, app: &mut Console, start: egui::Pos2, end: egui::Pos2) {
        frame(ctx, app, vec![egui::Event::PointerMoved(start)]);
        let btn = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(ctx, app, vec![btn(start, true)]);
        frame(ctx, app, vec![egui::Event::PointerMoved(end)]);
        frame(ctx, app, vec![btn(end, false)]);
        frame(ctx, app, vec![]);
    }
    #[test]
    fn manual_take_ignores_clicks_early_release_and_emergency() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.toggle_plates();
        app.cue(1);
        frame(&ctx, &mut app, vec![]);
        let d = crate::layout::Layout::new(1340., 810., app.workspace);
        let rail = crate::switcher::Switcher::new(d.keys, d.horizontal).rail();
        let left = rail.left_center() + vec2(8., 0.);
        let right = rail.right_center() - vec2(8., 0.);
        click(&ctx, &mut app, right.x, right.y);
        assert_eq!(app.bus.program, 0);
        drag(&ctx, &mut app, left, rail.center());
        assert_eq!((app.bus.program, app.manual), (0, 0.));
        drag(&ctx, &mut app, left, right);
        assert_eq!((app.bus.program, app.manual), (1, 0.));
        app.last_take = None;
        app.cue(2);
        frame(&ctx, &mut app, vec![]);
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(left), press(left, true)],
        );
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(right)]);
        assert!(app.manual >= 0.96);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::F12,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        frame(&ctx, &mut app, vec![press(right, false)]);
        assert!(app.bus.locked() && app.bus.dark() && app.bus.silent());
        assert_eq!((app.bus.program, app.manual), (1, 0.));
        let safety = crate::toolbar::SafetyBar::new(1340.);
        for target in [safety.black, safety.mute] {
            click(&ctx, &mut app, target.center().x, target.center().y);
            assert!(app.dialog == crate::Dialog::None && app.bus.locked());
        }
    }

    #[test]
    fn pointer_only_at_boundaries() {
        use egui::{CursorIcon, Event::PointerMoved};
        for (w, h) in [(780., 490.), (1340., 810.), (1584., 660.)] {
            let ctx = Context::default();
            let mut app = Console::new(&ctx);
            let d = crate::layout::Layout::new(w, h, app.workspace);
            let mut sample = |pos| {
                let out = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(w, h))),
                        events: vec![PointerMoved(pos)],
                        ..Default::default()
                    },
                    |ctx| app.draw(ctx),
                );
                (
                    out.platform_output.cursor_icon,
                    out.shapes
                        .iter()
                        .filter(|s| matches!(s.shape, egui::Shape::Path(_)))
                        .count(),
                )
            };
            sample(d.preview.center());
            let idle = sample(d.preview.center());
            assert_eq!(idle.0, CursorIcon::Default);
            for pt in [
                pos2(d.preview.right(), d.preview.center().y),
                pos2(230., d.pool.top()),
                pos2(d.mixer.left(), d.mixer.center().y),
            ] {
                let hover = sample(pt);
                assert_eq!(hover.0, CursorIcon::None);
                assert_eq!(hover.1, idle.1 + 4);
                assert_eq!(sample(d.preview.center()), idle);
            }
        }
    }
    #[test]
    fn drag_splitters_and_restore() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        let layout = |a: &Console| crate::layout::Layout::new(1340., 810., a.workspace);
        frame(&ctx, &mut app, vec![]);
        let orig = layout(&app);
        drag(
            &ctx,
            &mut app,
            pos2(350., orig.pool.top()),
            pos2(350., 400.),
        );
        assert_eq!(layout(&app).pool.top(), 400.);
        drag(
            &ctx,
            &mut app,
            pos2(orig.preview.right(), 170.),
            pos2(442., 170.),
        );
        assert_eq!(layout(&app).preview.width(), 442.);
        drag(
            &ctx,
            &mut app,
            pos2(orig.mixer.left(), 624.),
            pos2(900., 624.),
        );
        assert!((layout(&app).mixer.left() - 900.).abs() < 2.);
        click(&ctx, &mut app, 350., 400.);
        click(&ctx, &mut app, 350., 400.);
        assert_eq!(layout(&app).pool.top(), orig.pool.top());
        assert_eq!(layout(&app).preview.width(), 442.);
    }
    #[test]
    #[ignore = "requires local video fixture (VRUST_FIXTURE)"]
    fn real_seek_and_page_burst() {
        let ctx = Context::default();
        let _ = ctx.run(
            egui::RawInput {
                max_texture_side: Some(8192),
                ..Default::default()
            },
            |_| {},
        );
        let mut app = Console::new(&ctx);
        let video =
            std::env::var("VRUST_FIXTURE").expect("set VRUST_FIXTURE to a local video fixture");
        let video = PathBuf::from(video);
        let pdf = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo.pdf");
        for _ in 0..2 {
            let start = Instant::now();
            app.enqueue(vec![video.clone(), pdf.clone()]);
            while app.jobs.busy > 0 {
                app.events(&ctx);
                assert!(start.elapsed().as_secs() < 60);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(app.jobs.offline.is_empty(), "{:?}", app.errors);
            println!("video + PDF {:?}", start.elapsed());
        }
        app.cue(6);
        let first = app.decks[0].frame.as_ref().unwrap().id();
        app.step_forward(0, &ctx);
        app.step_forward(0, &ctx);
        assert!(!app.ready());
        let start = Instant::now();
        while app.decks[0].pending.is_some() {
            assert_eq!(app.decks[0].frame.as_ref().unwrap().id(), first);
            app.poll_pages(&ctx);
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(app.decks[0].page, 2);
        app.jump(0, 0, &ctx);
        assert_eq!(app.decks[0].frame.as_ref().unwrap().id(), first);
        app.cue(5);
        for i in 0..2 {
            let start = Instant::now();
            while !app.decks[0].ready() {
                app.tick(&ctx);
                assert!(start.elapsed().as_secs() < 10);
                std::thread::sleep(Duration::from_millis(5));
            }
            if i == 1 {
                app.take(crate::Fx::Cut);
            }
            let tex = app.decks[i].frame.as_ref().unwrap().id();
            app.seek(i, 1., false);
            assert_eq!(app.decks[i].frame.as_ref().unwrap().id(), tex);
            assert!(!app.decks[i].ready());
        }
    }

    #[test]
    #[ignore = "requires VRUST_FIXTURE"]
    fn go_from_zero_manual_take_from_preview() {
        for (scripted, resume) in [(true, false), (false, false), (true, true)] {
            let ctx = Context::default();
            let _ = ctx.run(
                eframe::egui::RawInput {
                    max_texture_side: Some(8192),
                    ..Default::default()
                },
                |_| {},
            );
            let mut app = Console::new(&ctx);
            app.prefs.resume = None;
            if resume {
                app.controls.resume.insert(5, true);
            }
            app.enqueue(vec![PathBuf::from(
                std::env::var_os("VRUST_FIXTURE").unwrap(),
            )]);
            let t = Instant::now();
            while app.jobs.busy > 0 {
                app.events(&ctx);
                assert!(t.elapsed().as_secs() < 12);
                std::thread::sleep(Duration::from_millis(3));
            }
            app.sheet.push(crate::cue::Cue {
                source: Some(5),
                ..Default::default()
            });
            app.prepare_row();
            for at in [0., 1.5] {
                if at > 0. {
                    app.seek(0, at, false);
                }
                while !app.decks[0].ready() {
                    app.tick(&ctx);
                    assert!(t.elapsed().as_secs() < 15);
                    std::thread::sleep(Duration::from_millis(3));
                }
            }
            if resume {
                app.add_title("other".into());
                app.cue(6);
                app.prepare_row();
                while !app.decks[0].ready() {
                    app.tick(&ctx);
                    assert!(t.elapsed().as_secs() < 15);
                    std::thread::sleep(Duration::from_millis(3));
                }
            }
            if scripted {
                app.cue_go();
            } else {
                app.take(crate::Fx::Cut);
            }
            assert_eq!(app.bus.program, 5);
            assert_eq!(app.decks[1].pos, if scripted && !resume { 0. } else { 1.5 });
            assert!(app.decks[1].ready());
        }
    }
    #[test]
    fn pristine_project_opens_without_discard_dialog() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        assert!(!app.confirm_open());
        assert!(matches!(app.dialog, crate::Dialog::None));
        app.jobs.busy = 1;
        assert!(app.confirm_open());
        assert!(matches!(app.dialog, crate::Dialog::Open));
        app.dialog = crate::Dialog::None;
        app.jobs.busy = 0;
        app.dirty = true;
        assert!(app.confirm_open());
        assert!(matches!(app.dialog, crate::Dialog::Open));
    }
    #[test]
    fn finish_row_retries_after_a_dialog_closes() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.toggle_plates();
        app.cue(1);
        let _ = app.take(crate::Fx::Cut);
        app.decks[1].pos = 5.;
        app.run = Some(crate::cue::Run {
            end: crate::cue::End::Stop,
            previous: 0,
            follow: None,
        });
        app.dialog = crate::Dialog::Help;
        app.finish_row();
        assert!(app.run.is_some());
        app.dialog = crate::Dialog::None;
        app.finish_row();
        assert!(app.run.is_none());
        assert_eq!(app.decks[1].pos, 0.);
    }
    #[test]
    fn no_implicit_primary_fallback() {
        use crate::display::{Screen, preferred_screen};
        let main = Screen {
            bounds: [0, 0, 1920, 1080],
            primary: true,
            device: [1; 32],
        };
        let right = Screen {
            bounds: [1920, 0, 1920, 1080],
            primary: false,
            device: [2; 32],
        };
        assert_eq!(preferred_screen(&[], Some(main)), None);
        assert_eq!(preferred_screen(&[main], Some(main)), None);
        assert_eq!(preferred_screen(&[main, right], Some(right)), None);
        assert_eq!(preferred_screen(&[main, right], None), None);
        assert_eq!(preferred_screen(&[main, right], Some(main)), Some(right));
    }
    #[test]
    fn intentional_output_move_skips_identify_card() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        assert!(!app.open_display(None));
        assert!(!app.output && app.output_target.is_none());
        app.arm_output();
        assert!(app.armed && !app.identify);
        let opened = app.monitor_settle.unwrap();
        app.observe_output_monitor((1920., 1080.), opened + Duration::from_millis(50));
        assert!(app.armed && !app.identify);
        app.observe_output_monitor((1280., 720.), opened + Duration::from_millis(100));
        assert!(app.armed && !app.identify);
        let settled = opened + Duration::from_secs(3);
        app.observe_output_monitor((1280., 720.), settled);
        assert!(app.armed && !app.identify);
        app.observe_output_monitor((800., 600.), settled);
        assert!(!app.armed && app.identify);
        app.close_output();
        assert!(!app.output && app.armed && !app.identify);
        app.arm_output();
        let reopened = app.monitor_settle.unwrap();
        app.observe_output_monitor((1920., 1080.), reopened + Duration::from_millis(500));
        assert!(app.armed && !app.identify);
    }
    #[test]
    fn output_fps_follows_program_or_explicit_choice() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.toggle_plates();
        app.cue(1);
        let _ = app.take(crate::Fx::Cut);
        assert_eq!(app.output_fps(), crate::media::Fps::new(30, 1));
        app.sources.iter_mut().find(|s| s.id == 1).unwrap().fps =
            crate::media::Fps::new(30000, 1001);
        assert_eq!(app.output_fps(), crate::media::Fps::new(30000, 1001));
        app.studio.fps = Some(crate::media::Fps::new(50, 1));
        assert_eq!(app.output_fps(), crate::media::Fps::new(50, 1));
        app.studio.fps = None;
        app.sources.iter_mut().find(|s| s.id == 1).unwrap().fps = crate::media::Fps::new(25, 1);
        assert_eq!(app.output_fps(), crate::media::Fps::new(25, 1));
    }
    #[test]
    fn empty_pool_and_builtin_removal() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        assert!(app.sources.is_empty());
        app.step(1);
        app.toggle_plates();
        app.cue(1);
        frame(&ctx, &mut app, vec![]);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!app.available_input(1));
        app.cue(4);
        app.take(crate::Fx::Cut);
        app.output = true;
        assert!(!app.removable(4));
        app.output = false;
        app.toggle_plates();
        assert!(app.sources.is_empty());
        assert_eq!(app.bus.program, 0);
        let show = app.snapshot();
        app.toggle_plates();
        app.jobs
            .send
            .send(Event::Open(show, "empty".into()))
            .unwrap();
        app.events(&ctx);
        assert!(app.sources.is_empty());
    }
    #[test]
    fn remove_preview_via_grid_and_list() {
        for rows in [false, true] {
            let ctx = Context::default();
            let mut app = Console::new(&ctx);
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("keep.txt");
            fs::write(&path, b"keep").unwrap();
            app.add_title("测试".into());
            app.sources.iter_mut().find(|s| s.id == 5).unwrap().path = Some(path.clone());
            app.cue(5);
            app.rows = rows;
            let pgm = app.bus.program;
            frame(&ctx, &mut app, vec![]);
            let pool = crate::layout::Layout::new(1340., 810., app.workspace).pool;
            let cw = (pool.width() - 26.) / 5.;
            let y = pool.top() + 44. + (cw - 26.) * 9. / 16. + 79. - 51.;
            if rows {
                click(&ctx, &mut app, pool.right() - 48., pool.top() + 63.);
            } else {
                click(&ctx, &mut app, 26., y + 12.);
            }
            assert!(!app.sources.iter().any(|s| s.id == 5), "rows={rows}");
            assert_eq!(app.bus.preview, 0);
            assert_eq!(app.bus.program, pgm);
            assert_eq!(fs::read(path).unwrap(), b"keep");
        }
    }
    #[test]
    fn removal_protects_stage_and_pending_commands() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.add_title("stage".into());
        app.cue(5);
        app.output = true;
        app.controls.preview_out = true;
        app.remove_selection();
        assert_eq!(app.bus.preview, 5);
        app.output = false;
        app.controls.queued = Some((5, crate::Fx::Cut, Instant::now()));
        app.input_action(5, crate::controls::Action::Remove);
        assert!(app.controls.queued.is_some());
        app.controls.queued = None;
        app.remove_selection();
        assert!(!app.available_input(5));
    }
    #[test]
    fn prioritize_pending_without_arming_it() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.enqueue(
            (0..10)
                .map(|i| PathBuf::from(format!("pending-{i}.jpg")))
                .collect(),
        );
        frame(&ctx, &mut app, vec![]);
        let pool = crate::layout::Layout::new(1340., 810., app.workspace).pool;
        click(&ctx, &mut app, pool.left() + 50., pool.top() + 72.);
        assert_eq!(app.jobs.priority, Some(5));
        assert!(!app.available_input(5));
        assert_eq!((app.bus.program, app.bus.preview), (0, 0));
        app.jobs.priority = Some(14);
        app.jobs.visible_pending = vec![10];
        let (tx, rx) = unbounded();
        app.jobs.worker = tx;
        for id in [14, 13, 12, 10, 5] {
            app.jobs.active[0] = crate::hardware::import_workers().max(2) - 1;
            app.jobs.dispatch([Some(13), Some(12)], false);
            assert_eq!(rx.try_recv().unwrap().0, id);
        }
    }

    #[test]
    #[ignore = "opt-in local import timing"]
    fn batch_import_timing() {
        let dir = std::env::var_os("VRUST_BATCH_DIR").expect("set VRUST_BATCH_DIR");
        let mut files = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<Vec<_>>();
        files.sort();
        assert!(!files.is_empty());
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        let playing = std::env::var_os("VRUST_BATCH_PLAYBACK");
        if let Some(path) = &playing {
            app.enqueue(vec![PathBuf::from(path)]);
            let t = Instant::now();
            while app.jobs.busy > 0 {
                app.events(&ctx);
                assert!(t.elapsed().as_secs() < 30);
                thread::sleep(Duration::from_millis(2));
            }
            assert!(app.errors.is_empty());
            app.sources[0].audio = false;
            app.controls.repeat.insert(5);
            app.cue(5);
            while !app.ready() {
                app.tick(&ctx);
                assert!(t.elapsed().as_secs() < 30);
                thread::sleep(Duration::from_millis(2));
            }
            app.take(crate::Fx::Cut);
            assert_eq!(app.bus.program, 5);
        }
        let initial = app.sources.len();
        if std::env::var_os("VRUST_BENCH_SETTLE").is_some() {
            thread::sleep(Duration::from_secs(3));
        }
        let start = Instant::now();
        app.enqueue(files.clone());
        let mut first = None;
        while app.jobs.busy > 0 {
            app.events(&ctx);
            if playing.is_some() {
                app.tick(&ctx);
                frame(&ctx, &mut app, vec![]);
                assert_eq!(app.bus.program, 5);
                assert!(!app.decks[1].error && app.decks[1].playing);
            }
            if app.sources.len() > initial {
                first.get_or_insert(start.elapsed());
            }
            assert!(start.elapsed().as_secs() < 180);
            std::thread::sleep(Duration::from_millis(2));
        }
        let ready = start.elapsed();
        while app.jobs.active != [0; 2] {
            app.events(&ctx);
            assert!(start.elapsed().as_secs() < 180);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(app.errors.is_empty(), "{:?}", app.errors);
        assert_eq!(app.sources.len(), files.len() + initial);
        if playing.is_some() {
            println!(
                "program submitted {} dropped {}",
                app.decks[1].submitted, app.decks[1].dropped
            );
        }
        for source in &app.sources {
            if let Some(p) = &source.pages {
                p.wait_render().unwrap();
                p.read(p.count - 1).unwrap();
                println!("document pages {}", p.count);
            }
        }
        println!(
            "batch {} first {:?} ready {:?} complete {:?}",
            files.len(),
            first,
            ready,
            start.elapsed()
        );
    }

    #[test]
    fn stage_status_and_direct_controls() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, 41., 796.);
        assert!(app.dialog == crate::Dialog::Settings && app.studio.tab == 2);
        assert!(app.studio.session.is_none());
        app.output = true;
        app.studio.stage_pixels = vec2(1920., 1080.);
        assert!(
            app.stage_label()
                .starts_with(crate::text::tr("节目", "PGM"))
        );
        app.controls.preview_out = true;
        assert!(
            app.stage_label()
                .starts_with(crate::text::tr("预监", "PVW"))
        );
        app.identify = true;
        let identify = app.stage_label();
        assert!(!identify.starts_with(crate::text::tr("预监", "PVW")));
        app.emergency();
        assert_ne!(app.stage_label(), identify);
    }
    #[test]
    fn grid_shortcuts_do_not_cue_by_accident() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.toggle_plates();
        app.cue(1);
        frame(&ctx, &mut app, vec![]);
        let d = crate::layout::Layout::new(1340., 810., app.workspace);
        let cw = (d.pool.width() - 26.) / 5.;
        let y = d.pool.top() + 44. + (cw - 26.) * 9. / 16. + 79. - 51.;
        let x = 16. + cw;
        click(&ctx, &mut app, x + 10., y + 34.);
        assert_eq!(app.controls.layers[0].as_ref().unwrap().id, 4);
        assert_eq!(app.bus.preview, 1);
        click(&ctx, &mut app, x + 10., y + 34.);
        assert!(app.controls.layers[0].is_none());
        click(&ctx, &mut app, x + (cw - 12.) * 3. / 7., y + 12.);
        assert_eq!(app.bus.program, 4);
        app.emergency();
        click(&ctx, &mut app, 16. + (cw - 12.) * 3. / 7., y + 12.);
        assert_eq!(app.bus.program, 4);
    }
    #[test]
    fn dual_seek_and_lock() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.toggle_plates();
        app.cue(1);
        for s in app.sources.iter_mut().filter(|s| s.id == 1 || s.id == 4) {
            s.kind = Kind::Clip;
            s.length = 100.;
        }
        app.cue(4);
        app.take(crate::Fx::Cut);
        app.cue(1);
        let d = crate::layout::Layout::new(1340., 810., app.workspace);
        frame(&ctx, &mut app, vec![]);
        for (i, r) in [d.preview, d.program].into_iter().enumerate() {
            let y = r.bottom() - 42.;
            drag(
                &ctx,
                &mut app,
                pos2(r.left() + 20., y),
                pos2(r.center().x, y),
            );
            assert!((app.decks[i].pos - 50.).abs() < 0.1);
        }
        app.emergency();
        click(
            &ctx,
            &mut app,
            d.program.left() + 24.,
            d.program.bottom() - 42.,
        );
        assert!((app.decks[1].pos - 50.).abs() < 0.1);
    }
    #[test]
    fn reject_repeated_cut() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.take(crate::Fx::Cut);
        let id = app.bus.program;
        app.go();
        app.take(crate::Fx::Cut);
        assert_eq!(app.bus.program, id);
        app.emergency();
        app.take(crate::Fx::Fade);
        assert_eq!(app.bus.program, id);
    }
    #[test]
    fn pointer_cue_take_emergency() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.toggle_plates();
        app.cue(1);
        frame(&ctx, &mut app, vec![]);
        let top = crate::layout::Layout::new(1340., 810., app.workspace)
            .pool
            .top();
        click(&ctx, &mut app, 1005., top + 17.);
        assert!(app.rows);
        click(&ctx, &mut app, 970., top + 17.);
        assert!(!app.rows);
        click(&ctx, &mut app, 280., top + 90.);
        assert_eq!((app.bus.preview, app.bus.program), (4, 0));
        click(&ctx, &mut app, 668., 170.);
        assert_eq!((app.bus.preview, app.bus.program), (0, 4));
        click(&ctx, &mut app, 1260., 28.);
        assert!(app.bus.locked() && app.bus.dark() && app.bus.silent());
        click(&ctx, &mut app, 668., 170.);
        assert_eq!(app.bus.program, 4);
    }
    #[test]
    fn countdown_reports_remaining_and_finish() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        assert!(app.countdown_text().is_none());
        app.countdown = Some((Instant::now(), 90.));
        let text = app.countdown_text().unwrap();
        assert!(text.starts_with("倒计时 01:"), "{text}");
        // A deadline already in the past clamps instead of underflowing.
        app.countdown = Some((Instant::now() - Duration::from_secs(120), 90.));
        assert!(app.countdown_text().unwrap().contains("时间到"));
    }
    #[test]
    fn cue_sheet_survives_a_save_cycle() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.add_title("开场".into());
        app.add_title("闭幕".into());
        let first = app
            .sources
            .iter()
            .find(|s| !s.camera)
            .map(|s| s.id)
            .unwrap();
        app.sheet.push(crate::cue::Cue {
            source: Some(first),
            note: "暖场".into(),
            ..Default::default()
        });
        let show = app.snapshot();
        let bytes = serde_json::to_vec(&show).unwrap();
        let back: Show = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(back.cues.len(), 1);
        assert_eq!(back.cues[0].note, "暖场");
        // Stored as an entry index, not a live input id.
        assert!(back.cues[0].source.is_some());
    }
    #[test]
    fn atomic_write_leaves_a_readable_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("autosave.vrust");
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.add_title("开场".into());
        let show = app.snapshot();
        super::write_atomic(&path, &show).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let back: Show = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(back.entries.len(), show.entries.len());
        // No temporary file is left behind.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    #[test]
    fn legacy_display_defaults() {
        let legacy = r#"{"version":1,"entries":[],"levels":[1,1,1],"duration":750}"#;
        let mut show: super::Show = serde_json::from_str(legacy).unwrap();
        assert_eq!(show.fit, crate::display::Fit::Contain);
        assert_eq!(show.ratio, 0);
        show.fit = crate::display::Fit::Fill;
        show.ratio = 4;
        let file = serde_json::to_vec(&show).unwrap();
        let restored: super::Show = serde_json::from_slice(&file).unwrap();
        assert_eq!(restored.fit, show.fit);
        assert_eq!(restored.ratio, show.ratio);
    }
    #[test]
    fn ordered_go_and_reopen() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.add_title("开场".into());
        app.add_title("闭幕".into());
        app.cue(5);
        app.go();
        assert_eq!((app.bus.program, app.bus.preview), (5, 6));
        app.reorder(6, 5);
        assert_eq!(app.sources[0].id, 6);
        assert_eq!(app.bus.program, 5);
        let show = Show {
            hall: Default::default(),
            version: 1,
            entries: vec![
                Entry::Title("1".into()),
                Entry::Builtin(0),
                Entry::Title("2".into()),
            ],
            levels: [0.4; 3],
            duration: 800,
            fit: Default::default(),
            ratio: 0,
            fps: None,
            out_height: 0,
            workspace: Default::default(),
            cues: Vec::new(),
            inputs: vec![InputOptions {
                resume: Some(true),
                gain: None,
                fit: Some(crate::display::Fit::Fill),
                muted: true,
                repeat: true,
            }],
        };
        let data = serde_json::to_vec(&show).unwrap();
        app.jobs
            .send
            .send(Event::Open(
                serde_json::from_slice(&data).unwrap(),
                "test".into(),
            ))
            .unwrap();
        app.events(&ctx);
        assert_eq!(app.bus.program, 0);
        assert_eq!(app.sources[1].id, 0);
        assert_eq!(app.sources[2].caption, "2");
        assert_eq!(app.audio.levels, [0.4; 3]);
        assert_eq!(app.duration, 800);
        let first = app.sources[0].id;
        assert!(app.controls.muted.contains(&first));
        assert_eq!(app.controls.resume.get(&first), Some(&true));
        assert_eq!(app.snapshot().inputs[0].resume, Some(true));
        let old: InputOptions = serde_json::from_str(r#"{"muted":false,"repeat":true}"#).unwrap();
        assert_eq!(old.resume, None);
        assert!(app.controls.repeat.contains(&first));
        assert_eq!(app.controls.fit[&first], crate::display::Fit::Fill);
    }
}
