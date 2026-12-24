//! The cursor travels in screen points. Layer targets stay in page coordinates
//! so a pan or zoom during an edit does not move the effect off the artwork.

use std::f32::consts::{FRAC_PI_2, PI};

use super::{ARRIVE, AgentMotion, Area, Beat, FOCUS, Trace, reveal::{Reveal, Shape}};
use crate::{
    editor::Editor,
    icons::cursor_mark,
    theme::{Theme, ty},
    widgets::label,
};
use rune::{Color, El, Shadow, el, row};

fn ease(t: f32) -> f32 {
    let p = t.clamp(0., 1.);
    p * p * (3. - 2. * p)
}

impl Area {
    pub(super) fn screen(self, ed: &Editor) -> Option<[f32; 4]> {
        let [_, _, vw, vh] = ed.viewport;
        if vw < 1. || vh < 1. {
            return None;
        }
        let [px, py] = ed.pan;
        let z = ed.zoom;
        let (x, y, w, h) = match self {
            Self::Stage => (1., 1., vw - 2., vh - 2.),
            Self::Point([x, y]) => (x * z + px - 16., y * z + py - 16., 32., 32.),
            Self::Layer([x, y, w, h]) => (x * z + px, y * z + py, w * z, h * z),
        };
        if ![x, y, w, h].into_iter().all(f32::is_finite) {
            return None;
        }
        let l = x.max(0.);
        let t = y.max(0.);
        let w = (x + w).min(vw) - l;
        let h = (y + h).min(vh) - t;
        (w >= 2. && h >= 2.).then_some([l, t, w, h])
    }

    fn tip(self, ed: &Editor) -> Option<[f32; 2]> {
        let [x, y, w, h] = self.screen(ed)?;
        Some(match self {
            Self::Stage => [x + w * 0.22, y + h * 0.18],
            Self::Point(_) => [x + w * 0.5, y + h * 0.5],
            Self::Layer(_) => [x + (w * 0.76).min(w - 1.), y + (h * 0.65).min(44.)],
        })
    }
}

impl Trace {
    fn opacity(&self) -> f32 {
        let enter = self.start_alpha + (1. - self.start_alpha) * ease(self.age() / 0.105);
        enter * (1. - ease((self.progress() - 0.55) / 0.45))
    }

    fn position(&self, ed: &Editor) -> Option<[f32; 2]> {
        let [x, y] = self.rects.first()?.tip(ed)?;
        let [a, b] = self.from;
        let time = self.age();
        let p = ease(time / 0.34);
        let arc = ((x - a).hypot(y - b) * 0.16).min(38.) * 4. * p * (1. - p);
        let hover = p * (1. - ease(self.progress() * 2.));
        let left = a + (x - a) * p + hover * (time * 2.4).sin() * 7.;
        let top = b + (y - b) * p - arc + hover * (time * 3.2).cos() * 4.;
        Some([left.clamp(2., (ed.viewport[2] - 22.).max(2.)), top.clamp(2., (ed.viewport[3] - 22.).max(2.))])
    }
}

impl AgentMotion {
    pub(super) fn origin(&self, ed: &Editor, name: &str, area: Area) -> ([f32; 2], f32) {
        if let Some(previous) = self.trace.as_ref().filter(|trace| trace.name == name)
            && let Some(position) = previous.position(ed)
        {
            return (position, previous.opacity());
        }
        let [x, y] = area.tip(ed).unwrap_or_default();
        ([x + if x > ed.viewport[2] * 0.65 { -54. } else { 54. }, y + 30.], 0.)
    }

    pub fn overlay(&self, t: &Theme, ed: &Editor, mut layer: El) -> El {
        if self.reduced.get() {
            return layer;
        }
        let [px, py] = ed.pan;
        let accent = t.selection;
        // A page reached by following fades in from its stage colour.
        if let Some(at) = self.arrived {
            let p = at.elapsed().as_secs_f32() / ARRIVE;
            if p < 1. {
                let [_, _, vw, vh] = ed.viewport;
                layer = layer.child(
                    el().key("agent/arrive")
                        .absolute(-px, -py)
                        .size(vw, vh)
                        .inert()
                        .a11y_hidden()
                        .fill(ed.stage_fill(t.canvas).alpha(1. - ease(p))),
                );
            }
        }
        if let Some((at, target)) = self.focus
            && let Some([x, y, w, h]) = target.screen(ed)
        {
            let p = at.elapsed().as_secs_f32() / FOCUS;
            if p < 1. {
                let inset = (1. - ease(p)) * 4.;
                let mark = el().absolute(-inset, -inset)
                    .size(w + 2. * inset, h + 2. * inset)
                    .radius(inset)
                    .border(1., accent.alpha((1. - p) * 0.52))
                    .fill(accent.alpha((1. - p) * 0.055));
                layer =
                    layer.child(el().key("canvas/focus").absolute(x - px, y - py).inert().a11y_hidden().child(mark));
            }
        }
        if let Some(reveal) = &self.reveal {
            layer = build_up(t, reveal, ed, layer);
        }
        let Some(trace) = &self.trace else { return layer };
        let age = trace.age();
        let alpha = trace.opacity();
        for (i, &area) in trace.rects.iter().enumerate() {
            if matches!(trace.phase, Beat::Applied)
                && let Area::Layer(rect) = area
                && self.reveal.as_ref().is_some_and(|r| r.roots.contains(&rect))
            {
                continue;
            }
            let Some([x, y, w, h]) = area.screen(ed) else { continue };
            let local = age - i as f32 * 0.035;
            if local < 0. {
                continue;
            }
            let mark = match area {
                Area::Point(_) => ripple(accent, (local / 0.86).min(1.), w, h),
                _ => wash(accent, area, w, h, local, trace.phase),
            };
            layer = layer.child(
                el().key(format!("agent/edit/{i}"))
                    .absolute(x - px, y - py)
                    .size(w, h)
                    .inert()
                    .a11y_hidden()
                    .opacity(alpha)
                    .child(mark),
            );
        }
        if let Some([x, y]) = trace.position(ed) {
            layer =
                layer.child(cursor(t, trace, [x, y], ed.viewport).absolute(x - px - 2., y - py - 2.).opacity(alpha));
        }
        layer
    }
}

