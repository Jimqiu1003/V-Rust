#![forbid(unsafe_code)]
#![windows_subsystem = "windows"]
//! Windows-native V-Rust console.
mod art;
mod audio;
mod auxiliary;
mod benchmark;
mod cache;
mod console;
mod controls;
mod cue;
mod deck;
mod desk_key;
mod desktop;
mod display;
mod encoder;
mod engine;
mod glyph;
mod hardware;
mod html;
mod keys;
mod layout;
mod library;
mod media;
mod menus;
mod mixer;
mod motion;
mod pages;
mod planes;
mod project;
mod resume;
mod slides;
mod stage;
#[cfg(test)]
mod studio_gallery;
mod switcher;
mod text;
mod theme;
mod toolbar;
#[cfg(feature = "smoke")]
mod validation;
mod widgets;
use audio::Audio;
use deck::{Deck, Source, Tick};
use eframe::egui::*;
use media::Kind;
use project::Jobs;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use v_rust::{Bus, Fx};

#[derive(PartialEq, Debug)]
pub enum TakeResult {
    Executed,
    Pending,
    Rejected,
}
const TAKE_GUARD: Duration = Duration::from_millis(180);

struct Transition {
    old: TextureHandle,
    fit: display::Fit,
    size: [usize; 2],
    caption: String,
    fx: Fx,
    start: Instant,
    ms: u32,
}
#[derive(Copy, Clone, PartialEq)]
enum Dialog {
    New,
    None,
    Settings,
    Input,
    Cue,
    Preflight,
    Office,
    OfficeCapture,
    Html(usize),
    Restore,
    Exit,
    Open,
    Title,
    Help,
    SlideHelp,
    Errors,
    Black,
    Mute,
}
struct Console {
    mark: TextureHandle,
    bus: Bus,
    workspace: layout::Workspace,
    zoomed: Option<usize>,
    saved: Option<Box<project::Show>>,
    dirty: bool,
    studio: display::Studio,
    hall: stage::Layout,
    hall_draft: Option<stage::Layout>,
    controls: controls::Controls,
    sheet: cue::Sheet,
    run: Option<cue::Run>,
    page_request: Option<(usize, usize)>,
    sheet_view: bool,
    plates: Vec<Source>,
    sources: Vec<Source>,
    order: Vec<usize>,
    next: usize,
    decks: [Deck; 3],
    standby_zero: Option<Deck>,
    audio: Audio,
    endpoints: audio::Endpoints,
    jobs: Jobs,
    duration: u32,
    transition: Option<Transition>,
    manual: f32,
    alternate: bool,
    last_take: Option<Instant>,
    output: bool,
    full: bool,
    name: String,
    note: String,
    errors: Vec<String>,
    search: String,
    filter: usize,
    rows: bool,
    density: f32,
    dialog: Dialog,
    html_import: Option<(usize, usize)>,
    html_choices: std::collections::HashMap<usize, html::Choice>,
    title: String,
    exit: bool,
    started: Instant,
    pending_music: Option<usize>,
    smoke: bool,
    #[cfg_attr(not(feature = "smoke"), allow(dead_code))]
    shot: bool,
    /// Frame held while FREEZE is latched.
    still: Option<console::Frozen>,
    /// When the last recovery copy was written.
    auto_at: Instant,
    /// Running countdown: start instant and total seconds.
    countdown: Option<(Instant, f64)>,
    /// Output window is showing the identify card instead of program.
    identify: bool,
    /// The current output target was confirmed by the operator.
    armed: bool,
    /// Last observed monitor size for the output window.
    out_device: Option<(f32, f32)>,
    /// Intentional output open/move: ignore monitor-size churn until settled.
    monitor_settle: Option<Instant>,
    /// User key bindings.
    keys: keys::Keys,
    /// Action waiting for its new chord.
    capturing: Option<keys::Action>,
    /// Saved interface preferences.
    prefs: text::Prefs,
    /// Live slideshow, when a deck is playing through Office.
    slides: Option<slides::Slides>,
    /// Input the live slideshow belongs to.
    office_alarm: bool,
    output_target: Option<display::Screen>,
    control_hwnd: isize,
    slides_for: Option<usize>,
    bench_run: Option<benchmark::BenchRun>,
}
impl Console {
    fn new(ctx: &Context) -> Self {
        widgets::style(ctx);
        let prefs = text::Prefs::load();
        let faces = [1, 4, 2, 3, 0].map(|id| (id, text::plate_name(prefs.lang, id)));
        // Each plate is a megapixel of per-pixel arithmetic and none of them
        // depend on another, so they are painted side by side. Serially this
        // was the longest part of the launch on a four-core host.
        let plates = std::thread::scope(|scope| {
            let jobs: Vec<_> = faces
                .iter()
                .map(|(id, _)| {
                    let id = *id;
                    scope.spawn(move || art::plate(id))
                })
                .collect();
            jobs.into_iter()
                .map(|job| job.join().unwrap_or_else(|_| art::plate(0)))
                .collect::<Vec<_>>()
        });
        let sources = faces
            .into_iter()
            .zip(plates)
            .map(|((id, name), plate)| Source {
                matrix: None,
                id,
                name: name.to_owned(),
                camera: false,
                pages: None,
                size: [1280, 720],
                kind: Kind::Still,
                fps: media::Fps::default(),
                length: 0.,
                path: None,
                audio: false,
                caption: String::new(),
                poster: Some(media::texture(ctx, plate)),
            })
            .collect::<Vec<_>>();
        let mut bus = Bus::default();
        bus.preview = 0;
        let decks = [
            Deck::cue(&sources[4], 0., false, false),
            Deck::cue(&sources[4], 0., false, false),
            Deck::default(),
        ];
        let keys = keys::Keys::load();
        prefs.decode.apply();
        media::set_low_end(prefs.low_end);
        let prefs_lang = prefs.lang;
        text::set_current(prefs_lang);
        let mark = widgets::icon();
        let mut app = Self {
            mark: ctx.load_texture(
                "V-Rust",
                ColorImage::from_rgba_unmultiplied(
                    [mark.width as usize, mark.height as usize],
                    &mark.rgba,
                ),
                TextureOptions::LINEAR,
            ),
            bus,
            workspace: Default::default(),
            zoomed: None,
            saved: None,
            dirty: false,
            studio: Default::default(),
            hall: Default::default(),
            hall_draft: None,
            controls: Default::default(),
            sheet: cue::Sheet::default(),
            run: None,
            page_request: None,
            sheet_view: false,
            order: Vec::new(),
            plates: sources,
            sources: Vec::new(),
            next: 5,
            decks,
            standby_zero: None,
            audio: Audio::new(prefs.master_device.as_deref()),
            endpoints: Default::default(),
            jobs: Jobs::new(ctx),
            duration: 750,
            transition: None,
            manual: 0.,
            alternate: false,
            last_take: None,
            output: false,
            full: false,
            name: crate::text::mn_untitled(prefs_lang).into(),
            note: if Self::recovery_path().is_some() {
                format!(
                    "{} · {}",
                    text::status_recover(prefs_lang),
                    keys.hint(keys::Action::Recover)
                )
            } else {
                text::status_ready(prefs_lang).to_owned()
            },
            errors: Vec::new(),
            search: String::new(),
            filter: 0,
            rows: false,
            density: 194.,
            dialog: Dialog::None,
            html_import: None,
            html_choices: Default::default(),
            title: String::new(),
            exit: false,
            started: Instant::now(),
            pending_music: None,
            smoke: false,
            shot: false,
            still: None,
            auto_at: Instant::now(),
            countdown: None,
            identify: false,
            armed: true,
            out_device: None,
            monitor_settle: None,
            keys,
            capturing: None,
            prefs,
            slides: None,
            office_alarm: false,
            output_target: None,
            control_hwnd: 0,
            slides_for: None,
            bench_run: None,
        };
        app.saved = Some(Box::new(app.snapshot()));
        // Displays are enumerated once at startup so a freshly attached screen
        // shows up without hunting for the refresh button.
        app.jobs.run(ctx, || {
            Some(crate::project::Event::Screens(
                crate::display::scan_screens(),
            ))
        });
        if !app.keys.conflicts().is_empty() {
            app.note = crate::text::mn_key_clash(prefs_lang).into();
        }
        app
    }
    fn set_language(&mut self, lang: text::Lang) {
        let old = self.prefs.lang;
        self.prefs.lang = lang;
        text::set_current(lang);
        for plate in self.plates.iter_mut().chain(&mut self.sources) {
            if plate.id < 5 && plate.name == text::plate_name(old, plate.id) {
                plate.name = text::plate_name(lang, plate.id).to_owned();
            }
        }
    }

