//! The inspector's values: CSS as people read it in fields (a hex and a percentage, degrees, a
//! bare number of pixels) and back, and the pen tool's path data. Pure, so it is tested here.

use sheet_css::Rgba;

/// A colour as the Fill row shows it: six hex digits (no `#`, upper case) and its opacity
/// as a whole percentage.
#[derive(Clone, Debug, PartialEq)]
pub struct Paint {
    pub hex: String,
    pub alpha: u8,
}

impl Paint {
    /// The solid colour a CSS value names, or `None` for gradients, images and `currentColor`.
    pub fn parse(css: &str) -> Option<Paint> {
        let sheet_css::color::ColorValue::Rgba(c) = sheet_css::color::parse_color(css)? else { return None };
        Some(Self::from_rgba(c))
    }

    pub fn from_rgba(c: Rgba) -> Self {
        let hex = c.with_alpha(1.0).to_hex().trim_start_matches('#').to_ascii_uppercase();
        Paint { hex, alpha: (c.a * 100.0).round().clamp(0.0, 100.0) as u8 }
    }

    pub fn rgba(&self) -> Option<Rgba> {
        let h = self.hex.trim().trim_start_matches('#');
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
        let h = match h.len() {
            3 => h.chars().flat_map(|c| [c, c]).collect::<String>(),
            6 => h.to_owned(),
            _ => return None,
        };
        let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Rgba::rgb8(byte(0)?, byte(2)?, byte(4)?).with_alpha(f32::from(self.alpha.min(100)) / 100.0))
    }

    /// The CSS to write: `#rrggbb` when opaque, else `rgba(…)`.
    pub fn css(&self) -> Option<String> {
        let c = self.rgba()?;
        if self.alpha >= 100 {
            return Some(c.to_hex());
        }
        let b = |v: f32| (v * 255.0).round() as u8;
        Some(format!("rgba({}, {}, {}, {})", b(c.r), b(c.g), b(c.b), f32::from(self.alpha) / 100.0))
    }
}

/// A percentage typed into a field (`40`, `40%`, `0.4` reads as 40%), clamped to 0–100.
pub fn percent(input: &str) -> Option<u8> {
    let s = input.trim().trim_end_matches('%').trim();
    let v: f32 = s.parse().ok()?;
    let v = if v <= 1.0 && s.contains('.') { v * 100.0 } else { v };
    Some(v.round().clamp(0.0, 100.0) as u8)
}

/// The number a field shows, read as a scrub's start: `12`, `12px`, `45°` and `40%` read;
/// other units (`2rem`, `auto`) do not.
pub fn number(input: &str) -> Option<f32> {
    let s = input.trim();
    let s = s.strip_suffix("px").or_else(|| s.strip_suffix('°')).or_else(|| s.strip_suffix('%')).unwrap_or(s);
    s.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

/// A length typed as a bare number gets `px`; anything else is kept as typed.
pub fn length(input: &str) -> String {
    let s = input.trim();
    if s.parse::<f64>().is_ok() { format!("{s}px") } else { s.to_owned() }
}

/// A pixel value as a field shows it: `12px` reads `12`; other units stay.
pub fn bare_px(css: &str) -> String {
    let s = css.trim();
    s.strip_suffix("px").filter(|n| n.parse::<f64>().is_ok()).unwrap_or(s).to_owned()
}

/// The degrees of the `rotate(…)` in a `transform`, 0 when there is none.
pub fn rotation(transform: Option<&str>) -> f32 {
    let Some(t) = transform else { return 0.0 };
    let Some(start) = t.find("rotate(") else { return 0.0 };
    let inner = &t[start + 7..];
    let Some(end) = inner.find(')') else { return 0.0 };
    let v = inner[..end].trim();
    if let Some(d) = v.strip_suffix("deg") {
        d.trim().parse().unwrap_or(0.0)
    } else if let Some(r) = v.strip_suffix("turn") {
        r.trim().parse::<f32>().map(|r| r * 360.0).unwrap_or(0.0)
    } else if let Some(r) = v.strip_suffix("rad") {
        r.trim().parse::<f32>().map(f32::to_degrees).unwrap_or(0.0)
    } else {
        v.parse().unwrap_or(0.0)
    }
}

/// `transform` with its rotation set to `deg`, keeping any other functions; `None` when
/// nothing is left.
pub fn with_rotation(transform: Option<&str>, deg: f32) -> Option<String> {
    let rest: Vec<&str> = match transform {
        Some(t) => split_functions(t).into_iter().filter(|f| !f.starts_with("rotate(")).collect(),
        None => Vec::new(),
    };
    let mut parts: Vec<String> = rest.into_iter().map(str::to_owned).collect();
    if deg.abs() > 0.001 {
        let d = (deg * 100.0).round() / 100.0;
        parts.push(format!("rotate({d}deg)"));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn split_functions(t: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut start = None;
    for (i, c) in t.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0
                    && let Some(s) = start.take()
                {
                    out.push(t[s..=i].trim());
                }
            }
            c if !c.is_whitespace() && start.is_none() && depth == 0 => start = Some(i),
            _ => {}
        }
    }
    out
}

/// One point of a pen path in page points, with the handle a drag pulled out of it (the
/// incoming handle mirrors it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PenPoint {
    pub at: [f32; 2],
    pub out: Option<[f32; 2]>,
}

impl PenPoint {
    fn handle_in(&self) -> Option<[f32; 2]> {
        self.out.map(|o| [2.0 * self.at[0] - o[0], 2.0 * self.at[1] - o[1]])
    }
}