/// 4×4 ordered-dither thresholds.
const BAYER: [[f32; 4]; 4] = [[0., 8., 2., 10.], [12., 4., 14., 6.], [3., 11., 1., 9.], [15., 7., 13., 5.]];
/// Most dither cells across one new subtree.
const CELLS: f32 = 320.;

/// Each placeholder stays anchored to the layout and gives way to exactly
/// its own layer. A thin, grainy highlight travels across the new composition.
fn build_up(t: &Theme, reveal: &Reveal, ed: &Editor, mut layer: El) -> El {
    let [px, py] = ed.pan;
    let z = ed.zoom;
    let accent = t.selection;
    let ink = t.ink.mix(accent, 0.22);
    for (i, part) in reveal.parts.iter().enumerate() {
        let alpha = 1. - part.alpha.get();
        if alpha <= 0. || Area::Layer(part.rect).screen(ed).is_none() { continue; }
        let [x, y, w, h] = part.rect.map(|v| v * z);
        let shape = el().key(format!("agent/skeleton/{i}"))
            .absolute(x, y).size(w, h).inert().a11y_hidden().instant_changes();
        layer = layer.child(match &part.shape {
            Shape::Group => shape.radius(6.).border(1., ink.alpha(0.11 * alpha)).fill(ink.alpha(0.05 * alpha)),
            Shape::Block(radius) => {
                let strength = if w * h > 48_000. { 0.09 } else { 0.17 };
                shape.radius((radius * z).max(4.).min(w.min(h) * 0.5)).fill(ink.alpha(strength * alpha))
            }
            Shape::Text(lines) => lines.iter().fold(shape, |shape, line| {
                let [l, t, width, height] = line.map(|v| v * z);
                shape.child(el().absolute(l, t).size(width, height).radius(height * 0.5).fill(ink.alpha(0.24 * alpha)))
            }),
        });
    }
    let p = reveal.started.elapsed().as_secs_f32() / 0.54;
    if p >= 1. {
        return layer;
    }
    for (n, &rect) in reveal.roots.iter().enumerate() {
        let Some([sx, sy, sw, sh]) = Area::Layer(rect).screen(ed) else { continue };
        let cell = (sw * sh / CELLS).sqrt().max(6.);
        let (cols, rows) = ((sw / cell).ceil() as usize, (sh / cell).ceil() as usize);
        let mut sweep = el().key(format!("agent/dither/{n}")).absolute(sx - px, sy - py)
            .size(sw, sh).inert().a11y_hidden().instant_changes().clip_rounded(0.);
        for r in 0..rows {
            for c in 0..cols {
                // Sweep along the longer dimension, including narrow nav bars.
                let along = if sw > sh { c as f32 / cols as f32 } else { r as f32 / rows as f32 };
                let threshold = 0.72 * along + 0.28 * (BAYER[r % 4][c % 4] + 0.5) / 16.;
                let d = (threshold - p * 1.15 + 0.1).abs();
                if d >= 0.1 {
                    continue;
                }
                let strength = 1. - d / 0.1;
                let tint = if (r + c) % 3 == 0 { Color::WHITE } else { accent };
                sweep = sweep.child(
                    el().absolute(c as f32 * cell, r as f32 * cell)
                        .size(cell - 1., cell - 1.)
                        .fill(tint.alpha(0.20 * strength * (1. - ease(p)))),
                );
            }
        }
        layer = layer.child(sweep);
    }
    layer
}

