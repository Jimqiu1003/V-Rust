//! Media pool, with compact thumbnails and a sortable running order.
use crate::{
    Console, Dialog, Kind,
    glyph::{Icon::*, draw, tool},
    widgets::*,
};
use eframe::egui::*;
pub struct View {
    pub search: String,
    pub filter: usize,
    pub rows: bool,
    pub density: f32,
    pub sheet_view: bool,
}
impl Default for View {
    fn default() -> Self {
        Self {
            search: String::new(),
            filter: 0,
            rows: false,
            density: 194.,
            sheet_view: false,
        }
    }
}
impl Console {
    fn pool_tools(&mut self, ui: &mut Ui, r: Rect) {
        let (x, y, w) = (r.left(), r.top(), r.width());
        let narrow = w < 750.;
        let scale = w >= 915.;
        let mut at = x + 8.;
        let tabs = [
            (
                rect(at, y + 4., 44., CONTROL),
                crate::text::pl_media(self.prefs.lang),
                !self.library.sheet_view,
            ),
            (
                rect(at + 46., y + 4., 52., CONTROL),
                crate::text::pl_sheet(self.prefs.lang),
                self.library.sheet_view,
            ),
        ];
        for (index, (tab, label, active)) in tabs.into_iter().enumerate() {
            if button(
                ui,
                tab,
                label,
                if active { BORDER } else { BG },
                if active { WHITE } else { DIM },
                BODY,
            ) {
                self.library.sheet_view = index == 1;
            }
        }
        at += 106.;
        if self.library.sheet_view {
            left(
                ui,
                rect(at + 10., y, w - 240., 34.),
                format!(
                    "{}   {} / {}    {}",
                    crate::text::tr("执行节目单", "Cue GO"),
                    (self.sheet.armed + 1).min(self.sheet.cues.len()),
                    self.sheet.cues.len(),
                    crate::text::tr("双击编辑", "Double-click to edit")
                ),
                SMALL,
                WHITE,
            );
            if button(
                ui,
                rect(x + w - 116., y + 4., 108., CONTROL),
                crate::text::tr("彩排检查", "Preflight"),
                PANEL,
                DIM,
                SMALL,
            ) {
                self.preflight(ui.ctx());
            }
            return;
        }
        for (icon, name, tip) in [
            (
                Import,
                if narrow {
                    crate::text::tr("添加", "Add")
                } else {
                    crate::text::pl_add(self.prefs.lang)
                },
                crate::text::pl_import(self.prefs.lang),
            ),
            (
                Title,
                crate::text::pl_title(self.prefs.lang),
                crate::text::pl_add_title(self.prefs.lang),
            ),
        ] {
            let width = text_width(ui, name, BODY) + if narrow { 12. } else { 40. };
            let area = rect(at, y + 4., width, CONTROL);
            let clicked = if narrow {
                button(ui, area, name, BG, DIM, BODY)
            } else {
                tool(ui, area, icon, name, tip, DIM)
            };
            if clicked {
                if matches!(icon, Import) {
                    self.jobs.pick(ui.ctx(), self.prefs.lang);
                } else {
                    self.dialog = Dialog::Title;
                }
            }
            at += width;
        }
        at += 8.;
        let names = [
            crate::text::pl_all(self.prefs.lang),
            crate::text::pl_video(self.prefs.lang),
            crate::text::pl_image(self.prefs.lang),
            crate::text::pl_audio(self.prefs.lang),
            crate::text::pl_builtin(self.prefs.lang),
            crate::text::pl_document(self.prefs.lang),
            crate::text::pl_title(self.prefs.lang),
            crate::text::pl_camera(self.prefs.lang),
        ];
        ui.scope_builder(
            UiBuilder::new().max_rect(rect(at, y + 5., 180., 26.)),
            |ui| {
                ui.horizontal(|ui| {
                    ComboBox::from_id_salt("filter")
                        .width(78.)
                        .selected_text(names[self.library.filter])
                        .show_ui(ui, |ui| {
                            for (i, name) in names.iter().enumerate() {
                                ui.selectable_value(&mut self.library.filter, i, *name);
                            }
                        });
                    ui.add_enabled_ui(self.jobs.busy == 0, |ui| {
                        ui.menu_button(crate::text::pl_sort(self.prefs.lang), |ui| {
                            menu_layout(ui, 222.);
                            ui.small(crate::text::pl_sort_hint(self.prefs.lang));
                            ui.separator();
                            for (i, n) in [
                                crate::text::pl_name(self.prefs.lang),
                                crate::text::pl_type(self.prefs.lang),
                                crate::text::pl_id(self.prefs.lang),
                            ]
                            .iter()
                            .enumerate()
                            {
                                if menu_row(ui, [List, Grid, Pool][i], n, WHITE).clicked() {
                                    if self.catalog.sort(i, self.prefs.lang) {
                                        self.project.mark_edited();
                                    }
                                    ui.close_menu();
                                }
                            }
                        });
                    });
                });
            },
        );
        at += 142.;
        let end = r.right() - if scale { 197. } else { 85. };
        let sw = (end - at - 10.).clamp(82., 222.);
        let sx = end - sw;
        fill(ui, rect(sx, y + 5., sw, 25.), 7, BG);
        draw(ui, Search, pos2(sx + 14., y + 17.), 14., MID);
        ui.put(
            rect(sx + 25., y + 6., sw - 30., 23.),
            TextEdit::singleline(&mut self.library.search)
                .id(Id::new("search"))
                .frame(false)
                .font(FontId::proportional(12.))
                .hint_text(crate::text::pl_search(self.prefs.lang))
                .desired_width(sw - 30.)
                .margin(Margin::symmetric(1, 4)),
        );
        if scale {
            let bar = rect(r.right() - 178., y + 16., 84., 3.);
            fill(ui, bar, 2, RULE);
            let res = hit(ui, bar.expand(8.), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::ResizeHorizontal);
            if (res.clicked() || res.dragged())
                && let Some(p) = res.interact_pointer_pos()
            {
                self.library.density =
                    172. + ((p.x - bar.left()) / bar.width()).clamp(0., 1.) * 124.;
                self.library.rows = false;
            }
            ui.painter().circle_filled(
                pos2(
                    bar.left() + (self.library.density - 172.) / 124. * bar.width(),
                    bar.center().y,
                ),
                5.,
                DIM,
            );
        }
        let bx = r.right() - 76.;
        fill(ui, rect(bx, y + 4., 68., 27.), 7, BG);
        fill(
            ui,
            rect(
                bx + if self.library.rows { 34. } else { 2. },
                y + 6.,
                32.,
                23.,
            ),
            5,
            BORDER,
        );
        for (i, ic) in [Grid, List].into_iter().enumerate() {
            let row = i == 1;
            if tool(
                ui,
                rect(bx + 2. + i as f32 * 32., y + 5., 32., 25.),
                ic,
                "",
                if row {
                    crate::text::pl_list(self.prefs.lang)
                } else {
                    crate::text::pl_grid(self.prefs.lang)
                },
                if self.library.rows == row { WHITE } else { MID },
            ) {
                self.library.rows = row;
            }
        }
    }
    pub fn inputs(&mut self, ui: &mut Ui, r: Rect) {
        let (x, y, w) = (r.left(), r.top(), r.width());
        fill(ui, r, 0, WELL);
        fill(ui, rect(x, y, w, 36.), 0, PANEL);
        rule(ui, x, y + 35., w, 1.);
        self.jobs.visible_pending.clear();
        self.pool_tools(ui, r);
        if self.library.sheet_view {
            self.sheet_panel(ui, rect(x + 2., y + 40., w - 4., r.height() - 44.));
            return;
        }
        let area = rect(x + 12., y + 44., w - 20., r.height() - 48.);
        let query = self.library.search.to_lowercase();
        let mut quick = None;
        let mut select = None;
        let (mut action, mut remove, mut reorder) = (None, None, None);
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let columns = if self.library.rows {
                        1
                    } else {
                        ((area.width() - 6.)
                            / self.library.density.max(self.minimum_tile_width(ui)))
                        .floor()
                        .max(1.) as usize
                    };
                    let cw = (area.width() - 6.) / columns as f32;
                    let ch = if self.library.rows {
                        39.
                    } else {
                        ((cw - 26.) * 9. / 16. + 79.).min(area.height().max(116.))
                    };
                    let short = ch < 145.;
                    let mut n = 0_usize;
                    let start = ui.cursor().min;
                    // Pending entries have no Source and can never be taken to air.
                    for (idx, (id, source)) in self.catalog.slots().enumerate() {
                        let Some(s) = source else {
                            let path = &self.jobs.pending[&id];
                            let name = path.file_stem().unwrap_or_default().to_string_lossy();
                            let ext = path
                                .extension()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_ascii_lowercase();
                            let ty = match ext.as_str() {
                                "ppt" | "pptx" | "pps" | "ppsx" | "pptm" | "ppsm" | "dps"
                                | "dpt" | "key" | "potx" | "potm" | "html" | "htm" | "pdf"
                                | "odp" => 5,
                                "jpg" | "jpeg" | "png" | "webp" | "bmp" | "avif" | "tif"
                                | "tiff" | "jfif" => 2,
                                "mp3" | "aac" | "m4a" | "flac" | "wav" | "opus" | "ogg" | "aif"
                                | "aiff" | "wma" | "mka" | "ac3" => 3,
                                _ => 1,
                            };
                            if (self.library.filter != 0 && self.library.filter != ty)
                                || (!query.is_empty() && !name.to_lowercase().contains(&query))
                            {
                                continue;
                            }
                            let x = start.x + (n % columns) as f32 * cw;
                            let y = start.y + (n / columns) as f32 * ch;
                            n += 1;
                            let tile = rect(x, y, cw - 4., ch - 1.);
                            if !ui.is_rect_visible(tile) {
                                continue;
                            }
                            self.jobs.visible_pending.push(id);
                            let response = ui
                                .interact(tile, ui.id().with(("load", id)), Sense::click())
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(crate::text::tr(
                                    "点击优先加载，完成后手动预监",
                                    "Click to load first, then preview manually",
                                ));
                            if response.clicked() {
                                self.jobs.priority = Some(id);
                            }
                            let priority = self.jobs.priority == Some(id);
                            let status = if !self.jobs.queued(id) {
                                crate::text::tr("加载中", "Loading")
                            } else if priority {
                                crate::text::tr("优先加载", "Prioritized")
                            } else {
                                crate::text::tr("等待加载", "Queued")
                            };
                            fill(ui, tile, 3, WELL);
                            edge(
                                ui,
                                tile,
                                3,
                                if priority || response.hovered() {
                                    BLUE
                                } else {
                                    RULE
                                },
                            );
                            if self.library.rows {
                                left(ui, tile.shrink2(vec2(10., 0.)), status, SMALL, BLUE);
                                left(ui, rect(x + 110., y, cw - 132., ch), name, SMALL, DIM);
                            } else {
                                center(ui, tile.translate(vec2(0., -12.)), status, SMALL, BLUE);
                                center(
                                    ui,
                                    tile.shrink(6.).translate(vec2(0., 12.)),
                                    name,
                                    SMALL,
                                    DIM,
                                );
                            }
                            continue;
                        };
                        if (!query.is_empty() && !s.name.to_lowercase().contains(&query))
                            || !match self.library.filter {
                                1 => {
                                    s.label(self.prefs.lang)
                                        == crate::text::pl_video(self.prefs.lang)
                                }
                                5 => s.pages.is_some(),
                                6 => !s.caption.is_empty(),
                                7 => s.camera,
                                2 => {
                                    s.label(self.prefs.lang)
                                        == crate::text::pl_image(self.prefs.lang)
                                }
                                3 => s.kind == Kind::Music,
                                4 => s.id < 5,
                                _ => true,
                            }
                        {
                            continue;
                        }
                        let x = start.x + (n % columns) as f32 * cw;
                        let y = start.y + (n / columns) as f32 * ch;
                        n += 1;
                        let tile = rect(x, y, cw - 4., ch - 1.);
                        if !ui.is_rect_visible(tile) {
                            continue;
                        }
                        let (color, tag) = if s.offline {
                            (RED, crate::text::tr("离线", "OFF"))
                        } else if self.playout.bus.program == s.id
                            && self.playout.bus.preview == s.id
                        {
                            (RED, crate::text::tr("节目+预监", "PGM+PVW"))
                        } else if self.playout.bus.program == s.id {
                            (RED, crate::text::tr("节目", "PGM"))
                        } else if self.playout.bus.preview == s.id {
                            (GREEN, crate::text::tr("预监", "PVW"))
                        } else if self.playout.pending_music == Some(s.id) {
                            (BLUE, "CUE")
                        } else if self.playout.decks[2].id == s.id && s.kind == Kind::Music {
                            (BLUE, crate::text::tr("音乐", "BGM"))
                        } else {
                            (DIM, "")
                        };
                        let res = ui
                            .interact(
                                if self.library.rows {
                                    Rect::from_min_max(tile.min, tile.max - vec2(62., 0.))
                                } else {
                                    Rect::from_min_max(tile.min, tile.max - vec2(0., 51.))
                                },
                                ui.id().with(s.id),
                                Sense::click_and_drag(),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        res.clone().on_hover_ui(|ui| {
                            ui.label(&s.name);
                            ui.weak(crate::text::tr(
                                "双击打开输入设置 · 右键查看更多操作",
                                "Double-click for input settings · Right-click for more",
                            ));
                        });
                        res.dnd_set_drag_payload(s.id);
                        if let Some(from) = res.dnd_release_payload::<usize>() {
                            reorder = Some((*from, s.id));
                        }
                        if res.double_clicked() {
                            quick = Some((s.id, crate::controls::Action::Settings));
                        } else if res.clicked() {
                            if ui.input(|i| i.modifiers.command) {
                                select = Some(s.id);
                            } else {
                                action = Some(s.id);
                            }
                        }
                        res.context_menu(|ui| {
                            menu_layout(ui, 254.);
                            ui.add(Label::new(RichText::new(&s.name).strong()).truncate())
                                .on_hover_text(&s.name);
                            if s.offline
                                && menu_row(
                                    ui,
                                    Folder,
                                    crate::text::tr("重新定位…", "Relink…"),
                                    WARN,
                                )
                                .clicked()
                            {
                                let id = s.id;
                                self.jobs.run(ui.ctx(), move || {
                                    Some(crate::project::Event::Relink(
                                        id,
                                        rfd::FileDialog::new().pick_file()?,
                                    ))
                                });
                                ui.close_menu();
                            }
                            if let Some(path) = &s.path {
                                ui.add(
                                    Label::new(
                                        RichText::new(path.display().to_string())
                                            .small()
                                            .color(DIM),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(path.display().to_string());
                            }
                            ui.separator();
                            if s.pages.is_some() && self.catalog.is_online(s.id) {
                                for (forward, label) in [
                                    (false, crate::text::tr("上一页", "Previous page")),
                                    (true, crate::text::tr("下一页", "Next page")),
                                ] {
                                    if menu_row(
                                        ui,
                                        if forward { Right } else { Left },
                                        label,
                                        WHITE,
                                    )
                                    .on_hover_text(if self.playout.bus.program == s.id {
                                        crate::text::ctl_page_next(self.prefs.lang)
                                    } else {
                                        crate::text::ctl_page_preview(self.prefs.lang)
                                    })
                                    .clicked()
                                    {
                                        quick =
                                            Some((s.id, crate::controls::Action::Page(forward)));
                                        ui.close_menu();
                                    }
                                }
                            }
                            if s.kind != Kind::Music
                                && !s.camera
                                && self.catalog.is_online(s.id)
                                && menu_row(
                                    ui,
                                    List,
                                    crate::text::tr("加入节目单", "Queue input"),
                                    WHITE,
                                )
                                .clicked()
                            {
                                quick = Some((s.id, crate::controls::Action::Append));
                                ui.close_menu();
                            }
                            if menu_row(
                                ui,
                                Sliders,
                                crate::text::ctl_input_settings(self.prefs.lang),
                                WHITE,
                            )
                            .clicked()
                            {
                                quick = Some((s.id, crate::controls::Action::Settings));
                                ui.close_menu();
                            }
                            if menu_row(ui, Play, crate::text::pl_cue(self.prefs.lang), BLUE)
                                .clicked()
                            {
                                action = Some(s.id);
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui
                                .add_enabled_ui(self.removable(s.id), |ui| {
                                    menu_row(
                                        ui,
                                        Close,
                                        crate::text::pl_remove(self.prefs.lang),
                                        RED,
                                    )
                                })
                                .inner
                                .on_disabled_hover_text(self.remove_block(s.id).unwrap_or_default())
                                .clicked()
                            {
                                remove = Some(s.id);
                                ui.close_menu();
                            }
                        });

                        let frame = if self.library.rows {
                            if res.hovered() {
                                fill(ui, tile, 0, SOFT);
                            }
                            rule(ui, x, tile.bottom(), cw - 8., 1.);
                            left(
                                ui,
                                rect(x + 4., y, 38., ch),
                                format!("{:02}", idx + 1),
                                12.,
                                DIM,
                            );
                            left(ui, rect(x + 116., y, cw - 410., ch), &s.name, BODY, WHITE);
                            left(ui, rect(x + cw - 270., y, 56., ch), tag, SMALL, color);
                            left(
                                ui,
                                rect(x + cw - 204., y, 58., ch),
                                s.label(self.prefs.lang),
                                SMALL,
                                DIM,
                            );
                            if let Some(pages) = &s.pages {
                                right(
                                    ui,
                                    rect(x + cw - 142., y, 76., ch),
                                    crate::text::pl_pages(self.prefs.lang, pages.count),
                                    11.,
                                    WHITE,
                                );
                            } else if s.length > 0. {
                                right(
                                    ui,
                                    rect(x + cw - 142., y, 76., ch),
                                    timecode(s.length),
                                    12.,
                                    DIM,
                                );
                            }
                            {
                                let b = rect(tile.right() - 60., y + 3., 58., ch - 6.);
                                let why = self.remove_block(s.id);
                                let res = if let Some(reason) = why {
                                    hit(ui, b, Sense::hover()).on_hover_text(reason)
                                } else {
                                    hit(ui, b, Sense::click()).on_hover_text(crate::text::tr(
                                        "从工程移除 · 保留原文件",
                                        "Remove from project · keep file",
                                    ))
                                };
                                let (face, col) = feedback(ui, &res, b, DIM, why.is_none());
                                draw(
                                    ui,
                                    Close,
                                    pos2(face.left() + 10., face.center().y),
                                    14.,
                                    col,
                                );
                                center(
                                    ui,
                                    rect(face.left() + 18., face.top(), 40., face.height()),
                                    crate::text::tr("移除", "Remove"),
                                    CAPTION,
                                    col,
                                );
                                if why.is_none() && res.clicked() {
                                    remove = Some(s.id);
                                }
                            }
                            rect(x + 43., y + 3., 56., 31.5)
                        } else {
                            rect(
                                x + 4.,
                                y + 26.,
                                cw - if s.audio { 25. } else { 12. },
                                ch - 79.,
                            )
                        };
                        fill(ui, frame, 2, BLACK);
                        let kind = match s.kind {
                            Kind::Music => Note,
                            Kind::Clip => Video,
                            Kind::Still if !s.caption.is_empty() => Title,
                            _ => Still,
                        };
                        if let Some(tex) = self.playout.decks[..2]
                            .iter()
                            .rev()
                            .find(|d| d.id == s.id)
                            .and_then(|d| d.frame.as_ref())
                            .or_else(|| self.saved_page_texture(s.id))
                            .or_else(|| self.catalog.thumbnail(s.id))
                            .or(s.poster.as_ref())
                        {
                            crate::display::Fit::Contain.paint(
                                ui.painter(),
                                frame,
                                tex,
                                &s.caption,
                                1.,
                                self.studio.relative(s.size),
                            );
                        } else {
                            fill(ui, frame, 0, if s.offline { WELL } else { rgb(0x1b2826) });
                            draw(
                                ui,
                                if s.offline {
                                    Alert
                                } else if s.camera {
                                    Video
                                } else {
                                    kind
                                },
                                frame.center(),
                                frame.height() * 0.42,
                                if s.offline { WARN } else { GREEN },
                            );
                        }
                        if !self.library.rows {
                            let header = rect(frame.left(), y + 3., cw - 12., 23.);
                            let offline = s.offline;
                            let tint = if offline || self.playout.bus.program == s.id {
                                TALLY_PGM
                            } else if self.playout.bus.preview == s.id {
                                TALLY_PVW
                            } else if res.hovered() {
                                HOVER
                            } else {
                                WELL
                            };
                            fill(ui, header, 0, tint);
                            fill(
                                ui,
                                rect(header.left(), header.top(), 26., 23.),
                                0,
                                if tag.is_empty() { SOFT } else { color },
                            );
                            center(
                                ui,
                                rect(header.left(), header.top(), 26., 23.),
                                format!("{:02}", idx + 1),
                                SMALL,
                                if tag.is_empty() { WHITE } else { BG },
                            );
                            let label = if let Some(d) = self.playout.decks[..2]
                                .iter()
                                .find(|d| d.id == s.id && (d.error || d.pending.is_some()))
                            {
                                if d.error {
                                    crate::text::tr("中断", "ERR")
                                } else {
                                    crate::text::tr("翻页", "PAGE")
                                }
                            } else {
                                tag
                            };
                            let lw = if label.is_empty() {
                                0.
                            } else {
                                text_width(ui, label, CAPTION) + 6.
                            };
                            fitted(
                                ui,
                                rect(
                                    header.left() + 32.,
                                    header.top(),
                                    header.width() - lw - 35.,
                                    23.,
                                ),
                                &s.name,
                                SMALL,
                                WHITE,
                                Align2::LEFT_CENTER,
                            );
                            if lw > 0. {
                                right(
                                    ui,
                                    rect(header.right() - lw - 5., header.top(), lw, 23.),
                                    label,
                                    CAPTION,
                                    WHITE,
                                );
                            }
                            if !short {
                                let info = if let Some(p) = &s.pages {
                                    if let Some(page) = self.library_page(s.id) {
                                        format!("{} / {}", page + 1, p.count)
                                    } else {
                                        crate::text::pl_pages(self.prefs.lang, p.count)
                                    }
                                } else if s.length > 0. {
                                    clock(s.length)
                                } else {
                                    String::new()
                                };
                                let footer =
                                    rect(frame.left(), frame.bottom() - 18., frame.width(), 18.);
                                fill(ui, footer, 0, Color32::from_black_alpha(148));
                                draw(
                                    ui,
                                    if offline { Alert } else { kind },
                                    pos2(footer.left() + 11., footer.center().y),
                                    13.,
                                    WHITE,
                                );
                                left(
                                    ui,
                                    rect(
                                        footer.left() + 23.,
                                        footer.top(),
                                        footer.width() - 85.,
                                        18.,
                                    ),
                                    if offline {
                                        crate::text::tr("待重连", "Relink")
                                    } else {
                                        s.label(self.prefs.lang)
                                    },
                                    CAPTION,
                                    WHITE,
                                );
                                right(ui, footer.shrink2(vec2(5., 0.)), info, CAPTION, WHITE);
                            }
                        }
                        if !self.library.rows {
                            let keys = rect(frame.left(), tile.bottom() - 50., cw - 12., 47.);
                            if let Some(a) = self.input_keys(ui, s, keys) {
                                quick = Some((s.id, a));
                            }
                            if s.audio {
                                let peaks = if self.playout.bus.program == s.id
                                    && self.playout.decks[1].playing
                                {
                                    self.audio.peaks[0]
                                } else if self.playout.decks[2].id == s.id
                                    && self.playout.decks[2].playing
                                {
                                    self.audio.peaks[1]
                                } else {
                                    [0.; 2]
                                };
                                for (k, peak) in peaks.into_iter().enumerate() {
                                    let meter = rect(
                                        frame.right() + 3. + k as f32 * 5.,
                                        frame.top(),
                                        4.,
                                        frame.height(),
                                    );
                                    fill(ui, meter, 0, RULE);
                                    let db = (1. + peak.log10() / 3.).clamp(0., 1.);
                                    for (lo, hi, col) in [
                                        (0., 0.8, GREEN),
                                        (0.8, 0.95, rgb(0xd5ae59)),
                                        (0.95, 1., RED),
                                    ] {
                                        if db > lo {
                                            fill(
                                                ui,
                                                rect(
                                                    meter.left(),
                                                    meter.bottom() - db.min(hi) * meter.height(),
                                                    4.,
                                                    (db.min(hi) - lo) * meter.height(),
                                                ),
                                                0,
                                                col,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        edge(
                            ui,
                            frame.expand(1.),
                            3,
                            if tag.is_empty() {
                                if res.hovered() { DIM } else { RULE }
                            } else {
                                color
                            },
                        );
                        if self.controls.selected.contains(&s.id)
                            || res.dnd_hover_payload::<usize>().is_some()
                        {
                            edge(ui, tile, 2, BLUE);
                        }
                    }
                    if n == 0 {
                        ui.add_space(22.);
                        ui.label(if self.catalog.loaded().is_empty() {
                            crate::text::tr(
                                "拖入素材，或单独拖入一个 .vrust 工程",
                                "Drop media here or open one .vrust project",
                            )
                        } else {
                            crate::text::pl_no_match(self.prefs.lang)
                        });
                    }
                    ui.allocate_space(vec2(area.width() - 10., n.div_ceil(columns) as f32 * ch));
                });
        });
        if let Some((from, to)) = reorder {
            self.reorder(from, to);
        }
        if let Some((id, a)) = quick {
            if let crate::controls::Action::Page(forward) = a {
                let i = usize::from(self.playout.bus.program == id);
                if i == 0 && self.playout.bus.preview != id {
                    self.cue(id);
                }
                if self.playout.decks[i].id == id {
                    if forward {
                        self.step_forward(i, ui.ctx())
                    } else {
                        self.step_back(i, ui.ctx())
                    }
                }
            } else {
                self.input_action(id, a);
            }
        }
        if let Some(id) = select {
            if !self.controls.selected.remove(&id) {
                self.controls.selected.insert(id);
                self.controls.focus = Some(id);
            } else {
                self.controls.focus = self.controls.selected.iter().min().copied();
            }
        }
        if let Some(id) = action {
            self.cue(id);
        }
        if let Some(id) = remove {
            self.input_action(id, crate::controls::Action::Remove);
        }
    }
}