/// SVG path data through `points`, each point shifted by `origin`: straight where neither end
/// has a handle, a cubic curve otherwise; `closed` joins the last point back to the first.
pub fn pen_d(points: &[PenPoint], origin: [f32; 2], closed: bool) -> String {
    let p = |v: [f32; 2]| format!("{} {}", round2(v[0] - origin[0]), round2(v[1] - origin[1]));
    let Some(first) = points.first() else { return String::new() };
    let mut d = format!("M{}", p(first.at));
    let seg = |d: &mut String, a: &PenPoint, b: &PenPoint| {
        if a.out.is_none() && b.out.is_none() {
            d.push_str(&format!("L{}", p(b.at)));
        } else {
            d.push_str(&format!("C{} {} {}", p(a.out.unwrap_or(a.at)), p(b.handle_in().unwrap_or(b.at)), p(b.at)));
        }
    };
    for w in points.windows(2) {
        seg(&mut d, &w[0], &w[1]);
    }
    if closed && points.len() > 2 {
        if let Some(last) = points.last() {
            seg(&mut d, last, first);
        }
        d.push('Z');
    }
    d
}

/// The box a pen path covers, points and handles both: `[x, y, w, h]` in page points.
pub fn pen_bounds(points: &[PenPoint]) -> [f32; 4] {
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    for pt in points {
        for v in [Some(pt.at), pt.out, pt.handle_in()].into_iter().flatten() {
            for k in 0..2 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
    }
    if !lo[0].is_finite() {
        return [0.0; 4];
    }
    [lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]]
}

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

/// An editable CSS shadow layer. The inspector leaves unfamiliar syntax in its manual field.
#[derive(Clone)]
pub struct ShadowLayer {
    pub index: usize,
    pub lengths: [f32; 4],
    pub color: Option<String>,
    pub inset: bool,
}

pub fn shadow_parts<'a>(property: &str, value: &'a str) -> Vec<&'a str> {
    use sheet_css::tokens::{split_top, split_ws};
    if value.trim().is_empty() || value.trim() == "none" {
        Vec::new()
    } else if property == "filter" {
        split_ws(value)
    } else {
        split_top(value, ',')
    }
}

impl ShadowLayer {
    pub fn parse(property: &str, index: usize, raw: &str) -> Option<Self> {
        use sheet_css::tokens::{function, split_ws};
        let raw = if property == "filter" {
            let (name, body) = function(raw)?;
            if name != "drop-shadow" { return None; }
            body
        } else {
            raw
        };
        let mut lengths = [0.0; 4];
        let mut count = 0;
        let mut color = None;
        let mut inset = false;
        let box_shadow = property == "box-shadow";
        for token in split_ws(raw) {
            if box_shadow && token == "inset" && !inset {
                inset = true;
            } else if let Some(value) = token.strip_suffix("px").or_else(|| (token == "0").then_some(token)).and_then(number) {
                if count >= if box_shadow { 4 } else { 3 } { return None; }
                lengths[count] = value;
                count += 1;
            } else if color.is_none() && sheet_css::color::parse_color(token).is_some() {
                color = Some(token.to_owned());
            } else {
                return None;
            }
        }
        (count >= 2 && lengths[2] >= 0.0).then_some(Self { index, lengths, color, inset })
    }

    pub fn replace(&self, property: &str, raw: &str) -> Option<String> {
        let mut parts: Vec<String> = shadow_parts(property, raw).into_iter().map(str::to_owned).collect();
        let [x, y, blur, spread] = self.lengths;
        let mut layer = format!("{x}px {y}px {blur}px");
        if property == "box-shadow" {
            layer.push_str(&format!(" {spread}px"));
        }
        if let Some(color) = &self.color {
            layer.push(' ');
            layer.push_str(color);
        }
        if self.inset {
            layer.push_str(" inset");
        }
        *parts.get_mut(self.index)? = if property == "filter" { format!("drop-shadow({layer})") } else { layer };
        Some(parts.join(if property == "filter" { " " } else { ", " }))
    }
}

pub fn replace_drop_shadow(value: &str, shadow: Option<&str>) -> Option<String> {
    let mut parts = shadow_parts("filter", value);
    parts.retain(|part| !sheet_css::tokens::function(part).is_some_and(|(name, _)| name == "drop-shadow"));
    parts.extend(shadow);
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The argument of the first `name(…)` in a `filter` / `backdrop-filter` list.
pub fn filter_arg<'a>(value: &'a str, name: &str) -> Option<&'a str> {
    shadow_parts("filter", value).into_iter().filter_map(sheet_css::tokens::function).find(|(n, _)| n == name).map(|(_, body)| body.trim())
}

/// `value` with `name(arg)` in place of its first `name(…)` (or appended), or removed with
/// `None`; other functions keep their order. `None` when nothing is left.
pub fn with_filter(value: &str, name: &str, arg: Option<&str>) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut placed = false;
    for part in shadow_parts("filter", value) {
        if !placed && sheet_css::tokens::function(part).is_some_and(|(n, _)| n == name) {
            if let Some(a) = arg { parts.push(format!("{name}({a})")); }
            placed = true;
        } else {
            parts.push(part.to_owned());
        }
    }
    if let (Some(a), false) = (arg, placed) {
        parts.push(format!("{name}({a})"));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// A single dimension with its authored unit. Expressions and mixed values stay editable as text.
pub fn dimension(value: &str) -> Option<(f32, &str)> {
    let unit = ["vmin", "vmax", "rem", "px", "em", "ch", "ex", "vw", "vh", "pt", "pc", "cm", "mm", "in", "%"]
        .into_iter().find(|unit| value.ends_with(unit))?;
    Some((number(value.strip_suffix(unit)?)?, unit))
}