fn ripple(accent: Color, p: f32, w: f32, h: f32) -> El {
    let r = 4. + 18. * (1. - (1. - p).powi(3));
    el().absolute(w * 0.5 - r, h * 0.5 - r)
        .size(r * 2., r * 2.)
        .radius(r)
        .border(1.5, accent.alpha(0.65 * (1. - p)))
        .fill(accent.alpha(0.11 * (1. - p)))
}

/// While waiting, a soft band moves over the target. On arrival it clears in
/// one pass. A page background only catches light along its perimeter.
fn wash(tint: Color, area: Area, w: f32, h: f32, age: f32, phase: Beat) -> El {
    let radius = 9_f32.min(w.min(h) * 0.14);
    let breath = 0.5 + 0.5 * (age * 4.).sin();
    let mut field = el().size(w, h).radius(radius).clip_rounded(radius);
    if matches!(area, Area::Stage) {
        let strength = (0.1 + breath * 0.1) * if matches!(phase, Beat::Working) { 1. } else { 1. - ease(age / 0.85) };
        for (angle, x, y, width, height) in [
            (PI, 0., 0., w, 56.),
            (0., 0., h - 56., w, 56.),
            (FRAC_PI_2, 0., 0., 56., h),
            (-FRAC_PI_2, w - 56., 0., 56., h),
        ] {
            field = field.child(
                el().absolute(x, y)
                    .size(width, height)
                    .linear_gradient(angle, [(0., tint.alpha(strength)), (1., tint.alpha(0.))]),
            );
        }
        return field.border(1.5, tint.alpha(0.48));
    }
    let checking = matches!(phase, Beat::Inspected(_));
    let power = if checking { 0.5 } else { 1. };
    let travel = match phase {
        Beat::Working => (age / 1.45).fract(),
        Beat::Applied | Beat::Inspected(_) => ease(age / 0.67),
    };
    let band = (w * 0.56).clamp(28., 300.);
    field
        .fill(tint.alpha(power * (0.05 + 0.04 * breath)))
        .border(1.2, tint.alpha(power * (0.38 + 0.28 * breath)))
        .child(el().absolute((w + band) * travel - band, 0.).size(band, h).linear_gradient(
            FRAC_PI_2 - (band * 0.14 / h).atan().min(0.25),
            [
                (0.13, tint.alpha(0.)),
                (0.5, tint.alpha(0.13 * power)),
                (0.62, Color::WHITE.alpha(0.19 * power)),
                (0.87, tint.alpha(0.)),
            ],
        ))
}

fn cursor(t: &Theme, trace: &Trace, [x, y]: [f32; 2], [_, _, vw, vh]: [f32; 4]) -> El {
    let color = t.selection;
    let ink = if color.luminance() > 0.179 { Color::BLACK } else { Color::WHITE };
    let action = crate::i18n::text(trace.action);
    let name_width = rune::text::measure(&trace.name, &[], ty::MEDIUM, None).0.ceil();
    let action_width = rune::text::measure(action, &[], ty::XS, None).0.ceil();
    let width = (name_width + action_width + 2. * 9. + 2. * 6. + 3.).min((vw - 12.).max(0.));
    let left = (vw - x - width - 6.).min(16.).max(6. - x);
    let top = if y + 55. > vh { -29. } else { 19. };
    let caption = row()
        .key("agent/caption")
        .absolute(left, top)
        .size(width, 24.)
        .px(9.)
        .gap(6.)
        .items_center()
        .radius(8.)
        .continuous_corners()
        .fill(color)
        .box_shadow(Shadow { x: 0., y: 3., blur: 10., spread: -1., color: Color::BLACK.alpha(0.18), inset: false })
        .child(label(trace.name.clone(), ty::MEDIUM, ink).min_w(0.).shrink().truncate())
        .child(el().size(3., 3.).radius(1.5).fill(ink.alpha(0.55)))
        .child(label(action, ty::XS, ink).min_w(0.).shrink().truncate());
    cursor_mark(27., color).key("agent/cursor").child(caption)
}

#[test]
fn localized_caption_fits_the_right_edge() {
    crate::i18n::Language::Japanese.apply();
    let trace = Trace {
        call: None, name: "Claude".into(), action: "Wiring controls", start: std::time::Instant::now(),
        from: [0., 0.], start_alpha: 1., rects: vec![], phase: Beat::Working, follows: false,
    };
    let mut rt = rune::Runtime::new(trace, |trace, _| {
        el().size(400., 240.).child(cursor(&Theme::of(false), trace, [378., 100.], [0., 0., 400., 240.]).absolute(376., 98.))
    }, (400., 240.), rune::Env::default());
    rt.frame(0.);
    let elements = rt.elements();
    let caption = elements.iter().find(|e| e.key.as_deref() == Some("agent/caption")).expect("caption");
    let action = elements.iter().find(|e| e.text.as_deref() == Some("コントロールを接続中")).expect("action");
    assert!(caption.rect[0] + caption.rect[2] <= 400.);
    assert!(action.rect[0] + action.rect[2] <= 400.);
}
