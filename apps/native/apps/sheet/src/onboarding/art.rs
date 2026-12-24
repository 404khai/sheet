//! Native artwork for the welcome canvas. The same prints reappear in the live theme preview.
use std::sync::OnceLock;

mod surround;
use rune::{Color, El, Icon, Pixels, Shadow, Spring, TextStyle, Transition, el, row};
pub(super) use surround::Scene;

use super::{HEAD, MEDIUM, Print};
use crate::app_icon::AppIcon;
use crate::icons::{cursor_mark, icon};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, label};

static FORMA: Icon = Icon::svg("welcome-forma", include_str!("forma.svg"));
static OFFSET: Icon = Icon::svg("welcome-offset", include_str!("offset.svg"));
static BLOOM: Icon = Icon::svg("welcome-bloom", include_str!("bloom.svg"));

fn ink(value: &str) -> Color {
    rune::color::hex(value).unwrap_or(Color::BLACK)
}

fn shade(y: f32, blur: f32, alpha: f32) -> Shadow {
    Shadow { x: 0., y, blur, spread: -y * 0.25, color: Color::BLACK.alpha(alpha), inset: false }
}

/// Draw the dots once, with a radial falloff so the canvas disappears into the window.
fn canvas(t: &Theme) -> El {
    static GRID: OnceLock<Pixels> = OnceLock::new();
    let dots = GRID.get_or_init(|| {
        let (w, h) = (1440, 720);
        let mut data = vec![0; w * h * 4];
        for y in (0..h).step_by(32) {
            for x in (0..w).step_by(32) {
                let d = ((x as f32 - 720.) / 720.).powi(2) + ((y as f32 - 360.) / 360.).powi(2);
                let a = ((1. - d).clamp(0., 0.72) * 255.) as u8;
                for dy in 0..3 {
                    for dx in 0..3 {
                        let start = ((y + dy) * w + x + dx) * 4;
                        data[start..start + 4].copy_from_slice(&[
                            255,
                            255,
                            255,
                            if dx != 1 && dy != 1 { a / 2 } else { a },
                        ]);
                    }
                }
            }
        }
        Pixels::from_rgba(w as u32, h as u32, data)
    });
    el().absolute(-30., -30.).size(720., 360.).pixels_fit(dots, rune::SurfaceFit::Fit).pixels_tint(t.ink.alpha(0.32))
}

fn pointer(name: &'static str, color: Color) -> El {
    el().size(98., 52.).inert().a11y_hidden().child(cursor_mark(24., color)).child(
        row()
            .absolute(17., 19.)
            .h(27.)
            .px(10.)
            .radius(8.)
            .items_center()
            .fill(color)
            .box_shadow(shade(3., 8., 0.14))
            .child(label(name, MEDIUM, Color::WHITE)),
    )
}

/// Selection handles remain square in the miniature and in the full-size composition.
fn selected(w: f32, h: f32, color: Color) -> El {
    let mut outline = el().absolute(0., 0.).size(w, h).border(1.6, color);
    for (x, y) in [(0., 0.), (w, 0.), (0., h), (w, h)] {
        outline = outline.child(el().absolute(x - 4., y - 4.).size(8., 8.).fill(Color::WHITE).border(1.6, color));
    }
    outline
}

fn print(which: Print) -> El {
    let (paper, text, mark, index) = match which {
        Print::Offset => ("#ff692a", "#241b17", &OFFSET, "01"),
        Print::Forma => ("#254afd", "#fffdeb", &FORMA, "02"),
        Print::Bloom => ("#fff2ce", "#271c16", &BLOOM, "03"),
    };
    let foreground = ink(text);
    let title = TextStyle::new(41., 600.).family(HEAD).tracking(-2.0);
    el().size(196., 244.)
        .radius(3.)
        .fill(ink(paper))
        .box_shadow(shade(3., 6., 0.12))
        .box_shadow(shade(14., 30., 0.18))
        .child(label(which.name(), title, foreground).absolute(12., 5.))
        .child(label(index, ty::MONO_XS, foreground).absolute(169., 15.))
        .child(rune::icon(mark, 196.).absolute(0., 48.))
}

