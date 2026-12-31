//! Each successful GO owns its own end action. The deck reports End once, while
//! transient UI states can last any number of frames. No action outlives its run.
use super::{Cue, End, Sheet, Trigger};
use crate::{Console, Dialog, Fx, TakeResult};

/// Capture control fields only. Editing a note cannot change what goes on air.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Target {
    row: usize,
    source: usize,
    page: usize,
    trigger: Trigger,
    end: End,
}

impl Target {
    fn new(row: usize, cue: &Cue) -> Option<Self> {
        Some(Self {
            row,
            source: cue.source?,
            page: cue.page,
            trigger: cue.trigger,
            end: cue.end,
        })
    }
}

#[derive(Clone, Copy)]
enum PendingEnd {
    Rewind,
    Return(usize),
    Follow(Target),
}

/// A cue with no explicit start page may resume on a remembered page. Match
/// what was actually armed, including the HTML mode and animation step.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PreparedPreview {
    id: usize,
    page: usize,
    step: usize,
    live_html: bool,
}

impl PreparedPreview {
    fn capture(app: &Console) -> Option<Self> {
        let deck = &app.playout.decks[0];
        if matches!(app.dialog, Dialog::Html(_)) || deck.error || deck.auto_failed {
            return None;
        }
        let (page, step) = match app.playout.page_request {
            Some(request) if request.id == deck.id => (request.page, request.step),
            Some(_) => return None,
            None => deck.target_page.unwrap_or((deck.page, deck.step)),
        };
        Some(Self {
            id: deck.id,
            page,
            step,
            live_html: deck.html.is_some(),
        })
    }
}

pub(super) struct Run {
    previous: usize,
    owner: Target,
    revision: u64,
    follow: Option<Target>,
    prepared: Option<PreparedPreview>,
    pending: Option<PendingEnd>,
}

impl Run {
    fn belongs_to(&self, sheet: &Sheet, playout: &crate::playout::Playout) -> bool {
        let row = self.owner.row;
        playout.bus.program == self.owner.source
            && playout.decks[1].id == self.owner.source
            && !playout.decks[1].playing
            && !playout.decks[1].error
            && sheet.live == Some(row)
            && sheet.revision == self.revision
            && sheet.cues.get(row).and_then(|c| Target::new(row, c)) == Some(self.owner)
    }
}

impl Console {
    pub fn prepare_row(&mut self) {
        if let Some(c) = self.sheet.current()
            && let Some(id) = c.source
        {
            let (page, looping) = (c.page, c.end == End::Loop);
            self.cue(id);
            if self.playout.bus.preview == id {
                self.preview_start(looping);
            }
            if self.playout.bus.preview == id && page > 0 {
                self.playout.request_page(id, page - 1);
            }
        }
    }
    pub fn sheet_allowed(&self) -> bool {
        self.playout.can_switch() && self.sheet.current().is_some()
    }
    pub fn cue_go(&mut self) {
        if !self.sheet_allowed() {
            if self.sheet.current().is_none() {
                self.note = crate::text::mn_sheet_empty(self.prefs.lang).into();
            }
            return;
        }
        let Some(c) = self.sheet.current() else {
            return;
        };
        let before = self.sheet.armed;
        if let Some(c) = Target::new(before, c) {
            let id = c.source;
            if self
                .office
                .session
                .as_ref()
                .is_some_and(|h| h.capture.is_some())
            {
                self.note = crate::text::tr(
                    "PPT 合成中，请手动切换或停止捕获后使用节目单",
                    "Use manual TAKE or stop PPT capture before cue GO",
                )
                .into();
                return;
            }
            if !self.catalog.is_online(id)
                || self.catalog.source(id).kind == crate::Kind::Music
                || self.office.session.is_some()
            {
                self.note = crate::text::tr(
                    "请检查画面输入或关闭 Office 直出",
                    "Check video input or stop Office",
                )
                .into();
                return;
            }
            if c.page > 0
                && self
                    .catalog
                    .source(id)
                    .pages
                    .as_ref()
                    .is_none_or(|p| p.count < c.page)
            {
                self.note = crate::text::tr("起始页无效", "Invalid start page").into();
                return;
            }
            if self.playout.bus.preview != id
                || (c.page > 0 && self.playout.decks[0].page + 1 != c.page)
            {
                if self.playout.decks[0].pending.is_none() {
                    self.prepare_row();
                }
                self.note = crate::text::mn_armed(self.prefs.lang, &self.catalog.source(id).name);
                return;
            }
            self.preview_start(c.end == End::Loop);
            if !self.playout.decks[0].ready()
                || self.playout.page_request.is_some()
                || (self.catalog.source(id).length > 0.
                    && self.playout.decks[0].pos >= self.catalog.source(id).length)
            {
                self.note = crate::text::mn_not_ready(self.prefs.lang).into();
                return;
            }
            let previous = self.playout.bus.program;
            if self.execute(crate::Fx::Cut, true) != crate::TakeResult::Executed {
                return;
            }
            self.playout.decks[1].repeat = c.end == End::Loop;
            self.sheet.commit();
            let next = self.sheet.current().filter(|_| before != self.sheet.armed);
            let follow = next
                .filter(|row| row.trigger == Trigger::FollowPrevious)
                .and_then(|row| Target::new(self.sheet.armed, row));
            if c.end == End::Return && self.catalog.source(id).length > 0. {
                self.cue(previous);
            } else if next.is_some() {
                self.prepare_row();
            }
            self.sheet.run = Some(Run {
                previous,
                owner: c,
                revision: self.sheet.revision,
                follow,
                prepared: PreparedPreview::capture(self),
                pending: None,
            });
        } else {
            self.sheet.commit();
            self.prepare_row();
        }
    }
    fn same_preview(&self, run: &Run, action: PendingEnd) -> bool {
        let id = match action {
            PendingEnd::Rewind => return true,
            PendingEnd::Return(id) => id,
            PendingEnd::Follow(target) => {
                if self
                    .sheet
                    .current()
                    .and_then(|c| Target::new(self.sheet.armed, c))
                    != Some(target)
                {
                    return false;
                }
                target.source
            }
        };
        self.library.sheet_view
            && self.playout.bus.preview == id
            && self.playout.decks[0].id == id
            && self.catalog.is_online(id)
            && run.prepared.is_some()
            && run.prepared == PreparedPreview::capture(self)
            && !self.playout.decks[0].playing
            && self.office.session.is_none()
            && !self.office.alarm
            && self.controls.queued.is_none()
    }

