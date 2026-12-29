//! Sequenced cue sheet. One cue names one input and one explicit action.
//!
//! The sheet never changes the program bus by itself. It only tracks which cue
//! is armed; the console decides when a take is allowed.
use serde::{Deserialize, Serialize};

/// When a cue is allowed to run without an operator GO.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
pub enum Trigger {
    /// Needs an explicit GO.
    #[default]
    Manual,
    /// Follows the previous cue once its input reports ended.
    FollowPrevious,
}

/// What happens to the input once the cue finishes.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
pub enum End {
    /// Stop on the last frame.
    #[default]
    HoldLast,
    /// Keep looping.
    Loop,
    /// Stop at the first frame.
    Stop,
    /// Fall back to the previously played input.
    Return,
}

/// One line of the show.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Cue {
    /// Input this cue plays. `None` is a comment-only line the operator skips.
    pub source: Option<usize>,
    /// Free text shown in the list, such as the speaker or award name.
    pub note: String,
    #[serde(default)]
    pub page: usize,
    pub trigger: Trigger,
    pub end: End,
}

/// Ordered show list plus the armed position.
#[derive(Default)]
pub struct Sheet {
    pub cues: Vec<Cue>,
    /// Index of the cue a GO would run.
    pub armed: usize,
    /// Input played before the armed one, used by [`End::Return`].
    pub last: Option<usize>,
    pub live: Option<usize>,
}

impl Sheet {
    /// Move the armed marker, clamped to a valid row.
    pub fn arm(&mut self, i: usize) {
        if !self.cues.is_empty() {
            self.armed = i.min(self.cues.len() - 1);
        }
    }

    /// Step the armed marker by `delta` rows.
    pub fn step(&mut self, delta: isize) {
        if self.cues.is_empty() {
            return;
        }
        let n = self.cues.len() as isize - 1;
        self.armed = (self.armed as isize + delta).clamp(0, n) as usize;
    }

    /// Append a cue and arm it when the sheet was empty.
    pub fn push(&mut self, cue: Cue) {
        if self.cues.is_empty() {
            self.armed = 0;
        }
        self.cues.push(cue);
    }

    /// Insert before the armed row.
    pub fn insert(&mut self, at: usize, cue: Cue) {
        let at = at.min(self.cues.len());
        self.cues.insert(at, cue);
        self.live = self.live.map(|i| i + usize::from(i >= at));
        if at <= self.armed {
            self.arm(self.armed + 1);
        }
    }

    /// Remove a row and keep the armed marker on a real cue.
    pub fn remove(&mut self, i: usize) -> Option<Cue> {
        if i >= self.cues.len() {
            return None;
        }
        let cue = self.cues.remove(i);
        self.live = self
            .live
            .filter(|n| *n != i)
            .map(|n| n - usize::from(n > i));
        if self.armed > i || self.armed >= self.cues.len() {
            self.armed = self.armed.saturating_sub(1);
        }
        self.arm(self.armed);
        Some(cue)
    }

    /// Swap two rows, keeping the armed marker on the same cue.
    pub fn swap(&mut self, a: usize, b: usize) {
        if a >= self.cues.len() || b >= self.cues.len() || a == b {
            return;
        }
        self.cues.swap(a, b);
        self.live = self.live.map(|i| {
            if i == a {
                b
            } else if i == b {
                a
            } else {
                i
            }
        });
        if self.armed == a {
            self.armed = b;
        } else if self.armed == b {
            self.armed = a;
        }
    }

    /// Armed cue, if any.
    pub fn current(&self) -> Option<&Cue> {
        self.cues.get(self.armed)
    }

    /// Commit the armed cue and advance the marker past it.
    ///
    /// Returns the input that should reach program, if the cue names one.
    pub fn commit(&mut self) -> Option<usize> {
        let cue = self.cues.get(self.armed)?.clone();
        if cue.source.is_some() {
            self.live = Some(self.armed);
        }
        self.last = cue.source.or(self.last);
        if self.armed + 1 < self.cues.len() {
            self.armed += 1;
        }
        cue.source
    }
}

