//! Paint values: gradients, shadows and transforms.

use crate::color::{ColorValue, Rgba, parse_color};
use crate::length::{Length, Units, parse_length, split_number};
use crate::tokens::{function, split_top, split_ws};

#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub color: ColorValue,
    /// Position along the gradient line or around one turn. A line can also have a pixel offset.
    pub at: Option<StopAt>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StopAt {
    pub fraction: f32,
    pub px: f32,
}

impl StopAt {
    pub fn resolve(&self, line: f32) -> f32 {
        if line > 0.0 { self.fraction + self.px / line } else { self.fraction }
    }
}

fn stop_at(s: &str) -> Option<StopAt> {
    let s = s.trim();
    if let Some(p) = s.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|v| StopAt { fraction: v / 100.0, px: 0.0 });
    }
    match parse_length(s, &Units { em: 16.0, rem: 16.0, vw: 0.0, vh: 0.0 })? {
        Length::Calc { px, pct } => Some(StopAt { fraction: pct / 100.0, px }),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Image {
    /// Angle in radians, CSS convention (0 up, π/2 right).
    Linear { angle: f32, stops: Vec<Stop>, repeating: bool },
    Radial { center: [f32; 2], circle: bool, stops: Vec<Stop>, repeating: bool },
    /// Angular origin in radians, clockwise from the top.
    Conic { from: f32, center: [f32; 2], stops: Vec<Stop> },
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transform {
    Translate(Length, Length),
    Scale(f32, f32),
    Rotate(f32),
    Skew(f32, f32),
    Matrix([f32; 6]),
}

pub(crate) fn angle(s: &str) -> Option<f32> {
    let (v, unit) = split_number(s)?;
    Some(match unit.to_ascii_lowercase().as_str() {
        "deg" | "" => v.to_radians(),
        "rad" => v,
        "turn" => v * std::f32::consts::TAU,
        "grad" => v * std::f32::consts::PI / 200.0,
        _ => return None,
    })
}

fn side_angle(s: &str) -> Option<f32> {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let words: Vec<String> = split_ws(s).into_iter().map(str::to_ascii_lowercase).collect();
    if words.first().map(String::as_str) != Some("to") {
        return None;
    }
    let has = |w: &str| words.iter().any(|x| x == w);
    Some(match (has("top"), has("bottom"), has("left"), has("right")) {
        (true, _, true, _) => -FRAC_PI_4,
        (true, _, _, true) => FRAC_PI_4,
        (_, true, true, _) => PI + FRAC_PI_4,
        (_, true, _, true) => PI - FRAC_PI_4,
        (true, _, _, _) => 0.0,
        (_, true, _, _) => PI,
        (_, _, true, _) => -FRAC_PI_2,
        (_, _, _, true) => FRAC_PI_2,
        _ => return None,
    })
}

fn stops(parts: &[&str], position: impl Fn(&str) -> Option<StopAt>) -> Vec<Stop> {
    let mut out = Vec::new();
    for p in parts {
        let w = split_ws(p);
        let Some(color) = w.first().and_then(|c| parse_color(c)) else { continue };
        let at = w.get(1).and_then(|x| position(x));
        out.push(Stop { color, at });
        // `red 10% 20%` is two stops.
        if let Some(second) = w.get(2).and_then(|x| position(x)) {
            out.push(Stop { color, at: Some(second) });
        }
    }
    out
}

fn conic_stop_at(s: &str) -> Option<StopAt> {
    let fraction = match s.strip_suffix('%') {
        Some(percent) => percent.parse::<f32>().ok()? / 100.0,
        None => angle(s)? / std::f32::consts::TAU,
    };
    fraction.is_finite().then_some(StopAt { fraction, px: 0.0 })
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

pub fn parse_image(s: &str) -> Option<Image> {
    let (name, body) = function(s)?;
    let parts = split_top(body, ',');
    match name.as_str() {
        "linear-gradient" | "repeating-linear-gradient" | "-webkit-linear-gradient" => {
            let first = parts.first()?;
            let (a, rest) = if let Some(a) = side_angle(first) {
                (a, &parts[1..])
            } else if let Some(a) = angle(first).filter(|_| parse_color(first).is_none()) {
                (a, &parts[1..])
            } else {
                (std::f32::consts::PI, &parts[..])
            };
            Some(Image::Linear { angle: a, stops: stops(rest, stop_at), repeating: name.starts_with("repeating") })
        }
        "radial-gradient" | "repeating-radial-gradient" => {
            let first = parts.first()?;
            let shape_given = parse_color(split_ws(first).first().copied().unwrap_or("")).is_none();
            let (circle, center, rest) = if shape_given {
                let at = first.find(" at ").map(|i| &first[i + 4..]).or_else(|| first.strip_prefix("at "));
                (first.contains("circle"), at.map(position).unwrap_or([0.5, 0.5]), &parts[1..])
            } else {
                (false, [0.5, 0.5], &parts[..])
            };
            Some(Image::Radial {
                center,
                circle,
                stops: stops(rest, stop_at),
                repeating: name.starts_with("repeating"),
            })
        }
        "conic-gradient" => {
            let first = parts.first()?;
            let given = first.starts_with("from") || first.starts_with("at");
            let from = first.strip_prefix("from ").and_then(|x| angle(split_ws(x).first().copied().unwrap_or(""))).unwrap_or(0.0);
            let center = first.find("at ").map(|i| position(&first[i + 3..])).unwrap_or([0.5, 0.5]);
            let rest = if given { &parts[1..] } else { &parts[..] };
            Some(Image::Conic { from, center, stops: stops(rest, conic_stop_at) })
        }
        "url" => Some(Image::Url(body.trim().trim_matches(['"', '\'']).to_owned())),
        _ => None,
    }
}

/// The images of a `background-image` list, each with its place among the CSS layers.
pub fn parse_image_layers(s: &str) -> Vec<(usize, Image)> {
    split_top(s, ',').into_iter().enumerate().filter_map(|(layer, s)| Some((layer, parse_image(s)?))).collect()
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