    fn src(&self, id: usize) -> &Source {
        self.sources
            .iter()
            .find(|s| s.id == id)
            .or_else(|| self.plates.iter().find(|s| s.id == id))
            .expect("active source must exist")
    }
    pub(crate) fn cue(&mut self, id: usize) {
        if !self.available_input(id) {
            self.note = text::tr("输入离线或加载中", "Offline or loading").into();
            return;
        }
        if self.manual > 0. {
            return;
        }
        self.controls.queued = None;
        self.controls.focus = Some(id);
        self.controls.selected.clear();
        self.controls.selected.insert(id);
        let s = self.src(id);
        if s.kind == Kind::Music {
            if self.bus.locked() {
                return;
            }
            self.pending_music = Some(id);
            self.note = crate::text::mn_bgm_armed(self.prefs.lang).into();
        } else {
            if self.bus.preview != self.bus.program || id == self.bus.preview {
                self.remember(0);
            }
            self.page_request = None;
            if id == self.bus.program && id != self.bus.preview {
                self.remember(1);
            }
            self.decks[0] = self.library_deck(id);
            self.standby_zero = None;
            self.decks[0].fit = self
                .controls
                .fit
                .get(&id)
                .copied()
                .unwrap_or(self.studio.fit);
            self.decks[0].repeat = self.controls.repeat.contains(&id);
            self.bus.preview = id;
            self.cue_html(id);
        }
    }
    fn step(&mut self, dir: isize) {
        let ids: Vec<_> = self
            .sources
            .iter()
            .filter(|s| s.kind != Kind::Music)
            .map(|s| s.id)
            .collect();
        if ids.is_empty() {
            return;
        }
        let cur = ids
            .iter()
            .position(|&id| id == self.bus.preview)
            .unwrap_or(if dir > 0 { ids.len() - 1 } else { 0 });
        let next = (cur as isize + dir).rem_euclid(ids.len() as isize) as usize;
        self.cue(ids[next]);
    }
    fn can_fire(&self) -> bool {
        self.ready()
            && self.manual == 0.
            && self
                .last_take
                .is_none_or(|at| at.elapsed() >= crate::TAKE_GUARD)
    }
    fn go(&mut self) {
        if self.sheet_view {
            self.cue_go();
            return;
        }
        if !self.can_fire() {
            return;
        }
        let next = self
            .sources
            .iter()
            .skip_while(|s| s.id != self.bus.preview)
            .skip(1)
            .find(|s| s.kind != Kind::Music && s.id >= 5 && self.available_input(s.id))
            .map(|s| s.id);
        if self.take(Fx::Cut) == TakeResult::Executed
            && let Some(id) = next
        {
            self.cue(id);
        }
    }
    /// Whether an input is a deck Office can present natively.
    fn is_deck(&self, id: usize) -> bool {
        let s = self.src(id);
        s.pages.is_some() && s.path.as_ref().is_some_and(|p| slides::is_presentation(p))
    }
    /// Start or stop Office-native playback of the armed deck.
    ///
    /// Native playback keeps animations, slide transitions, embedded video and
    /// the real fonts. Direct mode bypasses the mixer. Capture mode routes
    /// only the picture through the preview and program decks.
    pub(crate) fn toggle_slides(&mut self, capture: bool) {
        if self.bus.locked() || self.slides.is_some() || self.office_alarm {
            return;
        }
        let id = self.bus.preview;
        if !self.is_deck(id) {
            self.note = crate::text::mn_not_deck(self.prefs.lang).into();
            return;
        }
        let path = match self.src(id).path.clone() {
            Some(p) => p,
            None => {
                self.note = crate::text::mn_no_path(self.prefs.lang).into();
                return;
            }
        };
        if capture
            && (self.output
                || self.studio.session.is_some()
                || id == self.bus.program
                || !self.decks[0].ready()
                || self.manual > 0.
                || self.transition.is_some())
        {
            self.note = text::tr(
                "请先关闭输出和录制，单独预览就绪的 PPT",
                "Close output and recording, preview a ready off-air PPT",
            )
            .into();
            return;
        }
        let screen = if capture {
            None
        } else {
            let list = display::scan_screens();
            let control = stage_window::control(self.control_hwnd);
            let chosen = if let Ok(n) = std::env::var("VRUST_SLIDES_SCREEN") {
                n.parse::<usize>()
                    .ok()
                    .and_then(|v| v.checked_sub(1))
                    .and_then(|i| list.get(i).copied())
            } else {
                self.output_target
                    .or_else(|| display::preferred_screen(&list, control))
            };
            let Some(target) = chosen.filter(|t| list.contains(t) && t.external(control)) else {
                self.note = text::out_missing(self.prefs.lang).into();
                return;
            };
            Some(target)
        };
        match slides::Slides::open(
            &path,
            screen,
            self.decks[0].page + 1,
            self.controls.repeat.contains(&id),
            capture.then(|| media::fit_within(self.decks[0].size, media::decode_max())),
            self.prefs.lang,
        ) {
            Ok(host) => {
                self.slides = Some(host);
                self.slides_for = Some(id);
                self.note = crate::text::mn_slides_started(self.prefs.lang).into();
            }
            Err(e) => {
                self.note = crate::text::mn_slides_failed(self.prefs.lang, &e.to_string());
            }
        }
    }
    fn stop_office(&mut self) {
        if let Some(host) = &mut self.slides {
            host.stop();
        }
    }
    fn office_label(&self) -> Option<String> {
        use text::tr;
        if self.office_alarm {
            return Some(
                tr(
                    "Office 未确认退出 · 检查大屏",
                    "Office exit unknown · check stage",
                )
                .into(),
            );
        }
        self.slides.as_ref().map(|h| {
            if h.stopping.is_some() {
                tr("Office 停止中 · 核查大屏", "Stopping Office · check stage").into()
            } else if h.stale() {
                tr(
                    "Office 无响应 · 检查大屏",
                    "Office not responding · check stage",
                )
                .into()
            } else if let Some(w) = &h.warning {
                format!("Office · {}", w.chars().take(48).collect::<String>())
            } else if let Some(c) = &h.capture {
                if c.ready() && h.total > 0 {
                    format!(
                        "{} {}/{}",
                        tr("Office 合成 · 仅画面", "Office mix · video only"),
                        h.page,
                        h.total
                    )
                } else {
                    tr("等待放映画面", "Waiting for slideshow").into()
                }
            } else if h.pending() > 0 {
                format!("Office · {} {}", tr("等待执行", "Pending"), h.pending())
            } else if h.total == 0 {
                tr("Office 启动中", "Starting Office").into()
            } else {
                format!(
                    "{} {}/{}",
                    tr("Office 直出 · 不录制", "Office direct · excluded"),
                    h.page,
                    h.total
                )
            }
        })
    }
    /// Send a page command to the live deck when it owns the given input.
    fn slides_move(&mut self, id: usize, forward: bool, slide: Option<usize>) -> bool {
        if self.bus.locked() {
            return true;
        }
        if self.slides_for != Some(id) {
            return false;
        }
        let Some(host) = &mut self.slides else {
            return false;
        };
        match slide {
            Some(n) => host.goto(n),
            None if forward => host.next(),
            None => host.prev(),
        }
        true
    }
    /// Remaining countdown text, or `None` when no countdown is running.
    pub(crate) fn countdown_text(&self) -> Option<String> {
        let (start, total) = self.countdown?;
        let left = (total - start.elapsed().as_secs_f64()).max(0.);
        let (m, s) = ((left / 60.) as u32, (left % 60.) as u32);
        Some(if left <= 0. {
            crate::text::mn_countdown_done(self.prefs.lang).to_owned()
        } else {
            crate::text::mn_countdown(self.prefs.lang, m, s)
        })
    }
    pub(crate) fn ready(&self) -> bool {
        self.page_request.is_none()
            && !matches!(self.dialog, Dialog::Html(_))
            && !(self.slides_for == Some(self.bus.preview)
                && self.slides.as_ref().is_some_and(|h| {
                    h.capture.as_ref().is_some_and(|c| {
                        h.total == 0
                            || !c.ready()
                            || h.stale()
                            || h.stopping.is_some()
                            || self.decks[0].office_frame.is_none()
                    })
                }))
            && self.available_input(self.bus.preview)
            && self.decks[0].ready()
            && (self.src(self.bus.preview).length == 0.
                || self.decks[0].pos < self.src(self.bus.preview).length)
            && (self.bus.program != self.bus.preview
                || self.decks[0].html.is_some() != self.decks[1].html.is_some()
                || (self.src(self.bus.preview).pages.is_some()
                    && (self.decks[0].page, self.decks[0].step)
                        != (self.decks[1].page, self.decks[1].step)))
            && !self.bus.locked()
            && self.transition.is_none()
    }
    pub(crate) fn take(&mut self, fx: Fx) -> TakeResult {
        self.execute(fx, false)
    }
    fn execute(&mut self, fx: Fx, repeat_source: bool) -> TakeResult {
        if self.page_request.is_some() {
            return TakeResult::Pending;
        }
        if matches!(self.dialog, Dialog::Html(_)) {
            return TakeResult::Rejected;
        }
        if !self.decks[0].ready() && !self.decks[0].error && !self.bus.locked() {
            return TakeResult::Pending;
        }
        let restart = repeat_source
            && self.bus.program == self.bus.preview
            && self.decks[0].ready()
            && self.manual == 0.
            && !self.bus.locked()
            && self.transition.is_none()
            && self
                .last_take
                .is_none_or(|t| t.elapsed() >= crate::TAKE_GUARD);
        if !(self.can_fire() || restart)
            || (self.bus.program != self.bus.preview && !self.bus.take(self.decks[0].ready()))
        {
            return TakeResult::Rejected;
        }
        if self.bus.still() {
            self.bus.freeze();
        }
        self.still = None;
        self.manual = 0.;
        self.controls.queued = None;
        self.run = None;
        self.sheet.live = None;
        self.last_take = Some(Instant::now());
        self.standby_zero = None;
        self.remember(1);
        self.decks.swap(0, 1);
        let incoming = &self.decks[1];
        if self.slides_for != Some(incoming.id)
            && incoming.html.is_none()
            && self
                .src(incoming.id)
                .pages
                .as_ref()
                .is_some_and(|p| p.opening(incoming.page, incoming.step))
            && let Some(start) = self.decks[1].entry_frame.take()
        {
            let d = &mut self.decks[1];
            d.frame = Some(start);
            d.motion = None;
            d.auto_failed = false;
            d.step = 0;
        }
        if fx != Fx::Cut {
            self.decks[0].pinned = true;
            self.transition = self.decks[0].picture().cloned().map(|old| Transition {
                old,
                fit: self.decks[0].fit,
                size: self.decks[0].size,
                caption: self.src(self.bus.preview).caption.clone(),
                fx,
                start: Instant::now(),
                ms: self.duration,
            });
        }
        if self.slides_for != Some(self.decks[0].id) {
            self.decks[0].office_frame = None;
            if let Some(page) = self.decks[0].office_page.take()
                && self.resumes(self.bus.preview)
            {
                self.page_request = Some((self.bus.preview, page));
            }
        }
        if self.decks[0].live || self.src(self.bus.preview).pages.is_some() {
            self.decks[0].playing = false;
        } else {
            let id = self.bus.preview;
            self.decks[0] = self.library_deck(id);
            self.decks[0].fit = self
                .controls
                .fit
                .get(&id)
                .copied()
                .unwrap_or(self.studio.fit);
            self.decks[0].repeat = self.controls.repeat.contains(&id);
        }
        if self.src(self.bus.program).kind == Kind::Clip {
            self.decks[1].playing = true;
            self.decks[1].reset_clock();
        }
        self.route(1);
        self.note = format!(
            "{} · {}",
            text::tr("节目", "Program"),
            self.src(self.bus.program).name
        );
        TakeResult::Executed
    }
    fn route(&mut self, i: usize) {
        if i == 0 {
            return;
        }
        let d = &self.decks[i];
        let s = self.src(d.id);
        let clock = self.audio.route(
            i - 1,
            s.path
                .as_deref()
                .filter(|_| s.audio)
                .map(|p| (p, d.pos, d.looped && d.repeat)),
        );
        self.decks[i].set_clock(clock);
    }
    fn seek(&mut self, i: usize, pos: f64, play: bool) {
        let old = &self.decks[i];
        let s = self.src(old.id);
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
            let mut first = std::mem::replace(&mut self.decks[0], next);
            first.playing = false;
            self.standby_zero = Some(first);
        } else {
            self.decks[i] = next;
            if i == 0 && pos <= 0. {
                self.standby_zero = None;
            }
        }
        self.route(i);
    }
    /// GO and library quick cuts respect the restart policy. Manual TAKE
    /// deliberately keeps the selected PVW position.
    fn preview_start(&mut self, repeat: bool) {
        let d = &self.decks[0];
        if self.src(d.id).kind != Kind::Clip || d.live {
            return;
        }
        let (id, fit) = (d.id, d.fit);
        if self.resumes(id) && !d.error && d.pos < self.src(id).length {
            if d.looped != repeat {
                let pos = d.pos;
                self.decks[0].repeat = repeat;
                self.seek(0, pos, false);
            }
            self.decks[0].playing = false;
            self.decks[0].repeat = repeat;
            return;
        }
        if d.pos != 0. || d.error || d.looped != repeat {
            let mut head = self
                .standby_zero
                .take()
                .filter(|h| h.id == id && h.looped == repeat && h.ready())
                .unwrap_or_else(|| Deck::cue(self.src(id), 0., false, repeat));
            head.fit = fit;
            self.decks[0] = head;
        }
        self.decks[0].playing = false;
        self.decks[0].repeat = repeat;
    }
    fn toggle(&mut self, i: usize) {
        let d = &self.decks[i];
        let len = self.src(d.id).length;
        if len == 0. || (i != 0 && self.bus.locked()) {
            return;
        }
        if d.pos >= len || d.error {
            self.seek(i, 0., true);
        } else {
            if i == 2 && d.pos == 0. && !d.playing {
                self.route(i);
            }
            let d = &self.decks[i];
            if i == 0 && !d.playing && d.pos == 0. && d.streaming() && !d.live {
                self.standby_zero = Some(Deck::cue(self.src(d.id), 0., false, d.repeat));
            }
            self.decks[i].toggle();
        }
    }
    fn emergency(&mut self) {
        self.run = None;
        self.page_request = None;
        self.controls.queued = None;
        self.controls.inspector = None;
        self.bus.emergency();
        self.capturing = None;
        self.still = None;
        self.stop_office();
        self.manual = 0.;
        self.transition = None;
        self.dialog = Dialog::None;
        self.audio.update([true, true], true);
    }
    fn tick(&mut self, ctx: &Context) {
        // Loop can be switched on after a deck has already started. Restart
        // that deck once so FFmpeg repeats internally, instead of paying a
        // decoder start at every pass.
        for i in 0..3 {
            let id = self.decks[i].id;
            let (repeat, looped, streaming) = (
                self.decks[i].repeat,
                self.decks[i].looped,
                self.decks[i].streaming(),
            );
            if repeat != looped && streaming && self.src(id).length > 0. {
                let (pos, play) = (self.decks[i].pos, self.decks[i].playing);
                self.seek(i, pos, play);
            }
        }
        self.apply_page_request(ctx);

        if let Some(head) = &mut self.standby_zero
            && !head.ready()
            && !head.error
        {
            head.tick(ctx, 0.);
        }
        if let Some(at) = self.last_take {
            if at.elapsed() >= crate::TAKE_GUARD {
                self.last_take = None;
            } else {
                ctx.request_repaint_after(TAKE_GUARD.saturating_sub(at.elapsed()));
            }
        }
        if let Some(t) = &self.transition {
            if t.start.elapsed().as_millis() >= t.ms as u128 {
                self.transition = None;
            }
            ctx.request_repaint();
        }
        for i in 0..3 {
            let len = self.src(self.decks[i].id).length;
            match self.decks[i].tick(ctx, len) {
                Tick::Loop => {
                    // An internally looping deck already rewound itself; only
                    // a deck without -stream_loop needs a fresh decoder.
                    if !self.decks[i].looped {
                        self.seek(i, 0., true);
                    }
                }
                Tick::End | Tick::Failed => {
                    if i > 0 {
                        self.audio.route(i - 1, None);
                    }
                    if i == 1 && !self.decks[i].error {
                        self.finish_row();
                    }
                    if self.decks[i].error {
                        self.note = crate::text::mn_decode_lost(self.prefs.lang).into();
                    }
                }
                _ => {}
            }
        }
        // A playhead-relative deadline avoids adding render time to each period.
        // egui subtracts the predicted presentation interval. Our D3D loop
        // uses absolute deadlines and a 1 ms prediction, so compensate here
        // rather than waking just before the next source frame is eligible.
        let mut ms = self.decks[..2]
            .iter()
            .filter_map(Deck::deadline_ms)
            .min()
            .map(|ms| ms + u64::from(engine::active()))
            .unwrap_or(if self.decks[2].playing { 40 } else { 1000 });
        if self.countdown.is_some() {
            ms = ms.min(100);
        }
        // Hold the first frame seen after FREEZE so the output stops moving
        // while playback and audio keep running underneath.
        if self.bus.still() {
            if self.still.is_none() {
                self.pin_program();
            }
        } else {
            self.still = None;
        }
        // A live deck holds the screen, so leaving it must release the screen.
        if let Some(id) = self.slides_for
            && id != self.bus.preview
            && id != self.bus.program
        {
            self.stop_office();
            self.note = crate::text::mn_deck_left(self.prefs.lang).into();
        }
        if let Some(host) = &mut self.slides {
            if let Some(capture) = &mut host.capture {
                ms = ms.min(16);
                if let Some(image) = capture.next_frame()
                    && host.stopping.is_none()
                    && host.total > 0
                    && !self.bus.locked()
                    && let Some(id) = self.slides_for
                {
                    // Keep the texture pinned by a freeze or transition immutable.
                    let [pvw, pgm, _] = &mut self.decks;
                    let mut matching = [pgm, pvw].into_iter().filter(|d| d.id == id);
                    if let Some(deck) = matching.next() {
                        if !deck.pinned
                            && let Some(t) = &mut deck.office_frame
                        {
                            t.set(image, eframe::egui::TextureOptions::LINEAR);
                        } else {
                            deck.office_frame = Some(media::texture(ctx, image));
                        }
                        deck.pinned = false;
                        if let Some(other) = matching.next() {
                            other.office_frame = deck.office_frame.clone();
                        }
                    }
                    ctx.request_repaint();
                }
            }
            if host.poll() {
                ctx.request_repaint();
            }
            ms = ms.min(100);
            if host.stopping.is_some_and(|t| t.elapsed().as_secs() >= 4) {
                self.office_alarm = true;
            }
            if host.ended {
                self.office_alarm = !host.confirmed;
                self.note = if let Some(w) = &host.warning {
                    format!("Office · {w}")
                } else if host.confirmed {
                    crate::text::mn_slides_stopped(self.prefs.lang).into()
                } else {
                    crate::text::mn_slides_ended(self.prefs.lang, &host.status)
                };
                if host.capture.is_some() {
                    self.decks[0].office_frame = None;
                    if self.decks[1].office_frame.is_some() {
                        self.note.push_str(text::tr(
                            " · 节目保持末帧，切换后释放",
                            " · Program holds last frame until TAKE",
                        ));
                    }
                }
                if let Some(id) = self.slides_for
                    && host.total > 0
                    && host.page > 0
                {
                    let page = host.page - 1;
                    if self.decks[1].id == id {
                        self.decks[1].office_page = Some(page);
                    }
                    if self.decks[0].id == id && self.resumes(id) {
                        self.page_request = Some((id, page));
                    }
                }
                self.slides = None;
                self.slides_for = None;
            }
        }
        self.autosave();
        ctx.request_repaint_after(Duration::from_millis(ms));
    }
    fn hotkeys(&mut self, ctx: &Context) {
        if ctx.input(|i| i.key_pressed(Key::F12)) || self.keys.matches(keys::Action::Emergency, ctx)
        {
            self.emergency();
            return;
        }
        let key = |k| {
            ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e,Event::Key{key,pressed:true,repeat:false,..} if *key==k))
            })
        };
        // A modal replaced by a close request must not capture the operator's next key.
        if self.dialog != Dialog::Help {
            self.capturing = None;
        }
        // A pending rebind swallows the next keystroke instead of acting on it.
        if let Some(a) = self.capturing {
            let pressed = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        ..
                    } => Some(*key),
                    _ => None,
                })
            });
            if let Some(k) = pressed {
                if k == Key::Escape {
                    self.capturing = None;
                    self.note = crate::text::mn_cancel_rebind(self.prefs.lang).into();
                } else {
                    let m = ctx.input(|i| i.modifiers);
                    let b = keys::Binding {
                        key: k.name().to_owned(),
                        ctrl: m.ctrl,
                        shift: m.shift,
                    };
                    if self.keys.conflicts_with(a, &b) {
                        self.capturing = None;
                        self.note = text::tr("按键已占用", "Shortcut in use").into();
                        return;
                    }
                    self.keys.set(a, b.clone());
                    self.keys.save();
                    self.note = crate::text::mn_rebound(
                        self.prefs.lang,
                        a.label(self.prefs.lang),
                        &b.text(),
                    );
                    self.capturing = None;
                }
            }
            return;
        }

        if self.dialog != Dialog::None || ctx.wants_keyboard_input() {
            return;
        }
        if self.keys.matches(keys::Action::Freeze, ctx) {
            self.bus.freeze();
            if self.bus.still() {
                self.pin_program();
            }
            self.note = if self.bus.still() {
                crate::text::mn_panic_held(self.prefs.lang).into()
            } else {
                crate::text::mn_following(self.prefs.lang).into()
            };
            return;
        }
        if self.keys.matches(keys::Action::Recover, ctx) {
            self.recover(ctx);
            return;
        }
        if self.keys.matches(keys::Action::Archive, ctx) {
            self.archive(ctx);
            return;
        }
        if self.keys.matches(keys::Action::Present, ctx) {
            if self.slides.is_some() {
                self.stop_office();
            } else if !self.bus.locked()
                && self.dialog == Dialog::None
                && !ctx.wants_keyboard_input()
            {
                self.dialog = Dialog::Office;
            }
            return;
        }
        if self.keys.matches(keys::Action::Countdown, ctx) {
            self.countdown = if self.countdown.is_some() {
                self.note = crate::text::mn_countdown_cleared(self.prefs.lang).into();
                None
            } else {
                let total = std::env::var("VRUST_COUNTDOWN")
                    .ok()
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|s| s.is_finite() && *s > 0.)
                    .unwrap_or(300.);
                self.note = crate::text::mn_countdown_started(self.prefs.lang, total);
                Some((Instant::now(), total))
            };
            return;
        }

        let arrows = [
            Key::ArrowRight,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowUp,
        ];
        if ctx.input(|i| i.modifiers.ctrl) && arrows.iter().any(|k| key(*k)) {
            let d = if key(Key::ArrowRight) || key(Key::ArrowDown) {
                1
            } else {
                -1
            };
            self.sheet.step(d);
            self.prepare_row();
            self.note = crate::text::mn_sheet_pos(
                self.prefs.lang,
                (self.sheet.armed + 1).min(self.sheet.cues.len()),
                self.sheet.cues.len(),
            );
            return;
        }
        if key(Key::Delete) && !self.sheet_view {
            self.remove_selection();
            return;
        }
        if ctx.input(|i| i.modifiers.ctrl) {
            for (n, k) in [
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
                Key::Num7,
                Key::Num8,
                Key::Num9,
            ]
            .into_iter()
            .enumerate()
            {
                if key(k)
                    && let Some(s) = self.sources.get(n)
                {
                    self.cue(s.id);
                    return;
                }
            }
        }
        if key(Key::Escape) {
            self.zoomed = None;
            self.manual = 0.;
        }
        if key(Key::PageDown) || key(Key::PageUp) {
            let i = if ctx.input(|s| s.modifiers.shift) {
                0
            } else {
                1
            };
            if key(Key::PageDown) {
                self.step_forward(i, ctx);
            } else {
                self.step_back(i, ctx);
            }
        }
        if self.keys.matches(keys::Action::Take, ctx) || (self.sheet_view && key(Key::Enter)) {
            self.go();
        } else if self.keys.matches(keys::Action::Cut, ctx) {
            self.take(Fx::Cut);
        } else if self.keys.matches(keys::Action::Fade, ctx) {
            self.take(Fx::Fade);
        }
        if key(Key::ArrowRight) {
            self.step(1);
        }
        if key(Key::ArrowLeft) {
            self.step(-1);
        }
        if key(Key::Space) {
            self.toggle(0);
        }
        if key(Key::O) && ctx.input(|i| i.modifiers.command) {
            self.jobs.pick(ctx);
        }
        if key(Key::S) && ctx.input(|i| i.modifiers.command) {
            self.save(ctx);
        }
    }
}
impl eframe::App for Console {
    fn raw_input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        #[cfg(feature = "smoke")]
        if self.smoke && std::env::var_os("VRUST_LIGHT_CHECK").is_some() {
            input.system_theme = Some(Theme::Light);
        }
        if self.smoke
            && input.viewport_id == ViewportId::ROOT
            && let Some(rect) = input.screen_rect
            && let Ok(axis) = std::env::var("VRUST_CURSOR_CHECK")
        {
            let d = layout::Layout::new(rect.width(), rect.height(), self.workspace);
            let pos = if axis == "x" {
                pos2(d.preview.right(), d.preview.center().y)
            } else {
                pos2(d.pool.center().x, d.pool.top())
            };
            input.events.push(Event::PointerMoved(pos));
        }
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        self.control_hwnd = match frame.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(win)) => win.hwnd.get(),
            _ => 0,
        };
        self.update_console(ctx);
    }
}
impl Console {
    fn update_console(&mut self, ctx: &Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.exit {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialog = Dialog::Exit;
        }
        let available = ctx.screen_rect().size() * ctx.zoom_factor();
        let zoom = layout::workspace_zoom(available);
        if (ctx.zoom_factor() - zoom).abs() > 0.005 {
            ctx.set_zoom_factor(zoom);
        }
        let dropped = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        self.enqueue(dropped);
        let refresh = !self.jobs.recv.is_empty()
            || ctx.input(|i| {
                i.pointer.any_down()
                    || i.events.iter().any(|e| {
                        !matches!(
                            e,
                            eframe::egui::Event::PointerMoved(_)
                                | eframe::egui::Event::MouseMoved(_)
                        )
                    })
            });
        self.events(ctx);
        self.poll_endpoint(ctx);
        self.hotkeys(ctx);
        self.poll_pages(ctx);
        self.tick(ctx);
        self.poll_controls(ctx);
        self.encode_tick(ctx);
        self.benchmark_tick(ctx);
        #[cfg(feature = "smoke")]
        self.validate(ctx);
        self.draw(ctx);
        if self.jobs.busy == 0 && (refresh || self.saved.is_none()) {
            let snapshot = self.snapshot();
            self.dirty = **self.saved.get_or_insert_with(|| Box::new(snapshot.clone())) != snapshot;
        }
        self.audio.input_gain = [self.bus.program, self.decks[2].id]
            .map(|id| self.controls.gain.get(&id).copied().unwrap_or(1.));
        self.audio.input_mute = [
            self.controls.muted.contains(&self.bus.program),
            self.controls.muted.contains(&self.decks[2].id),
        ];
        self.audio.update(
            [
                !self.decks[1].playing || !self.decks[1].ready(),
                !self.decks[2].playing,
            ],
            self.bus.silent()
                && !(self.smoke && self.studio.session.is_some() && !self.bus.locked()),
        );
        self.stage(ctx);
        self.solo_window(ctx);
    }
}
fn initial_size() -> [f32; 2] {
    if let Ok(s) = std::env::var("VRUST_SIZE")
        && let Some((w, h)) = s.split_once('x')
        && let (Ok(w), Ok(h)) = (w.parse::<u16>(), h.parse::<u16>())
    {
        return [w.clamp(640, 3840) as f32, h.clamp(340, 2160) as f32];
    }
    if std::env::var_os("VRUST_SMALL").is_some() {
        [1024., 640.]
    } else {
        [1340., 810.]
    }
}

