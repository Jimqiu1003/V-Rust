//! Take keys, alternate effect picker, duration and a guarded manual fader.
use crate::{
    Console, Fx, Kind,
    desk_key::{DeskKey, Tone, picker},
    glyph::Icon::*,
    keys::Action,
    text::{self, tr},
    widgets::*,
};
use eframe::egui::*;

const MIN_MS: u32 = 100;
const MAX_MS: u32 = 3000;
const PRESETS: [(u32, &str); 3] = [(250, "250"), (500, "500"), (1000, "1000")];
const COMMIT: f32 = 0.96;

pub(crate) struct Switcher {
    pub takes: [Rect; 4],
    pub picker: Rect,
    pub duration: Rect,
    pub(crate) presets: Option<Rect>,
    pub bar: Rect,
    steps: Rect,
    header: Option<Rect>,
    captions: bool,
}

impl Switcher {
    pub fn new(r: Rect, row: bool) -> Self {
        let (mut takes, duration, presets, bar, steps, header, captions);
        if row {
            // Reserve room for two independent targets at the ends of the bar:
            // a step click must never start a manual take.
            let span = (r.width() - 16.).min(924.);
            let left = r.center().x - span * 0.5;
            let y = r.top() + 7.;
            let w = ((span - 520.) / 3.).floor().clamp(78., 114.);
            takes = std::array::from_fn(|i| rect(left + (w + 4.) * i as f32, y, w, 36.));
            takes[3].max.x = takes[3].left() + 106.;
            duration = rect(takes[3].right() + 10., y + 3., 132., 30.);
            steps = rect(left + span - 132., y + 3., 132., 30.);
            let x = duration.right() + 10.;
            bar = rect(x, y + 3., steps.left() - 10. - x, 30.);
            captions = false;
            header = None;
            presets = None;
        } else {
            let w = r.width() - 16.;
            let x = r.left() + 8.;
            let line = |y, h| rect(x, y, w, h);
            captions = r.height() >= 365.;
            let quick = r.height() >= 333.;
            steps = line(r.bottom() - 36., 28.);
            bar = line(steps.top() - 36., 28.);
            header = Some(line(r.top(), 28.));
            let top = r.top() + 28.;
            let spare = bar.top()
                - top
                - 12.
                - 28.
                - 16.
                - if captions { 40. } else { 0. }
                - if quick { 28. } else { 0. };
            let h = (spare * 0.25).floor().clamp(30., KEY + 6.);
            takes = std::array::from_fn(|i| line(top + (h + 4.) * i as f32, h));
            let pad = ((spare - 4. * h) * 0.4).clamp(0., 24.);
            duration = line(
                takes[3].bottom() + 8. + pad + if captions { 20. } else { 0. },
                28.,
            );
            presets = quick.then(|| line(duration.bottom() + 4., 24.));
        }
        let pick = rect(
            takes[3].right() - 28.,
            takes[3].top(),
            28.,
            takes[3].height(),
        );
        takes[3].max.x = pick.left() - 2.;
        Self {
            takes,
            picker: pick,
            duration,
            presets,
            bar,
            steps,
            header,
            captions,
        }
    }

    fn step(&self, n: usize) -> Rect {
        let half = (self.steps.width() - 4.) * 0.5;
        rect(
            self.steps.left() + n as f32 * (half + 4.),
            self.steps.top(),
            half,
            self.steps.height(),
        )
    }
    pub(crate) fn rail(&self) -> Rect {
        let mut r = self.bar;
        if !self.captions {
            r.max.x -= 36.;
        }
        r
    }
}

fn effect_name(fx: Fx) -> &'static str {
    match fx {
        Fx::Cut => tr("切换", "Cut"),
        Fx::Fade => tr("淡化", "Fade"),
        Fx::Dip => tr("浸黑", "Dip"),
        Fx::Wipe => tr("擦除", "Wipe"),
    }
}

