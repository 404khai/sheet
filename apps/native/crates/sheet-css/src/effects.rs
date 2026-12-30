//! Named layer effects. Keep their editable grouping and visibility separate
//! from authored CSS shadows and filters, then compose after the cascade.
use crate::color::{ColorValue, Rgba, parse_color};
use crate::paint::{FilterOp, Shadow};
use crate::style::EffectsStyle;
use crate::tokens::{function, split_ws};

pub const PROPERTY: &str = "-sheet-effects";
pub const MAX_LAYERS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    DropShadow, InnerShadow, OuterGlow, InnerGlow, Bevel, Overlay, Blur, Backdrop, Noise,
}

impl Kind {
    pub const ALL: [Self; 9] = [
        Self::DropShadow, Self::InnerShadow, Self::OuterGlow, Self::InnerGlow, Self::Bevel,
        Self::Overlay, Self::Blur, Self::Backdrop, Self::Noise,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::DropShadow => "drop-shadow",
            Self::InnerShadow => "inner-shadow",
            Self::OuterGlow => "outer-glow",
            Self::InnerGlow => "inner-glow",
            Self::Bevel => "bevel",
            Self::Overlay => "color-overlay",
            Self::Blur => "blur",
            Self::Backdrop => "backdrop-blur",
            Self::Noise => "noise",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub kind: Kind,
    pub hidden: bool,
    pub color: Rgba,
    pub highlight: Rgba,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub angle: f32,
    pub size: f32,
    pub amount: f32,
}

impl Layer {
    pub fn new(kind: Kind) -> Self {
        let color = match kind {
            Kind::InnerGlow | Kind::OuterGlow => Rgba::rgb8(142, 113, 255).with_alpha(0.8),
            Kind::Overlay => Rgba::rgb8(92, 82, 240).with_alpha(0.4),
            Kind::Bevel => Rgba::BLACK.with_alpha(0.45),
            _ => Rgba::BLACK.with_alpha(0.25),
        };
        let glow = matches!(kind, Kind::OuterGlow | Kind::InnerGlow);
        Self {
            kind, color, hidden: false, highlight: Rgba::WHITE.with_alpha(0.75),
            x: 0., y: 4., blur: if glow { 24. } else if kind == Kind::Bevel { 6. } else { 12. },
            spread: if glow { 3. } else { 0. }, angle: 135., size: if kind == Kind::Noise { 1. } else { 4. },
            amount: 20.,
        }
    }

    fn parse(value: &str) -> Option<Self> {
        let (name, body) = function(value)?;
        let kind = Kind::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(&name))?;
        let mut layer = Self::new(kind);
        let mut args = split_ws(body).into_iter().peekable();
        layer.hidden = args.next_if(|w| w.eq_ignore_ascii_case("hidden")).is_some();
        let number = |word: &str, unit: &str, lo: f32, hi: f32| {
            let n = word.len().checked_sub(unit.len())?;
            let (head, tail) = word.split_at_checked(n)?;
            tail.eq_ignore_ascii_case(unit).then(|| head.parse::<f32>().ok().filter(|v| v.is_finite() && (lo..=hi).contains(v)))?
        };
        let color = |word| match parse_color(word)? { ColorValue::Rgba(c) => Some(c), _ => None };
        match kind {
            Kind::DropShadow | Kind::InnerShadow | Kind::OuterGlow | Kind::InnerGlow => {
                if matches!(kind, Kind::DropShadow | Kind::InnerShadow) {
                    layer.x = number(args.next()?, "px", -500., 500.)?;
                    layer.y = number(args.next()?, "px", -500., 500.)?;
                }
                layer.blur = number(args.next()?, "px", 0., 250.)?;
                layer.spread = number(args.next()?, "px", -250., 250.)?;
                layer.color = color(args.next()?)?;
            }
            Kind::Bevel => {
                layer.size = number(args.next()?, "px", 0., 100.)?;
                layer.blur = number(args.next()?, "px", 0., 250.)?;
                layer.angle = number(args.next()?, "deg", 0., 360.)?;
                layer.highlight = color(args.next()?)?;
                layer.color = color(args.next()?)?;
            }
            Kind::Overlay => layer.color = color(args.next()?)?,
            Kind::Blur | Kind::Backdrop => layer.blur = number(args.next()?, "px", 0., 250.)?,
            Kind::Noise => {
                layer.amount = number(args.next()?, "%", 0., 100.)?;
                layer.size = number(args.next()?, "px", 0.25, 32.)?;
            }
        }
        args.next().is_none().then_some(layer)
    }

    fn css(&self) -> String {
        let Self { kind, hidden, color, highlight, x, y, blur, spread, angle, size, amount } = *self;
        let ink = color.to_hex();
        let args = match kind {
            Kind::DropShadow | Kind::InnerShadow => format!("{x}px {y}px {blur}px {spread}px {ink}"),
            Kind::InnerGlow | Kind::OuterGlow => format!("{blur}px {spread}px {ink}"),
            Kind::Bevel => format!("{size}px {blur}px {angle}deg {} {ink}", highlight.to_hex()),
            Kind::Overlay => ink,
            Kind::Blur | Kind::Backdrop => format!("{blur}px"),
            Kind::Noise => format!("{amount}% {size}px"),
        };
        format!("{}({}{args})", kind.name(), if hidden { "hidden " } else { "" })
    }
}

pub fn parse(value: &str) -> Option<Vec<Layer>> {
    if value.trim().eq_ignore_ascii_case("none") { return Some(vec![]); }
    let parts = split_ws(value);
    if parts.is_empty() || parts.len() > MAX_LAYERS { return None; }
    parts.into_iter().map(Layer::parse).collect()
}

pub fn css(layers: &[Layer]) -> String {
    if layers.is_empty() { return "none".into(); }
    layers.iter().map(Layer::css).collect::<Vec<_>>().join(" ")
}

impl EffectsStyle {
    pub(crate) fn compose_layers(&mut self) {
        self.composed_filter = 0;
        self.composed_backdrop = 0;
        for layer in self.layers.iter().filter(|l| !l.hidden) {
            let shadow = |x, y, inset, color| Shadow {
                x, y, inset, color: ColorValue::Rgba(color), blur: layer.blur, spread: layer.spread,
            };
            match layer.kind {
                Kind::DropShadow | Kind::InnerShadow => self.shadows.push(shadow(layer.x, layer.y, layer.kind == Kind::InnerShadow, layer.color)),
                Kind::InnerGlow | Kind::OuterGlow => self.shadows.push(shadow(0., 0., layer.kind == Kind::InnerGlow, layer.color)),
                Kind::Bevel => {
                    let (sin, cos) = layer.angle.to_radians().sin_cos();
                    let (x, y) = (layer.size * sin, -layer.size * cos);
                    self.shadows.push(shadow(x, y, true, layer.highlight));
                    self.shadows.push(shadow(-x, -y, true, layer.color));
                }
                Kind::Blur => {
                    self.filter.push(FilterOp::Blur(layer.blur));
                    self.composed_filter += 1;
                }
                Kind::Backdrop => {
                    self.backdrop_filter.push(FilterOp::Blur(layer.blur));
                    self.composed_backdrop += 1;
                }
                // These operate on the painted subtree, preserving its alpha.
                Kind::Noise | Kind::Overlay => {}
            }
        }
    }
}
