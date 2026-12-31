//! One LED processor input divided into full-height regions. Pixel widths are
//! relative to the configured processor raster, never to the operator's DPI.
use crate::{Console, display::Fit, media::Kind, text::tr};
use eframe::egui::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub struct Layout {
    pub split: bool,
    pub width: u32,
    pub sides: [u32; 2],
    pub posters: [Option<usize>; 2],
    pub crop: bool,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            split: false,
            width: 1920,
            sides: [320, 320],
            posters: [None; 2],
            crop: false,
        }
    }
}
impl Layout {
    pub fn remap(mut self, mut f: impl FnMut(usize) -> Option<usize>) -> Self {
        self.posters = self.posters.map(|v| v.and_then(&mut f));
        if !self.valid() {
            return Self::default();
        }
        self
    }
    fn valid(&self) -> bool {
        (3..=65536).contains(&self.width)
            && self.sides.iter().all(|&x| x > 0 && x < self.width)
            && self.sides[0] + self.sides[1] < self.width
    }
    fn regions(self, r: Rect) -> [Rect; 3] {
        let px = r.width() / self.width as f32;
        let a = r.left() + self.sides[0] as f32 * px;
        let b = r.right() - self.sides[1] as f32 * px;
        [
            Rect::from_min_max(r.min, pos2(a, r.bottom())),
            Rect::from_min_max(pos2(a, r.top()), pos2(b, r.bottom())),
            Rect::from_min_max(pos2(b, r.top()), r.max),
        ]
    }
}
pub struct Frame {
    layout: Layout,
    images: [Option<TextureHandle>; 2],
}
impl Frame {
    pub fn paint(&self, p: &Painter, canvas: Rect) -> Rect {
        if !self.layout.split {
            return canvas;
        }
        let [left, center, right] = self.layout.regions(canvas);
        for (tex, r) in self.images.iter().zip([left, right]) {
            if let Some(t) = tex {
                let fit = if self.layout.crop {
                    Fit::Fill
                } else {
                    Fit::Contain
                };
                fit.paint(p, r, t, "", 1., t.size_vec2() / t.size_vec2().y.max(1.));
            }
        }
        center
    }
}
impl Console {
    pub fn stage_frame(&self) -> Frame {
        let layout = self.hall;
        let images = layout.posters.map(|id| {
            if !layout.split {
                return None;
            }
            let id = id?;
            self.catalog
                .loaded()
                .iter()
                .find(|s| s.id == id && s.kind == Kind::Still && s.pages.is_none())?
                .poster
                .clone()
        });
        Frame { layout, images }
    }
    pub fn stage_settings(&mut self, ui: &mut Ui) {
        let mut draft = self.hall_draft.unwrap_or(self.hall);
        crate::widgets::panel_title(
            ui,
            crate::glyph::Icon::Screen,
            tr("舞台分区 · 单路 LED 信号", "Stage · single LED feed"),
            crate::widgets::BLUE,
        );
        ui.small(tr(
            "先按 LED 处理器设置画布比例。输入整幅画布宽度及左右海报宽度，单位为像素。",
            "Match the processor aspect first. Enter the total and side widths in pixels.",
        ));
        ui.checkbox(
            &mut draft.split,
            tr(
                "左海报 + 主节目 + 右海报",
                "Left poster + program + right poster",
            ),
        );
        ui.horizontal(|ui| {
            ui.label(tr("总宽", "Width"));
            ui.add(DragValue::new(&mut draft.width).range(3..=65536));
            if self.studio.stage_pixels.x > 0.
                && ui.button(tr("读取输出宽度", "Use output width")).clicked()
            {
                draft.width = self.studio.stage_pixels.x.round() as u32;
            }
        });
        for (i, label) in [tr("左", "Left"), tr("右", "Right")]
            .into_iter()
            .enumerate()
        {
            ui.horizontal(|ui| {
                ui.label(label);
                ui.add(DragValue::new(&mut draft.sides[i]).range(1..=65535));
                let id = &mut draft.posters[i];
                let name = id
                    .and_then(|n| self.catalog.loaded().iter().find(|s| s.id == n))
                    .map(|s| s.name.as_str())
                    .unwrap_or(tr("黑色", "Black"));
                ComboBox::from_id_salt(("poster", i))
                    .width(212.)
                    .selected_text(name)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(id, None, tr("黑色", "Black"));
                        for s in self.catalog.loaded().iter().filter(|s| {
                            s.kind == Kind::Still
                                && s.pages.is_none()
                                && (s.poster.is_some() || self.catalog.thumbnail(s.id).is_some())
                                && !s.offline
                                && s.path.is_some()
                        }) {
                            ui.selectable_value(id, Some(s.id), &s.name);
                        }
                    });
            });
        }
        ui.checkbox(
            &mut draft.crop,
            tr("等比铺满海报并裁边", "Crop posters to fill"),
        );
        if draft.valid() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::hover());
            if draft.split {
                for (i, zone) in draft.regions(r).into_iter().enumerate() {
                    ui.painter().rect_filled(
                        zone.shrink(1.),
                        3.,
                        if i == 1 {
                            Color32::from_rgb(29, 102, 86)
                        } else {
                            Color32::from_rgb(50, 74, 109)
                        },
                    );
                    if zone.width() > 38. {
                        ui.painter().text(
                            zone.center(),
                            Align2::CENTER_CENTER,
                            format!("{:.0}", zone.width() * draft.width as f32 / r.width()),
                            FontId::proportional(13.),
                            Color32::WHITE,
                        );
                    }
                }
            } else {
                ui.painter()
                    .rect_filled(r, 3., Color32::from_rgb(29, 102, 86));
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    tr("整屏节目", "Full program"),
                    FontId::proportional(14.),
                    Color32::WHITE,
                );
            }
        } else {
            ui.colored_label(
                Color32::LIGHT_RED,
                tr(
                    "耳屏宽度之和必须小于总宽",
                    "Side widths must leave room for program",
                ),
            );
        }
        let full = !draft.split
            || draft
                .posters
                .into_iter()
                .flatten()
                .all(|id| self.catalog.online(id).is_some_and(|s| s.poster.is_some()));
        if !full {
            ui.small(tr(
                "等待耳屏原图，离线素材请重新定位",
                "Waiting for full-size posters. Relink offline files.",
            ));
        }
        let safe = !self.playout.bus.locked()
            && !self.playout.bus.still()
            && self.playout.transition.is_none()
            && self.playout.manual == 0.
            && self.office.session.is_none()
            && !self.office.alarm;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    safe && draft.valid() && full,
                    Button::new(tr("应用到舞台", "Apply to stage")),
                )
                .clicked()
            {
                self.hall = draft;
            }
            if ui
                .add_enabled(safe, Button::new(tr("恢复整屏", "Full stage")))
                .clicked()
            {
                self.hall.split = false;
                draft = self.hall;
            }
            if ui.button(tr("撤销未应用编辑", "Revert edits")).clicked() {
                draft = self.hall;
            }
        });
        ui.small(tr(
            "只作用于节目输出。Office 直出和预览直出会绕过分区。",
            "Program only. Direct Office and preview feeds bypass regions.",
        ));
        self.hall_draft = (draft != self.hall).then_some(draft);
    }
}
#[test]
fn pixel_mapping_and_invalid_files() {
    let l = Layout {
        width: 1920,
        sides: [256, 384],
        split: true,
        ..Default::default()
    };
    let [a, b, c] = l.regions(Rect::from_min_size(pos2(12., 3.), vec2(960., 540.)));
    assert_eq!([a.width(), b.width(), c.width()], [128., 640., 192.]);
    assert_eq!(a.right(), b.left());
    assert_eq!(b.right(), c.left());
    assert_eq!(
        Layout {
            sides: [u32::MAX, 1],
            ..l
        }
        .remap(Some),
        Layout::default()
    );
}

#[test]
fn poster_layout_survives_id_reassignment() {
    let original = Layout {
        split: true,
        posters: [Some(8), Some(6)],
        ..Default::default()
    };
    let source = [6, 8];
    let stored = original.remap(|id| source.iter().position(|&n| n == id));
    let saved = serde_json::to_string(&stored).unwrap();
    let restored: Layout = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        restored.remap(|n| [17, 19].get(n).copied()).posters,
        [Some(19), Some(17)]
    );
}
