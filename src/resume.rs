//! The project saves policy only. Playheads belong to the current session.
use crate::{Console, Deck, Source, text::tr};
use eframe::egui::{TextureHandle, Ui};

use std::collections::{HashMap, VecDeque};

const RESUME_TEXTURE_BYTES: usize = 48 * 1024 * 1024;
const MAX_FRAMES: usize = 6;

/// The inexpensive playheads outlive their optional GPU textures.
/// Order changes on leaving a deck, never when painting its library tile.
#[derive(Default)]
pub struct Positions {
    points: HashMap<usize, Position>,
    recent: VecDeque<(usize, usize)>,
}

impl Positions {
    fn get(&self, id: &usize) -> Option<&Position> {
        self.points.get(id)
    }

    pub fn remove(&mut self, id: &usize) {
        self.recent.retain(|(key, _)| key != id);
        self.points.remove(id);
    }

    fn insert(&mut self, id: usize, mut point: Position, limit: usize) {
        self.remove(&id);
        if let Position::Page { frame: slot, .. } = &mut point
            && let Some(frame) = slot
        {
            let [w, h] = frame.size();
            let bytes = w.saturating_mul(h).saturating_mul(4);
            if bytes <= limit {
                self.recent.push_back((id, bytes));
            } else {
                *slot = None;
            }
            let mut used: usize = self.recent.iter().map(|(_, bytes)| bytes).sum();
            while used > limit || self.recent.len() > MAX_FRAMES {
                let (old, bytes) = self.recent.pop_front().unwrap();
                used -= bytes;
                if let Some(Position::Page { frame, .. }) = self.points.get_mut(&old) {
                    *frame = None;
                }
            }
        }
        self.points.insert(id, point);
    }
}

enum Position {
    Time(f64),
    Page {
        index: usize,
        step: usize,
        frame: Option<TextureHandle>,
        thumb: Option<TextureHandle>,
    },
}

// Sample only the pixels needed for the library, never read back the GPU.
pub fn thumbnail(ctx: &eframe::egui::Context, src: &eframe::egui::ColorImage) -> TextureHandle {
    let [w, h] = src.size;
    let stride = w.max(h).div_ceil(192).max(1);
    let size = [w.div_ceil(stride), h.div_ceil(stride)];
    let mut image = eframe::egui::ColorImage::new(size, eframe::egui::Color32::BLACK);
    for (y, row) in image.pixels.chunks_mut(size[0]).enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            *pixel = src[(x * stride, y * stride)];
        }
    }
    crate::media::texture(ctx, image)
}

fn eligible(s: &Source) -> bool {
    !s.camera
        && (s.length > 0.
            || (s.pages.is_some() && !s.path.as_deref().is_some_and(crate::html::supported)))
}

impl Console {
    fn default_resume(&self, id: usize) -> bool {
        self.prefs
            .resume
            .unwrap_or_else(|| self.catalog.is_deck(id))
    }

    pub fn resumes(&self, id: usize) -> bool {
        self.controls
            .resume
            .get(&id)
            .copied()
            .unwrap_or_else(|| self.default_resume(id))
    }

    pub fn remember(&mut self, i: usize) {
        let d = &self.playout.decks[i];
        let id = d.id;
        let s = self.catalog.source(id);
        if !eligible(s) || !self.resumes(id) {
            self.controls.positions.remove(&id);
            return;
        }
        if d.error
            || (i == 0
                && (self.playout.page_request.is_some_and(|r| r.id == id)
                    || (d.pending.is_some()
                        && d.page == 0
                        && matches!(self.controls.positions.get(&id),
                Some(Position::Page { frame:None,index,step,.. }) if *index > 0 || *step > 0))))
        {
            return;
        }
        let point = if let Some(pages) = &s.pages {
            let index = self
                .office_page(id)
                .or(d.office_page)
                .unwrap_or(d.page)
                .min(pages.count.saturating_sub(1));
            // Never keep a mutable capture or half-composited animation frame.
            let stable = index == d.page && d.motion.is_none() && d.office_frame.is_none();
            Position::Page {
                index,
                step: if stable { d.step } else { 0 },
                frame: if stable { d.frame.clone() } else { None },
                thumb: if index == d.page {
                    d.page_thumb.clone()
                } else {
                    None
                },
            }
        } else if d.pos > 0. && d.pos < s.length {
            Position::Time(d.pos)
        } else {
            self.controls.positions.remove(&id);
            return;
        };
        let limit = if matches!(point, Position::Page { frame: Some(_), .. })
            && crate::engine::memory_pressure()
        {
            RESUME_TEXTURE_BYTES / 3
        } else {
            RESUME_TEXTURE_BYTES
        };
        self.controls.positions.insert(id, point, limit);
    }

