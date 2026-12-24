//! A few loose objects at the edges of the canvas, with two independent pointers.
//! Live transforms keep the rest of the welcome and its controls stationary.
use std::{cell::Cell, time::Duration};

use super::{HEAD, ink, label, pointer, selected, shade};
use crate::{
    App,
    onboarding::Page,
    theme::{Theme, mo},
};
use rune::{Color, El, Icon, Live, TextStyle, Transition, Tx, el};

static CURVE: Icon = Icon::svg("welcome-curve", include_str!("../curve.svg"));

pub(crate) struct Scene {
    drift: [Live<[f32; 2]>; 4],
    pointers: [Live<[f32; 2]>; 2],
    travel: Cell<f32>,
    aim: [f32; 2],
    gaze: [f32; 2],
    start: Option<f64>,
}

impl Scene {
    pub(crate) fn new() -> Self {
        Self {
            drift: std::array::from_fn(|_| Live::new([0., 0.])),
            pointers: std::array::from_fn(|_| Live::new([0., 0.])),
            travel: Cell::new(0.),
            aim: [0.; 2],
            gaze: [0.; 2],
            start: None,
        }
    }

    pub(crate) fn advance(&mut self, tx: &mut Tx) {
        let travel = self.travel.get();
        if travel == 0. {
            return;
        }
        let now = tx.clock();
        let time = (now - *self.start.get_or_insert(now)) as f32;
        for (gaze, aim) in self.gaze.iter_mut().zip(self.aim) {
            *gaze += (aim - *gaze) * 0.13;
        }
        let [x, y] = self.gaze;
        for (i, live) in self.drift.iter().enumerate() {
            let phase = time * (0.52 + i as f32 * 0.04) + i as f32 * 1.76;
            let depth = if i % 2 == 0 { 9. } else { 15. };
            live.set([phase.cos() * 6. - x * depth, phase.sin() * 8. - y * depth]);
        }
        // A cursor moves to its next object, pauses, then takes a different path back.
        for (i, live) in self.pointers.iter().enumerate() {
            let side = if i == 0 { 1. } else { -1. };
            let phase = time * if i == 0 { 0.43 } else { 0.35 } + i as f32 * 0.8;
            let p = (0.5 - phase.cos() * 0.78).clamp(0., 1.);
            let ease = p * p * (3. - 2. * p);
            live.set([
                side * (phase.sin() * 32. + (phase * 3.).sin() * 6.) + x * 8.,
                side * (travel * ease + (phase * 4.).sin() * 8.) + y * 6.,
            ]);
        }
        tx.wake_after(Duration::from_millis(25));
    }