    /// Polled after all three deck ticks. Transient blockers preserve this
    /// run's intent, but re-arming, editing a target or losing it cancels it.
    pub(crate) fn finish_row(&mut self) {
        let Some(run) = self.sheet.run.as_ref() else {
            return;
        };
        // A failed decode has no successful End. A later manual retry must
        // never complete an old run and unexpectedly advance the sheet.
        if self.playout.decks[1].error || self.playout.bus.locked() {
            self.sheet.run = None;
            return;
        }
        let Some(action) = run.pending else { return };
        if !run.belongs_to(&self.sheet, &self.playout) || !self.same_preview(run, action) {
            self.sheet.run = None;
            return;
        }
        if self.playout.bus.still()
            || self.playout.manual > 0.
            || self.dialog != Dialog::None
            || self.playout.transition.is_some()
            || self
                .playout
                .last_take
                .is_some_and(|t| t.elapsed() < crate::TAKE_GUARD)
        {
            return;
        }
        // Consume before executing. A successful GO may install a new Run,
        // including a second cue that uses exactly the same input.
        self.sheet.run = None;
        match action {
            PendingEnd::Rewind => self.seek(1, 0., false),
            PendingEnd::Return(_) => {
                if self.playout.decks[0].target_page.is_some()
                    || !self.can_fire()
                    || self.take(Fx::Cut) != TakeResult::Executed
                {
                    self.note =
                        crate::text::tr("返回画面未就绪", "Return source unavailable").into();
                }
            }
            PendingEnd::Follow(target) => {
                let preview = &self.playout.decks[0];
                if preview.ready()
                    && self.playout.page_request.is_none()
                    && preview.target_page.is_none()
                    && (target.page == 0 || preview.page + 1 == target.page)
                {
                    self.cue_go();
                } else {
                    self.note = crate::text::tr(
                        "预监未就绪，请手动执行",
                        "Preview not ready. Use GO manually.",
                    )
                    .into();
                }
            }
        }
    }
}

impl Sheet {
    pub(crate) fn running(&self) -> bool {
        self.run.is_some()
    }
    pub(crate) fn needs_return_input(&self, id: usize) -> bool {
        self.run
            .as_ref()
            .is_some_and(|r| r.owner.end == End::Return && r.previous == id)
    }
    pub(crate) fn cancel_run(&mut self) {
        self.run = None;
    }
    pub(crate) fn release_program(&mut self) {
        self.cancel_run();
        self.live = None;
    }
    /// Called only on the program deck's actual, successful Tick::End.
    pub(crate) fn queue_row_end(&mut self) {
        let Some(run) = &mut self.run else { return };
        run.pending = match run.owner.end {
            End::Stop => Some(PendingEnd::Rewind),
            End::Return => Some(PendingEnd::Return(run.previous)),
            End::HoldLast => run.follow.map(PendingEnd::Follow),
            End::Loop => None,
        };
        if run.pending.is_none() {
            self.run = None;
        }
    }

    /// Seeking/restarting the finished program revokes its outstanding action.
    pub(crate) fn cancel_pending_end(&mut self) {
        if self.run.as_ref().is_some_and(|r| r.pending.is_some()) {
            self.run = None;
        }
    }
}