    pub fn office_page(&self, id: usize) -> Option<usize> {
        self.office
            .session
            .as_ref()
            .filter(|h| self.office.source == Some(id) && h.total > 0)
            .and_then(|h| h.page.checked_sub(1))
    }

    pub fn library_page(&self, id: usize) -> Option<usize> {
        if let Some(d) = self.playout.decks[..2].iter().rev().find(|d| d.id == id) {
            return Some(self.office_page(id).or(d.office_page).unwrap_or(d.page));
        }
        match self.controls.positions.get(&id) {
            Some(Position::Page { index, .. }) if self.resumes(id) => Some(*index),
            _ => None,
        }
    }

    pub fn saved_page_texture(&self, id: usize) -> Option<&TextureHandle> {
        match self.controls.positions.get(&id) {
            Some(Position::Page { frame, thumb, .. }) if self.resumes(id) => {
                frame.as_ref().or(thumb.as_ref())
            }
            _ => None,
        }
    }

    pub fn library_deck(&mut self, id: usize) -> Deck {
        let s = self.catalog.source(id);
        let point = self
            .controls
            .positions
            .get(&id)
            .filter(|_| self.resumes(id));
        let at = match point {
            Some(Position::Time(pos)) if *pos < s.length => *pos,
            _ => 0.,
        };
        let mut deck = Deck::cue(s, at, false, self.controls.repeat.contains(&id));
        if let Some(Position::Page {
            index,
            step,
            frame,
            thumb,
        }) = point
            && let Some(pages) = &s.pages
            && *index < pages.count
        {
            if let Some(tex) = frame
                && !pages.opening(*index, *step)
            {
                deck.frame = Some(tex.clone());
                deck.page_thumb = thumb.clone();
                deck.size = tex.size();
                deck.page = *index;
                deck.step = *step;
            } else {
                // Automatic entrances replay on TAKE. A manually reached
                // step, including one on page zero, must survive eviction.
                let step = if pages.opening(*index, *step) {
                    0
                } else {
                    *step
                };
                if *index > 0 || step > 0 {
                    self.playout.page_request = Some(crate::playout::PageRequest {
                        id,
                        page: *index,
                        step,
                    });
                }
            }
        }
        deck
    }

    pub fn load_music(&mut self, id: usize) {
        self.remember(2);
        self.playout.decks[2] = self.library_deck(id);
        self.playout.decks[2].repeat = self.controls.repeat.contains(&id);
        if self.playout.decks[2].pos > 0. {
            self.route(2);
        }
    }

    pub fn resume_settings(&mut self, ui: &mut Ui) -> bool {
        crate::widgets::panel_title(
            ui,
            crate::glyph::Icon::Play,
            tr("再次选择素材时", "When selecting an input again"),
            crate::widgets::BLUE,
        );
        ui.spacing_mut().item_spacing.y = 10.;
        let old = self.prefs.resume;
        ui.radio_value(
            &mut self.prefs.resume,
            None,
            tr("按素材类型", "By media type"),
        );
        ui.small(tr(
            "PPT 记住页码，视频、音乐和其他文档从头开始。",
            "Remember PowerPoint slides. Restart videos, music and other documents.",
        ));
        ui.radio_value(
            &mut self.prefs.resume,
            Some(false),
            tr("从头开始", "Restart"),
        );
        ui.radio_value(&mut self.prefs.resume, Some(true), tr("记住位置", "Resume"));
        ui.separator();
        ui.label(tr(
            "检查器中的单独设置优先。位置只在本次打开工程期间保留。",
            "Input overrides take priority. Positions last until you close the project.",
        ));
        self.prefs.resume != old
    }