    pub(crate) fn surround(&self, stage: El, t: &Theme, page: Page, (w, h): (f32, f32), reduced: bool) -> El {
        let room = (w - 600.) * 0.5;
        if room < 80. || h < 440. {
            self.travel.set(0.);
            return stage;
        }
        let k = (room / 230.).clamp(0.55, 1.15).min(h / 665.);
        let x = (w * 0.158).min(room * 0.56);
        let high = (h * 0.25).max(116.);
        let low = (h * 0.755).min(h - 89.);
        self.travel.set(if reduced { 0. } else { low - high - 22. });
        let mut field = el().key("welcome/surround").absolute(0., 0.).w_full().h_full().inert().a11y_hidden();
        let items =
            [(x, high, -0.14), (w - x * 0.88, high + 29., 0.18), (x * 0.86, low, -0.23), (w - x, low - 10., 0.14)];
        for (i, (left, top, angle)) in items.into_iter().enumerate() {
            let item = match (page, i) {
                (Page::Setup, 0) => letters(t, "Aa", t.selection),
                (Page::Setup, 1) => eclipse(t),
                (Page::Setup, 3) | (_, 0) => rune::icon(&CURVE, 126.),
                (Page::Agents, 1) => swatches(t),
                (Page::Agents, 2) | (_, 1) => star(),
                (Page::Agents, _) => letters(t, "</>", t.component),
                (_, 2) => swatches(t),
                _ => letters(t, "Aa", t.selection),
            };
            let mut object = el()
                .key(format!("welcome/object/{i}"))
                .absolute(left - 64., top - 64.)
                .size(128., 128.)
                .center()
                .rotate(angle)
                .scale(k)
                .child(
                    item.key(format!("art/{page:?}/{i}"))
                        .transition(Transition::scale(0.82).combined(Transition::opacity()))
                        .transition_motion(mo::LIFT, mo::EXIT)
                        .enter_delay(0.06 * i as f32),
                )
                .transition(
                    Transition::offset(if i % 2 == 0 { -22. } else { 22. }, 12.).combined(Transition::opacity()),
                )
                .transition_motion(mo::LIFT, mo::EXIT);
            if !reduced {
                object = object.live_offset(&self.drift[i]);
            }
            field = field.child(object);
        }
        for (i, (name, color, left, top)) in
            [(tr!("Agent"), "#8651eb", x - 3., high + 22.), (tr!("You"), "#1769f5", w - x - 25., low + 7.)]
                .into_iter()
                .enumerate()
        {
            let mut arrow = pointer(name, ink(color))
                .key(format!("welcome/cursor/{name}"))
                .absolute(left, top)
                .origin(0., 0.)
                .scale(k.clamp(0.77, 1.))
                .transition(Transition::offset(30., 16.).combined(Transition::opacity()))
                .transition_motion(mo::ENTER, mo::EXIT)
                .enter_delay(0.16);
            if !reduced {
                arrow = arrow.live_offset(&self.pointers[i]);
            }
            field = field.child(arrow);
        }
        let stage = stage.child(field);
        if reduced {
            return stage;
        }
        stage.on_pointer_move_local(move |s: &mut App, p, tx| {
            if let Some(o) = &mut s.onboarding {
                o.scene.aim = [(2. * p.x / w - 1.).clamp(-1., 1.), (2. * p.y / h - 1.).clamp(-1., 1.)];
                tx.live_only();
            }
        })
    }
}

fn letters(t: &Theme, text: &'static str, color: Color) -> El {
    el().size(103., 75.)
        .center()
        .child(label(
            text,
            TextStyle::new(if text == "Aa" { 52. } else { 36. }, 530.).family(HEAD).tracking(-2.),
            t.ink.mix(color, 0.38),
        ))
        .child(selected(103., 75., color))
}

fn swatches(t: &Theme) -> El {
    let mut stack = el().size(96., 84.);
    for (i, color) in [ink("#ff7950"), ink("#ffd76c"), t.selection].into_iter().enumerate() {
        stack = stack.child(
            el().absolute(4. + 18. * i as f32, 5.)
                .size(56., 74.)
                .radius(10.)
                .continuous_corners()
                .origin(0.5, 0.9)
                .rotate((i as f32 - 1.) * 0.24)
                .fill(color)
                .border(1., Color::WHITE.alpha(0.3))
                .box_shadow(shade(4., 10., 0.14))
                .child(el().absolute(9., 57.).size(7., 7.).radius(4.).fill(Color::WHITE.alpha(0.86))),
        );
    }
    stack
}

fn star() -> El {
    let mut flower = el().size(86., 86.);
    for i in 0..6 {
        flower = flower.child(
            el().absolute(35., 0.)
                .size(16., 86.)
                .radius(8.)
                .rotate(i as f32 * std::f32::consts::PI / 6.)
                .fill(ink("#ff7850")),
        );
    }
    flower
}

fn eclipse(t: &Theme) -> El {
    el().size(86., 86.)
        .radius(43.)
        .clip_rounded(43.)
        .linear_gradient(135_f32.to_radians(), [(0., ink("#ffcc57")), (1., ink("#ff7245"))])
        .child(el().absolute(27., -9.).size(77., 77.).radius(39.).fill(t.background))
}
