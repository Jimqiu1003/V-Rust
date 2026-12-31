//! Panel geometry is expressed in logical points. Preserve picture aspect inside monitors.
use crate::widgets::rect;
use eframe::egui::{CursorIcon, Id, Rect, Sense, Ui};
#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub hide_mix: bool,
    pub inspect: bool,
    height: Option<f32>,
    mix: Option<f32>,
    split: Option<f32>,
}
pub fn workspace_zoom(available: eframe::egui::Vec2) -> f32 {
    (available.x / 780.).min(available.y / 490.).clamp(0.65, 1.)
}
// Only the pointer carries the resize affordance, never the pane edge.
fn resize_cursor(ui: &Ui, pos: eframe::egui::Pos2, horizontal: bool) {
    use eframe::egui::{Color32, Shape, Stroke, vec2};
    ui.ctx().set_cursor_icon(CursorIcon::None);
    let painter = ui.ctx().debug_painter();
    let at = |x: f32, y: f32| pos + if horizontal { vec2(y, x) } else { vec2(x, y) };
    for (width, color) in [
        (3.2_f32, Color32::from_black_alpha(215)),
        (1.45, Color32::WHITE),
    ] {
        for sign in [-1., 1.] {
            let stroke = Stroke::new(width, color);
            painter.line_segment([at(-7., sign * 1.6), at(7., sign * 1.6)], stroke);
            painter.line_segment([at(0., sign * 2.), at(0., sign * 7.)], stroke);
            painter.add(Shape::convex_polygon(
                vec![at(-3.3, sign * 6.), at(3.3, sign * 6.), at(0., sign * 9.5)],
                color,
                if width > 2. {
                    Stroke::new(1.35_f32, color)
                } else {
                    Stroke::NONE
                },
            ));
        }
    }
}
impl crate::Console {
    pub fn preset(&mut self, n: usize) {
        self.workspace = Workspace {
            hide_mix: n == 2,
            height: match n {
                1 => Some(0.48),
                2 => Some(0.54),
                _ => None,
            },
            ..Default::default()
        };
        self.library.sheet_view = n == 1;
        self.library.rows = n == 2;
        self.zoomed = None;
    }
}
impl Workspace {
    pub fn handles(&mut self, ui: &mut Ui, d: &Layout, w: f32, h: f32) {
        let side = d.mixer.top() < d.pool.top();
        let body = if side { d.mixer.left() - 1. } else { w };
        let space = d.preview.width() + d.program.width();
        let handle =
            |n: u8, r: Rect, vertical: bool, ratio: &mut Option<f32>, offset: f32, span: f32| {
                let id = Id::new(("split", n));
                let res = ui.interact(r, id, Sense::click_and_drag());
                if (res.hovered() || res.dragged())
                    && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
                {
                    resize_cursor(ui, pos, vertical);
                }
                if res.double_clicked() {
                    *ratio = None;
                    ui.ctx().request_repaint();
                } else if (res.dragged() || res.drag_stopped())
                    && let Some(p) = res
                        .interact_pointer_pos()
                        .or_else(|| ui.input(|i| i.pointer.latest_pos()))
                {
                    let v = if vertical { p.x } else { p.y };
                    *ratio = Some(((v - offset) / span).clamp(0., 1.));
                    ui.ctx().request_repaint();
                }
            };
        handle(
            0,
            rect(0., d.pool.top() - 5., body, 9.),
            false,
            &mut self.height,
            0.,
            h,
        );
        if d.mix_visible {
            handle(
                1,
                rect(
                    d.mixer.left() - 5.,
                    d.mixer.top() + 4.,
                    9.,
                    d.mixer.height() - 4.,
                ),
                true,
                &mut self.mix,
                w,
                -w,
            );
        }
        handle(
            2,
            rect(
                d.preview.right() - 4.,
                d.preview.top(),
                9.,
                d.preview.height() - 5.,
            ),
            true,
            &mut self.split,
            0.,
            space,
        );
        if !d.horizontal {
            handle(
                3,
                rect(
                    d.program.left() - 5.,
                    d.program.top(),
                    9.,
                    d.program.height() - 5.,
                ),
                true,
                &mut self.split,
                d.program.left() - d.preview.right(),
                space,
            );
        }
    }
}

