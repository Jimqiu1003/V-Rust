//! Only this module can replace the active project. Every async open is bound
//! both to one request and to the exact edits the operator agreed to discard.
use super::{
    Console, Context, Entry, Event, Identity, PathBuf, Show, data_dir, document,
    storage::read_recovery,
};
use crate::{
    Dialog,
    text::{self, tr},
};
use std::collections::HashMap;

enum OpenAction {
    Pick,
    File(PathBuf),
    Recover,
    Apply(Box<(Show, Identity)>),
}

pub(crate) struct OpenTicket {
    request: u64,
    approved: Show,
}

/// Save baseline, pending authorization and operator-visible state move
/// together. This data outlives individual workers, not the console.
pub struct ProjectState {
    pub(crate) name: String,
    pub(super) binding: Option<document::Binding>,
    pub(super) saving: Option<u64>,
    pub(crate) dirty: bool,
    pub(super) auto_at: std::time::Instant,
    pub(super) saved: Option<Box<Show>>,
    // The disk baseline is in entry order, even while probes finish out of
    // order. Only the original probe may normalize a saved reference.
    pub(super) resolving: HashMap<usize, usize>,
    pub(super) changed: bool,
    prompt: Option<OpenAction>,
    request: u64,
    next_save: u64,
    committed_save: u64,
}

impl ProjectState {
    pub(crate) fn new(lang: text::Lang) -> Self {
        Self {
            name: text::mn_untitled(lang).into(),
            binding: None,
            saving: None,
            dirty: false,
            auto_at: std::time::Instant::now(),
            saved: None,
            resolving: HashMap::new(),
            changed: false,
            prompt: None,
            request: 0,
            next_save: 0,
            committed_save: 0,
        }
    }

    pub(crate) fn saving(&self) -> bool {
        self.saving.is_some()
    }

    pub(crate) fn cancel_open(&mut self) {
        self.request = self.request.wrapping_add(1);
        self.prompt = None;
    }
    pub(crate) fn open_label(&self) -> &'static str {
        match self.prompt {
            Some(OpenAction::Recover) => tr("恢复工程", "Recover project"),
            Some(OpenAction::File(_) | OpenAction::Apply(_)) => {
                tr("放弃修改并打开", "Discard edits and open")
            }
            _ => tr("选择工程", "Choose project"),
        }
    }
    pub(crate) fn mark_edited(&mut self) {
        self.changed = true;
    }

    /// An older async completion cannot overwrite the name or clear newer edits.
    fn record_save(
        &mut self,
        sequence: u64,
        target: Identity,
        show: Box<Show>,
        dirty: bool,
    ) -> bool {
        if sequence <= self.committed_save {
            return false;
        }
        self.committed_save = sequence;
        self.dirty = dirty;
        self.saved = Some(show);
        self.resolving.clear();
        self.name = target.name;
        self.binding = target.bound;
        true
    }

    pub(super) fn resolved(&mut self, id: usize, path: Option<&PathBuf>) {
        if let Some(index) = self.resolving.remove(&id)
            && let Some(path) = path
            && let Some(saved) = &mut self.saved
            && let Some(Entry::File(original)) = saved.entries.get_mut(index)
        {
            original.clone_from(path);
        }
    }

    pub(super) fn finish_save(&mut self, sequence: u64) -> bool {
        if self.saving != Some(sequence) {
            return false;
        }
        self.saving = None;
        true
    }

    pub(super) fn next_save(&mut self) -> u64 {
        self.next_save += 1;
        self.next_save
    }
}

impl Console {
    pub(super) fn commit_save(&mut self, sequence: u64, target: Identity, show: Box<Show>) {
        let dirty = !show.matches(self);
        self.project.finish_save(sequence);
        if self.project.record_save(sequence, target, show, dirty) {
            self.note = text::pj_saved(self.prefs.lang).into();
        }
    }

    fn replacement_allowed(&mut self) -> bool {
        let lang = self.prefs.lang;
        let reason = if self.project.saving.is_some() {
            tr(
                "请等待工程保存完成",
                "Wait for the project to finish saving",
            )
        } else if self.studio.session.is_some() {
            tr(
                "录制、直播或封装期间不能替换工程",
                "Wait for recording, streaming and finalization to finish",
            )
        } else if self.audience.active() || self.jobs.busy != 0 {
            text::dlg_need_idle(lang)
        } else if self.office.session.is_some() || self.office.alarm {
            tr(
                "请先停止 Office 直出并解除警报",
                "Stop Office output and clear its alarm first",
            )
        } else if self.playout.bus.locked() || self.exit || self.dialog != Dialog::None {
            text::pj_need_idle(lang)
        } else {
            return true;
        };
        self.note = reason.into();
        false
    }

    pub(super) fn authorize_open(&mut self) -> Box<OpenTicket> {
        self.project.cancel_open();
        Box::new(OpenTicket {
            request: self.project.request,
            approved: self.snapshot(),
        })
    }

