//! Docked workspace and both transport panels.
use crate::{
    Console, Kind,
    glyph::{Icon::*, draw, tool},
    widgets::*,
};
use eframe::egui::*;
impl Console {
    pub fn draw(&mut self, ctx: &Context) {
        CentralPanel::default()
            .frame(Frame::NONE.fill(RULE))
            .show(ctx, |ui| {
                let (w, h) = (
                    ui.max_rect().width().max(780.),
                    ui.max_rect().height().max(490.),
                );
                self.top(ui, w);
                let d = crate::layout::Layout::new(w, h, self.workspace);
                if let Some(i) = self.zoomed {
                    self.monitor(
                        ui,
                        rect(0., d.preview.top(), w, h - d.preview.top() - 29.),
                        i,
                    );
                    self.status(ui, w, h - 28.);
                    return;
                }
                self.monitor(ui, d.preview, 0);
                self.monitor(ui, d.program, 1);
                self.switcher(ui, d.keys, d.horizontal);
                self.inputs(ui, d.pool);
                if d.mix_visible {
                    self.mixer(ui, d.mixer);
                }
                if let Some(r) = d.inspector {
                    self.inspect(ui, r);
                }
                self.status(ui, w, h - 28.);
                self.workspace.handles(ui, &d, w, h);
            });
        self.dialogs(ctx);
    }
    pub(crate) fn program(&self, p: &Painter, r: Rect) {
        p.rect_filled(r, 0, BLACK);
        if self.playout.bus.dark() {
            return;
        }
        if self.playout.bus.still()
            && let Some(held) = &self.playout.still
        {
            held.paint(p, r);
            return;
        }
        let r = self.stage_frame().paint(p, self.studio.canvas(r));
        let d = &self.playout.decks[1];
        let title = &self.catalog.source(d.id).caption;
        let Some(current) = d.picture() else { return };
        if let Some(t) = &self.playout.transition {
            let progress = t.start.elapsed().as_secs_f32() * 1000. / t.ms as f32;
            let (a, b, c) = v_rust::layers(t.fx, progress);
            t.fit
                .paint(p, r, &t.old, &t.caption, a, self.studio.relative(t.size));
            let clip = p.with_clip_rect(rect(r.left(), r.top(), r.width() * c, r.height()));
            d.fit
                .paint(&clip, r, current, title, b, self.studio.relative(d.size));
        } else {
            d.fit
                .paint(p, r, current, title, 1., self.studio.relative(d.size));
            if self.playout.manual > 0.
                && let Some(f) = self.playout.decks[0].picture()
            {
                self.playout.decks[0].fit.paint(
                    p,
                    r,
                    f,
                    &self.catalog.source(self.playout.bus.preview).caption,
                    self.playout.manual,
                    self.studio.relative(self.playout.decks[0].size),
                );
            }
        }
        self.draw_layers(p, r);
    }

