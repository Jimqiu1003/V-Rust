//! Low-allocation controls and colors shared across the desk.
use crate::glyph::Icon;
pub use crate::theme::*;
use eframe::egui::*;

pub fn menu_layout(ui: &mut Ui, width: f32) {
    ui.set_width(width);
    ui.spacing_mut().item_spacing = vec2(6., 2.);
    ui.spacing_mut().button_padding = vec2(9., 5.);
    ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
}

pub fn menu_row(ui: &mut Ui, icon: Icon, label: &str, tint: Color32) -> Response {
    menu_choice(ui, icon, label, tint, false)
}

pub fn menu_choice(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    tint: Color32,
    selected: bool,
) -> Response {
    let (title, key) = label.split_once("    ").unwrap_or((label, ""));
    // Reserve a real gutter for the glyph, independent of the font's space width.
    let padding = ui.spacing().button_padding.x;
    ui.spacing_mut().button_padding.x = 29.;
    let r = ui.add(
        Button::new(RichText::new(title).color(tint))
            .selected(selected)
            .corner_radius(RADIUS)
            .min_size(vec2(ui.available_width(), 31.))
            .truncate()
            .shortcut_text(RichText::new(key).monospace().size(11.).color(DIM)),
    );
    ui.spacing_mut().button_padding.x = padding;
    let color = if !ui.is_enabled() {
        MID
    } else if tint != WHITE {
        tint
    } else if r.hovered() {
        BLUE
    } else {
        DIM
    };
    crate::glyph::draw(
        ui,
        icon,
        pos2(r.rect.left() + 15., r.rect.center().y),
        15.,
        color,
    );
    r
}

pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(5.);
    ui.label(RichText::new(title).size(12.).strong().color(BLUE));
    ui.add_space(2.);
}

pub fn surface() -> Frame {
    Frame::new()
        .fill(WELL)
        .corner_radius(6)
        .inner_margin(12)
        .stroke(Stroke::new(LINE, BORDER))
}

pub fn panel_title(ui: &mut Ui, icon: Icon, title: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(26., 28.), Sense::hover());
        crate::glyph::draw(ui, icon, r.center(), 19., color);
        ui.label(RichText::new(title).size(17.).strong());
    });
    ui.add_space(4.);
}

pub fn footer(ui: &mut Ui, title: &str) -> bool {
    ui.add_space(6.);
    ui.separator();
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_sized([104., 32.], Button::new(title).fill(ACCENT))
            .clicked()
    })
    .inner
}
pub fn timecode(seconds: f64) -> String {
    let n = (seconds * 30.).floor() as u64;
    format!("{}:{:02}", clock((n / 30) as f64), n % 30)
}
pub fn rule(ui: &Ui, x: f32, y: f32, w: f32, h: f32) {
    fill(ui, rect(x, y, w, h), 0, RULE);
}
pub const BLACK: Color32 = Color32::BLACK;
pub fn style(ctx: &Context) {
    // Windows may first report a light theme *after* Console::new. The studio
    // paints fixed dark panels, so its native egui controls must match them.
    ctx.set_theme(Theme::Dark);
    let mut fonts = FontDefinitions::default();
    for (name, path) in [
        ("yahei", r"C:\Windows\Fonts\msyh.ttc"),
        ("symbols", r"C:\Windows\Fonts\seguisym.ttf"),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.into(), FontData::from_owned(bytes).into());
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.get_mut(&family).unwrap().push(name.into());
            }
        }
    }
    ctx.set_fonts(fonts);
    let mut style = (*ctx.style()).clone();
    crate::theme::apply(&mut style);
    ctx.set_style(style);
}

