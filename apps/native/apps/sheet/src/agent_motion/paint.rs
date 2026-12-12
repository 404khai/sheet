//! The cursor travels in screen points. Layer targets stay in page coordinates
//! so a pan or zoom during an edit does not move the effect off the artwork.

use std::f32::consts::{FRAC_PI_2, PI};

use super::{AgentMotion, Area, Beat, FOCUS, Trace};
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
        if let Some((at, target)) = self.focus
            && let Some([x, y, w, h]) = target.screen(ed)
        {
            let p = at.elapsed().as_secs_f32() / FOCUS;
            if p < 1. {
                let mark = if matches!(target, Area::Point(_)) {
                    ripple(accent, p, w, h)
                } else {
                    let inset = (1. - ease(p)) * 4.;
                    el().absolute(-inset, -inset)
                        .size(w + 2. * inset, h + 2. * inset)
                        .radius(inset)
                        .border(1., accent.alpha((1. - p) * 0.52))
                        .fill(accent.alpha((1. - p) * 0.055))
                };
                layer =
                    layer.child(el().key("canvas/focus").absolute(x - px, y - py).inert().a11y_hidden().child(mark));
            }
        }
        let Some(trace) = &self.trace else { return layer };
        let age = trace.age();
        let alpha = trace.opacity();
        for (i, &area) in trace.rects.iter().enumerate() {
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
    let width = ((trace.name.chars().count() + trace.action.chars().count()) as f32 * 6.5 + 30.).min(245.);
    let left = (vw - x - width - 6.).min(16.).max(6. - x);
    let top = if y + 55. > vh { -29. } else { 19. };
    let caption = row()
        .absolute(left, top)
        .h(24.)
        .px(9.)
        .gap(6.)
        .items_center()
        .radius(8.)
        .continuous_corners()
        .fill(color)
        .box_shadow(Shadow { x: 0., y: 3., blur: 10., spread: -1., color: Color::BLACK.alpha(0.18), inset: false })
        .child(label(trace.name.clone(), ty::MEDIUM, ink))
        .child(el().size(3., 3.).radius(1.5).fill(ink.alpha(0.55)))
        .child(label(trace.action, ty::XS, ink));
    cursor_mark(27., color).key("agent/cursor").child(caption)
}