impl Console {
    pub fn switcher(&mut self, ui: &mut Ui, area: Rect, horizontal: bool) {
        let s = Switcher::new(area, horizontal);
        fill(ui, area, 0, PANEL);
        let lang = self.prefs.lang;
        let locked = self.playout.bus.locked();
        let ready = self.can_fire();
        let live = self.playout.transition.as_ref().map(|t| {
            (
                t.fx,
                (t.start.elapsed().as_secs_f32() * 1000. / t.ms.max(1) as f32).min(1.),
            )
        });
        let waiting = self.controls.queued.is_some() || self.playout.page_request.is_some();
        let heading = if locked {
            text::fx_locked(lang)
        } else if let Some((fx, _)) = live {
            effect_name(fx)
        } else if waiting {
            text::fx_wait_frame(lang)
        } else if self.playout.manual > 0. {
            if self.playout.manual >= COMMIT {
                tr("松手切换", "Release to take")
            } else {
                tr("松手取消", "Release to cancel")
            }
        } else if self.library.sheet_view && self.sheet.current().is_some() {
            tr("节目单执行", "Cue GO")
        } else if self.ready() {
            text::fx_control(lang)
        } else {
            text::fx_wait_preview(lang)
        };
        let ink = if locked {
            RED_LIGHT
        } else if live.is_some() || self.playout.manual > 0. {
            ICE
        } else if waiting {
            WARN
        } else {
            DIM
        };
        if let Some(r) = s.header {
            if let Some((_, t)) = live {
                left(ui, r, heading, SMALL, ink);
                right(ui, r, format!("{:.0}%", 100. * t), SMALL, ink);
            } else {
                center(ui, r, heading, SMALL, ink);
            }
        }
        let alt = if self.playout.alternate {
            Fx::Wipe
        } else {
            Fx::Dip
        };
        for (i, (ic, fx, action)) in [
            (Go, Fx::Cut, Some(Action::Take)),
            (Cut, Fx::Cut, Some(Action::Cut)),
            (Fade, Fx::Fade, Some(Action::Fade)),
            (if self.playout.alternate { Wipe } else { Dip }, alt, None),
        ]
        .into_iter()
        .enumerate()
        {
            let key = action.map(|a| self.keys.hint(a)).unwrap_or_default();
            let sheet = i == 0 && self.library.sheet_view;
            let enabled = if sheet { self.sheet_allowed() } else { ready };
            let progress = live.filter(|(active, _)| i > 0 && *active == fx);
            let label = if i == 0 {
                tr("执行", "GO")
            } else {
                effect_name(fx)
            };
            let cap = DeskKey {
                icon: Some(ic),
                label,
                shortcut: &key,
                align_left: !horizontal,
                enabled,
                tone: if i == 0 { Tone::Go } else { Tone::Key },
            };
            let rect = s.takes[i];
            let hit = cap.show(ui, rect, ("take", i));
            if let Some((_, t)) = progress {
                fill(
                    ui,
                    Rect::from_min_size(
                        rect.left_bottom() - vec2(0., 3.),
                        vec2(rect.width() * t, 3.),
                    ),
                    2,
                    ICE,
                );
            }
            if hit.hovered() {
                let tip = if locked {
                    text::fx_locked(lang).to_owned()
                } else if sheet && self.sheet.current().is_none() {
                    text::mn_sheet_empty(lang).to_owned()
                } else if !enabled && (live.is_some() || waiting || self.playout.manual > 0.) {
                    heading.to_owned()
                } else if !enabled {
                    text::fx_need_ready(lang).to_owned()
                } else if sheet {
                    format!("{} · {key}", tr("执行节目单", "Run cue"))
                } else {
                    match i {
                        0 => text::fx_go_hint(lang).replace("F8", &key),
                        1 => text::fx_cut_hint(lang).replace("F9", &key),
                        2 => text::fx_fade_hint(lang).replace("F10", &key),
                        _ if self.playout.alternate => text::fx_wipe_hint(lang).into(),
                        _ => text::fx_dip_hint(lang).into(),
                    }
                };
                hit.clone().on_hover_text(tip);
            }
            if enabled && hit.clicked() {
                if i == 0 {
                    self.go();
                } else {
                    self.take(fx);
                }
            }
        }
        self.pick_effect(ui, s.picker);
        if s.captions {
            left(
                ui,
                rect(
                    s.duration.left(),
                    s.duration.top() - 22.,
                    s.duration.width(),
                    20.,
                ),
                text::fx_duration(lang),
                SMALL,
                DIM,
            );
        }
        self.duration_control(ui, s.duration);
        if let Some(row) = s.presets {
            let w = (row.width() - 6.) / 3.;
            for (i, (n, label)) in PRESETS.into_iter().enumerate() {
                let r = rect(row.left() + i as f32 * (w + 3.), row.top(), w, row.height());
                let key = DeskKey {
                    tone: if self.playout.duration == n {
                        Tone::Chosen
                    } else {
                        Tone::Key
                    },
                    ..DeskKey::new(label)
                };
                if key.show(ui, r, ("preset", n)).clicked() {
                    self.playout.duration = n;
                }
            }
        }
        self.manual_fader(ui, &s, heading, ink);
        let can_step = self.playout.manual == 0.
            && self.catalog.loaded().iter().any(|s| s.kind != Kind::Music);
        for (i, label) in [text::fx_prev(lang), text::fx_next(lang)]
            .into_iter()
            .enumerate()
        {
            let key = DeskKey {
                enabled: can_step,
                ..DeskKey::new(label)
            };
            if key
                .show(ui, s.step(i), ("step", i))
                .on_hover_text(if i == 0 {
                    tr("预监上一项  ←", "Previous preview  ←")
                } else {
                    tr("预监下一项  →", "Next preview  →")
                })
                .clicked()
                && can_step
            {
                self.step(if i == 0 { -1 } else { 1 });
            }
        }
    }