pub struct Layout {
    pub preview: Rect,
    pub program: Rect,
    pub keys: Rect,
    pub pool: Rect,
    pub inspector: Option<Rect>,
    pub mix_visible: bool,
    pub mixer: Rect,
    pub horizontal: bool,
}
/// Keep the same top inset for rendering, hit testing and the panel splitters.
pub(crate) fn header_height(width: f32) -> f32 {
    if width < 1100. { 60. } else { 35. }
}

impl Layout {
    pub fn new(w: f32, h: f32, ws: Workspace) -> Self {
        let y = header_height(w);
        let end = h - 29.;
        let side = w / h > 2.06 && w >= 1380. && !ws.hide_mix;
        let horizontal = w < 980. || h < 626. || h > w * 0.94;
        let mw = if side {
            (w * 0.184).clamp(298., 422.)
        } else {
            (w * 0.23).clamp(252., 380.)
        }
        .round();
        let mw = ws.mix.map_or(mw, |f| {
            (w * f).round().clamp(
                if side { 298. } else { 252. },
                (w - if side { 981. } else { 522. }).min(580.),
            )
        });
        let body = if side { w - mw - 1. } else { w };
        let extra = if horizontal { 51. } else { 0. };
        let gap = if horizontal {
            1.
        } else {
            (body * 0.111).clamp(133., 178.).round() + 2.
        };
        let width = ((body - gap) * 0.5).floor();
        let bin_h = if side {
            161.
        } else if h < 590. {
            158.
        } else {
            (h * 0.32).clamp(205., 286.)
        };
        let ideal = (width - 20.) * 9. / 16. + 102.;
        let limit = end - y - bin_h - extra - 1.;
        let height = ideal.min(limit).min(h * 0.585).round();
        let height = ws.height.map_or(height, |f| {
            (h * f - y - extra - 1.)
                .round()
                .clamp(if horizontal { 148. } else { 300. }, end - y - extra - 159.)
        });
        let lw = ws.split.map_or(width, |f| {
            (2. * width * f).round().clamp(348., 2. * width - 348.)
        });
        let preview = rect(0., y, lw, height);
        let program = rect(body - 2. * width + lw, y, 2. * width - lw, height);
        let keys = if horizontal {
            rect(0., y + height + 1., body, 50.)
        } else {
            rect(lw + 1., y, body - width * 2. - 2., height)
        };
        let bottom = y + height + extra + 1.;
        let mix_visible = !ws.hide_mix && (!ws.inspect || w - mw >= 799.);
        let mx = if mix_visible { w - mw } else { w + 1. };
        let iw = if ws.inspect {
            (mx - 522.).clamp(250., 300.)
        } else {
            0.
        };
        let inspector = ws
            .inspect
            .then(|| rect(mx - iw, bottom, iw - 1., end - bottom));
        let pool = rect(0., bottom, mx - iw - 1., end - bottom);
        let my = if side { y } else { bottom };
        let mixer = rect(w - mw, my, mw, end - my);
        Self {
            preview,
            program,
            keys,
            pool,
            inspector,
            mix_visible,
            mixer,
            horizontal,
        }
    }
}
#[test]
fn panels_fit_and_do_not_intersect() {
    for w in (780..=3440).step_by(13) {
        for h in (490..=2160).step_by(23) {
            let (w, h) = (w as f32, h as f32);
            for ws in [
                Workspace::default(),
                Workspace {
                    hide_mix: false,
                    inspect: false,
                    height: Some(0.),
                    mix: Some(0.),
                    split: Some(0.),
                },
                Workspace {
                    hide_mix: false,
                    inspect: false,
                    height: Some(1.),
                    mix: Some(1.),
                    split: Some(1.),
                },
            ] {
                let d = Layout::new(w, h, ws);
                assert!(d.preview.width() >= 348. && d.program.width() >= 348.);
                let panels = [d.preview, d.program, d.keys, d.pool, d.mixer];
                assert!(d.mixer.width() >= 252. && d.mixer.height() >= 157.);
                assert!(d.pool.width() >= 520. && d.pool.height() >= 157.);
                assert!(d.horizontal || d.keys.height() >= 300.);
                for (i, r) in panels.iter().enumerate() {
                    assert!(r.is_positive() && rect(0., 0., w, h).contains_rect(*r));
                    for other in &panels[..i] {
                        assert!(!r.intersects(*other));
                    }
                }
            }
        }
    }
}
