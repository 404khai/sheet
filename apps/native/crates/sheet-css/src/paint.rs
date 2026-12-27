//! Paint values: gradients, shadows and transforms.

use crate::color::{ColorValue, Rgba, parse_color};
use crate::length::{Length, Units, negative_literal, parse_length, split_number};
use crate::tokens::{corner_radii, four, function, split_top, split_ws};

#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub color: ColorValue,
    /// Position along the gradient line or around one turn. A line can also have a pixel offset.
    pub at: Option<StopAt>,
    /// Where the color is halfway to the next stop's (`red, 30%, blue`), instead of the middle.
    pub hint: Option<StopAt>,
}

/// The color space a gradient mixes its stops in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Space {
    #[default]
    Srgb,
    SrgbLinear,
    Lab,
    Lch(HueArc),
    Oklab,
    Oklch(HueArc),
}

/// Which way around the hue circle an `lch` or `oklch` gradient goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HueArc {
    #[default]
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

impl HueArc {
    pub(crate) fn parse(word: &str) -> Option<HueArc> {
        Some(match word {
            "shorter" => Self::Shorter,
            "longer" => Self::Longer,
            "increasing" => Self::Increasing,
            "decreasing" => Self::Decreasing,
            _ => return None,
        })
    }
}

impl Space {
    pub(crate) fn parse(name: &str, arc: Option<HueArc>) -> Option<Space> {
        let arc = arc.unwrap_or_default();
        Some(match name {
            "srgb" => Self::Srgb,
            "srgb-linear" => Self::SrgbLinear,
            "lab" => Self::Lab,
            "lch" => Self::Lch(arc),
            "oklab" => Self::Oklab,
            "oklch" => Self::Oklch(arc),
            _ => return None,
        })
    }