    pub fn input_resume_ui(&mut self, ui: &mut Ui, id: usize) {
        let s = self.catalog.source(id);
        if !eligible(s) {
            return;
        }
        let remember = if s.pages.is_some() {
            tr("记住页码", "Remember page")
        } else {
            tr("记住进度", "Resume")
        };
        let restart = tr("从头开始", "Restart");
        let default = if self.default_resume(id) {
            remember
        } else {
            restart
        };
        let mut value = self.controls.resume.get(&id).copied();
        ui.separator();
        ui.strong(tr("再次选择时", "On reselect"));
        ui.radio_value(
            &mut value,
            None,
            format!("{} · {default}", tr("跟随全局", "Use global")),
        );
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut value, Some(false), restart);
            ui.radio_value(&mut value, Some(true), remember);
        });
        if let Some(v) = value {
            self.controls.resume.insert(id, v);
        } else {
            self.controls.resume.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fx, Kind, controls::Action};
    use eframe::egui::*;
    use std::time::{Duration, Instant};

    #[test]
    fn resume_cache_evicts_old_pixels_by_cost_and_preserves_every_playhead() {
        let ctx = Context::default();
        let texture = |w| crate::media::texture(&ctx, ColorImage::new([w, 1], Color32::YELLOW));
        let mut cache = Positions::default();
        let hold = texture(10);
        let page = |frame: TextureHandle, index| Position::Page {
            index,
            step: 2,
            frame: Some(frame),
            thumb: Some(texture(1)),
        };
        let saved = |store: &Positions, id| {
            matches!(store.get(&id), Some(Position::Page { frame: Some(_), .. }))
        };
        cache.insert(0, page(hold.clone(), 0), 120);
        for id in 1..=2 {
            cache.insert(id, page(texture(10), id), 120);
        }
        cache.insert(0, page(hold.clone(), 0), 120);
        cache.insert(3, page(texture(20), 3), 120);
        assert!(saved(&cache, 0) && saved(&cache, 3));
        assert!(!saved(&cache, 1) && !saved(&cache, 2));
        cache.insert(4, page(texture(31), 4), 120);
        assert!(!saved(&cache, 4));
        for id in 5..20 {
            cache.insert(id, page(texture(2), id), 120);
        }
        assert_eq!(cache.recent.len(), MAX_FRAMES);
        assert_eq!(cache.recent.front().unwrap().0, 14);
        assert_eq!(hold.size(), [10, 1]);
        for id in 0..20 {
            assert!(
                matches!(cache.get(&id),Some(Position::Page{index,step:2,thumb:Some(_),..}) if *index==id)
            );
        }
        cache.remove(&19);
        assert_eq!(cache.recent.len(), MAX_FRAMES - 1);
        assert!(cache.get(&19).is_none());
    }

    #[test]
    fn ppt_returns_from_both_buses_and_explicit_cue_wins() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.prefs.resume = None;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("presentation.pptx");
        std::fs::write(&path, include_bytes!("../tests/fixtures/clicks.zip")).unwrap();
        app.enqueue(vec![path]);
        let wait = |a: &mut Console| {
            let start = Instant::now();
            while a.jobs.busy > 0
                || a.playout.page_request.is_some()
                || a.playout.decks[..2]
                    .iter()
                    .any(|d| d.pending.is_some() || d.motion.is_some())
            {
                a.events(&ctx);
                a.tick(&ctx);
                a.poll_pages(&ctx);
                assert!(start.elapsed() < Duration::from_secs(25), "{}", a.note);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait(&mut app);
        app.add_title("other".into());
        app.cue(5);
        app.step_forward(0, &ctx);
        wait(&mut app);
        assert_eq!(app.playout.decks[0].step, 1);
        app.cue(6);
        let point = app.controls.positions.points.remove(&5).unwrap();
        app.controls.positions.insert(5, point, 0);
        app.cue(5);
        assert!(!app.ready());
        wait(&mut app);
        assert_eq!(
            (app.playout.decks[0].page, app.playout.decks[0].step),
            (0, 1)
        );
        assert!(app.playout.decks[0].motion.is_none());
        app.jump(0, 1, &ctx);
        wait(&mut app);
        assert_eq!(app.playout.decks[0].page, 1);
        let tex = app.playout.decks[0].frame.as_ref().unwrap().id();
        app.cue(6);
        assert_eq!(app.library_page(5), Some(1));
        assert_eq!(app.saved_page_texture(5).unwrap().id(), tex);
        let point = app.controls.positions.points.remove(&5).unwrap();
        app.controls.positions.insert(5, point, 0);
        assert!(
            app.saved_page_texture(5)
                .unwrap()
                .size()
                .into_iter()
                .max()
                .unwrap()
                <= 192
        );
        app.cue(5);
        assert!(!app.ready());
        wait(&mut app);
        assert_eq!(app.playout.decks[0].page, 1);
        app.jump(0, 0, &ctx);
        wait(&mut app);
        app.take(Fx::Cut);
        assert_eq!(app.playout.bus.program, 5);
        app.jump(1, 1, &ctx);
        wait(&mut app);
        app.cue(6);
        app.playout.last_take = None;
        app.take(Fx::Cut);
        assert_eq!(app.playout.bus.program, 6);
        app.cue(6);
        app.cue(5);
        assert_eq!(app.playout.decks[0].page, 1);
        app.cue(6);
        app.prefs.resume = Some(false);
        app.cue(5);
        assert_eq!(app.playout.decks[0].page, 0);
        app.controls.resume.insert(5, true);
        app.jump(0, 1, &ctx);
        wait(&mut app);
        app.cue(6);
        app.cue(5);
        assert_eq!(app.playout.decks[0].page, 1);
        app.sheet.push(crate::cue::Cue {
            source: Some(5),
            page: 1,
            ..Default::default()
        });
        app.prepare_row();
        assert!(!app.ready());
        wait(&mut app);
        assert_eq!(app.playout.decks[0].page, 0);
        app.controls.resume.insert(5, false);
        app.prefs.resume = Some(true);
        app.jump(0, 1, &ctx);
        wait(&mut app);
        app.cue(6);
        app.cue(5);
        assert_eq!(app.playout.decks[0].page, 0);
        assert_eq!(app.playout.bus.program, 6);
    }

    #[test]
    fn timed_media_restart_resume_and_end() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.prefs.resume = None;
        for (name, kind) in [
            ("video", Kind::Clip),
            ("a", Kind::Music),
            ("b", Kind::Music),
            ("other", Kind::Still),
        ] {
            app.add_title(name.into());
            let s = app.catalog.loaded_mut().last_mut().unwrap();
            s.kind = kind;
            s.length = if kind == Kind::Still { 0. } else { 90. };
            s.caption.clear();
        }
        for (policy, want) in [(None, 0.), (Some(true), 24.), (Some(false), 0.)] {
            app.prefs.resume = policy;
            app.cue(5);
            app.playout.decks[0].pos = 24.;
            app.cue(8);
            app.cue(5);
            app.preview_start(false);
            assert_eq!(app.playout.decks[0].pos, want);
            app.load_music(6);
            app.playout.decks[2].pos = 24.;
            app.input_action(7, Action::Play);
            app.input_action(6, Action::Play);
            assert_eq!(app.playout.decks[2].pos, want);
        }
        app.controls.resume.insert(5, true);
        app.playout.decks[0].pos = 17.;
        app.take(Fx::Cut);
        assert_eq!(app.playout.bus.program, 5);
        app.cue(8);
        app.playout.last_take = None;
        app.take(Fx::Cut);
        assert_eq!(app.playout.decks[0].pos, 17.);
        app.playout.decks[0].pos = 90.;
        app.cue(8);
        app.cue(5);
        assert_eq!(app.playout.decks[0].pos, 0.);
    }

    #[test]
    fn click_global_and_inspector_radios() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.prefs.resume = None;
        app.add_title("music".into());
        app.catalog.loaded_mut()[0].kind = Kind::Music;
        app.catalog.loaded_mut()[0].length = 90.;
        let draw = |app: &mut Console, global, events| {
            ctx.run(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(540., 620.))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        if global {
                            app.resume_settings(ui);
                        } else {
                            app.properties(ui, 5);
                        }
                    });
                },
            )
        };
        let click = |app: &mut Console, global, label: &str| {
            let out = draw(app, global, vec![]);
            let pos = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text().starts_with(label) => {
                        Some(t.pos + vec2(3., 6.))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing radio {label}"));
            for pressed in [true, false] {
                draw(
                    app,
                    global,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        click(&mut app, true, tr("记住位置", "Resume"));
        assert!(app.resumes(5));
        let prefs: crate::text::Prefs =
            serde_json::from_slice(&serde_json::to_vec(&app.prefs).unwrap()).unwrap();
        assert_eq!(prefs.resume, Some(true));
        click(&mut app, false, tr("从头开始", "Restart"));
        assert!(!app.resumes(5));
        click(&mut app, false, tr("跟随全局", "Use global"));
        assert!(app.resumes(5));
        assert!(!app.controls.resume.contains_key(&5));
        click(&mut app, true, tr("按素材类型", "By media type"));
        assert!(!app.resumes(5));
    }
}
