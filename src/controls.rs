//! Input shortcuts and silent picture-in-picture decks.
use crate::{Console, Deck, Dialog, Fx, Kind, Source, Tick, widgets::*};
use eframe::egui::*;
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
#[derive(Default)]
pub struct Controls {
    pub preview_out: bool,
    pub layers: [Option<Deck>; 4],
    pub loading_layer: [Option<(usize, Instant)>; 4],
    pub solo: Option<usize>,
    pub gain: HashMap<usize, f32>,
    pub muted: HashSet<usize>,
    pub repeat: HashSet<usize>,
    pub resume: HashMap<usize, bool>,
    pub positions: crate::resume::Positions,
    pub fit: HashMap<usize, crate::display::Fit>,
    pub queued: Option<(usize, Fx, Instant)>,
    pub selected: HashSet<usize>,
    pub draft: Option<(usize, String)>,
    pub focus: Option<usize>,
    pub inspector: Option<usize>,
}
impl Controls {
    fn forget(&mut self, id: usize) {
        for pending in &mut self.loading_layer {
            if pending.is_some_and(|(n, _)| n == id) {
                *pending = None;
            }
        }
        self.selected.remove(&id);
        if self.focus == Some(id) {
            self.focus = self.selected.iter().min().copied();
        }
        if self.draft.as_ref().is_some_and(|(n, _)| *n == id) {
            self.draft = None;
        }
        self.fit.remove(&id);
        self.resume.remove(&id);
        self.positions.remove(&id);
        self.muted.remove(&id);
        self.gain.remove(&id);
        self.repeat.remove(&id);
    }
}
#[derive(Clone, Copy)]
pub enum Action {
    Append,
    Remove,
    Page(bool),
    Take(Fx),
    Looping,
    Play,
    Overlay(usize),
    Audio,
    Monitor,
    Settings,
}
impl Console {
    pub fn inspect(&mut self, ui: &mut Ui, r: Rect) {
        let id = self.controls.focus.unwrap_or(self.playout.bus.preview);
        fill(ui, r, 0, PANEL);
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(r.shrink(10.))
                .layout(Layout::top_down(Align::Min)),
            |ui| {
                ui.set_clip_rect(r.shrink(6.));
                ScrollArea::vertical()
                    .id_salt("input_inspector")
                    .show(ui, |ui| {
                        panel_title(
                            ui,
                            crate::glyph::Icon::Sliders,
                            crate::text::ctl_inspector(self.prefs.lang),
                            BLUE,
                        );
                        let Some(s) = self.catalog.get(id) else {
                            ui.weak(crate::text::tr("选择素材以查看属性", "Select an input"));
                            return;
                        };
                        ui.spacing_mut().item_spacing.y = 7.;
                        ui.add_space(5.);
                        ui.add(Label::new(RichText::new(&s.name).size(15.)).truncate())
                            .on_hover_text(&s.name);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(s.label(self.prefs.lang));
                            if s.kind != Kind::Music {
                                ui.label(format!("{} × {}", s.size[0], s.size[1]));
                            }
                            if s.length > 0. {
                                ui.label(clock(s.length));
                            }
                        });
                        if let Some(path) = &s.path {
                            ui.collapsing(crate::text::tr("文件位置", "File location"), |ui| {
                                ui.add(Label::new(path.display().to_string()).wrap());
                            });
                        }
                        self.properties(ui, id);
                        if ui
                            .button(crate::text::ctl_input_settings_more(self.prefs.lang))
                            .clicked()
                        {
                            self.controls.inspector = Some(id);
                            self.dialog = Dialog::Input;
                        }
                    });
            },
        );
    }
    pub fn properties(&mut self, ui: &mut Ui, id: usize) {
        let s = self.catalog.source(id);
        if self.playout.bus.program == id {
            ui.colored_label(RED, crate::text::ctl_pgm_warning(self.prefs.lang));
        }
        if let Some(p) = &s.pages {
            ui.label(crate::text::ctl_pages(self.prefs.lang, p.count));
        }
        if s.audio {
            ui.label(if s.kind == Kind::Music {
                crate::text::tr("背景音乐 → 主输出", "BGM → Master")
            } else {
                crate::text::tr("节目原声 → 主输出", "Program → Master")
            });
        }
        ui.add_enabled_ui(
            !self.playout.bus.locked() && self.playout.manual == 0.,
            |ui| {
                self.input_resume_ui(ui, id);
                let s = self.catalog.source(id);
                let (music, audio, loopable) =
                    (s.kind == crate::Kind::Music, s.audio, s.length > 0.);
                if !s.caption.is_empty() {
                    let original = s.caption.clone();
                    if self
                        .controls
                        .draft
                        .as_ref()
                        .is_none_or(|(edit, _)| *edit != id)
                    {
                        self.controls.draft = Some((id, original.clone()));
                    }
                    if let Some((_, text)) = &mut self.controls.draft {
                        ui.add(TextEdit::singleline(text).char_limit(48));
                        let live = self.playout.bus.program == id
                            || self.controls.layers.iter().flatten().any(|d| d.id == id);
                        if ui
                            .add_enabled(
                                !text.trim().is_empty() && *text != original,
                                Button::new(if live {
                                    crate::text::tr("更新播出字幕", "Update on air")
                                } else {
                                    crate::text::tr("应用字幕", "Apply title")
                                }),
                            )
                            .clicked()
                            && let Some(src) = self.catalog.get_mut(id)
                        {
                            src.name = text.clone();
                            src.caption = text.clone();
                        }
                    }
                }
                if !music {
                    ui.separator();
                    section(ui, crate::text::ctl_fit(self.prefs.lang));
                    let mut mode = self
                        .controls
                        .fit
                        .get(&id)
                        .copied()
                        .unwrap_or(self.studio.fit);
                    ui.horizontal_wrapped(|ui| {
                        for (value, name, _) in crate::display::fits(self.prefs.lang) {
                            if ui.selectable_value(&mut mode, value, name).clicked() {
                                self.controls.fit.insert(id, mode);
                                for d in self.playout.decks[..2]
                                    .iter_mut()
                                    .chain(self.controls.layers.iter_mut().flatten())
                                    .filter(|d| d.id == id)
                                {
                                    d.fit = mode;
                                }
                            }
                        }
                    });
                    ui.small(crate::text::ctl_fit_note(self.prefs.lang));
                }
                if audio {
                    let mut value = self.controls.gain.get(&id).copied().unwrap_or(1.);
                    ui.separator();
                    section(ui, crate::text::ctl_volume(self.prefs.lang));
                    if ui
                        .add(Slider::new(&mut value, 0.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        self.controls.gain.insert(id, value);
                    }
                }
                if audio
                    && ui
                        .checkbox(
                            &mut !self.controls.muted.contains(&id),
                            crate::text::ctl_audio_on(self.prefs.lang),
                        )
                        .changed()
                {
                    self.input_action(id, crate::controls::Action::Audio);
                }
                if loopable
                    && ui
                        .checkbox(
                            &mut self.controls.repeat.contains(&id),
                            crate::text::ctl_loop(self.prefs.lang),
                        )
                        .changed()
                {
                    self.input_action(id, crate::controls::Action::Looping);
                }
            },
        );
    }
    pub fn remove_selection(&mut self) {
        let chosen = self.controls.selected.clone();
        if chosen.is_empty() {
            self.note = crate::text::tr("请先选择素材", "Select inputs first").into();
            return;
        }
        let mut count = 0;
        let mut reason = None;
        for id in chosen {
            if let Some(why) = self.remove_block(id) {
                reason = Some(why);
            } else {
                self.input_action(id, Action::Remove);
                count += 1;
            }
        }
        if let Some(why) = reason {
            self.note = if count == 0 {
                why.into()
            } else {
                format!(
                    "{} {} · {}",
                    crate::text::tr("已移除", "Removed"),
                    count,
                    why
                )
            };
        } else if count > 1 {
            self.note = format!("{} {}", crate::text::tr("已移除", "Removed"), count);
        }
    }
    pub fn remove_block(&self, id: usize) -> Option<&'static str> {
        if self.hall.split && self.hall.posters.contains(&Some(id)) {
            return Some(crate::text::tr(
                "请先解除耳屏海报",
                "Release the stage poster first",
            ));
        }
        use crate::text::tr;
        if self.playout.bus.locked()
            || self.playout.manual > 0.
            || self.playout.transition.is_some()
        {
            return Some(tr(
                "应急或转场中，暂不能移除",
                "Emergency or transition active",
            ));
        }
        if (self.playout.bus.program == id || self.playout.decks[1].id == id)
            && id != 0
            && (id >= 5
                || self.audience.active()
                || self.studio.session.is_some()
                || self.playout.bus.still())
        {
            return Some(tr(
                "正在播出，请先切换节目",
                "On program. Take another input first",
            ));
        }
        if self.audience.active() && self.controls.preview_out && self.playout.bus.preview == id {
            return Some(tr("正在外部输出预监，请先切离", "Preview is on the output"));
        }
        if self.playout.decks[2].id == id && self.playout.decks[2].playing {
            return Some(tr("请先暂停背景音乐", "Pause BGM first"));
        }
        if self.sheet.cues.iter().any(|c| c.source == Some(id)) {
            return Some(tr(
                "节目单正在引用，请先移除对应条目",
                "Remove references from the cue sheet first",
            ));
        }
        if self.controls.layers.iter().flatten().any(|d| d.id == id) {
            return Some(tr("请先关闭该画中画", "Disable this overlay first"));
        }
        if self.controls.queued.is_some_and(|(n, _, _)| n == id)
            || self
                .playout
                .page_request
                .is_some_and(|request| request.id == id)
            || self.sheet.needs_return_input(id)
        {
            return Some(tr(
                "待执行命令正在使用该输入",
                "Input needed by a pending action",
            ));
        }
        if self.catalog.get(id).is_none()
            || self.jobs.pending.contains_key(&id)
            || self.office.source == Some(id)
            || self.controls.inspector == Some(id)
            || self.controls.solo == Some(id)
        {
            return Some(tr(
                "请先结束加载、直出、设置或独立监看",
                "Loading, Office, settings or monitor active",
            ));
        }
        None
    }
    pub fn removable(&self, id: usize) -> bool {
        self.remove_block(id).is_none()
    }
    fn remove_input(&mut self, id: usize) {
        // Validate references against the original layout. On rejection the
        // operator must be able to restore the previous program unchanged.
        if let Some(why) = self.remove_block(id) {
            self.note = why.into();
            return;
        }
        self.hall = self.hall.remap(|n| (n != id).then_some(n));
        self.hall_draft = self.hall_draft.map(|d| d.remap(|n| (n != id).then_some(n)));
        if self.playout.detach_input(id, self.catalog.black()) {
            self.audio.route(1, None);
        }
        self.controls.forget(id);
        self.catalog.remove(id);
        self.project.mark_edited();
        self.note = crate::text::tr(
            "已从工程移除，原文件保留",
            "Removed from project. File kept",
        )
        .into();
    }
    pub fn input_action(&mut self, id: usize, a: Action) {
        if matches!(a, Action::Remove) {
            self.remove_input(id);
            return;
        }
        if !self.catalog.is_online(id) {
            self.note = crate::text::tr("请右键重新定位", "Right-click to relink").into();
            return;
        }
        let music = self.catalog.source(id).kind == Kind::Music;
        if self.playout.bus.locked() || self.playout.manual > 0. {
            return;
        }
        if matches!(a, Action::Take(_))
            && self
                .playout
                .last_take
                .is_some_and(|t| t.elapsed() < Duration::from_millis(180))
        {
            return;
        }
        self.controls.queued = None;
        match a {
            Action::Append => {
                if !music && !self.catalog.source(id).camera {
                    self.sheet.push(crate::cue::Cue {
                        source: Some(id),
                        ..Default::default()
                    });
                    self.note = crate::text::tr("已加入节目单", "Added to cue sheet").into();
                }
            }
            Action::Page(_) => {}
            Action::Remove => unreachable!(),
            Action::Take(fx)
                if !music
                    && self.playout.transition.is_none()
                    && self.playout.bus.program != id =>
            {
                if self.playout.bus.preview != id {
                    self.cue(id);
                }
                if matches!(self.dialog, crate::Dialog::Html(_)) {
                    return;
                }
                self.preview_start(self.controls.repeat.contains(&id));
                if self.ready() {
                    self.take(fx);
                } else {
                    self.controls.queued = Some((id, fx, Instant::now()));
                    self.note = crate::text::ctl_wait_frame(self.prefs.lang).into();
                }
            }
            Action::Take(_) => {}
            Action::Play if music => {
                self.playout.pending_music = None;
                if self.playout.decks[2].id != id {
                    self.load_music(id);
                }
                self.toggle(2);
            }
            Action::Play => {
                let index = usize::from(self.playout.bus.program == id);
                if index == 0 && self.playout.bus.preview != id {
                    self.cue(id);
                }
                self.toggle(index);
            }
            Action::Audio => {
                if !self.controls.muted.remove(&id) {
                    self.controls.muted.insert(id);
                }
            }
            Action::Looping => {
                let on = !self
                    .playout
                    .decks
                    .iter()
                    .rev()
                    .find(|d| d.id == id)
                    .map_or_else(|| self.controls.repeat.contains(&id), |d| d.repeat);
                self.controls.repeat.remove(&id);
                if on {
                    self.controls.repeat.insert(id);
                }
                for d in self
                    .playout
                    .decks
                    .iter_mut()
                    .chain(self.controls.layers.iter_mut().flatten())
                    .filter(|d| d.id == id)
                {
                    d.repeat = on;
                }
            }
            Action::Monitor => {
                if self.controls.solo == Some(id) {
                    self.controls.solo = None;
                } else {
                    if self.playout.bus.program != id && self.playout.bus.preview != id {
                        self.cue(id);
                    }
                    self.controls.solo = Some(id);
                }
            }
            Action::Settings => {
                self.controls.inspector = Some(id);
                self.dialog = Dialog::Input;
            }
            Action::Overlay(n) => {
                if self.controls.loading_layer[n]
                    .take()
                    .is_some_and(|(pending, _)| pending == id)
                {
                    return;
                }
                if self.controls.layers[n].as_ref().is_some_and(|d| d.id == id) {
                    self.controls.layers[n] = None;
                    return;
                }
                if self.catalog.needs_picture(id) {
                    // Keep the old layer until the replacement is ready.
                    self.controls.loading_layer[n] = Some((id, Instant::now()));
                    self.note = crate::text::ctl_wait_frame(self.prefs.lang).into();
                    return;
                }
                self.install_layer(id, n);
            }
        }
    }
    fn install_layer(&mut self, id: usize, n: usize) {
        let mut deck = Deck::cue(self.catalog.source(id), 0., true, false);
        if let Some(d) = self.playout.decks[..2].iter().find(|d| d.id == id)
            && self.catalog.source(id).pages.is_some()
        {
            deck.frame = d.frame.clone();
            deck.page = d.page;
            deck.step = d.step;
            deck.size = d.size;
        }
        deck.repeat = self.controls.repeat.contains(&id);
        deck.fit = self.controls.fit.get(&id).copied().unwrap_or_default();
        self.controls.layers[n] = Some(deck);
    }
    pub fn poll_controls(&mut self, ctx: &Context) {
        for (n, pending) in self.controls.loading_layer.into_iter().enumerate() {
            let Some((id, start)) = pending else { continue };
            if self.playout.bus.locked()
                || self.playout.manual > 0.
                || self.dialog != Dialog::None
                || !self.catalog.is_online(id)
                || start.elapsed() > Duration::from_secs(5)
                || ctx.input(|i| i.key_pressed(Key::Escape))
            {
                self.controls.loading_layer[n] = None;
            } else if !self.catalog.needs_picture(id) {
                self.controls.loading_layer[n] = None;
                self.install_layer(id, n);
            }
        }
        if let Some((id, fx, start)) = self.controls.queued {
            if self.playout.bus.locked()
                || self.playout.bus.preview != id
                || self.dialog != Dialog::None
                || self.playout.decks[0].error
                || start.elapsed() > Duration::from_secs(5)
                || ctx.input(|i| i.key_pressed(Key::Escape))
            {
                self.controls.queued = None;
                self.note = crate::text::ctl_cancelled(self.prefs.lang).into();
            } else if self.ready() {
                self.take(fx);
            }
        }
        for i in 0..4 {
            let Some(d) = &self.controls.layers[i] else {
                continue;
            };
            let id = d.id;
            let len = self.catalog.source(id).length;
            let d = self.controls.layers[i].as_mut().unwrap();
            match d.tick(ctx, len) {
                Tick::Failed => {
                    self.controls.layers[i] = None;
                    self.note = crate::text::ctl_overlay(self.prefs.lang, i + 1);
                }
                Tick::Loop => {
                    let fit = d.fit;
                    let mut next = Deck::cue(self.catalog.source(id), 0., true, false);
                    next.repeat = true;
                    next.fit = fit;
                    self.controls.layers[i] = Some(next);
                }
                _ => {}
            }
            if len > 0. {
                ctx.request_repaint_after(Duration::from_millis(24));
            }
        }
    }
    pub fn draw_layers(&self, p: &Painter, r: Rect) {
        for (n, d) in self.controls.layers.iter().enumerate() {
            if let Some(d) = d
                && let Some(tex) = &d.frame
            {
                let size = r.size() * 0.3;
                let origin = r.min
                    + r.size() * 0.035
                    + vec2((n % 2) as f32 * r.width(), (n / 2) as f32 * r.height()) * 0.63;
                d.fit.paint(
                    p,
                    Rect::from_min_size(origin, size),
                    tex,
                    &self.catalog.source(d.id).caption,
                    1.,
                    self.studio.relative(d.size) * (1. / 0.3),
                );
            }
        }
    }
    /// Returns true if the monitor requested an emergency on this pass.
    pub fn solo_window(&mut self, ctx: &Context) -> bool {
        let Some(id) = self.controls.solo else {
            return false;
        };
        let Some(d) = self.playout.decks[..2].iter().rev().find(|d| d.id == id) else {
            self.controls.solo = None;
            return false;
        };
        let mut close = false;
        let mut emergency = false;
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("input-monitor"),
            ViewportBuilder::default()
                .with_inner_size([640., 360.])
                .with_title(crate::text::ctl_monitor(
                    self.prefs.lang,
                    &self.catalog.source(id).name,
                )),
            |out, _| {
                emergency |= self.emergency_requested(out);
                close = out.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape));
                CentralPanel::default()
                    .frame(Frame::NONE.fill(BLACK))
                    .show(out, |ui| {
                        if !emergency
                            && !self.playout.bus.locked()
                            && let Some(tex) = d.picture()
                        {
                            d.fit.paint(
                                ui.painter(),
                                ui.max_rect(),
                                tex,
                                &self.catalog.source(id).caption,
                                1.,
                                self.studio.relative(d.size),
                            );
                        }
                    });
            },
        );
        if emergency {
            self.emergency();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        if close {
            self.controls.solo = None;
        }
        emergency
    }
    // Measure both play states once per grid so pausing never moves adjacent keys.
    pub fn minimum_tile_width(&self, ui: &Ui) -> f32 {
        use crate::text::tr;
        [
            (tr("移除", "Close"), 1.35),
            (crate::text::ctl_quick(self.prefs.lang), 1.65),
            (tr("切换", "Cut"), 1.3),
            (tr("循环", "Loop"), 1.35),
            (tr("播放", "Play"), 1.35),
            (tr("暂停", "Pause"), 1.35),
            (tr("音频", "Audio"), 1.9),
            (tr("监看", "Monitor"), 2.3),
        ]
        .into_iter()
        .map(|(name, units)| ((text_width(ui, name, CAPTION) + 6.) * 7. / units).ceil() + 12.)
        .fold(0., f32::max)
    }
    pub fn input_keys(&self, ui: &mut Ui, s: &Source, r: Rect) -> Option<Action> {
        let mut result = None;
        let music = s.kind == Kind::Music;
        let deck = self.playout.decks.iter().rev().find(|d| d.id == s.id);
        let playing = deck.is_some_and(|d| d.playing);
        let looped = deck.map_or_else(|| self.controls.repeat.contains(&s.id), |d| d.repeat);
        let sound = !self.controls.muted.contains(&s.id);
        fill(ui, r, 0, RULE);
        let mut key = |ui: &mut Ui,
                       b: Rect,

                       text: &str,
                       tip: &str,
                       act: Action,
                       enabled: bool,
                       active: bool| {
            let b = b.shrink(0.5);
            let enabled = enabled && !self.playout.bus.locked() && self.playout.manual == 0.;
            let resp = hit(ui, b, Sense::click()).on_hover_text(tip);
            let t = ui.ctx().animate_bool_with_time(
                resp.id.with("input"),
                enabled && resp.hovered(),
                MOTION,
            );
            let base = if active { SOFT } else { WELL };
            fill(
                ui,
                b,
                0,
                if enabled && resp.is_pointer_button_down_on() {
                    BG
                } else {
                    base.lerp_to_gamma(HOVER, t)
                },
            );
            if active {
                fill(ui, rect(b.left(), b.bottom() - 2., b.width(), 2.), 0, BLUE);
            }

            let (b, fg) = feedback(ui, &resp, b, if active { WHITE } else { DIM }, enabled);
            center(ui, b, text, CAPTION, fg);
            if enabled && resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                result = Some(act);
            }
        };
        let (x, y, w) = (r.left(), r.top(), r.width());

        let u = w / 7.;
        let take = !music
            && self.catalog.is_online(s.id)
            && self.playout.bus.program != s.id
            && self.playout.transition.is_none()
            && self.playout.last_take.is_none();
        let b = |i: f32, len: f32| rect(x + u * i, y, u * len, 24.);
        use crate::text::tr;
        let lang = self.prefs.lang;
        let timed = s.length > 0. && s.pages.is_none();
        let online = self.catalog.is_online(s.id);
        key(
            ui,
            b(0., 1.35),
            tr("移除", "Close"),
            self.remove_block(s.id).unwrap_or(tr(
                "从工程移除 · 保留原文件",
                "Remove from project · keep file",
            )),
            Action::Remove,
            self.removable(s.id),
            false,
        );
        // A live cut always occupies the same slot. Never stretch it over the
        // area used for transport controls on the next card.
        if !online {
            center(
                ui,
                b(1.35, 5.65),
                tr("右键重新定位", "Right-click to relink"),
                CAPTION,
                WARN,
            );
            fill(ui, rect(x, y + 24., w, 23.), 0, WELL);
            return result;
        }
        if !music {
            key(
                ui,
                b(1.35, 1.65),
                crate::text::ctl_quick(lang),
                crate::text::ctl_fade_in(lang),
                Action::Take(Fx::Fade),
                take,
                false,
            );
            key(
                ui,
                b(3., 1.3),
                tr("切换", "Cut"),
                crate::text::ctl_cut_in(lang),
                Action::Take(Fx::Cut),
                take,
                false,
            );
        } else {
            center(ui, b(1.35, 2.95), tr("背景音乐", "Music"), CAPTION, DIM);
        }
        if timed {
            key(
                ui,
                b(4.3, 1.35),
                tr("循环", "Loop"),
                crate::text::ctl_loop(lang),
                Action::Looping,
                true,
                looped,
            );
            key(
                ui,
                b(5.65, 1.35),
                if playing {
                    tr("暂停", "Pause")
                } else {
                    tr("播放", "Play")
                },
                crate::text::ctl_play_pause(lang),
                Action::Play,
                true,
                playing,
            );
        } else {
            let [width, height] = s.size;
            fitted(
                ui,
                b(4.3, 2.7).shrink(2.),
                &format!("{width}×{height}"),
                CAPTION,
                MID,
                Align2::CENTER_CENTER,
            );
        }
        let cell = |i: f32, len: f32| rect(x + i * u, y + 24., len * u, 23.);
        if !music {
            let slot = if s.audio { 0.7 } else { 4.7 / 4. };
            for i in 0..4 {
                key(
                    ui,
                    cell(i as f32 * slot, slot),
                    ["1", "2", "3", "4"][i],
                    crate::text::ctl_pip(lang),
                    Action::Overlay(i),
                    true,
                    self.controls.layers[i]
                        .as_ref()
                        .is_some_and(|d| d.id == s.id),
                );
            }
            key(
                ui,
                cell(4.7, 2.3),
                tr("监看", "Monitor"),
                crate::text::ctl_solo_mute(lang),
                Action::Monitor,
                true,
                self.controls.solo == Some(s.id),
            );
        }
        if s.audio {
            key(
                ui,
                if music { cell(0., 7.) } else { cell(2.8, 1.9) },
                tr("音频", "Audio"),
                crate::text::ctl_input_audio(lang),
                Action::Audio,
                true,
                sound,
            );
        }
        result
    }
}