    /// The color `t` of the way from `a` to `b`, faded colors counting for less.
    pub fn mix(self, a: Rgba, b: Rgba, t: f32) -> Rgba {
        let arc = match self {
            Space::Srgb => return a.mix(b, t, false),
            Space::Oklab => return a.mix(b, t, true),
            Space::SrgbLinear => return a.to_linear().mix(b.to_linear(), t, false).to_encoded(),
            Space::Lab => {
                let (from, to) = (a.to_lab(), b.to_lab());
                let alpha = a.a + (b.a - a.a) * t;
                if alpha <= 0.0 {
                    return Rgba::TRANSPARENT;
                }
                return Rgba::from_lab(std::array::from_fn(|i| (from[i] * a.a * (1.0 - t) + to[i] * b.a * t) / alpha), alpha);
            }
            Space::Lch(arc) | Space::Oklch(arc) => arc,
        };
        let ok = matches!(self, Space::Oklch(_));
        let gray = if ok { 0.002 } else { 0.1 };
        let polar = |c: Rgba| {
            let [l, x, y] = if ok { c.to_oklab() } else { c.to_lab() };
            (l, x.hypot(y), y.atan2(x).to_degrees().rem_euclid(360.0))
        };
        let ((l0, c0, mut h0), (l1, c1, mut h1)) = (polar(a), polar(b));
        // A gray has no hue of its own. A clear color still does.
        if c0 < gray { h0 = h1 }
        if c1 < gray { h1 = h0 }
        let mut turn = h1 - h0;
        match arc {
            HueArc::Shorter if turn > 180.0 => turn -= 360.0,
            HueArc::Shorter if turn < -180.0 => turn += 360.0,
            HueArc::Longer if turn > 0.0 && turn < 180.0 => turn -= 360.0,
            HueArc::Longer if turn > -180.0 && turn <= 0.0 => turn += 360.0,
            HueArc::Increasing if turn < 0.0 => turn += 360.0,
            HueArc::Decreasing if turn > 0.0 => turn -= 360.0,
            _ => {}
        }
        let alpha = a.a + (b.a - a.a) * t;
        if alpha <= 0.0 {
            return Rgba::TRANSPARENT;
        }
        let part = |x: f32, y: f32| (x * a.a * (1.0 - t) + y * b.a * t) / alpha;
        let (c, h) = (part(c0, c1), (h0 + turn * t).to_radians());
        let mixed = [part(l0, l1), c * h.cos(), c * h.sin()];
        if ok { Rgba::from_oklab(mixed, alpha) } else { Rgba::from_lab(mixed, alpha) }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stops {
    pub list: Vec<Stop>,
    pub space: Space,
}

/// How far a radial gradient reaches from its center.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    FarthestCorner,
    FarthestSide,
    ClosestCorner,
    ClosestSide,
    /// Horizontal and vertical radii; percentages are of the box's width and height.
    Radii(Length, Length),
}

impl Reach {
    /// The radii in a `w`×`h` box, for a gradient centered at `center` (fractions of the box).
    pub fn radii(&self, center: [f32; 2], circle: bool, w: f32, h: f32) -> [f32; 2] {
        let (cx, cy) = (center[0] * w, center[1] * h);
        let far = [cx.abs().max((w - cx).abs()), cy.abs().max((h - cy).abs())];
        let near = [cx.abs().min((w - cx).abs()), cy.abs().min((h - cy).abs())];
        let side = |[x, y]: [f32; 2], farthest: bool| match circle {
            true if farthest => [x.max(y); 2],
            true => [x.min(y); 2],
            false => [x, y],
        };
        let corner = |[x, y]: [f32; 2]| if circle { [x.hypot(y); 2] } else { [x * std::f32::consts::SQRT_2, y * std::f32::consts::SQRT_2] };
        match self {
            Self::FarthestCorner => corner(far),
            Self::ClosestCorner => corner(near),
            Self::FarthestSide => side(far, true),
            Self::ClosestSide => side(near, false),
            Self::Radii(x, y) => [x.resolve(w).unwrap_or(0.0).max(0.0), y.resolve(h).unwrap_or(0.0).max(0.0)],
        }
    }
}

/// Where a color or a halfway point sits on a gradient's line; percentages are of the line.
#[derive(Clone, Debug, PartialEq)]
pub struct StopAt(Length);

impl StopAt {
    /// The fraction of a line `line` points long this is at. Points count for nothing on a line
    /// that has none.
    pub fn resolve(&self, line: f32) -> f32 {
        match &self.0 {
            Length::Calc { px, pct } if line > 0.0 => pct / 100.0 + px / line,
            Length::Calc { pct, .. } => pct / 100.0,
            at if line > 0.0 => at.resolve(line).unwrap_or(0.0) / line,
            _ => 0.0,
        }
    }
}

fn stop_at(s: &str, u: &Units) -> Option<StopAt> {
    let s = s.trim();
    if let Some(p) = s.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|v| StopAt(Length::pct(v)));
    }
    parse_length(s, u).filter(Length::is_size).map(StopAt)
}

/// Where a linear gradient's line points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LinearDirection {
    /// Radians, CSS convention (0 up, π/2 right).
    Angle(f32),
    /// `to top right` and the like: its angle follows the box's proportions, so that the color
    /// halfway runs through the two corners beside the one it names.
    Corner { right: bool, bottom: bool },
}