/// Row height of one cue line.
const ROW: f32 = 32.;
/// Height of the action bar under the list.
pub struct Run {
    pub end: End,
    pub previous: usize,
    pub follow: Option<(usize, usize)>,
}
impl crate::Console {
    pub fn prepare_row(&mut self) {
        if let Some(c) = self.sheet.current().cloned()
            && let Some(id) = c.source
        {
            self.cue(id);
            if self.bus.preview == id {
                self.preview_start(c.end == End::Loop);
            }
            if self.bus.preview == id && c.page > 0 {
                self.page_request = Some((id, c.page - 1));
            }
        }
    }
    pub fn sheet_allowed(&self) -> bool {
        !self.bus.locked()
            && self.manual == 0.
            && self.transition.is_none()
            && self
                .last_take
                .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(180))
            && self.sheet.current().is_some()
    }
    pub fn cue_go(&mut self) {
        if !self.sheet_allowed() {
            if self.sheet.current().is_none() {
                self.note = crate::text::mn_sheet_empty(self.prefs.lang).into();
            }
            return;
        }
        let Some(c) = self.sheet.current().cloned() else {
            return;
        };
        let before = self.sheet.armed;
        if let Some(id) = c.source {
            if self.slides.as_ref().is_some_and(|h| h.capture.is_some()) {
                self.note = crate::text::tr(
                    "PPT 合成中，请手动切换或停止捕获后使用节目单",
                    "Use manual TAKE or stop PPT capture before cue GO",
                )
                .into();
                return;
            }
            if !self.available_input(id)
                || self.src(id).kind == crate::Kind::Music
                || self.slides.is_some()
            {
                self.note = crate::text::tr(
                    "请检查画面输入或关闭 Office 直出",
                    "Check video input or stop Office",
                )
                .into();
                return;
            }
            if c.page > 0 && self.src(id).pages.as_ref().is_none_or(|p| p.count < c.page) {
                self.note = crate::text::tr("起始页无效", "Invalid start page").into();
                return;
            }
            if self.bus.preview != id || (c.page > 0 && self.decks[0].page + 1 != c.page) {
                if self.decks[0].pending.is_none() {
                    self.prepare_row();
                }
                self.note = crate::text::mn_armed(self.prefs.lang, &self.src(id).name);
                return;
            }
            self.preview_start(c.end == End::Loop);
            if !self.decks[0].ready()
                || self.page_request.is_some()
                || (self.src(id).length > 0. && self.decks[0].pos >= self.src(id).length)
            {
                self.note = crate::text::mn_not_ready(self.prefs.lang).into();
                return;
            }
            let previous = self.bus.program;
            if self.execute(crate::Fx::Cut, true) != crate::TakeResult::Executed {
                return;
            }
            self.decks[1].repeat = c.end == End::Loop;
            self.sheet.commit();
            let next = self.sheet.current().filter(|_| before != self.sheet.armed);
            let follow = next
                .filter(|row| row.trigger == Trigger::FollowPrevious)
                .and_then(|row| row.source)
                .map(|id| (self.sheet.armed, id));
            self.run = Some(Run {
                end: c.end,
                previous,
                follow,
            });
            if c.end == End::Return && self.src(id).length > 0. {
                self.cue(previous);
            } else if next.is_some() {
                self.prepare_row();
            }
        } else {
            self.sheet.commit();
            self.prepare_row();
        }
    }
    pub fn finish_row(&mut self) {
        if self.run.is_none() {
            return;
        }
        if self.bus.locked()
            || self.bus.still()
            || self.manual > 0.
            || self.dialog != crate::Dialog::None
            || self.transition.is_some()
            || self.controls.queued.is_some()
        {
            return;
        }
        let Some(run) = self.run.take() else {
            return;
        };
        match run.end {
            End::Stop => self.seek(1, 0., false),
            End::Return if self.sheet_view => {
                if self.bus.preview == run.previous && self.ready() {
                    self.take(crate::Fx::Cut);
                } else {
                    self.note =
                        crate::text::tr("返回画面未就绪", "Return source unavailable").into();
                }
            }
            End::HoldLast
                if self.sheet_view
                    && run.follow == Some((self.sheet.armed, self.bus.preview))
                    && self.sheet.current().is_some_and(|c| {
                        c.source == Some(self.bus.preview) && c.trigger == Trigger::FollowPrevious
                    })
                    && self.decks[0].ready() =>
            {
                self.cue_go()
            }
            _ => {}
        }
    }
}
const BAR: f32 = 40.;

