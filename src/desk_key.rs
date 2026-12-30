//! Shared key faces for the on-air controls. Hit boxes never move on press.
use crate::{
    glyph::{self, Icon},
    widgets::*,
};
use eframe::egui::*;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Tone {
    Key,
    Go,
    Chosen,
    Preview,
    Program,
    Check,
    Panic,
    Latched,
}

impl Tone {
    fn colors(self) -> (Color32, Color32) {
        match self {
            Self::Key => (SOFT, WHITE),
            Self::Go => (ICE, INK),
            Self::Chosen => (SELECTED, ICE),
            Self::Preview => (TALLY_PVW, GREEN_LIGHT),
            Self::Program => (TALLY_PGM, RED_LIGHT),
            Self::Check => (AMBER_WELL, WARN),
            Self::Panic => (PANIC_WELL, RED_LIGHT),
            Self::Latched => (RED, INK),
        }
    }
}

pub(crate) struct DeskKey<'a> {
    pub icon: Option<Icon>,
    pub label: &'a str,
    pub shortcut: &'a str,
    pub tone: Tone,
    pub enabled: bool,
    pub align_left: bool,
}

impl<'a> DeskKey<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            icon: None,
            label,
            shortcut: "",
            tone: Tone::Key,
            enabled: true,
            align_left: false,
        }
    }
    pub fn show(&self, ui: &mut Ui, r: Rect, id: impl std::hash::Hash) -> Response {
        let enabled = self.enabled && ui.is_enabled();
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let res = ui.interact(r, ui.make_persistent_id(("desk-key", id)), sense);
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, self.label));
        let (mut bg, mut fg) = self.tone.colors();
        let hot = enabled && res.hovered();
        let down = enabled && res.is_pointer_button_down_on();
        let bright = matches!(self.tone, Tone::Go | Tone::Latched);
        if !enabled {
            bg = if self.tone == Tone::Program {
                PANIC_WELL
            } else {
                WELL
            };
            fg = if self.tone == Tone::Program {
                RED_LIGHT
            } else {
                INACTIVE
            };
        } else if down {
            bg = bg.lerp_to_gamma(BLACK, 0.19);
        } else if hot {
            bg = bg.lerp_to_gamma(WHITE, if bright { 0.24 } else { 0.10 });
        }
        fill(ui, r, RADIUS, bg);
        if enabled && res.has_focus() {
            edge(ui, r, RADIUS, if bright { WHITE } else { BLUE });
        } else if self.tone == Tone::Panic {
            edge(ui, r, RADIUS, PANIC_EDGE);
        }
        let face = r.translate(vec2(0., if down { 1. } else { 0. }));
        let cy = face.center().y;
        let key = self.shortcut;
        let mut title = face.shrink2(vec2(4., 0.));
        let show_key = !key.is_empty() && key.len() <= 3 && face.width() >= 96.;
        let size = if face.height() < 28. || (self.icon.is_none() && face.width() < 61.) {
            SMALL
        } else if face.height() < 36. {
            BODY
        } else {
            14.
        };
        if show_key {
            let ink = if bright && enabled {
                INK
            } else if self.tone == Tone::Panic {
                RED_LIGHT
            } else if enabled {
                DIM
            } else {
                INACTIVE
            };
            let cap = Rect::from_center_size(pos2(face.right() - 21., cy), vec2(29., 17.));
            fill(
                ui,
                cap,
                3,
                if bright && enabled {
                    Color32::from_black_alpha(24)
                } else {
                    Color32::from_black_alpha(48)
                },
            );
            center(ui, cap, key, CAPTION, ink);
            title.max.x = cap.left() - 3.;
        }
        if let Some(ic) = self.icon {
            let start = if self.align_left {
                face.left() + 10.
            } else if show_key {
                face.left() + 6.
            } else {
                let span = text_width(ui, self.label, size) + 22.;
                (title.center().x - span / 2.).max(title.left())
            };
            glyph::draw(ui, ic, pos2(start + 8., cy), ICON, fg);
            title.min.x = start + 22.;
            fitted(ui, title, self.label, size, fg, Align2::LEFT_CENTER);
        } else {
            center(ui, face, self.label, size, fg);
        }
        if enabled {
            res.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            res
        }
    }
}

pub(crate) fn picker(ui: &mut Ui, area: Rect, kind: &'static str, tip: &str) -> (Response, Id) {
    let resp = ui
        .interact(
            area,
            ui.make_persistent_id(("picker", kind)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip);
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::ComboBox, ui.is_enabled(), tip));
    let id = resp.id.with("options");
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    let open = ui.memory(|m| m.is_popup_open(id));
    fill(
        ui,
        area,
        RADIUS,
        if open {
            SELECTED
        } else if resp.is_pointer_button_down_on() {
            BG
        } else if resp.hovered() {
            HOVER
        } else {
            SOFT
        },
    );
    if resp.has_focus() {
        edge(ui, area, RADIUS, BLUE);
    }
    let p = area.center();
    let dy = if open { -2. } else { 2. };
    ui.painter().add(Shape::line(
        vec![p + vec2(-4., -dy), p + vec2(0., dy), p + vec2(4., -dy)],
        Stroke::new(1.6_f32, if open { ICE } else { WHITE }),
    ));
    (resp, id)
}