impl LinearDirection {
    /// The unit vector the line follows in a `w`×`h` box, y pointing down.
    pub fn resolve(self, w: f32, h: f32) -> (f32, f32) {
        match self {
            // What `sin` and `cos` leave of a zero would tilt the line of `to right`.
            Self::Angle(angle) => {
                let flat = |v: f32| if v.abs() < 1e-6 { 0.0 } else { v };
                (flat(angle.sin()), flat(-angle.cos()))
            }
            Self::Corner { right, bottom } => {
                let (sx, sy) = (if right { 1.0 } else { -1.0 }, if bottom { 1.0 } else { -1.0 });
                let diagonal = w.hypot(h);
                if diagonal > 0.0 {
                    (sx * h / diagonal, sy * w / diagonal)
                } else {
                    (sx * std::f32::consts::FRAC_1_SQRT_2, sy * std::f32::consts::FRAC_1_SQRT_2)
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Image {
    Linear { direction: LinearDirection, stops: Stops, repeating: bool },
    Radial { center: [f32; 2], circle: bool, reach: Reach, stops: Stops, repeating: bool },
    /// Angular origin in radians, clockwise from the top.
    Conic { from: f32, center: [f32; 2], stops: Stops },
    Url(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: ColorValue,
    pub inset: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Transform {
    Translate(Length, Length),
    Scale(f32, f32),
    Rotate(f32),
    Skew(f32, f32),
    Matrix([f32; 6]),
}

fn angle(s: &str) -> Option<f32> {
    let (v, unit) = split_number(s)?;
    Some(match unit.to_ascii_lowercase().as_str() {
        "deg" | "" => v.to_radians(),
        "rad" => v,
        "turn" => v * std::f32::consts::TAU,
        "grad" => v * std::f32::consts::PI / 200.0,
        _ => return None,
    })
}

fn side_or_corner(s: &str) -> Option<LinearDirection> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let words: Vec<String> = split_ws(s).into_iter().map(str::to_ascii_lowercase).collect();
    if words.first().map(String::as_str) != Some("to") {
        return None;
    }
    let has = |w: &str| words.iter().any(|x| x == w);
    let (top, bottom, left, right) = (has("top"), has("bottom"), has("left"), has("right"));
    Some(match (top || bottom, left || right) {
        (true, true) => LinearDirection::Corner { right, bottom },
        (true, false) => LinearDirection::Angle(if top { 0.0 } else { PI }),
        (false, true) => LinearDirection::Angle(if left { -FRAC_PI_2 } else { FRAC_PI_2 }),
        (false, false) => return None,
    })
}

fn stops(parts: &[&str], position: impl Fn(&str) -> Option<StopAt>) -> Vec<Stop> {
    let mut out: Vec<Stop> = Vec::new();
    for p in parts {
        let w = split_ws(p);
        let Some(color) = w.first().and_then(|c| parse_color(c)) else {
            if let ([hint], Some(before)) = (w.as_slice(), out.last_mut()) {
                before.hint = position(hint);
            }
            continue;
        };
        let at = w.get(1).and_then(|x| position(x));
        out.push(Stop { color, at, hint: None });
        // `red 10% 20%` is two stops.
        if let Some(second) = w.get(2).and_then(|x| position(x)) {
            out.push(Stop { color, at: Some(second), hint: None });
        }
    }
    out
}

fn conic_stop_at(s: &str) -> Option<StopAt> {
    let percent = match s.strip_suffix('%') {
        Some(percent) => percent.parse::<f32>().ok()?,
        None => angle(s)? / std::f32::consts::TAU * 100.0,
    };
    percent.is_finite().then_some(StopAt(Length::pct(percent)))
}

fn position(s: &str) -> [f32; 2] {
    let mut out = [0.5, 0.5];
    let words = split_ws(s);
    let mut axis = 0;
    for w in words {
        match w.to_ascii_lowercase().as_str() {
            "left" => out[0] = 0.0,
            "right" => out[0] = 1.0,
            "top" => out[1] = 0.0,
            "bottom" => out[1] = 1.0,
            "center" => {}
            x => {
                if let Some(v) = x.strip_suffix('%').and_then(|v| v.parse::<f32>().ok()) {
                    out[axis.min(1)] = v / 100.0;
                }
            }
        }
        axis += 1;
    }
    out
}

/// Takes `in oklab` (or another space) out of a gradient's first argument. `None` for the space
/// when it isn't given or Sheet doesn't mix in it.
fn take_space(first: &str) -> (String, Option<Space>) {
    let mut words = split_ws(first);
    let Some(at) = words.iter().position(|w| w.eq_ignore_ascii_case("in")) else { return (first.trim().to_owned(), None) };
    let name = words.get(at + 1).map(|w| w.to_ascii_lowercase()).unwrap_or_default();
    let arc = words.get(at + 2).and_then(|w| HueArc::parse(&w.to_ascii_lowercase()));
    let end = (at + if arc.is_some() { 4 } else { 2 }).min(words.len());
    words.drain(at..end);
    (words.join(" "), Space::parse(&name, arc))
}

/// A gradient mixes in sRGB unless one of its colors is written in a newer space.
fn default_space(parts: &[&str]) -> Space {
    let newer = |part: &&str| {
        let part = part.trim_start().to_ascii_lowercase();
        ["oklch(", "oklab(", "lch(", "lab(", "color("].iter().any(|name| part.starts_with(name))
    };
    if parts.iter().any(newer) { Space::Oklab } else { Space::Srgb }
}

/// A radial gradient's shape and size: `circle`, `closest-side`, `40px`, `50% 30%`.
fn reach(words: &[&str], u: &Units) -> (bool, Reach) {
    let mut circle = words.contains(&"circle");
    let mut keyword = Reach::FarthestCorner;
    let mut lengths = Vec::new();
    for word in words {
        match *word {
            "farthest-corner" => keyword = Reach::FarthestCorner,
            "farthest-side" => keyword = Reach::FarthestSide,
            "closest-corner" => keyword = Reach::ClosestCorner,
            "closest-side" => keyword = Reach::ClosestSide,
            word => lengths.extend(parse_length(word, u)),
        }
    }
    match lengths.as_slice() {
        [r] => {
            circle = true;
            (circle, Reach::Radii(r.clone(), r.clone()))
        }
        [x, y] => (false, Reach::Radii(x.clone(), y.clone())),
        _ => (circle, keyword),
    }
}

/// One layer of a `background-image` or a `mask-image`, on an element whose lengths are in `u`.
pub fn parse_image(s: &str, u: &Units) -> Option<Image> {
    let (name, body) = function(s)?;
    if name == "url" {
        return Some(Image::Url(body.trim().trim_matches(['"', '\'']).to_owned()));
    }
    let parts = split_top(body, ',');
    let (first, space) = take_space(parts.first()?);
    let first = first.as_str();
    let space = space.unwrap_or_else(|| default_space(&parts));
    // The first argument is a setting, unless it is already a color.
    let rest = |given: bool| if given || first.is_empty() { &parts[1..] } else { &parts[..] };
    match name.as_str() {
        "linear-gradient" | "repeating-linear-gradient" | "-webkit-linear-gradient" => {
            let given = side_or_corner(first).or_else(|| angle(first).filter(|_| parse_color(first).is_none()).map(LinearDirection::Angle));
            let stops = Stops { list: stops(rest(given.is_some()), |at| stop_at(at, u)), space };
            let direction = given.unwrap_or(LinearDirection::Angle(std::f32::consts::PI));
            Some(Image::Linear { direction, stops, repeating: name.starts_with("repeating") })
        }
        "radial-gradient" | "repeating-radial-gradient" => {
            let given = parse_color(split_ws(first).first().copied().unwrap_or("")).is_none();
            let lower = if given { first.to_ascii_lowercase() } else { String::new() };
            let words = split_ws(&lower);
            let at = words.iter().position(|w| *w == "at").unwrap_or(words.len());
            let (circle, reach) = reach(&words[..at], u);
            let center = words.get(at + 1..).filter(|w| !w.is_empty()).map_or([0.5, 0.5], |w| position(&w.join(" ")));
            let stops = Stops { list: stops(rest(given), |at| stop_at(at, u)), space };
            Some(Image::Radial { center, circle, reach, stops, repeating: name.starts_with("repeating") })
        }
        "conic-gradient" => {
            let given = first.starts_with("from") || first.starts_with("at");
            let from = first.strip_prefix("from ").and_then(|x| angle(split_ws(x).first().copied().unwrap_or(""))).unwrap_or(0.0);
            let center = first.find("at ").map(|i| position(&first[i + 3..])).unwrap_or([0.5, 0.5]);
            Some(Image::Conic { from, center, stops: Stops { list: stops(rest(given), conic_stop_at), space } })
        }
        _ => None,
    }
}

/// The images of a `background-image` list, each with its place among the CSS layers.
pub fn parse_image_layers(s: &str, u: &Units) -> Vec<(usize, Image)> {
    split_top(s, ',').into_iter().enumerate().filter_map(|(layer, s)| Some((layer, parse_image(s, u)?))).collect()
}

/// How big one tile of a background or a mask is.
#[derive(Clone, Debug, PartialEq)]
pub enum TileSize {
    Cover,
    Contain,
    /// The width and the height; `None` is `auto`. Percentages are of the box.
    Sides([Option<Length>; 2]),
}

impl TileSize {
    pub const AUTO: TileSize = TileSize::Sides([None, None]);

    /// The `background-size` of one layer. A side that says it is negative makes it invalid, while
    /// math that comes out negative is a size of nothing.
    pub fn parse(s: &str, u: &Units) -> Option<TileSize> {
        let side = |word: &str| match word.eq_ignore_ascii_case("auto") {
            true => Some(None),
            false => parse_length(word, u).filter(|side| side.is_size() && !negative_literal(word)).map(Some),
        };
        Some(match split_ws(s)[..] {
            [fit] if fit.eq_ignore_ascii_case("cover") => TileSize::Cover,
            [fit] if fit.eq_ignore_ascii_case("contain") => TileSize::Contain,
            [width] => TileSize::Sides([side(width)?, None]),
            [width, height] => TileSize::Sides([side(width)?, side(height)?]),
            _ => return None,
        })
    }
}

pub(crate) fn parse_drop_shadow(s: &str, u: &Units) -> Option<Shadow> {
    let mut lengths = [0.0; 3];
    let mut count = 0;
    let mut color = None;
    for part in split_ws(s) {
        if let Some(value) = parse_length(part, u).and_then(|l| l.fixed()).filter(|v| v.is_finite()) {
            *lengths.get_mut(count)? = value;
            count += 1;
        } else if color.is_none() {
            color = Some(parse_color(part)?);
        } else {
            return None;
        }
    }
    let [x, y, blur] = lengths;
    (count >= 2 && blur >= 0.0).then_some(Shadow { x, y, blur, color: color.unwrap_or(ColorValue::Current), spread: 0.0, inset: false })
}

pub fn parse_shadows(s: &str, u: &Units) -> Vec<Shadow> {
    if s.trim().eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for layer in split_top(s, ',') {
        let mut nums = Vec::new();
        let mut color = ColorValue::Rgba(Rgba::BLACK.with_alpha(1.0));
        let mut color_given = false;
        let mut inset = false;
        for p in split_ws(layer) {
            if p.eq_ignore_ascii_case("inset") {
                inset = true;
            } else if let Some(l) = parse_length(p, u).and_then(|l| l.fixed()) {
                nums.push(l);
            } else if let Some(c) = parse_color(p) {
                color = c;
                color_given = true;
            }
        }
        if !color_given {
            color = ColorValue::Current;
        }
        if nums.len() < 2 {
            continue;
        }
        out.push(Shadow {
            x: nums[0],
            y: nums[1],
            blur: nums.get(2).copied().unwrap_or(0.0).max(0.0),
            spread: nums.get(3).copied().unwrap_or(0.0),
            color,
            inset,
        });
    }
    out
}

pub fn parse_transforms(s: &str, u: &Units) -> Vec<Transform> {
    if s.trim().eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for f in split_ws(s) {
        let Some((name, body)) = function(f) else { continue };
        let a: Vec<&str> = split_top(body, ',');
        let len = |i: usize| a.get(i).and_then(|x| parse_length(x, u)).unwrap_or(Length::ZERO);
        let num = |i: usize, d: f32| {
            a.get(i)
                .and_then(|x| x.strip_suffix('%').map(|p| p.parse::<f32>().ok().map(|v| v / 100.0)).unwrap_or_else(|| x.parse().ok()))
                .unwrap_or(d)
        };
        let ang = |i: usize| a.get(i).and_then(|x| angle(x)).unwrap_or(0.0);
        out.push(match name.as_str() {
            "translate" => Transform::Translate(len(0), len(1)),
            "translatex" => Transform::Translate(len(0), Length::ZERO),
            "translatey" => Transform::Translate(Length::ZERO, len(0)),
            "translate3d" => Transform::Translate(len(0), len(1)),
            "scale" => {
                let x = num(0, 1.0);
                Transform::Scale(x, num(1, x))
            }
            "scalex" => Transform::Scale(num(0, 1.0), 1.0),
            "scaley" => Transform::Scale(1.0, num(0, 1.0)),
            "rotate" | "rotatez" => Transform::Rotate(ang(0)),
            "skew" => Transform::Skew(ang(0), ang(1)),
            "skewx" => Transform::Skew(ang(0), 0.0),
            "skewy" => Transform::Skew(0.0, ang(0)),
            "matrix" => {
                let [a, b, c, d, e, f] = a.as_slice() else { continue };
                let [Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)] =
                    [a, b, c, d, e, f].map(|value| value.trim().parse::<f32>().ok().filter(|v| v.is_finite()))
                else { continue };
                Transform::Matrix([a, b, c, d, e, f])
            }
            _ => continue,
        });
    }
    out
}

/// `mix-blend-mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    PlusLighter,
    /// A mode the GPU has no blend state for, or gets wrong for a layer that isn't opaque.
    Mixed(Mix),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mix {
    Overlay,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    Darken,
    Lighten,
}

pub fn parse_blend(s: &str) -> Blend {
    match s.trim().to_ascii_lowercase().as_str() {
        "multiply" => Blend::Multiply,
        "screen" => Blend::Screen,
        "darken" => Blend::Mixed(Mix::Darken),
        "lighten" => Blend::Mixed(Mix::Lighten),
        "plus-lighter" => Blend::PlusLighter,
        "overlay" => Blend::Mixed(Mix::Overlay),
        "color-dodge" => Blend::Mixed(Mix::ColorDodge),
        "color-burn" => Blend::Mixed(Mix::ColorBurn),
        "hard-light" => Blend::Mixed(Mix::HardLight),
        "soft-light" => Blend::Mixed(Mix::SoftLight),
        "difference" => Blend::Mixed(Mix::Difference),
        "exclusion" => Blend::Mixed(Mix::Exclusion),
        "hue" => Blend::Mixed(Mix::Hue),
        "saturation" => Blend::Mixed(Mix::Saturation),
        "color" => Blend::Mixed(Mix::Color),
        "luminosity" => Blend::Mixed(Mix::Luminosity),
        _ => Blend::Normal,
    }
}

/// One color step of a `filter`, in the order it is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorFilter {
    Brightness(f32),
    Contrast(f32),
    Saturate(f32),
    Grayscale(f32),
    Sepia(f32),
    Invert(f32),
    Opacity(f32),
    /// Radians.
    HueRotate(f32),
}

/// One function of a `filter`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilterOp {
    /// The standard deviation of the blur.
    Blur(f32),
    /// Its `blur` is the shadow's standard deviation, where a `box-shadow`'s is twice that.
    DropShadow(Shadow),
    Color(ColorFilter),
}

/// The functions of a `filter` in order: each works on what the ones before it drew. One that
/// Sheet can't read is left out.
pub fn parse_filter(s: &str, u: &Units) -> Vec<FilterOp> {
    split_ws(s).into_iter().filter_map(|f| filter_op(f, u)).collect()
}

pub(crate) fn filter_op(s: &str, u: &Units) -> Option<FilterOp> {
    let (name, body) = function(s)?;
    Some(match name.as_str() {
        "blur" if body.trim().is_empty() => FilterOp::Blur(0.0),
        "blur" => FilterOp::Blur(parse_length(body, u)?.fixed().filter(|v| v.is_finite() && *v >= 0.0)?),
        "drop-shadow" => FilterOp::DropShadow(parse_drop_shadow(body, u)?),
        name => FilterOp::Color(color_filter(name, body)?),
    })
}

fn color_filter(name: &str, body: &str) -> Option<ColorFilter> {
    let amount = |body: &str| {
        let body = body.trim();
        if body.is_empty() {
            return Some(1.0);
        }
        let value = match body.strip_suffix('%') {
            Some(percent) => percent.trim().parse::<f32>().ok()? / 100.0,
            None => body.parse::<f32>().ok()?,
        };
        value.is_finite().then_some(value.max(0.0))
    };
    Some(match name {
        "brightness" => ColorFilter::Brightness(amount(body)?),
        "contrast" => ColorFilter::Contrast(amount(body)?),
        "saturate" => ColorFilter::Saturate(amount(body)?),
        "grayscale" => ColorFilter::Grayscale(amount(body)?.min(1.0)),
        "sepia" => ColorFilter::Sepia(amount(body)?.min(1.0)),
        "invert" => ColorFilter::Invert(amount(body)?.min(1.0)),
        "opacity" => ColorFilter::Opacity(amount(body)?.min(1.0)),
        "hue-rotate" if body.trim().is_empty() => ColorFilter::HueRotate(0.0),
        "hue-rotate" => ColorFilter::HueRotate(angle(body.trim())?),
        _ => return None,
    })
}

/// The rectangle of a box that a background is placed in (`background-origin`) or ends at
/// (`background-clip`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxArea {
    Border,
    Padding,
    Content,
}

impl BoxArea {
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "border-box" => Self::Border,
            "padding-box" => Self::Padding,
            "content-box" => Self::Content,
            _ => return None,
        })
    }
}