/// One deferred edit, applied after the list borrow ends.
enum Act {
    Edit(usize),
    Arm(usize),
    Go,
    Add,
    Up,
    Down,
    Drop,
}

impl crate::Console {
    /// Cue sheet list with its action bar, drawn inside the media pool rect.
    pub fn sheet_panel(&mut self, ui: &mut eframe::egui::Ui, r: eframe::egui::Rect) {
        use crate::widgets::*;
        use eframe::egui::*;
        let (x, y, w, h) = (r.left(), r.top(), r.width(), r.height());
        fill(ui, r, 0, WELL);
        let area = rect(x + 8., y + 8., w - 16., (h - BAR - 16.).max(ROW));
        let mut act: Option<Act> = None;
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, ROW, self.sheet.cues.len(), |ui, rows| {
                    if self.sheet.cues.is_empty() {
                        center(ui, area, crate::text::cq_empty(self.prefs.lang), BODY, DIM);
                        return;
                    }
                    for i in rows {
                        let cue = &self.sheet.cues[i];
                        let row = rect(area.left(), ui.cursor().min.y, area.width(), ROW);
                        let armed = i == self.sheet.armed;
                        // Match the pool's row language: hover lifts the fill,
                        // a hairline separates rows, and state is carried by a
                        // tag colour plus an edge rather than a filled block.
                        let (tag, color) = match cue.source {
                            Some(id)
                                if self.sheet.live == Some(i)
                                    && armed
                                    && id == self.bus.program
                                    && id == self.bus.preview =>
                            {
                                (crate::text::tr("节目+预监", "PGM+PVW"), RED)
                            }
                            Some(id) if self.sheet.live == Some(i) && id == self.bus.program => {
                                (crate::text::tr("节目", "PGM"), RED)
                            }
                            Some(id) if armed && id == self.bus.preview => {
                                (crate::text::tr("预监", "PVW"), GREEN)
                            }
                            _ => ("", RULE),
                        };
                        let res = ui.interact(row, ui.id().with(("cue", i)), Sense::click());
                        if res.hovered() {
                            fill(ui, row, 0, SOFT);
                        }
                        rule(ui, row.left(), row.bottom(), row.width(), 1.);
                        edge(
                            ui,
                            row.expand(1.),
                            3,
                            if armed {
                                BLUE
                            } else if res.hovered() {
                                DIM
                            } else {
                                RULE
                            },
                        );
                        left(
                            ui,
                            rect(row.left() + 12., row.top(), 42., ROW),
                            format!("{:02}", i + 1),
                            SMALL,
                            if armed { WHITE } else { MID },
                        );
                        let title = match cue.source {
                            Some(id) if !self.available_input(id) => {
                                crate::text::tr("离线 / 加载中", "Offline / loading").into()
                            }
                            Some(id) => {
                                let s = self.src(id);
                                s.path
                                    .as_ref()
                                    .and_then(|p| p.file_name())
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| s.name.clone())
                            }
                            None => crate::text::cq_note_row(self.prefs.lang).to_owned(),
                        };
                        left(
                            ui,
                            rect(
                                row.left() + 52.,
                                row.top(),
                                (area.width() - 250.) * 0.60,
                                ROW,
                            ),
                            if cue.page > 0 {
                                format!(
                                    "{}   ·   {} {}",
                                    title,
                                    crate::text::tr("页", "p."),
                                    cue.page
                                )
                            } else {
                                title
                            },
                            BODY,
                            if armed { WHITE } else { DIM },
                        );
                        if !cue.note.is_empty() {
                            right(
                                ui,
                                rect(
                                    row.left() + 56. + (area.width() - 250.) * 0.60,
                                    row.top(),
                                    (area.width() - 250.) * 0.40,
                                    ROW,
                                ),
                                &cue.note,
                                CAPTION,
                                MID,
                            );
                        }
                        right(
                            ui,
                            rect(row.left(), row.top(), area.width() - 158., ROW),
                            match cue.trigger {
                                Trigger::Manual => "",
                                Trigger::FollowPrevious => crate::text::cq_follow(self.prefs.lang),
                            },
                            CAPTION,
                            BLUE,
                        );
                        if !tag.is_empty() {
                            right(
                                ui,
                                rect(row.left(), row.top(), area.width() - 12., ROW),
                                tag,
                                CAPTION,
                                color,
                            );
                        }
                        if res.double_clicked() {
                            act = Some(Act::Edit(i));
                        } else if res.clicked() {
                            act = Some(Act::Arm(i));
                        }
                        ui.advance_cursor_after_rect(row);
                    }
                });
        });
        let bar = rect(x, y + h - BAR, w, BAR);
        fill(ui, bar, 0, PANEL);
        rule(ui, x, bar.top(), w, 1.);
        let mut bx = x + 8.;
        let (bw, bh) = (60., CONTROL);
        let by = bar.top() + 7.;
        for (label, tip, a) in [
            (
                crate::text::cq_add(self.prefs.lang),
                crate::text::cq_add_hint(self.prefs.lang),
                Act::Add,
            ),
            (
                crate::text::cq_up(self.prefs.lang),
                crate::text::cq_up_hint(self.prefs.lang),
                Act::Up,
            ),
            (
                crate::text::cq_down(self.prefs.lang),
                crate::text::cq_down_hint(self.prefs.lang),
                Act::Down,
            ),
            (
                crate::text::cq_drop(self.prefs.lang),
                crate::text::cq_drop_hint(self.prefs.lang),
                Act::Drop,
            ),
        ] {
            if button(ui, rect(bx, by, bw, bh), label, SOFT, DIM, SMALL) {
                act = Some(a);
            }
            let _ = tip;
            bx += bw + 6.;
        }
        if button(
            ui,
            rect(bx, by, 74., bh),
            crate::text::tr("编辑", "Edit"),
            SOFT,
            WHITE,
            SMALL,
        ) && self.sheet.current().is_some()
        {
            self.dialog = crate::Dialog::Cue;
        }
        let go = rect(bar.right() - 96., by, 88., bh);
        if button(ui, go, crate::text::tr("执行", "GO"), ACCENT, WHITE, TITLE) {
            act = Some(Act::Go);
        }
        if let Some(a) = act {
            match a {
                Act::Edit(i) => {
                    self.sheet.arm(i);
                    self.dialog = crate::Dialog::Cue;
                }
                Act::Arm(i) => {
                    self.sheet.arm(i);
                    self.prepare_row();
                }
                Act::Go => self.cue_go(),
                Act::Add => {
                    let id = self.bus.preview;
                    if self.src(id).camera || !self.available_input(id) {
                        self.note = crate::text::tr(
                            "请选择可用的文件或内置画面",
                            "Choose an available file or built-in visual",
                        )
                        .into();
                        return;
                    }
                    let at = self.sheet.cues.len();
                    self.sheet.insert(
                        at,
                        Cue {
                            source: Some(id),
                            note: String::new(),
                            ..Default::default()
                        },
                    );
                    self.sheet.arm(at);
                    self.prepare_row();
                }
                Act::Up => {
                    let i = self.sheet.armed;
                    if i > 0 {
                        self.sheet.swap(i, i - 1);
                    }
                }
                Act::Down => {
                    let i = self.sheet.armed;
                    self.sheet.swap(i, i + 1);
                }
                Act::Drop => {
                    self.sheet.remove(self.sheet.armed);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_then_arm_and_edit_last_row_without_take() {
        use eframe::egui::*;
        let ctx = Context::default();
        let mut app = crate::Console::new(&ctx);
        let program = app.bus.program;
        app.add_title("Finale".into());
        app.sheet.cues = vec![Cue::default(); 1000];
        app.sheet.cues[999].source = Some(5);
        let pos = pos2(100., 235.);
        let mut time = 0.;
        let mut draw = |app: &mut crate::Console, events| {
            time += 1. / 30.;
            let input = RawInput {
                events,
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 400.))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    app.sheet_panel(ui, Rect::from_min_size(Pos2::ZERO, vec2(900., 300.)));
                });
            });
        };
        draw(&mut app, vec![Event::PointerMoved(pos)]);
        draw(
            &mut app,
            vec![Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., -60000.),
                modifiers: Modifiers::NONE,
            }],
        );
        for _ in 0..30 {
            draw(&mut app, vec![]);
        }
        for click in 0..2 {
            for pressed in [true, false] {
                draw(
                    &mut app,
                    vec![Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
            assert_eq!(app.sheet.armed, 999);
            assert_eq!(app.bus.preview, 5);
            assert_eq!(app.bus.program, program);
            assert_eq!(app.dialog == crate::Dialog::Cue, click == 1);
        }
    }

    #[test]
    fn live_row_tracks_repeated_inputs() {
        let mut s = Sheet::default();
        for _ in 0..3 {
            s.push(Cue {
                source: Some(1),
                ..Default::default()
            });
        }
        s.commit();
        assert_eq!(s.live, Some(0));
        s.swap(0, 2);
        s.remove(0);
        assert_eq!(s.live, Some(1));
        s.remove(1);
        assert_eq!(s.live, None);
    }
    fn sheet(n: usize) -> Sheet {
        let mut s = Sheet::default();
        for i in 0..n {
            s.push(Cue {
                source: Some(i + 1),
                ..Default::default()
            });
        }
        s
    }

    #[test]
    fn empty_sheet_takes_no_action() {
        let mut s = Sheet::default();
        s.step(1);
        s.step(-1);
        s.arm(5);
        assert_eq!(s.armed, 0);
        assert!(s.current().is_none());
        assert_eq!(s.commit(), None);
    }

    #[test]
    fn armed_marker_stays_on_a_row() {
        let mut s = sheet(3);
        s.arm(2);
        assert_eq!(s.armed, 2);
        s.step(9);
        assert_eq!(s.armed, 2);
        s.step(-9);
        assert_eq!(s.armed, 0);
        s.arm(99);
        assert_eq!(s.armed, 2);
    }

    #[test]
    fn commit_advances_and_records_last() {
        let mut s = sheet(3);
        assert_eq!(s.commit(), Some(1));
        assert_eq!(s.armed, 1);
        assert_eq!(s.commit(), Some(2));
        assert_eq!(s.armed, 2);
        // Last row stays armed after the final commit.
        assert_eq!(s.commit(), Some(3));
        assert_eq!(s.armed, 2);
        assert_eq!(s.last, Some(3));
    }

    #[test]
    fn remove_keeps_armed_in_range() {
        let mut s = sheet(3);
        s.arm(2);
        s.remove(2);
        assert_eq!(s.cues.len(), 2);
        assert_eq!(s.armed, 1);
        s.remove(0);
        assert_eq!(s.armed, 0);
        s.remove(0);
        assert_eq!(s.cues.len(), 0);
        assert_eq!(s.armed, 0);
        assert!(s.current().is_none());
    }

    #[test]
    fn insert_before_armed_keeps_the_same_cue() {
        let mut s = sheet(3);
        s.arm(1);
        let before = s.cues[s.armed].source;
        s.insert(0, Cue::default());
        assert_eq!(s.cues[s.armed].source, before);
        assert_eq!(s.armed, 2);
    }

    #[test]
    fn swap_keeps_the_armed_cue() {
        let mut s = sheet(3);
        s.arm(0);
        s.swap(0, 2);
        assert_eq!(s.armed, 2);
        assert_eq!(s.cues[2].source, Some(1));
    }
}