fn scaled(art: El, k: f32, width: f32, height: f32) -> El {
    el().size(width * k, height * k)
        .child(art.absolute(width * (k - 1.) / 2., height * (k - 1.) / 2.).size(width, height).scale(k))
}

/// A print at `k` of its size for something that moves. Its mark is a picture drawn once:
/// as an icon, the overlapping shapes are drawn again at each new position.
pub(super) fn poster(which: Print, k: f32) -> El {
    static MARKS: std::sync::OnceLock<[Option<Pixels>; 2]> = std::sync::OnceLock::new();
    let marks = MARKS.get_or_init(|| {
        [include_str!("forma.svg"), include_str!("offset.svg")].map(|svg| {
            let (w, h, rgba) = rune::svg_rgba_with_options(svg.as_bytes(), &rune::SvgRasterOptions::new(448)).ok()?;
            Some(Pixels::from_rgba(w, h, rgba))
        })
    });
    let (paper, text, index, mark) = match which {
        Print::Offset => ("#ff692a", "#241b17", "01", &marks[1]),
        _ => ("#254afd", "#fffdeb", "02", &marks[0]),
    };
    let title = TextStyle::new(41. * k, 600.).family(HEAD).tracking(-2. * k);
    el().size(196. * k, 244. * k)
        .radius(3.)
        .fill(ink(paper))
        .box_shadow(shade(6., 18., 0.16))
        .child(label(which.name(), title, ink(text)).absolute(12. * k, 5. * k))
        .child(label(index, ty::MONO_XS, ink(text)).absolute(169. * k - 3., 15. * k))
        .children(mark.as_ref().map(|mark| el().absolute(0., 48. * k).size(196. * k, 196. * k).pixels_fit(mark, rune::SurfaceFit::Fit)))
}

pub(super) fn collection(t: &Theme, active: Print, k: f32) -> El {
    let mut art = el().child(canvas(t));
    let mut deck = [(Print::Offset, 86., 37., -0.18), (Print::Bloom, 378., 37., 0.18), (Print::Forma, 232., 18., 0.)];
    deck.sort_by_key(|(which, ..)| *which == active);
    for (which, x, y, rotation) in deck {
        let on = active == which;
        let pose = Spring::new(0.34, 0.12);
        let mut card = print(which)
            .key(format!("welcome/print/{}", which.name()))
            .absolute(x, y)
            .rotate(if on { 0. } else { rotation })
            .rotate_motion(pose)
            .offset(0., if on { -7. } else { 0. })
            .motion(pose);
        if on {
            card = card.child(
                selected(196., 244., ink("#589cff"))
                    .transition(Transition::opacity())
                    .transition_motion(mo::FADE_IN, mo::EXIT),
            );
        }
        art = art.child(
            card.role("button")
                .label(tr!("Explore {{0}}", which.name()))
                .a11y_selected(on)
                .focusable(true)
                .felt()
                .hover_scale(1.025)
                .press_scale(0.98)
                .on_press(move |s: &mut crate::App, tx: &mut rune::Tx| {
                    if let Some(o) = &mut s.onboarding
                        && o.print != which
                    {
                        o.print = which;
                        crate::widgets::tick(tx);
                    }
                })
                .transition(Transition::offset((330. - x - 98.) * 0.55, 22.).combined(Transition::opacity()))
                .transition_motion(Spring::new(0.54, 0.09), mo::EXIT),
        );
    }
    let shift = match active {
        Print::Offset => -133.,
        Print::Bloom => 133.,
        Print::Forma => 0.,
    };
    art = art.child(
        cursor_mark(25., ink("#1769f5"))
            .absolute(418., 221.)
            .offset(shift, 0.)
            .motion(mo::LIFT)
            .transition(Transition::offset(18., 14.).combined(Transition::opacity()))
            .enter_delay(0.08),
    );
    scaled(art, k, 660., 300.)
}

