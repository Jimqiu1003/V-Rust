//! Resolution-independent control symbols on a 20-unit grid.
use crate::widgets::*;
use eframe::egui::*;
#[derive(Clone, Copy)]
pub enum Icon {
    Record,
    Sliders,
    Folder,
    Save,
    Keyboard,
    Output,
    Dark,
    Speaker,
    Mute,
    Alert,
    Lock,
    Import,
    Title,
    Grid,
    List,
    Search,
    Mixer,
    Start,
    Left,
    Right,
    Play,
    Pause,
    Stop,
    Loop,
    Video,
    Still,
    Note,
    Cut,
    Fade,
    Dip,
    Wipe,
    Go,
    Screen,
    Pool,
    Clock,
    Close,
}
pub fn draw(ui: &Ui, icon: Icon, at: Pos2, size: f32, c: Color32) {
    use Icon::*;
    let p = ui.painter();
    let k = size / 20.;
    let pt = |x: f32, y: f32| at + vec2(x - 10., y - 10.) * k;
    let stroke = Stroke::new((1.35 * k).max(0.9), c);
    let line = |x: f32, y: f32, a: f32, b: f32| {
        p.line_segment([pt(x, y), pt(a, b)], stroke);
    };
    let box_at = |x: f32, y: f32, w: f32, h: f32, solid: bool| {
        let r = Rect::from_min_size(pt(x, y), vec2(w, h) * k);
        if solid {
            p.rect_filled(r, 0, c);
        } else {
            p.rect_stroke(r, 1, stroke, StrokeKind::Middle);
        }
    };
    let poly = |a: (f32, f32), b: (f32, f32), d: (f32, f32)| {
        p.add(Shape::convex_polygon(
            vec![pt(a.0, a.1), pt(b.0, b.1), pt(d.0, d.1)],
            c,
            Stroke::NONE,
        ));
    };
    match icon {
        Folder => {
            line(1., 16., 1., 4.);
            line(1., 4., 7., 4.);
            line(7., 4., 9., 6.);
            line(9., 6., 17., 6.);
            line(17., 6., 17., 9.);
            line(1., 16., 16., 16.);
            line(16., 16., 19., 9.);
            line(19., 9., 4., 9.);
            line(4., 9., 1., 16.);
        }
        Save => {
            box_at(2., 2., 16., 16., false);
            box_at(5., 2., 9., 6., false);
            box_at(5., 11., 10., 7., false);
            line(11., 3., 11., 6.);
        }
        Keyboard => {
            box_at(1., 4., 18., 12., false);
            for i in 0..5 {
                for j in 0..2 {
                    box_at(3. + i as f32 * 3., 6. + j as f32 * 3., 1.8, 1.5, true);
                }
            }
            line(6., 13., 14., 13.);
        }
        Screen | Output | Dark => {
            box_at(1., 3., 18., 12., false);
            line(6., 18., 14., 18.);
            line(10., 15., 10., 18.);
            if matches!(icon, Dark) {
                line(4., 13., 16., 5.);
            } else if matches!(icon, Output) {
                line(7., 12., 13., 6.);
                line(13., 6., 13., 11.);
                line(8., 6., 13., 6.);
            }
        }
        Speaker | Mute => {
            box_at(1., 7., 4., 6., true);
            poly((2., 10.), (9., 3.), (9., 17.));
            if matches!(icon, Mute) {
                line(12., 7., 18., 13.);
                line(18., 7., 12., 13.);
            } else {
                for r in [5., 8.] {
                    p.add(Shape::line(
                        (-5..=5)
                            .map(|n| {
                                let a = n as f32 * 0.15;
                                pt(9. + r * a.cos(), 10. + r * a.sin())
                            })
                            .collect(),
                        stroke,
                    ));
                }
            }
        }
        Lock => {
            box_at(4., 9., 12., 9., false);
            p.add(Shape::line(
                vec![
                    pt(6., 9.),
                    pt(6., 5.),
                    pt(7., 3.),
                    pt(9., 2.),
                    pt(11., 2.),
                    pt(13., 3.),
                    pt(14., 5.),
                    pt(14., 9.),
                ],
                stroke,
            ));
            line(10., 12., 10., 15.);
        }
        Alert => {
            line(10., 2., 1., 17.);
            line(1., 17., 19., 17.);
            line(19., 17., 10., 2.);
            line(10., 7., 10., 12.);
            box_at(9., 13.5, 2., 2., true);
        }
        Import => {
            line(2., 11., 2., 17.);
            line(2., 17., 18., 17.);
            line(18., 17., 18., 11.);
            line(10., 1., 10., 13.);
            line(5., 8., 10., 13.);
            line(15., 8., 10., 13.);
        }
        Title => {
            box_at(1., 3., 18., 14., false);
            line(6., 6., 14., 6.);
            line(10., 6., 10., 14.);
            line(8., 14., 12., 14.);
        }
        Grid => {
            for n in 0..6 {
                box_at(
                    1.5 + (n % 3) as f32 * 6.,
                    4. + (n / 3) as f32 * 7.,
                    4.6,
                    5.,
                    true,
                );
            }
        }
        List => {
            for y in [4., 10., 16.] {
                box_at(1., y - 1., 2., 2., true);
                line(6., y, 19., y);
            }
        }
        Search => {
            p.circle_stroke(pt(8., 8.), 6. * k, stroke);
            line(12., 12., 18., 18.);
        }
        Mixer => {
            for (x, y) in [(4., 6.), (10., 14.), (16., 8.)] {
                line(x, 2., x, 18.);
                box_at(x - 2., y - 2., 4., 4., true);
            }
        }
        Start => {
            box_at(2., 4., 2., 12., true);
            poly((4., 10.), (11., 4.), (11., 16.));
            poly((11., 10.), (18., 4.), (18., 16.));
        }
        Left => {
            poly((4., 10.), (15., 3.), (15., 17.));
            box_at(3., 3., 1.5, 14., true);
        }
        Right => {
            poly((16., 10.), (5., 3.), (5., 17.));
            box_at(15.5, 3., 1.5, 14., true);
        }
        Play => poly((5., 2.), (17., 10.), (5., 18.)),
        Pause => {
            box_at(4., 3., 4., 14., true);
            box_at(12., 3., 4., 14., true);
        }
        Stop => box_at(3., 3., 14., 14., true),
        Loop => {
            // Two separate return paths, with mirrored arrowheads.
            for flip in [false, true] {
                let q = |x: f32, y: f32| if flip { pt(20. - x, 20. - y) } else { pt(x, y) };
                p.add(Shape::line(
                    vec![
                        q(2., 10.),
                        q(2., 8.),
                        q(2.3, 6.5),
                        q(3.4, 5.4),
                        q(5., 5.),
                        q(15., 5.),
                    ],
                    stroke,
                ));
                p.add(Shape::line(
                    vec![q(12., 2.), q(15., 5.), q(12., 8.)],
                    stroke,
                ));
            }
        }
        Video => {
            box_at(1., 5., 12., 10., false);
            poly((12., 10.), (19., 5.), (19., 15.));
        }
        Still => {
            box_at(1., 3., 18., 14., false);
            poly((2., 15.), (7., 9.), (12., 15.));
            poly((8., 15.), (14., 7.), (18., 15.));
            p.circle_filled(pt(5., 6.), 1.4 * k, c);
        }
        Note => {
            line(6., 15., 6., 5.);
            line(6., 5., 17., 2.);
            line(17., 2., 17., 13.);
            line(6., 7., 17., 4.);
            for (x, y) in [(4., 15.), (15., 13.)] {
                p.circle_filled(pt(x, y), 2.8 * k, c);
            }
        }
        Cut => {
            box_at(1., 4., 8., 12., true);
            box_at(11., 4., 8., 12., false);
        }
        Fade | Dip | Wipe => {
            box_at(1., 4., 18., 12., false);
            if matches!(icon, Fade) {
                line(1., 4., 19., 16.);
                line(1., 16., 19., 4.);
            } else if matches!(icon, Dip) {
                line(1., 4., 10., 16.);
                line(10., 16., 19., 4.);
            } else {
                poly((1., 4.), (1., 16.), (19., 4.));
            }
        }
        Go => {
            poly((2., 3.), (11., 10.), (2., 17.));
            poly((10., 3.), (19., 10.), (10., 17.));
        }
        Pool => {
            box_at(1., 5., 16., 13., false);
            line(4., 2., 19., 2.);
            line(19., 2., 19., 15.);
            poly((7., 8.), (13., 11.5), (7., 15.));
        }
        Clock => {
            p.circle_stroke(at, 8. * k, stroke);
            line(10., 4., 10., 10.);
            line(10., 10., 14., 12.);
        }
        Record => {
            p.circle_stroke(at, 8. * k, stroke);
            p.circle_filled(at, 4.4 * k, c);
        }
        Sliders => {
            for (x, y) in [(3., 7.), (10., 14.), (17., 5.)] {
                line(x, 1., x, y - 2.);
                line(x, y + 2., x, 19.);
                box_at(x - 2., y - 2., 4., 4., true);
            }
        }
        Close => {
            line(4., 4., 16., 16.);
            line(4., 16., 16., 4.);
        }
    }
}
pub fn tool(ui: &mut Ui, r: Rect, icon: Icon, name: &str, tip: &str, c: Color32) -> bool {
    let response = hit(ui, r, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip);
    let (r, col) = feedback(ui, &response, r, c, true);
    if name.is_empty() {
        draw(ui, icon, r.center(), ICON + 2., col);
    } else {
        draw(ui, icon, pos2(r.left() + 16., r.center().y), ICON + 2., col);
        left(
            ui,
            rect(r.left() + 31., r.top(), r.width() - 31., r.height()),
            name,
            13.,
            col,
        );
    }
    response.clicked()
}
