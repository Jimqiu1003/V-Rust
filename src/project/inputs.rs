//! Input order includes pending files and is authoritative for snapshots,
//! cue references, and the media pool. Worker completion order is arbitrary.
use super::{Console, Context, Kind, PathBuf, Probe, Source, stem};

impl Console {
    pub fn reorder(&mut self, from: usize, to: usize) {
        self.project.changed |= self.catalog.reorder(from, to);
    }
    fn reserve_input(&mut self, id: usize) {
        self.catalog.reserve(id);
        self.project.changed = true;
    }

    pub fn toggle_plates(&mut self) {
        if self.catalog.loaded().iter().any(|s| s.id < 5) {
            let ids: Vec<_> = self
                .catalog
                .loaded()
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
            if !self.catalog.show_plates() {
                self.note = crate::text::tr("输入数量超过上限", "Input limit exceeded").into();
                return;
            }
            self.library.filter = 0;
            self.library.search.clear();
            self.library.sheet_view = false;
        }
        self.project.changed = true;
    }
    pub fn add_title(&mut self, text: String) {
        if !self.catalog.available() {
            self.note = crate::text::pj_too_many(self.prefs.lang).into();
            return;
        }
        let title = self.catalog.title(text);
        self.reserve_input(title.id);
        self.catalog.place(title);
    }

    /// All operator-supplied paths enter here, regardless of the native source.
    /// A mixed batch must not both replace a show and append to it.
    pub(crate) fn receive_files(&mut self, ctx: &Context, mut paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if paths.iter().any(|p| super::document::is_project(p)) {
            if paths.len() == 1 {
                self.open_path(ctx, paths.pop().unwrap());
            } else {
                self.note = crate::text::tr(
                    "请一次单独打开一个 .vrust 工程，素材请另行添加",
                    "Open one .vrust project at a time. Add media separately",
                )
                .into();
            }
            return;
        }
        self.enqueue(paths);
    }

    pub fn enqueue(&mut self, files: Vec<PathBuf>) {
        if !files.is_empty() {
            self.catalog.html_import =
                (files.len() == 1 && crate::html::supported(&files[0]) && self.catalog.available())
                    .then_some((self.catalog.next_id(), self.playout.bus.preview));
        }
        for p in files {
            if !self.catalog.available() {
                self.note = crate::text::pj_too_many(self.prefs.lang).into();
                break;
            }
            let id = self.catalog.issue();
            self.jobs.submit(id, &p);
            self.reserve_input(id);
        }
    }

    /// Apply only an outstanding request. In particular a duplicate reply
    /// cannot remove the project's offline placeholder or decrement busy.
    pub(super) fn import_ready(
        &mut self,
        ctx: &Context,
        id: usize,
        result: Result<Probe, String>,
        on_air: bool,
        backing: Option<crate::catalog::pictures::Backing>,
    ) -> usize {
        let Some(path) = self.jobs.pending.remove(&id) else {
            return 0;
        };
        self.jobs.busy = self.jobs.pending.len();
        self.project
            .resolved(id, result.as_ref().ok().map(|p| &p.path));
        if self.jobs.priority == Some(id) {
            self.jobs.priority = None;
        }
        let uploaded = usize::from(result.as_ref().is_ok_and(|p| p.poster.is_some()));
        let preview_html = self.catalog.html_import == Some((id, self.playout.bus.preview));
        if self.catalog.html_import.is_some_and(|(n, _)| n == id) {
            self.catalog.html_import = None;
        }
        self.catalog.html_choices.remove(&id);
        match result {
            Err(e) => {
                self.note = e.clone();
                self.log(&e);
                self.errors.push(e);
                if self.catalog.get(id).is_none() {
                    self.catalog.place(Source {
                        offline: true,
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
                }
            }
            Ok(p) => {
                self.controls.positions.remove(&id);
                let pinned = self.hall.split && self.hall.posters.contains(&Some(id));
                self.catalog.pictures.remove(id);
                let poster = p.poster.and_then(|image| {
                    self.catalog
                        .pictures
                        .attach(ctx, id, image, backing, pinned)
                });
                self.catalog.place(Source {
                    offline: false,
                    id,
                    name: stem(&p.path),
                    camera: false,
                    pages: p.pages,
                    size: p.size,
                    kind: p.kind,
                    fps: p.fps,
                    matrix: p.matrix,
                    path: Some(p.path),
                    poster,
                    length: p.length,
                    audio: p.audio,
                    caption: String::new(),
                });
                if preview_html
                    && !on_air
                    && !self.playout.bus.locked()
                    && self.playout.transition.is_none()
                    && self.playout.manual == 0.
                    && self.dialog == crate::Dialog::None
                    && self.controls.queued.is_none()
                    && !self.sheet.running()
                    && self.playout.decks[0].html.is_none()
                    && self.playout.decks[1].html.is_none()
                {
                    self.cue(id);
                }
                if self.errors.is_empty() {
                    self.note = crate::text::pj_import_done(self.prefs.lang).into();
                }
            }
        }
        uploaded
    }
}
