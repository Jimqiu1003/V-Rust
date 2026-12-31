//! Program, preview, music and switch timing share a single state owner.
//! The host supplies inputs; no window, filesystem, worker or audio calls
//! are needed to gate or commit a take and to enter the emergency state.
use crate::{Console, Deck, Dialog, Kind, Source, display, text};
use eframe::egui::TextureHandle;
use std::time::{Duration, Instant};
use v_rust::{Bus, Fx};
#[derive(PartialEq, Debug)]
pub enum TakeResult {
    Executed,
    Pending,
    Rejected,
}
pub(crate) const TAKE_GUARD: Duration = Duration::from_millis(180);

pub(crate) struct Transition {
    pub old: TextureHandle,
    pub fit: display::Fit,
    pub size: [usize; 2],
    pub caption: String,
    pub fx: Fx,
    pub start: Instant,
    pub ms: u32,
}

/// A request is tied to its source. Explicit cues start at step zero,
/// while a missing resume texture can be reconstructed at a manual step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PageRequest {
    pub id: usize,
    pub page: usize,
    pub step: usize,
}

pub(crate) struct Playout {
    pub bus: Bus,
    pub decks: [Deck; 3],
    pub standby_zero: Option<Deck>,
    pub page_request: Option<PageRequest>,
    pub transition: Option<Transition>,
    pub manual: f32,
    pub alternate: bool,
    pub last_take: Option<Instant>,
    pub pending_music: Option<usize>,
    pub still: Option<crate::console::Frozen>,
    pub duration: u32,
}
impl Playout {
    pub fn new(black: &Source) -> Self {
        Self {
            bus: Bus::default(),
            decks: [
                Deck::cue(black, 0., false, false),
                Deck::cue(black, 0., false, false),
                Deck::default(),
            ],
            standby_zero: None,
            page_request: None,
            transition: None,
            manual: 0.,
            alternate: false,
            last_take: None,
            pending_music: None,
            still: None,
            duration: 750,
        }
    }
    pub fn request_page(&mut self, id: usize, page: usize) {
        self.page_request = Some(PageRequest { id, page, step: 0 });
    }
    pub fn can_switch(&self) -> bool {
        !self.bus.locked()
            && self.manual == 0.
            && self.transition.is_none()
            && self.last_take.is_none_or(|t| t.elapsed() >= TAKE_GUARD)
    }
    fn ready(&self, source: &Source) -> bool {
        let [preview, program, _] = &self.decks;
        !self.bus.locked()
            && self.transition.is_none()
            && preview.id == self.bus.preview
            && source.id == self.bus.preview
            && preview.ready()
            && (source.length == 0. || preview.pos < source.length)
            && (self.bus.preview != self.bus.program
                || preview.html.is_some() != program.html.is_some()
                || (source.pages.is_some()
                    && (preview.page, preview.step) != (program.page, program.step)))
    }
    /// A repeated source (next slide or explicit restart) keeps its bus ID.
    fn commit_take(&mut self) -> bool {
        let [preview, program, _] = &self.decks;
        if !self.can_switch()
            || preview.id != self.bus.preview
            || program.id != self.bus.program
            || !preview.ready()
        {
            return false;
        }
        if self.bus.program != self.bus.preview {
            if !self.bus.take(true) {
                return false;
            }
        } else if self.bus.still() {
            self.bus.freeze();
        }
        self.still = None;
        self.manual = 0.;
        self.standby_zero = None;
        self.last_take = Some(Instant::now());
        self.decks.swap(0, 1);
        true
    }
    /// Called only after all removal guards have passed. The saved first
    /// picture is a live decoder, not just a texture. Drop it with its source.
    /// Return whether the host should also disconnect the music bus.
    pub(crate) fn detach_input(&mut self, id: usize, black: &Source) -> bool {
        if self.bus.program == id || self.decks[1].id == id {
            self.bus.program = 0;
            self.decks[1] = Deck::cue(black, 0., false, false);
        }
        if self.bus.preview == id || self.decks[0].id == id {
            self.page_request = None;
            self.bus.preview = 0;
            self.decks[0] = Deck::cue(black, 0., false, false);
        }
        if self.standby_zero.as_ref().is_some_and(|d| d.id == id) {
            self.standby_zero = None;
        }
        if self.pending_music == Some(id) {
            self.pending_music = None;
        }
        if self.decks[2].id == id {
            self.decks[2] = Deck::default();
            return true;
        }
        false
    }

