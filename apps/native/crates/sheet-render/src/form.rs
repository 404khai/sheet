//! The native appearance of form inputs. Use the same geometry for screen,
//! bitmap and vector output. Custom controls opt out with appearance: none.
use rune::{Color, El, Icon, Shadow, el};
use sheet_css::{Rgba, cascade::Styled, style::Direction};
use sheet_model::controls::{Input, RangeInput};

use crate::color;

pub(crate) const CHECK: &str = include_str!("form/check.svg");

pub(crate) const THUMB_DROP: f32 = 1.5;
pub(crate) const THUMB_BLUR: f32 = 4.;
pub(crate) const THUMB_SHADOW: f32 = 0.20;
pub(crate) const THUMB_LINE: f32 = 0.5;
pub(crate) const THUMB_EDGE: f32 = 0.09;

pub(crate) struct Part {
    pub rect: [f32; 4],
    pub radius: f32,
    pub fill: Rgba,
    pub thumb: bool,
}

pub(crate) struct Control {
    pub parts: Vec<Part>,
    pub check: Option<[f32; 3]>,
    pub kind: Input,
    pub opacity: f32,
}

pub fn tint(node: &Styled, kind: Input) -> Rgba {
    node.style.accent_color.unwrap_or_else(|| {
        if kind == Input::Switch { Rgba::rgb8(52, 199, 89) } else { Rgba::rgb8(0, 122, 255) }
    })
}

/// The thumb centre runs from one semicircle centre to the other.
pub fn range_thumb(w: f32, h: f32) -> f32 { (h * 0.84).min(w).min(28.).max(0.) }

pub(crate) fn control(node: &Styled, w: f32, h: f32) -> Option<Control> {
    if node.style.appearance_none || w <= 0. || h <= 0. { return None; }
    let kind = Input::of(node.tag()?, &node.attributes)?;
    let checked = node.attributes.contains_key("checked");
    let rtl = node.style.direction == Direction::Rtl;
    let accent = tint(node, kind);
    let muted = Rgba::rgb8(126, 128, 137).with_alpha(0.35);
    let white = Rgba::WHITE;
    let opacity = if node.attributes.contains_key("disabled") { 0.46 } else { 1. };
    let mut parts = Vec::with_capacity(3);
    let mut check = None;
    let mut part = |rect, radius, fill, thumb| parts.push(Part { rect, radius, fill, thumb });
    match kind {
        Input::Switch => {
            let height = h.min(w);
            let pad = height * 2. / 31.;
            let d = height - 2. * pad;
            part([0., (h - height) / 2., w, height], height / 2., if checked { accent } else { muted }, false);
            let left = if checked != rtl { w - pad - d } else { pad };
            part([left, (h - d) / 2., d, d], d / 2., white, true);
        }
        Input::Range => {
            let fraction = RangeInput::from_attributes(&node.attributes).fraction();
            let d = range_thumb(w, h);
            let center = d * 0.5 + (w - d) * if rtl { 1. - fraction } else { fraction };
            let thick = (h * 0.17).min(6.);
            let y = (h - thick) * 0.5;
            part([0., y, w, thick], thick / 2., muted, false);
            let (left, filled) = if rtl { (center, w - center) } else { (0., center) };
            part([left, y, filled, thick], thick / 2., accent, false);
            part([center - d / 2., (h - d) / 2., d, d], d / 2., white, true);
        }
        Input::Radio | Input::Checkbox => {
            let d = h.min(w);
            let r = if kind == Input::Radio { d / 2. } else { d * 0.28 };
            let (x, y) = ((w - d) / 2., (h - d) / 2.);
            part([x, y, d, d], r, if checked { accent } else { muted }, false);
            if checked && kind == Input::Checkbox {
                check = Some([x, y, d]);
            } else {
                let pad = d * if checked { 0.26 } else { 0.085 };
                part([x + pad, y + pad, d - 2. * pad, d - 2. * pad], r - pad, white, false);
            }
        }
    }
    Some(Control { parts, check, kind, opacity })
}

impl Control {
    pub fn draw(self, w: f32, h: f32) -> El {
        let mut group = el().absolute(0., 0.).size(w, h).opacity(self.opacity);
        for part in self.parts {
            let [x, y, width, height] = part.rect;
            let mut item = el().absolute(x, y).size(width, height).radius(part.radius).fill(color(part.fill));
            if part.thumb {
                item = item.key("form/thumb")
                    .box_shadow(Shadow { x: 0., y: THUMB_DROP, blur: THUMB_BLUR, spread: 0., color: Color::BLACK.alpha(THUMB_SHADOW), inset: false })
                    .border(THUMB_LINE, Color::BLACK.alpha(THUMB_EDGE));
            }
            if self.kind == Input::Switch {
                item = item.animated_changes().motion(rune::Spring::new(0.21, 0.04));
            }
            group = group.child(item);
        }
        if let Some([x, y, size]) = self.check {
            static MARK: Icon = Icon::svg("glyphwork/solid/check", CHECK);
            group = group.child(rune::icon(&MARK, size).absolute(x, y).color(Color::WHITE));
        }
        group
    }
}