/// Where a background layer shows (`background-clip`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundClip {
    /// Up to the edges of this box.
    Box(BoxArea),
    /// Only in the letters.
    Text,
}

impl BackgroundClip {
    pub fn parse(word: &str) -> Option<Self> {
        if word == "text" { Some(Self::Text) } else { BoxArea::parse(word).map(Self::Box) }
    }
}

/// Whether `s` matches the CSS `<position>` 1-, 2-, 3-, or 4-value grammar.
pub(crate) fn is_position(s: &str, u: &Units) -> bool {
    #[derive(Clone, Copy)]
    enum Part {
        H,
        V,
        C,
        L,
    }
    let words = split_ws(s);
    if !(1..=4).contains(&words.len()) {
        return false;
    }
    let mut parts = [Part::C; 4];
    for (i, w) in words.iter().enumerate() {
        parts[i] = match w.to_ascii_lowercase().as_str() {
            "left" | "right" => Part::H,
            "top" | "bottom" => Part::V,
            "center" => Part::C,
            _ if parse_length(w, u).and_then(|l| l.resolve(100.0)).is_some_and(f32::is_finite) => Part::L,
            _ => return false,
        };
    }
    use Part::*;
    match &parts[..words.len()] {
        [_] => true,
        [H | C | L, V | C | L] | [V, H | C] | [C, H] => true,
        [H, L, V | C] | [V, L, H | C] | [V | C, H, L] | [H | C, V, L] => true,
        [H, L, V, L] | [V, L, H, L] => true,
        _ => false,
    }
}