    pub fn emergency(&mut self) {
        self.bus.emergency();
        self.still = None;
        self.manual = 0.;
        self.transition = None;
        self.pending_music = None;
        self.decks[0].cued_audio = None;
        self.page_request = None;
    }
}
impl Console {
    pub(crate) fn cue(&mut self, id: usize) {
        if !self.catalog.is_online(id) {
            self.note = text::tr("输入离线或加载中", "Offline or loading").into();
            return;
        }
        if self.playout.manual > 0. {
            return;
        }
        self.controls.queued = None;
        self.controls.focus = Some(id);
        self.controls.selected.clear();
        self.controls.selected.insert(id);
        let s = self.catalog.source(id);
        if s.kind == Kind::Music {
            if self.playout.bus.locked() {
                return;
            }
            self.playout.pending_music = Some(id);
            self.note = crate::text::mn_bgm_armed(self.prefs.lang).into();
        } else {
            if self.playout.bus.preview != self.playout.bus.program
                || id == self.playout.bus.preview
            {
                self.remember(0);
            }
            self.playout.page_request = None;
            if id == self.playout.bus.program && id != self.playout.bus.preview {
                self.remember(1);
            }
            self.playout.decks[0] = self.library_deck(id);
            self.playout.standby_zero = None;
            self.playout.decks[0].fit = self
                .controls
                .fit
                .get(&id)
                .copied()
                .unwrap_or(self.studio.fit);
            self.playout.decks[0].repeat = self.controls.repeat.contains(&id);
            self.playout.bus.preview = id;
            self.prepare_preview_audio();
            self.cue_html(id);
        }
    }
    pub(crate) fn step(&mut self, dir: isize) {
        let ids: Vec<_> = self
            .catalog
            .loaded()
            .iter()
            .filter(|s| s.kind != Kind::Music)
            .map(|s| s.id)
            .collect();
        if ids.is_empty() {
            return;
        }
        let cur = ids
            .iter()
            .position(|&id| id == self.playout.bus.preview)
            .unwrap_or(if dir > 0 { ids.len() - 1 } else { 0 });
        let next = (cur as isize + dir).rem_euclid(ids.len() as isize) as usize;
        self.cue(ids[next]);
    }
    pub(crate) fn can_fire(&self) -> bool {
        self.ready() && self.playout.can_switch()
    }
    pub(crate) fn go(&mut self) {
        if self.library.sheet_view {
            self.cue_go();
            return;
        }
        if !self.can_fire() {
            return;
        }
        let next = self
            .catalog
            .loaded()
            .iter()
            .skip_while(|s| s.id != self.playout.bus.preview)
            .skip(1)
            .find(|s| s.kind != Kind::Music && s.id >= 5 && self.catalog.is_online(s.id))
            .map(|s| s.id);
        if self.take(Fx::Cut) == TakeResult::Executed
            && let Some(id) = next
        {
            self.cue(id);
        }
    }
    pub(crate) fn ready(&self) -> bool {
        let id = self.playout.bus.preview;
        if self.playout.page_request.is_some() || matches!(self.dialog, Dialog::Html(_)) {
            return false;
        }
        let Some(input) = self.catalog.online(id) else {
            return false;
        };
        self.playout.ready(input)
            && !(self.office.source == Some(id)
                && self.office.session.as_ref().is_some_and(|h| {
                    h.capture.as_ref().is_some_and(|c| {
                        h.total == 0
                            || !c.ready()
                            || h.stale()
                            || h.stopping.is_some()
                            || self.playout.decks[0].office_frame.is_none()
                    })
                }))
    }
    pub(crate) fn take(&mut self, fx: Fx) -> TakeResult {
        self.execute(fx, false)
    }
    pub(crate) fn execute(&mut self, fx: Fx, repeat_source: bool) -> TakeResult {
        if self.playout.page_request.is_some() {
            return TakeResult::Pending;
        }
        if matches!(self.dialog, Dialog::Html(_)) {
            return TakeResult::Rejected;
        }
        if !self.playout.decks[0].ready()
            && !self.playout.decks[0].error
            && !self.playout.bus.locked()
        {
            return TakeResult::Pending;
        }
        let restart = repeat_source
            && self.playout.bus.program == self.playout.bus.preview
            && self.playout.decks[0].ready()
            && self.playout.can_switch();
        if !(self.can_fire() || restart) {
            return TakeResult::Rejected;
        }
        self.remember(1);
        if !self.playout.commit_take() {
            return TakeResult::Rejected;
        }
        self.controls.queued = None;
        self.sheet.release_program();
        let incoming = &self.playout.decks[1];
        if self.office.source != Some(incoming.id)
            && incoming.html.is_none()
            && self
                .catalog
                .source(incoming.id)
                .pages
                .as_ref()
                .is_some_and(|p| p.opening(incoming.page, incoming.step))
            && let Some(start) = self.playout.decks[1].entry_frame.take()
        {
            let d = &mut self.playout.decks[1];
            d.frame = Some(start);
            d.motion = None;
            d.auto_failed = false;
            d.step = 0;
        }
        if fx != Fx::Cut {
            self.playout.decks[0].pinned = true;
            self.playout.transition =
                self.playout.decks[0]
                    .picture()
                    .cloned()
                    .map(|old| Transition {
                        old,
                        fit: self.playout.decks[0].fit,
                        size: self.playout.decks[0].size,
                        caption: self
                            .catalog
                            .source(self.playout.bus.preview)
                            .caption
                            .clone(),
                        fx,
                        start: Instant::now(),
                        ms: self.playout.duration,
                    });
        }
        if self.office.source != Some(self.playout.decks[0].id) {
            self.playout.decks[0].office_frame = None;
            if let Some(page) = self.playout.decks[0].office_page.take()
                && self.resumes(self.playout.bus.preview)
            {
                self.playout.request_page(self.playout.bus.preview, page);
            }
        }
        if self.playout.decks[0].live
            || self
                .catalog
                .source(self.playout.bus.preview)
                .pages
                .is_some()
        {
            self.playout.decks[0].playing = false;
        } else {
            let id = self.playout.bus.preview;
            self.playout.decks[0] = self.library_deck(id);
            self.playout.decks[0].fit = self
                .controls
                .fit
                .get(&id)
                .copied()
                .unwrap_or(self.studio.fit);
            self.playout.decks[0].repeat = self.controls.repeat.contains(&id);
        }
        if self.catalog.source(self.playout.bus.program).kind == Kind::Clip {
            self.playout.decks[1].playing = true;
            self.playout.decks[1].reset_clock();
        }
        self.route(1);
        self.note = format!(
            "{} · {}",
            text::tr("节目", "Program"),
            self.catalog.source(self.playout.bus.program).name
        );
        TakeResult::Executed
    }
    fn prepare_preview_audio(&mut self) {
        let d = &mut self.playout.decks[0];
        d.cued_audio = self
            .catalog
            .get(d.id)
            .filter(|s| s.audio && s.kind == Kind::Clip && !d.playing && !d.live)
            .and_then(|s| s.path.as_deref())
            .and_then(|p| self.audio.prepare(p, d.pos, d.looped && d.repeat));
    }
    pub(crate) fn route(&mut self, i: usize) {
        if i == 0 {
            return;
        }
        let d = &mut self.playout.decks[i];
        let s = self.catalog.active(d.id).expect("routed source");
        let clock = self.audio.route_prepared(
            i - 1,
            s.path
                .as_deref()
                .filter(|_| s.audio)
                .map(|p| (p, d.pos, d.looped && d.repeat)),
            d.cued_audio.take(),
        );
        self.playout.decks[i].set_clock(clock);
    }
    pub(crate) fn seek(&mut self, i: usize, pos: f64, play: bool) {
        if i == 1 {
            self.sheet.cancel_pending_end();
        }
        let old = &self.playout.decks[i];
        let s = self.catalog.source(old.id);
        let mut next = Deck::cue(
            s,
            pos.clamp(0., (s.length - 0.08).max(0.)),
            play,
            old.repeat,
        );
        next.repeat = old.repeat;
        next.fit = old.fit;
        if i < 2 {
            next.frame = old.frame.clone();
            // A seek can keep the old deck alive as standby_zero, or as a
            // captured transition. Its texture must never be overwritten.
            next.pinned = old.frame.is_some();
        }
        if i == 0 && pos > 0. && old.pos == 0. && !old.error && old.streaming() {
            let mut first = std::mem::replace(&mut self.playout.decks[0], next);
            first.playing = false;
            self.playout.standby_zero = Some(first);
        } else {
            self.playout.decks[i] = next;
            if i == 0 && pos <= 0. {
                self.playout.standby_zero = None;
            }
        }
        self.route(i);
    }
    /// GO and library quick cuts respect the restart policy. Manual TAKE
    /// deliberately keeps the selected PVW position.
    pub(crate) fn preview_start(&mut self, repeat: bool) {
        let d = &self.playout.decks[0];
        if self.catalog.source(d.id).kind != Kind::Clip || d.live {
            return;
        }
        let (id, fit) = (d.id, d.fit);
        if self.resumes(id) && !d.error && d.pos < self.catalog.source(id).length {
            if d.looped != repeat {
                let pos = d.pos;
                self.playout.decks[0].repeat = repeat;
                self.seek(0, pos, false);
            }
            self.playout.decks[0].playing = false;
            self.playout.decks[0].repeat = repeat;
            return;
        }
        if d.pos != 0. || d.error || d.looped != repeat {
            let mut head = self
                .playout
                .standby_zero
                .take()
                .filter(|h| h.id == id && h.looped == repeat && h.ready())
                .unwrap_or_else(|| Deck::cue(self.catalog.source(id), 0., false, repeat));
            head.fit = fit;
            self.playout.decks[0] = head;
        }
        self.playout.decks[0].playing = false;
        self.playout.decks[0].repeat = repeat;
    }
    pub(crate) fn toggle(&mut self, i: usize) {
        let d = &self.playout.decks[i];
        let len = self.catalog.source(d.id).length;
        if len == 0. || (i != 0 && self.playout.bus.locked()) {
            return;
        }
        if d.pos >= len || d.error {
            self.seek(i, 0., true);
        } else {
            if i == 2 && d.pos == 0. && !d.playing {
                self.route(i);
            }
            let d = &self.playout.decks[i];
            if i == 0 && !d.playing && d.pos == 0. && d.streaming() && !d.live {
                self.playout.standby_zero =
                    Some(Deck::cue(self.catalog.source(d.id), 0., false, d.repeat));
            }
            self.playout.decks[i].toggle();
        }
    }
}