    fn monitor(&mut self, ui: &mut Ui, r: Rect, i: usize) {
        let (x, y, w) = (r.left(), r.top(), r.width());
        let color = if i == 0 { GREEN } else { RED };
        if hit(ui, rect(x, y + 29., w, r.height() - 82.), Sense::click())
            .on_hover_text(crate::text::cn_max_hint(self.prefs.lang))
            .double_clicked()
        {
            self.zoomed = if self.zoomed.is_some() { None } else { Some(i) };
        }
        let d = &self.playout.decks[i];
        let s = self.catalog.source(d.id);
        let empty = d.id == 0 && self.catalog.get(0).is_none();
        let clip = s.kind == Kind::Clip && !s.camera;
        let (pos, len, playing, repeat) = (d.pos, s.length, d.playing, d.repeat);
        let title = if i == 1 && self.playout.bus.locked() {
            crate::text::cn_panic_muted(self.prefs.lang)
        } else if i == 1 && self.playout.bus.dark() {
            crate::text::cn_forced_black(self.prefs.lang)
        } else if d.error {
            crate::text::cn_decode_lost(self.prefs.lang)
        } else if d.frame.is_none() {
            crate::text::cn_preparing(self.prefs.lang)
        } else if empty {
            crate::text::tr("无输入", "No input")
        } else {
            &s.name
        };
        fill(ui, r, 0, PANEL);
        let compact = w < 490.;
        let rail = if compact { 59. } else { 108. };
        fill(ui, rect(x, y, w, 28.), 0, WELL);
        fill(
            ui,
            rect(x, y, rail, 28.),
            0,
            if i == 0 { TALLY_PVW } else { TALLY_PGM },
        );
        fill(ui, rect(x, y, 3., 28.), 0, color);
        center(
            ui,
            rect(x + 3., y, rail - 3., 28.),
            match (i, compact) {
                (0, true) => crate::text::tr("预监", "PVW"),
                (0, false) => crate::text::cn_pvw(self.prefs.lang),
                (_, true) => crate::text::tr("节目", "PGM"),
                _ => crate::text::cn_pgm(self.prefs.lang),
            },
            SMALL,
            WHITE,
        );
        let info = if clip && w < 445. {
            format!("{}   −{}", clock(pos), clock((len - pos).max(0.)))
        } else if clip {
            format!(
                "{}  /  {}  /  −{}",
                clock(pos),
                clock(len),
                clock((len - pos).max(0.))
            )
        } else if self.office.source == Some(d.id)
            && let Some(host) = &self.office.session
        {
            // Office owns the real position, including animation steps.
            format!(
                "{} / {} {}{}",
                host.page,
                host.total.max(1),
                crate::text::cn_native(self.prefs.lang),
                host.clicks
                    .map_or_else(String::new, |(step, count)| format!(
                        " · {} {step}/{count}",
                        crate::text::tr("点击", "Click")
                    ))
            )
        } else if let Some(h) = &d.html {
            let status = if h.failed {
                crate::text::tr("已停止", "Stopped")
            } else if h.texture.is_none() {
                crate::text::tr("启动中", "Starting")
            } else {
                crate::text::tr("动态 1080p", "Live 1080p")
            };
            format!("HTML · {status}  {} / {}", d.page + 1, h.count)
        } else if d.office_frame.is_some() {
            crate::text::tr("放映已停 · 保持末帧", "Office stopped · held").into()
        } else if let Some(pages) = &s.pages {
            let (click, steps) = pages.clicks(d.page, d.step);
            let mut label = format!("{} / {}", d.page + 1, pages.count);
            if s.path
                .as_ref()
                .and_then(|p| p.extension())
                .is_some_and(|e| e.eq_ignore_ascii_case("key"))
            {
                label.push_str(crate::text::tr(
                    " · Keynote 静态预览",
                    " · Keynote PDF preview",
                ));
            } else if s.path.as_deref().is_some_and(crate::html::supported) {
                label.push_str(crate::text::tr(" · HTML 静态", " · Static HTML"));
            } else if !pages.effects.is_empty() && pages.partial(d.page) {
                label.push_str(crate::text::tr(" · 部分内容已降级", " · Partial rendering"));
            } else if !pages.effects.is_empty() {
                label.push_str(crate::text::tr(" · 内置预览版", " · Built-in beta"));
            }
            if steps > 0 {
                label.push_str(&format!(
                    " · {} {}/{}",
                    crate::text::tr("点击", "Click"),
                    click,
                    steps
                ));
            }
            label
        } else if s.camera {
            crate::text::tr("摄像机", "CAM").into()
        } else if empty {
            String::new()
        } else {
            s.label(self.prefs.lang).into()
        };
        let tw = text_width(ui, &info, SMALL) + 2.;
        let start = rail + 6.;
        let room = w - start - tw - 15.;
        let extra = format!("{} · {}", title, s.label(self.prefs.lang));
        let name = if (clip || s.pages.is_some()) && text_width(ui, &extra, 13.) <= room {
            &extra
        } else {
            title
        };
        fitted(
            ui,
            rect(x + start, y, room, 28.),
            name,
            13.,
            WHITE,
            Align2::CENTER_CENTER,
        );
        right(
            ui,
            rect(r.right() - tw - 10., y, tw, 28.),
            info,
            SMALL,
            WHITE,
        );
        rule(ui, x, y + 28., w, 1.);
        let screen = rect(x, y + 29., w, r.height() - 82.);
        fill(ui, screen, 0, BG);
        let video = self.studio.canvas(screen.shrink(9.));
        if i == 1 {
            self.program(ui.painter(), video);
        } else if let Some(tex) = d.picture() {
            fill(ui, video, 0, BLACK);
            d.fit.paint(
                ui.painter(),
                video,
                tex,
                &s.caption,
                1.,
                self.studio.relative(d.size),
            );
        } else {
            center(ui, screen, title, 14., DIM);
        }
        let y = screen.bottom();
        if empty {
            return;
        }
        let pages = s
            .pages
            .as_ref()
            .map(|p| d.html.as_ref().map_or(p.count, |h| h.count));
        let label = s.label(self.prefs.lang);
        // Anything with a duration gets a rail: clips, music and audio all
        // scrub, and the preview side seeks deck 0 the same way program does.
        if s.length > 0. || pages.is_some() {
            let total = pages.map_or(len, |n| n.saturating_sub(1) as f64);
            let current = if pages.is_some() {
                self.document_cursor(i) as f64
            } else {
                pos
            };
            let rail = rect(x + 14., y + 10., w - 28., 3.);
            let enabled = total > 0. && (i == 0 || !self.playout.bus.locked());
            if let Some(to) = scrub(
                ui,
                rail,
                current,
                total,
                pages.is_some(),
                enabled,
                self.prefs.lang,
            ) {
                if pages.is_some() {
                    self.jump(i, to.round() as usize, ui.ctx());
                } else {
                    self.seek(i, to, playing);
                }
            }
        }
        if let Some(count) = pages {
            self.page_controls(ui, i, rect(x, y + 20., w, 32.), count);
            return;
        }

        if !clip {
            draw(
                ui,
                if label == "摄像机" { Video } else { Still },
                pos2(x + 21., y + 26.),
                16.,
                DIM,
            );
            left(ui, rect(x + 39., y, 56., 52.), label, SMALL, DIM);
            let lang = self.prefs.lang;
            let mode = &mut self.playout.decks[i].fit;
            ui.scope_builder(
                UiBuilder::new().max_rect(rect(x + 94., y + 13., 92., 28.)),
                |ui| {
                    ComboBox::from_id_salt(("fit", i))
                        .width(86.)
                        .selected_text(crate::display::fits(lang)[*mode as usize].1)
                        .show_ui(ui, |ui| {
                            for (value, label, hint) in crate::display::fits(lang) {
                                ui.selectable_value(mode, value, label).on_hover_text(hint);
                            }
                        });
                },
            );
            right(
                ui,
                rect(r.right() - 107., y, 90., 52.),
                if i == 0 {
                    crate::text::cn_mute_preview(self.prefs.lang)
                } else if self.playout.bus.silent() {
                    crate::text::cn_mute_master(self.prefs.lang)
                } else {
                    crate::text::cn_hold_frame(self.prefs.lang)
                },
                12.,
                DIM,
            );
            return;
        }
        let fy = y + 36.;
        draw(ui, Video, pos2(x + 20., fy), 16., DIM);
        fill(ui, rect(x + 38., fy - 9., 1., 18.), 0, BORDER);
        draw(
            ui,
            if i == 0
                || self.playout.bus.silent()
                || self.controls.muted.contains(&self.playout.bus.program)
                || self.audio.mute[0]
                || self.audio.mute[2]
            {
                Mute
            } else {
                Speaker
            },
            pos2(x + 57., fy),
            17.,
            if i == 1 && self.playout.bus.silent() {
                RED
            } else {
                DIM
            },
        );
        if w > 500. {
            left(
                ui,
                rect(x + 76., fy - 12., 65., 24.),
                crate::text::cn_video(self.prefs.lang),
                SMALL,
                MID,
            );
        }
        let restart = rect(r.right() - 82., fy - 13., 76., 26.);
        if i == 0 || !self.playout.bus.locked() {
            fill(ui, restart, 4, rgb(0x384757));
            if button(
                ui,
                restart,
                crate::text::cn_restart(self.prefs.lang),
                SOFT,
                WHITE,
                12.,
            ) {
                self.seek(i, 0., true);
            }
        }
        for (j, (ic, help)) in [
            (Start, crate::text::cn_to_start(self.prefs.lang)),
            (Left, crate::text::cn_step_back(self.prefs.lang)),
            (Stop, crate::text::cn_stop_zero(self.prefs.lang)),
            (
                if playing { Pause } else { Play },
                crate::text::cn_play_pause(self.prefs.lang),
            ),
            (Right, crate::text::cn_step_fwd(self.prefs.lang)),
            (Loop, crate::text::cn_loop(self.prefs.lang)),
        ]
        .into_iter()
        .enumerate()
        {
            let pitch = ((w - 170.) / 6.).clamp(24., 35.);
            let b = rect(r.center().x + (j as f32 - 3.) * pitch, fy - 14., pitch, 28.);
            if i == 1 && self.playout.bus.locked() {
                draw(ui, ic, b.center(), 18., rgb(0x626368));
                continue;
            }
            if tool(
                ui,
                b,
                ic,
                "",
                help,
                if j == 5 && repeat {
                    BLUE
                } else if j == 3 && playing {
                    WHITE
                } else {
                    DIM
                },
            ) {
                let frame = 1. / self.playout.decks[i].fps.as_f64().max(1.);
                match j {
                    0 => self.seek(i, 0., playing),
                    1 => self.seek(i, pos - frame, false),
                    2 => self.seek(i, 0., false),
                    3 => self.toggle(i),
                    4 => self.seek(i, pos + frame, false),
                    _ => self
                        .input_action(self.playout.decks[i].id, crate::controls::Action::Looping),
                }
            }
        }
    }
}