fn main() -> eframe::Result {
    // Resolve the accelerator list while the window is still opening, so the
    // first decode already knows whether a GPU attempt is worth making.
    hardware::probe();
    let bench_cfg = match benchmark::BenchConfig::from_env() {
        Some(cfg) => match benchmark::prepare(&cfg) {
            Ok(()) => Some(cfg),
            Err(e) => {
                benchmark::write_error(&cfg, &e);
                return Ok(());
            }
        },
        None => None,
    };
    let bench_clip = bench_cfg
        .as_ref()
        .filter(|c| c.input.is_none())
        .map(|c| c.clip.clone());
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_maximized(
                std::env::var_os("VRUST_MAX_CHECK").is_some()
                    && std::env::args_os().any(|a| a == "--smoke"),
            )
            .with_inner_size(initial_size())
            .with_min_inner_size([640., 340.])
            .with_icon(widgets::icon()),
        ..Default::default()
    };
    let create = move |ctx: &Context| {
        let mut app = Console::new(ctx);
        let mut paths = Vec::new();
        for arg in std::env::args_os().skip(1) {
            if arg == "--benchmark" {
                continue;
            }
            if cfg!(feature = "smoke") && arg == "--smoke" {
                app.smoke = true;
                match std::env::var("VRUST_DIALOG_CHECK").as_deref() {
                    Ok("settings") => app.dialog = Dialog::Settings,
                    Ok("slides") => app.dialog = Dialog::SlideHelp,
                    Ok("keys") => app.dialog = Dialog::Help,
                    _ => {}
                }
                if std::env::var_os("VRUST_PLATES_CHECK").is_some() {
                    app.toggle_plates();
                }
            } else {
                paths.push(PathBuf::from(arg));
            }
        }
        app.enqueue(paths);
        if let Some(cfg) = bench_cfg {
            app.init_benchmark(ctx, cfg);
        }
        app
    };
    let title = concat!("V-Rust    ", env!("CARGO_PKG_VERSION"));
    let gpu = if std::env::var_os("VRUST_USE_GLOW").is_some() {
        None
    } else {
        stage_gpu::Renderer::new().ok()
    };
    let result = if let Some(renderer) = gpu {
        desktop::run(renderer, options.viewport.with_title(title), create)
    } else {
        eframe::run_native(
            title,
            options,
            Box::new(move |cc| Ok(Box::new(create(&cc.egui_ctx)))),
        )
    };
    if let Some(clip) = bench_clip {
        let _ = std::fs::remove_file(clip);
    }
    result
}