/// A `background-position`, `object-position` or the center of a clip shape: an offset on each
/// axis whose percentage is of the space left over. `right 10px` is `100% - 10px`.
pub fn parse_position(s: &str, u: &Units) -> [Length; 2] {
    let lower = s.to_ascii_lowercase();
    let words = split_ws(&lower);
    let mut out: [Option<Length>; 2] = [None, None];
    let mut i = 0;
    while i < words.len() {
        let word = words[i];
        let offset = |i: usize| words.get(i + 1).and_then(|w| parse_length(w, u));
        // An edge is followed by its own offset only when there are more than two words.
        let from = |i: usize| if words.len() > 2 { offset(i) } else { None };
        let (axis, value, used) = match word {
            "left" => (0, from(i).unwrap_or(Length::pct(0.0)), from(i).is_some()),
            "top" => (1, from(i).unwrap_or(Length::pct(0.0)), from(i).is_some()),
            "right" | "bottom" => {
                let back = match from(i) {
                    Some(l) => l.from_end(),
                    _ => Length::pct(100.0),
                };
                (usize::from(word == "bottom"), back, from(i).is_some())
            }
            "center" => (usize::from(out[0].is_some()), Length::pct(50.0), false),
            word => match parse_length(word, u) {
                Some(l) => (usize::from(out[0].is_some()), l, false),
                None => { i += 1; continue }
            },
        };
        out[axis] = Some(value);
        i += if used { 2 } else { 1 };
    }
    // `top left` and `center left` name the axes in the other order.
    if words.len() == 2 && matches!(words[1], "left" | "right") && words[0] == "center" {
        out = [Some(if words[1] == "left" { Length::pct(0.0) } else { Length::pct(100.0) }), Some(Length::pct(50.0))];
    }
    out.map(|l| l.unwrap_or(Length::pct(50.0)))
}