fn scrub(
    ui: &mut Ui,
    r: Rect,
    pos: f64,
    total: f64,
    pages: bool,
    enabled: bool,
    lang: crate::text::Lang,
) -> Option<f64> {
    let resp = hit(
        ui,
        r.expand2(vec2(6., 8.)),
        if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        },
    );
    let target = |x: f32| {
        let raw = ((x - r.left()) / r.width()).clamp(0., 1.) as f64 * total;
        if pages { raw.round() } else { raw }
    };
    let mut cursor = pos;
    let mut result = None;
    if enabled
        && let Some(p) = resp
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.latest_pos()))
    {
        let to = target(p.x);
        if resp.is_pointer_button_down_on() || resp.dragged() {
            cursor = to;
        }
        if resp.clicked() || resp.drag_stopped() {
            result = Some(to);
            cursor = to;
        }
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            let label = if pages {
                crate::text::cn_page(lang, to as usize + 1)
            } else {
                timecode(to)
            };
            let b = rect(
                p.x.clamp(r.left() + 49., r.right() - 49.) - 49.,
                r.top() - 29.,
                98.,
                22.,
            );
            fill(ui, b, 3, BG);
            center(ui, b, label, SMALL, WHITE);
        }
    }
    let steps = if pages {
        (total as usize).clamp(1, 60)
    } else {
        (r.width() / 17.) as usize
    };
    for k in 0..=steps {
        let h = if k % 5 == 0 { 5. } else { 2. };
        fill(
            ui,
            rect(
                r.left() + r.width() * k as f32 / steps as f32,
                r.top() - h - 2.,
                1.,
                h,
            ),
            0,
            MID,
        );
    }
    let x = r.width() * (cursor / total.max(f64::EPSILON)).clamp(0., 1.) as f32;
    fill(ui, r, 1, BORDER);
    fill(ui, rect(r.left(), r.top(), x, r.height()), 1, BLUE);
    let head = Rect::from_center_size(pos2(r.left() + x, r.center().y), vec2(7., 14.));
    fill(ui, head, 1, if enabled { WHITE } else { MID });
    edge(ui, head, 1, BG);
    result
}

