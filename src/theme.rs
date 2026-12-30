//! Studio theme in logical points. Semantic color and control metrics.
use eframe::egui::*;
pub const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub const BG: Color32 = rgb(0x171819);
// Idle top tools share the surrounding graphite surface. The transport keys
// live on a different surface and need to stay distinguishable at rest.
pub const TOOL_LABEL: Color32 = rgb(0xc5c8cd);
pub const TOOL_HOVER: Color32 = rgb(0x292b2e);
pub const TOOL_DOWN: Color32 = rgb(0x101113);
pub const PANEL: Color32 = rgb(0x28292e);
pub const SOFT: Color32 = rgb(0x34363b);
pub const TALLY_PGM: Color32 = rgb(0x662f2e);
pub const TALLY_PVW: Color32 = rgb(0x204939);
pub const BORDER: Color32 = rgb(0x393b41);
pub const WHITE: Color32 = rgb(0xe8eaed);
pub const DIM: Color32 = rgb(0xb0b3ba);
pub const GREEN: Color32 = rgb(0x56c987);
pub const RED: Color32 = rgb(0xf36254);
pub const BLUE: Color32 = rgb(0x77afe0);
pub const ACCENT: Color32 = rgb(0x355489);
pub const WELL: Color32 = rgb(0x202126);
pub const RULE: Color32 = rgb(0x0c0d0f);
pub const MID: Color32 = rgb(0x787e88);

pub const WARN: Color32 = rgb(0xf3ac43);
pub const ERROR: Color32 = rgb(0xdc2626);
pub const HOVER: Color32 = rgb(0x3d4047);
// Reserve high luminance for GO. Red and green retain their routing meanings.
pub const ICE: Color32 = rgb(0x9ecff4);
pub const INK: Color32 = rgb(0x101822);
pub const SELECTED: Color32 = rgb(0x294058);
pub const INACTIVE: Color32 = rgb(0x9297a1);
pub const RED_LIGHT: Color32 = rgb(0xffb3a9);
pub const GREEN_LIGHT: Color32 = rgb(0x9ae6bc);
pub const PANIC_WELL: Color32 = rgb(0x402523);
pub const PANIC_EDGE: Color32 = rgb(0x743c36);
pub const AMBER_WELL: Color32 = rgb(0x42351f);
pub const BODY: f32 = 13.;
pub const SMALL: f32 = 12.;
pub const CAPTION: f32 = 11.;
pub const TITLE: f32 = 15.;
pub const ICON: f32 = 16.;
pub const UNIT: f32 = 4.;
pub const CONTROL: f32 = UNIT * 7.;
pub const KEY: f32 = UNIT * 10.;
pub const RADIUS: u8 = 4;
pub const MOTION: f32 = 0.115;
pub const LINE: f32 = 1.;
pub fn apply(style: &mut Style) {
    style.visuals = Visuals::dark();
    let v = &mut style.visuals;
    v.window_fill = PANEL;
    v.panel_fill = WELL;
    v.faint_bg_color = BG;
    v.window_corner_radius = CornerRadius::same(9);
    v.window_shadow = Shadow {
        offset: [0, 6],
        blur: 22,
        spread: 2,
        color: Color32::from_black_alpha(88),
    };
    v.window_stroke = Stroke::new(LINE, rgb(0x454950));
    v.menu_corner_radius = CornerRadius::same(7);
    v.extreme_bg_color = BG;
    v.widgets.inactive.bg_fill = SOFT;
    v.widgets.inactive.weak_bg_fill = SOFT;
    v.widgets.hovered.bg_fill = HOVER;
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.active.bg_fill = ACCENT;
    v.widgets.active.weak_bg_fill = ACCENT;
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(LINE, WHITE);
    v.warn_fg_color = WARN;
    v.error_fg_color = ERROR;
    v.override_text_color = Some(WHITE);
    for s in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        s.corner_radius = CornerRadius::same(RADIUS);
        s.expansion = 0.;
    }
    style.animation_time = MOTION;
    style.spacing.window_margin = Margin::same(12);
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.button_padding = vec2(8., 4.);
    style.spacing.interact_size.y = CONTROL;
    style.spacing.icon_width = ICON;
    style.spacing.item_spacing = vec2(8., UNIT);
    for (kind, pt) in [
        (TextStyle::Small, CAPTION),
        (TextStyle::Body, BODY),
        (TextStyle::Button, BODY),
        (TextStyle::Heading, TITLE),
    ] {
        style.text_styles.insert(kind, FontId::proportional(pt));
    }
}