#[test]
fn studio_colors_survive_windows_theme_changes() {
    let ctx = Context::default();
    style(&ctx);
    for system_theme in [
        Some(Theme::Light),
        Some(Theme::Dark),
        None,
        Some(Theme::Light),
    ] {
        let _ = ctx.run(
            RawInput {
                system_theme,
                ..Default::default()
            },
            |ctx| {
                let style = ctx.style();
                let v = &style.visuals;
                assert!(v.dark_mode);
                assert_eq!(v.text_color(), WHITE);
                assert_eq!(v.extreme_bg_color, BG);
                assert_eq!(v.widgets.inactive.weak_bg_fill, SOFT);
                assert_eq!(v.window_fill, PANEL);
            },
        );
    }
}
pub fn icon() -> IconData {
    let img = image::load_from_memory(include_bytes!("../docs/assets/vrust.png"))
        .expect("application icon")
        .into_rgba8();
    IconData {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    }
}
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
pub fn fill(ui: &Ui, r: Rect, rad: u8, c: Color32) {
    ui.painter().rect_filled(r, rad, c);
}
pub fn edge(ui: &Ui, r: Rect, rad: u8, c: Color32) {
    ui.painter()
        .rect_stroke(r, rad, (1., c), StrokeKind::Inside);
}
pub fn text_width(ui: &Ui, text: &str, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(size), WHITE)
        .size()
        .x
        .ceil()
}
pub fn fitted(ui: &Ui, r: Rect, text: &str, size: f32, col: Color32, align: Align2) {
    if r.width() <= 0. {
        return;
    }
    let mut job = eframe::egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        FontId::proportional(size),
        col,
    );
    job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(r.width());
    let galley = ui.painter().layout_job(job);
    let pos = align.align_size_within_rect(galley.size(), r).min;
    ui.painter()
        .with_clip_rect(r.intersect(ui.clip_rect()))
        .galley(pos, galley, col);
}
pub fn label(ui: &Ui, r: Rect, text: impl ToString, size: f32, col: Color32, align: Align2) {
    ui.painter()
        .with_clip_rect(r.intersect(ui.clip_rect()))
        .text(
            align.pos_in_rect(&r),
            align,
            text,
            FontId::proportional(size),
            col,
        );
}
pub fn left(ui: &Ui, r: Rect, text: impl ToString, size: f32, col: Color32) {
    label(ui, r, text, size, col, Align2::LEFT_CENTER)
}
pub fn center(ui: &Ui, r: Rect, text: impl ToString, size: f32, col: Color32) {
    label(ui, r, text, size, col, Align2::CENTER_CENTER)
}
pub fn right(ui: &Ui, r: Rect, text: impl ToString, size: f32, col: Color32) {
    label(ui, r, text, size, col, Align2::RIGHT_CENTER)
}
pub fn hit(ui: &mut Ui, r: Rect, sense: Sense) -> Response {
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    ui.interact(r, id, sense)
}
/// Animate only the glyph and its label. The hit rectangle never moves.
pub fn feedback(ui: &Ui, res: &Response, r: Rect, base: Color32, enabled: bool) -> (Rect, Color32) {
    if !enabled {
        return (r, MID);
    }
    let down = res.is_pointer_button_down_on();
    let hover =
        ui.ctx()
            .animate_bool_with_time(res.id.with("light"), res.hovered() || down, MOTION);
    let push = ui.ctx().animate_bool_with_time(
        res.id.with("press"),
        down,
        if down { 0.045 } else { 0.105 },
    );
    let rest = if base == WHITE { rgb(0xd2d4d8) } else { base };
    let lit = rest.lerp_to_gamma(Color32::WHITE, hover * (2. - hover));
    let shade = lit.lerp_to_gamma(rest, 0.65 * push);
    if res.has_focus() {
        fill(
            ui,
            rect(r.left() + 4., r.bottom() - 2., r.width() - 8., 1.),
            0,
            BLUE,
        );
    }
    (r.translate(vec2(0., 1.5 * push)), shade)
}
pub fn button(ui: &mut Ui, r: Rect, text: &str, bg: Color32, fg: Color32, size: f32) -> bool {
    let res = hit(ui, r, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let (face, col) = feedback(ui, &res, r, fg, true);
    if bg != PANEL && bg != BG && bg != SOFT {
        fill(ui, r, 2, bg);
    }
    center(ui, face, text, size, col);
    res.clicked()
}
pub fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
pub fn image(p: &Painter, r: Rect, id: TextureId, alpha: f32) {
    p.image(
        id,
        r,
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE.gamma_multiply(alpha),
    );
}
pub fn layer(p: &Painter, r: Rect, tex: &TextureHandle, txt: &str, alpha: f32) {
    image(p, r, tex.id(), alpha);
    if !txt.is_empty() {
        let size = (r.width() * 0.78 / (txt.chars().count() as f32)).min(r.height() * 0.118);
        p.text(
            r.center(),
            Align2::CENTER_CENTER,
            txt,
            FontId::proportional(size),
            WHITE.gamma_multiply(alpha),
        );
    }
}

#[test]
fn feedback_brightens_depresses_and_recovers() {
    let ctx = Context::default();
    let r = rect(30., 30., 90., 30.);
    let pos = r.center();
    let sample = |time, events| {
        let mut state = (r, DIM);
        let _ = ctx.run(
            RawInput {
                time: Some(time),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let resp = hit(ui, r, Sense::click());
                    state = feedback(ui, &resp, r, DIM, true);
                    assert_eq!(resp.rect, r);
                });
            },
        );
        state
    };
    let press = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    sample(0., vec![]);
    sample(0.02, vec![Event::PointerMoved(pos)]);
    let lit = sample(0.18, vec![]);
    assert!(lit.1.r() > DIM.r());
    sample(0.2, vec![press(true)]);
    let down = sample(0.28, vec![]);
    assert!(down.0.top() > r.top() && down.1.r() < lit.1.r());
    sample(0.30, vec![press(false), Event::PointerMoved(pos2(1., 1.))]);
    assert_eq!(sample(0.52, vec![]), (r, DIM));
}