// Pin the actual layer textures; future uploads allocate a replacement once.
struct Layer {
    tex: TextureHandle,
    caption: String,
    fit: crate::display::Fit,
    relative: Vec2,
    alpha: f32,
    clip: f32,
    corner: Option<usize>,
}
pub struct Frozen {
    stage: crate::stage::Frame,
    aspect: f32,
    layers: Vec<Layer>,
}
impl Frozen {
    fn paint(&self, p: &Painter, r: Rect) {
        let width = r.width().min(r.height() * self.aspect);
        let canvas = Rect::from_center_size(r.center(), vec2(width, width / self.aspect));
        let canvas = self.stage.paint(p, canvas);
        let width = canvas.width();
        for l in &self.layers {
            let area = if let Some(n) = l.corner {
                Rect::from_min_size(
                    canvas.min
                        + canvas.size() * 0.035
                        + vec2((n % 2) as f32 * width, (n / 2) as f32 * canvas.height()) * 0.63,
                    canvas.size() * 0.3,
                )
            } else {
                canvas
            };
            l.fit.paint(
                &p.with_clip_rect(rect(
                    area.left(),
                    area.top(),
                    area.width() * l.clip,
                    area.height(),
                )),
                area,
                &l.tex,
                &l.caption,
                l.alpha,
                l.relative,
            );
        }
    }
}
impl Console {
    pub fn pin_program(&mut self) {
        let view = self.studio.canvas(rect(0., 0., 1000., 1000.));
        let mut layers = Vec::new();
        let mut alpha = 1.;
        let mut clip = 1.;
        if let Some(t) = &self.playout.transition {
            let (a, b, c) = v_rust::layers(
                t.fx,
                (t.start.elapsed().as_secs_f32() * 1000. / t.ms as f32).min(1.),
            );
            alpha = b;
            clip = c;
            layers.push(Layer {
                tex: t.old.clone(),
                caption: t.caption.clone(),
                fit: t.fit,
                relative: self.studio.relative(t.size),
                alpha: a,
                clip: 1.,
                corner: None,
            });
        }
        let mut pin = |d: &mut crate::Deck, alpha, clip, corner: Option<usize>| {
            if let Some(tex) = d.picture().cloned() {
                d.pinned = true;
                layers.push(Layer {
                    tex,
                    caption: self
                        .catalog
                        .get(d.id)
                        .map(|s| s.caption.clone())
                        .unwrap_or_default(),
                    fit: d.fit,
                    relative: self.studio.relative(d.size)
                        / if corner.is_some() { 0.3 } else { 1. },
                    alpha,
                    clip,
                    corner,
                });
            }
        };
        pin(&mut self.playout.decks[1], alpha, clip, None);
        if self.playout.manual > 0. && self.playout.transition.is_none() {
            pin(&mut self.playout.decks[0], self.playout.manual, 1., None);
        }
        for (n, d) in self.controls.layers.iter_mut().enumerate() {
            if let Some(d) = d {
                pin(d, 1., 1., Some(n));
            }
        }
        self.playout.still = Some(Frozen {
            stage: self.stage_frame(),
            aspect: view.aspect_ratio(),
            layers,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn painted(ctx: &Context, app: &Console) -> Vec<(TextureId, Rect)> {
        let out = ctx.run(RawInput::default(), |ctx| {
            app.program(
                &ctx.layer_painter(LayerId::background()),
                Rect::from_min_size(Pos2::ZERO, vec2(960., 540.)),
            );
        });
        out.shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Mesh(m) => Some((m.texture_id, s.clip_rect)),
                _ => None,
            })
            .collect()
    }
    #[test]
    #[ignore = "interactive Office import, capture, TAKE and release"]
    fn office_smoke_program() {
        use std::time::{Duration, Instant};
        let ctx = Context::default();
        let _ = ctx.run(
            RawInput {
                max_texture_side: Some(8192),
                ..Default::default()
            },
            |_| {},
        );
        let mut app = Console::new(&ctx);
        app.enqueue(vec![
            std::env::var("VRUST_ANIMATION_FIXTURE").unwrap().into(),
        ]);
        let wait = |app: &mut Console, check: fn(&Console) -> bool| {
            let start = Instant::now();
            while !check(app) {
                app.events(&ctx);
                app.poll_pages(&ctx);
                app.tick(&ctx);
                assert!(
                    start.elapsed().as_secs() < 24,
                    "{} {:?}",
                    app.note,
                    app.office.label()
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait(&mut app, |a| a.jobs.busy == 0);
        assert!(app.catalog.is_deck(5), "{}", app.note);
        app.catalog
            .source(5)
            .pages
            .as_ref()
            .unwrap()
            .wait_render()
            .unwrap();
        app.cue(5);
        app.jump(0, 1, &ctx);
        wait(&mut app, |a| a.playout.decks[0].page == 1);
        app.audience.simulated = true;
        app.toggle_slides(true);
        assert!(app.office.session.is_none());
        app.audience.simulated = false;
        app.toggle_slides(true);
        assert!(app.office.session.is_some() && !app.ready());
        wait(&mut app, |a| {
            a.ready()
                && a.office
                    .session
                    .as_ref()
                    .is_some_and(|h| h.clicks == Some((0, 2)))
        });
        let capture = app.playout.decks[0].office_frame.as_ref().unwrap().id();
        app.take(v_rust::Fx::Cut);
        assert_eq!(app.playout.bus.program, 5);
        assert!(painted(&ctx, &app).iter().any(|t| t.0 == capture));
        app.playout.bus.freeze();
        app.pin_program();
        app.step_forward(1, &ctx);
        wait(&mut app, |a| {
            a.office
                .session
                .as_ref()
                .is_some_and(|h| h.clicks == Some((1, 2)))
                && !a.playout.decks[1].pinned
        });
        assert!(painted(&ctx, &app).iter().any(|t| t.0 == capture));
        app.playout.bus.freeze();
        assert_ne!(app.playout.decks[1].picture().unwrap().id(), capture);
        app.playout.bus.black();
        assert!(painted(&ctx, &app).is_empty());
        app.office.stop();
        wait(&mut app, |a| a.office.session.is_none());
        assert!(!app.office.alarm && app.playout.decks[1].office_frame.is_some());
    }

    #[test]
    fn capture_stage_freeze_black_and_transition() {
        let ctx = Context::default();
        let mut app = Console::new(&ctx);
        app.toggle_plates();
        app.cue(1);
        app.hall.split = true;
        app.hall.posters = [Some(2), Some(3)];
        let texture =
            |v| crate::media::texture(&ctx, ColorImage::new([16, 9], Color32::from_gray(v)));
        let a = texture(100);
        let b = texture(180);
        app.playout.decks[0].office_frame = Some(a.clone());
        app.take(v_rust::Fx::Cut);
        let layers = painted(&ctx, &app);
        assert_eq!(layers.len(), 3);
        let area = layers.iter().find(|(id, _)| *id == a.id()).unwrap().1;
        assert!((area.width() - 640.).abs() < 1.);
        app.playout.bus.freeze();
        app.pin_program();
        app.playout.decks[1].office_frame = Some(b.clone());
        assert_eq!(painted(&ctx, &app), layers);
        app.playout.bus.black();
        assert!(painted(&ctx, &app).is_empty());
        app.playout.bus.black();
        app.playout.bus.freeze();
        assert!(painted(&ctx, &app).iter().any(|(id, _)| *id == b.id()));
        app.playout.last_take = None;
        app.cue(4);
        app.take(v_rust::Fx::Fade);
        assert_eq!(app.playout.transition.as_ref().unwrap().old.id(), b.id());
        app.emergency();
        assert!(painted(&ctx, &app).is_empty());
    }
}