    fn pick_effect(&mut self, ui: &mut Ui, area: Rect) {
        let (resp, id) = picker(
            ui,
            area,
            "effect",
            text::fx_pick_hint(self.prefs.lang),
            Tone::Key,
        );
        #[cfg(feature = "smoke")]
        if self.smoke && std::env::var_os("VRUST_FX_CHECK").is_some() {
            ui.memory_mut(|m| m.open_popup(id));
        }
        popup_below_widget(ui, id, &resp, PopupCloseBehavior::CloseOnClick, |ui| {
            menu_layout(ui, 234.);
            section(ui, crate::text::tr("转场方式", "Transition"));
            for (wipe, icon, title) in [
                (false, Dip, crate::text::fx_dip(self.prefs.lang)),
                (true, Wipe, crate::text::fx_wipe(self.prefs.lang)),
            ] {
                if menu_choice(ui, icon, title, WHITE, self.playout.alternate == wipe).clicked() {
                    self.playout.alternate = wipe;
                }
            }
            ui.separator();
            section(ui, crate::text::fx_duration(self.prefs.lang));
            ui.horizontal(|ui| {
                for (ms, _) in PRESETS {
                    let name = format!("{ms} {}", crate::text::tr("毫秒", "ms"));
                    if ui
                        .add_sized(
                            [74., 30.],
                            Button::new(name).selected(self.playout.duration == ms),
                        )
                        .clicked()
                    {
                        self.playout.duration = ms;
                    }
                }
            });
        });
    }
    fn duration_control(&mut self, ui: &mut Ui, r: Rect) {
        let side = if r.width() >= 124. { 28. } else { 24. };
        let suffix = tr(" 毫秒", " ms");
        let center = r.shrink2(vec2(side + 2., 0.));
        fill(ui, center, RADIUS, BG);
        ui.scope_builder(UiBuilder::new().max_rect(center), |ui| {
            ui.spacing_mut().button_padding.x = 1.;
            ui.spacing_mut().interact_size.x = center.width();
            ui.visuals_mut().widgets.inactive.weak_bg_fill = BG;
            ui.put(
                center,
                DragValue::new(&mut self.playout.duration)
                    .range(MIN_MS..=MAX_MS)
                    .speed(10.)
                    .suffix(suffix)
                    .update_while_editing(false),
            )
            .on_hover_text(text::fx_ms_hint(self.prefs.lang));
        });
        for (increase, label, x) in [(false, "−", r.left()), (true, "+", r.right() - side)] {
            let value = if increase {
                (self.playout.duration + 100).min(MAX_MS)
            } else {
                self.playout.duration.saturating_sub(100).max(MIN_MS)
            };
            let key = DeskKey {
                enabled: self.playout.duration != value,
                ..DeskKey::new(label)
            };
            if key
                .show(ui, rect(x, r.top(), side, r.height()), ("ms", increase))
                .on_hover_text(if increase {
                    tr("增加 100 毫秒", "Add 100 ms")
                } else {
                    tr("减少 100 毫秒", "Subtract 100 ms")
                })
                .clicked()
            {
                self.playout.duration = value;
            }
        }
    }