/// Corners with no radius.
const SQUARE: [[Length; 2]; 4] = [const { [Length::ZERO, Length::ZERO] }; 4];

fn parse_radii(s: &str, u: &Units) -> Option<[[Length; 2]; 4]> {
    let mut out = SQUARE;
    for (to, from) in out.iter_mut().flatten().zip(corner_radii(s)?.iter().flatten()) {
        *to = parse_length(from, u)?;
    }
    Some(out)
}

/// A `clip-path` shape.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipShape {
    /// Insets from the top, right, bottom and left, then each corner's horizontal and vertical radius.
    Inset([Length; 4], [[Length; 2]; 4]),
    /// Horizontal and vertical radii, and the center.
    Ellipse { circle: bool, radii: [ClipRadius; 2], center: [Length; 2] },
    Polygon { points: Vec<[Length; 2]>, even_odd: bool },
    Path { data: String, even_odd: bool },
}

/// How far a clip circle or ellipse reaches from its center.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipRadius {
    ClosestSide,
    FarthestSide,
    Length(Length),
}

pub fn parse_clip(s: &str, u: &Units) -> Option<ClipShape> {
    let s = s.trim();
    let (name, body) = split_ws(s).into_iter().find_map(function)?;
    let len = |w: &str| parse_length(w, u);
    let (rule, rest) = match body.split_once(',') {
        Some((first, rest)) if matches!(first.trim(), "evenodd" | "nonzero") => (first.trim() == "evenodd", rest),
        _ => (false, body),
    };
    match name.as_str() {
        "inset" => {
            let words = split_ws(body);
            let round = words.iter().position(|w| *w == "round").unwrap_or(words.len());
            let sides = words[..round].iter().map(|w| len(w)).collect::<Option<Vec<_>>>()?;
            let radii = words.get(round + 1..).and_then(|w| parse_radii(&w.join(" "), u));
            Some(ClipShape::Inset(four(&sides)?, radii.unwrap_or(SQUARE)))
        }
        "circle" | "ellipse" => {
            let words = split_ws(body);
            let at = words.iter().position(|w| *w == "at").unwrap_or(words.len());
            let radii = words[..at].iter().map(|w| match w.to_ascii_lowercase().as_str() {
                "closest-side" => Some(ClipRadius::ClosestSide),
                "farthest-side" => Some(ClipRadius::FarthestSide),
                w => len(w).map(ClipRadius::Length),
            }).collect::<Option<Vec<_>>>()?;
            let radii = match radii.as_slice() {
                [] => [ClipRadius::ClosestSide, ClipRadius::ClosestSide],
                [r] => [r.clone(), r.clone()],
                [x, y] if name == "ellipse" => [x.clone(), y.clone()],
                _ => return None,
            };
            let center = words.get(at + 1..).filter(|w| !w.is_empty()).map_or([Length::pct(50.0), Length::pct(50.0)], |w| parse_position(&w.join(" "), u));
            Some(ClipShape::Ellipse { circle: name == "circle", radii, center })
        }
        "polygon" => {
            let points = split_top(rest, ',').into_iter().map(|point| match split_ws(point).as_slice() {
                [x, y] => Some([len(x)?, len(y)?]),
                _ => None,
            }).collect::<Option<Vec<_>>>()?;
            (points.len() > 2).then_some(ClipShape::Polygon { points, even_odd: rule })
        }
        "path" => {
            let data = rest.trim().trim_matches(['"', '\'']).to_owned();
            data.bytes().all(|b| b.is_ascii_alphanumeric() || b.is_ascii_whitespace() || matches!(b, b',' | b'.' | b'-' | b'+'))
                .then_some(ClipShape::Path { data, even_odd: rule })
        }
        _ => None,
    }
}
