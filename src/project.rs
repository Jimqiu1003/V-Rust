//! Session files contain media references and captions, never a live bus.
use crate::{
    Console, Kind, Source,
    media::{self, Probe},
};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};

/// Messages raised on worker threads never see the interface preference, so
/// they stay in one language, like the media and document diagnostics.
const L: crate::text::Lang = crate::text::Lang::Zh;

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod document;
mod inputs;
mod jobs;
mod session;
mod snapshot;
mod standby;
mod storage;
#[cfg(test)]
mod tests;

use document::Identity;
pub use jobs::{Event, Jobs};
use session::OpenTicket;
pub use session::ProjectState;
use storage::{archive_one, data_dir, stem};
#[cfg(test)]
use storage::{rotate, write_atomic};

use crate::catalog::LIMIT as MAX_INPUTS;

#[derive(PartialEq, Serialize, Deserialize, Clone)]
pub enum Entry {
    File(PathBuf),
    Title(String),
    Builtin(usize),
}
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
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

impl Console {
    /// Simulate a native picker returning after a new recording started.
    #[cfg(test)]
    pub(crate) fn deferred_open(&mut self, target: Show) -> impl FnOnce() + use<> {
        let ticket = self.authorize_open();
        let out = self.jobs.send.clone();
        move || {
            out.send(Event::Open(ticket, Ok((target, "empty".into()))))
                .unwrap()
        }
    }

    /// Copy every referenced file into `media/` next to the chosen folder so a
    /// project can travel with its assets.
    pub fn archive(&mut self, ctx: &Context) {
        if self.jobs.busy != 0 {
            self.note = crate::text::pj_archive_busy(self.prefs.lang).into();
            return;
        }
        let files: Vec<_> = self
            .catalog
            .loaded()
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
    pub fn preflight(&mut self, ctx: &Context) {
        self.dialog = crate::Dialog::Preflight;
        if self.jobs.checking {
            return;
        }
        self.jobs.checking = true;
        let files: Vec<_> = self
            .catalog
            .loaded()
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

    fn project_event(&mut self, ctx: &Context, event: Event, on_air: bool) -> usize {
        self.project.changed = true;
        match event {
            Event::InitialScreens(s) => self.studio.screens = s,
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
            Event::Record(p) => {
                // A native picker may finish after F12 or an exit request.
                // Never start a new session from a now-blocked callback.
                if !self.playout.bus.locked() && !self.exit {
                    self.start_encoder(Some(p));
                }
            }
            Event::Import(paths) => self.receive_files(ctx, paths),
            Event::Note(msg) => self.note = msg,
            Event::Saved(sequence, target, show) => self.commit_save(sequence, target, show),
            Event::SaveAborted(sequence, reason) => {
                if self.project.finish_save(sequence)
                    && let Some(message) = reason
                {
                    self.note = message;
                }
            }
            Event::Missing(files) => {
                self.jobs.checking = false;
                for (id, path) in files {
                    if let Some(source) = self.catalog.get_mut(id)
                        && source.path.as_ref() == Some(&path)
                    {
                        source.offline = true;
                        if self.controls.queued.is_some_and(|(n, _, _)| n == id) {
                            self.controls.queued = None;
                        }
                    }
                }
            }
            Event::RecoveryAvailable(initial_note) => {
                // Never displace a key conflict, a newer action or an alarm.
                if self.note == initial_note
                    && self.catalog.order().is_empty()
                    && !self.project.dirty
                    && !self.playout.bus.locked()
                    && !self.exit
                    && self.dialog == crate::Dialog::None
                {
                    self.note = format!(
                        "{} · {}",
                        crate::text::status_recover(self.prefs.lang),
                        self.keys.hint(crate::keys::Action::Recover)
                    );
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
                if document::is_project(&path) {
                    self.note = crate::text::tr(
                        "请重新定位到素材文件，不能使用工程文件",
                        "Relink to media, not a project file",
                    )
                    .into();
                    return 0;
                }
                if self.playout.decks.iter().any(|d| d.id == id)
                    || self.controls.layers.iter().flatten().any(|d| d.id == id)
                    || self.office.source == Some(id)
                {
                    self.note = crate::text::ctl_release_first(self.prefs.lang).into();
                    return 0;
                }
                if self.catalog.get(id).is_some_and(|s| s.offline)
                    && !self.jobs.pending.contains_key(&id)
                {
                    self.jobs.submit(id, &path);
                }
            }
            Event::Archived(copies, errors) => {
                let mut moved = 0;
                for (id, from, to) in copies {
                    if let Some(s) = self
                        .catalog
                        .loaded_mut()
                        .iter_mut()
                        .find(|s| s.id == id && s.path.as_ref() == Some(&from))
                    {
                        s.path = Some(to);
                        moved += 1;
                    }
                }
                if moved > 0 {
                    self.project.mark_edited();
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
            Event::Open(ticket, result) => self.commit_open(*ticket, result),
            Event::ImportFinished(doc) => self.jobs.active[usize::from(doc)] -= 1,
            Event::Ready(id, result, backing) => {
                return self.import_ready(ctx, id, result, on_air, backing);
            }
        }
        0
    }

    pub fn events(&mut self, ctx: &Context) {
        let started = Instant::now();
        let on_air = self.audience.active()
            || self.playout.decks.iter().any(|d| d.playing)
            || self.studio.session.is_some()
            || self.office.session.is_some();
        let upload_limit = if on_air { 1 } else { 3 };
        let mut uploads = 0;
        while let Ok(reply) = self.jobs.recv.try_recv() {
            if let Some(event) = self.jobs.current(reply) {
                uploads += self.project_event(ctx, event, on_air);
            }
            if uploads >= upload_limit || started.elapsed() >= Duration::from_millis(3) {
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
        self.jobs
            .standby
            .sync(on_air, self.catalog.order().is_empty());
        self.poll_pictures(ctx, cues, uploads < upload_limit);
        self.jobs.dispatch(cues, on_air);
        if !self.jobs.recv.is_empty() {
            ctx.request_repaint();
        }
    }
}