    pub fn request_open(&mut self, ctx: &Context) {
        self.request_replacement(ctx, OpenAction::Pick);
    }

    pub(super) fn open_path(&mut self, ctx: &Context, path: PathBuf) {
        self.request_replacement(ctx, OpenAction::File(path));
    }

    pub fn recover(&mut self, ctx: &Context) {
        self.request_replacement(ctx, OpenAction::Recover);
    }

    fn request_replacement(&mut self, ctx: &Context, action: OpenAction) {
        if !self.replacement_allowed() {
            return;
        }
        self.project.cancel_open();
        self.project.prompt = Some(action);
        if !self.confirm_open() {
            self.accept_project_open(ctx);
        }
    }

    pub(super) fn confirm_open(&mut self) -> bool {
        if !self.project.dirty && self.jobs.busy == 0 && !self.has_unsaved_edits() {
            return false;
        }
        self.dialog = Dialog::Open;
        true
    }

    pub(crate) fn accept_project_open(&mut self, ctx: &Context) {
        let Some(action) = self.project.prompt.take() else {
            return;
        };
        if !self.replacement_allowed() {
            return;
        }
        if let OpenAction::Apply(target) = action {
            self.apply_project(target.0, target.1);
            return;
        }
        let ticket = self.authorize_open();
        let lang = self.prefs.lang;
        let recover = matches!(action, OpenAction::Recover);
        let path = match action {
            OpenAction::File(path) => Some(path),
            _ => None,
        };
        self.jobs.run(ctx, move || {
            let result = if recover {
                data_dir()
                    .ok_or_else(|| text::pj_no_recovery(lang).to_owned())
                    .and_then(|dir| read_recovery(&dir, lang))
                    .map(|(_, show)| (show, text::pj_recover_name(lang).into()))
            } else {
                let path = path.or_else(|| {
                    rfd::FileDialog::new()
                        .add_filter("V-Rust", &["vrust"])
                        .pick_file()
                })?;
                document::open(path).map_err(|why| why.message(lang))
            };
            Some(Event::Open(ticket, result))
        });
    }

    pub(super) fn commit_open(
        &mut self,
        ticket: OpenTicket,
        result: Result<(Show, Identity), String>,
    ) {
        if ticket.request != self.project.request {
            return;
        }
        self.project.cancel_open();
        if !self.replacement_allowed() {
            return;
        }
        let (show, name) = match result {
            Ok(target) if target.0.valid() => target,
            Ok(_) => {
                self.note = text::pj_broken(self.prefs.lang).into();
                return;
            }
            Err(error) => {
                self.note = error;
                return;
            }
        };
        if ticket.approved.matches(self) {
            self.apply_project(show, name);
        } else {
            self.project.prompt = Some(OpenAction::Apply(Box::new((show, name))));
            self.dialog = Dialog::Open;
        }
    }

    pub fn new_show(&mut self, ctx: &Context) {
        if !self.replacement_allowed() {
            return;
        }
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
        self.apply_project(show, text::pj_untitled(self.prefs.lang).into());
        ctx.request_repaint();
    }

    fn apply_project(&mut self, show: Show, target: Identity) {
        self.project.cancel_open();
        self.jobs.begin_project();
        self.audio.route(0, None);
        self.audio.route(1, None);
        self.audio.levels = show.levels;
        self.errors.clear();
        self.workspace = show.workspace;
        self.zoomed = None;
        self.studio.fit = show.fit;
        self.studio.ratio = show.ratio.min(5);
        self.studio.fps = show
            .fps
            .filter(|f| f.num > 0 && f.den > 0 && (1.0..=240.0).contains(&f.as_f64()));
        self.studio.out_height = if [0, 720, 1080, 1440, 2160].contains(&show.out_height) {
            show.out_height
        } else {
            0
        };
        self.playout = crate::playout::Playout::new(self.catalog.black());
        self.playout.duration = show.duration.clamp(100, 3000);
        self.controls = Default::default();
        self.catalog.clear();
        self.project.name = target.name;
        self.project.binding = target.bound;
        self.library.search.clear();
        self.library.filter = 0;
        self.note = crate::text::pj_opened(self.prefs.lang).into();
        let mut restored = Vec::with_capacity(show.entries.len());
        for (index, entry) in show.entries.into_iter().enumerate() {
            let id = match entry {
                Entry::File(path) => {
                    let id = self.catalog.issue();
                    self.catalog.append_pending(id);
                    self.jobs.submit(id, &path);
                    id
                }
                Entry::Title(text) => {
                    let title = self.catalog.title(text.chars().take(48).collect());
                    let id = title.id;
                    self.catalog.append(title);
                    id
                }
                Entry::Builtin(n) => {
                    self.catalog.append_builtin(n);
                    n
                }
            };
            restored.push(id);
            if let Some(opts) = show.inputs.get(index) {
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
        self.library.sheet_view = false;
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
        debug_assert_eq!(self.catalog.order(), restored);
        if self.catalog.is_online(1) {
            self.cue(1);
        }
        self.set_project_baseline();
    }
}