pub(super) fn workspace(t: &Theme, active: Print, k: f32) -> El {
    let chrome = if t.dark { t.surface_2 } else { t.surface };
    let mut preview = el()
        .size(450., 250.)
        .fill(chrome)
        .radius(16.)
        .continuous_corners()
        .box_shadow(shade(1., 3., 0.10))
        .box_shadow(shade(15., 42., if t.dark { 0.35 } else { 0.13 }))
        .border(1., t.edge)
        .child(
            el().absolute(100., 32.)
                .size(342., 210.)
                .fill(t.canvas)
                .radius(9.)
                .clip_rounded(9.)
                .child(canvas(t).absolute(-190., -70.))
                .child(print(active).absolute(73., -31.).scale(0.57))
                .child(selected(112., 140., t.selection).absolute(115., 21.))
                .child(cursor_mark(22., t.selection).absolute(222., 150.)),
        )
        .child(label(tr!("Studio"), ty::SM, t.ink).absolute(105., 9.))
        .child(icon("play", 12., t.muted_fg).absolute(398., 10.))
        .child(el().absolute(418., 8.).size(16., 16.).radius(8.).fill(t.accent).center().child(icon(
            "check",
            10.,
            t.accent_fg,
        )));
    for (n, color) in ["#ff6059", "#ffbd44", "#28c840"].into_iter().enumerate() {
        preview = preview.child(el().size(7., 7.).radius(4.).absolute(14. + n as f32 * 12., 13.).fill(ink(color)));
    }
    for (n, (symbol, name)) in
        [("frame", tr!("Poster")), ("type", active.name()), ("shapes", tr!("Artwork"))].into_iter().enumerate()
    {
        let color = if n == 0 { t.selection } else { t.muted_fg };
        preview = preview.child(
            row()
                .absolute(7., 40. + n as f32 * 23.)
                .size(86., 22.)
                .radius(5.)
                .items_center()
                .pl(if n == 0 { 6. } else { 14. })
                .gap(6.)
                .fill(if n == 0 { t.selection.alpha(0.14) } else { Color::TRANSPARENT })
                .child(icon(symbol, 11., color))
                .child(label(name, ty::XS, color)),
        );
    }
    let mut tools = row()
        .absolute(217., 201.)
        .h(30.)
        .px(4.)
        .gap(2.)
        .items_center()
        .radius(10.)
        .fill(chrome)
        .border(1., t.edge)
        .box_shadow(shade(3., 7., 0.16));
    for symbol in ["pointer", "frame", "square", "type"] {
        let (bg, fg) = if symbol == "pointer" { (t.accent, t.accent_fg) } else { (Color::TRANSPARENT, t.ink) };
        tools = tools.child(el().size(24., 23.).center().radius(6.).fill(bg).child(icon(symbol, 13., fg)));
    }
    scaled(el().a11y_hidden().child(preview.child(tools).absolute(105., 19.)), k, 660., 290.)
}

pub(super) fn connect(app_icon: AppIcon) -> El {
    el().size(250., 88.).a11y_hidden().child(app_icon.view(96.).absolute(77., -5.)).children(
        [(-1., "#8149e6"), (1., "#1769f5")].map(|(side, tint)| {
            let x = if side < 0. { 38. } else { 185. };
            cursor_mark(26., ink(tint))
                .absolute(x, if side < 0. { 10. } else { 46. })
                .rotate(if side < 0. { 2.63 } else { -0.17 })
                .transition(Transition::offset(side * 29., 6.).combined(Transition::opacity()))
                .transition_motion(Spring::new(0.45, 0.14), mo::EXIT)
                .enter_delay(0.08)
        }),
    )
}