    fn manual_fader(&mut self, ui: &mut Ui, s: &Switcher, heading: &str, ink: Color32) {
        let lang = self.prefs.lang;
        let rail = s.rail();
        let x = rail.left() + 8.;
        let w = rail.width() - 16.;
        let y = rail.center().y;
        let enabled = self.ready()
            && self.dialog == crate::Dialog::None
            && (self.playout.manual > 0. || self.can_fire());
        let id = ui.make_persistent_id("manual-take");
        let res = ui.interact(
            rail,
            id,
            if enabled {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            },
        );
        let pos = |p: Pos2| ((p.x - x) / w).clamp(0., 1.);
        let cancel = !enabled
            || ui.input(|i| {
                !i.focused
                    || i.key_pressed(Key::Escape)
                    || i.events.iter().any(|e| matches!(e, Event::PointerGone))
            });
        // A click at the end, a secondary-button drag, lost capture, or a
        // change of layout while dragging must never put a source on air.
        if !cancel
            && res.drag_started_by(PointerButton::Primary)
            && ui.input(|i| i.pointer.press_origin().is_some_and(|p| rail.contains(p)))
        {
            ui.data_mut(|d| d.insert_temp(id, rail));
        }
        let dragging = res.dragged_by(PointerButton::Primary);
        let release = res.drag_stopped_by(PointerButton::Primary);
        let was_active = ui.data(|d| d.get_temp::<Rect>(id));
        let active = !cancel && was_active == Some(rail);
        if active
            && dragging
            && let Some(p) = res.interact_pointer_pos()
        {
            self.playout.manual = pos(p);
        } else {
            let commit = active
                && release
                && self.playout.manual >= COMMIT
                && res.interact_pointer_pos().is_some_and(|p| pos(p) >= COMMIT);
            self.playout.manual = 0.;
            if was_active.is_some() {
                ui.data_mut(|d| d.remove::<Rect>(id));
            }
            if commit {
                self.take(Fx::Cut);
            }
        }
        res.widget_info(|| {
            WidgetInfo::slider(enabled, self.playout.manual as f64, text::fx_manual(lang))
        });
        let highlight = enabled && (res.hovered() || active);
        if enabled {
            res.on_hover_cursor(CursorIcon::ResizeHorizontal)
                .on_hover_text(text::fx_drag_hint(lang));
        } else {
            res.on_hover_text(text::fx_need_ready(lang));
        }
        if s.header.is_none() && !enabled {
            center(ui, s.bar, heading, SMALL, ink);
            return;
        }
        let level = if self.playout.manual >= COMMIT {
            GREEN_LIGHT
        } else if enabled {
            ICE
        } else {
            INACTIVE
        };
        let readout = if s.captions {
            let r = rect(s.bar.left(), s.bar.top() - 20., s.bar.width(), 20.);
            left(ui, r, tr("手动转场", "T-Bar"), SMALL, DIM);
            r
        } else {
            s.bar
        };
        right(
            ui,
            readout,
            format!("{:.0}%", self.playout.manual * 100.),
            SMALL,
            level,
        );
        let y = y + 2.;
        for k in 0..=10 {
            let h = if k % 5 == 0 { 5. } else { 3. };
            fill(
                ui,
                rect(x + w * k as f32 / 10., y - 6. - h, 1., h),
                0,
                if enabled { MID } else { HOVER },
            );
        }
        fill(ui, rect(x - 1., y - 2., w + 2., 4.), 2, RULE);
        if self.playout.manual > 0. {
            fill(ui, rect(x, y - 2., w * self.playout.manual, 4.), 2, level);
        }
        let at = pos2(x + w * self.playout.manual, y);
        fill(
            ui,
            Rect::from_center_size(at, vec2(16., 22.)),
            3,
            if highlight {
                level
            } else if enabled {
                WHITE
            } else {
                MID
            },
        );
        for dx in [-2., 1.] {
            fill(ui, rect(at.x + dx, y - 5., 1., 10.), 0, INK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controls_stay_inside_the_strip_and_never_steal_a_neighbour_click() {
        for h in 300..=710 {
            for w in [133., 150., 179.] {
                let area = rect(38., 64., w, h as f32);
                verify(area, false);
            }
        }
        for w in (780..=3840).step_by(5) {
            verify(rect(0., 251., w as f32, 50.), true);
        }
        fn verify(area: Rect, row: bool) {
            let s = Switcher::new(area, row);
            let mut keys = s.takes.to_vec();
            keys.extend([s.picker, s.duration, s.bar, s.step(0), s.step(1)]);
            keys.extend(s.presets);
            assert!(s.rail().width() >= 65.);
            for (i, key) in keys.iter().enumerate() {
                assert!(area.contains_rect(*key) && key.height() >= 24. && key.width() >= 28.);
                for other in &keys[..i] {
                    assert!(!key.intersects(*other), "{key:?} {other:?}");
                }
            }
        }
    }
}
