//! Lengths. Relative units resolve to px when the style is computed; percentages stay until
//! layout knows the containing block, kept as a linear `px + pct%` so `calc()` survives.

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Length {
    #[default]
    Auto,
    /// `px + pct% of the reference box`.
    Calc { px: f32, pct: f32 },
    /// `min-content`, `max-content`, `fit-content`.
    MinContent,
    MaxContent,
    FitContent,
}

impl Length {
    pub const ZERO: Length = Length::Calc { px: 0.0, pct: 0.0 };
    pub fn px(v: f32) -> Length {
        Length::Calc { px: v, pct: 0.0 }
    }
    pub fn pct(v: f32) -> Length {
        Length::Calc { px: 0.0, pct: v }
    }
    pub fn is_auto(&self) -> bool {
        matches!(self, Length::Auto)
    }
    /// Resolves against `reference` (the containing block's size on the axis).
    pub fn resolve(&self, reference: f32) -> Option<f32> {
        match *self {
            Length::Calc { px, pct } => Some(px + pct / 100.0 * reference),
            _ => None,
        }
    }
    /// The px part when there is no percentage.
    pub fn fixed(&self) -> Option<f32> {
        match *self {
            Length::Calc { px, pct } if pct == 0.0 => Some(px),
            _ => None,
        }
    }
}

/// Context for relative units.
#[derive(Clone, Copy, Debug)]
pub struct Units {
    pub em: f32,
    pub rem: f32,
    pub vw: f32,
    pub vh: f32,
}

fn unit_px(v: f32, unit: &str, u: &Units) -> Option<Length> {
    Some(match unit {
        "px" | "" => Length::px(v),
        "%" => Length::pct(v),
        "em" => Length::px(v * u.em),
        "rem" => Length::px(v * u.rem),
        "ch" => Length::px(v * u.em * 0.5),
        "ex" => Length::px(v * u.em * 0.5),
        "vw" | "svw" | "lvw" | "dvw" => Length::px(v * u.vw / 100.0),
        "vh" | "svh" | "lvh" | "dvh" => Length::px(v * u.vh / 100.0),
        "vmin" => Length::px(v * u.vw.min(u.vh) / 100.0),
        "vmax" => Length::px(v * u.vw.max(u.vh) / 100.0),
        "pt" => Length::px(v * 96.0 / 72.0),
        "pc" => Length::px(v * 16.0),
        "in" => Length::px(v * 96.0),
        "cm" => Length::px(v * 96.0 / 2.54),
        "mm" => Length::px(v * 96.0 / 25.4),
        "q" => Length::px(v * 96.0 / 101.6),
        _ => return None,
    })
}

/// A number and its unit: `12px` → `(12, "px")`.
pub fn split_number(s: &str) -> Option<(f32, &str)> {
    let s = s.trim();
    let end = s
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || ((c == '-' || c == '+') && i == 0) || (c == 'e' && i > 0 && s[i + 1..].starts_with(|d: char| d.is_ascii_digit() || d == '-'))))
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    if end == 0 {
        return None;
    }
    let v: f32 = s[..end].parse().ok()?;
    Some((v, &s[end..]))
}

pub fn parse_length(s: &str, u: &Units) -> Option<Length> {
    let s = s.trim();
    match s.to_ascii_lowercase().as_str() {
        "auto" => return Some(Length::Auto),
        "min-content" => return Some(Length::MinContent),
        "max-content" => return Some(Length::MaxContent),
        "fit-content" => return Some(Length::FitContent),
        "0" => return Some(Length::ZERO),
        _ => {}
    }
    if let Some((name, body)) = crate::tokens::function(s) {
        return match name.as_str() {
            "calc" | "-webkit-calc" => calc(body, u),
            "min" | "max" => {
                // Without layout, min()/max() of mixed units picks by px; equal kinds compare directly.
                let vals: Vec<Length> = crate::tokens::split_top(body, ',').into_iter().filter_map(|p| parse_length(p, u)).collect();
                let key = |l: &Length| l.resolve(1000.0).unwrap_or(0.0);
                if name == "min" {
                    vals.into_iter().min_by(|a, b| key(a).total_cmp(&key(b)))
                } else {
                    vals.into_iter().max_by(|a, b| key(a).total_cmp(&key(b)))
                }
            }
            "clamp" => {
                let vals: Vec<Length> = crate::tokens::split_top(body, ',').into_iter().filter_map(|p| parse_length(p, u)).collect();
                vals.get(1).copied()
            }
            "fit-content" => parse_length(body, u),
            _ => None,
        };
    }
    let (v, unit) = split_number(s)?;
    let unit = unit.to_ascii_lowercase();
    if unit.is_empty() && v != 0.0 {
        // Unitless non-zero lengths are invalid outside quirks mode.
        return None;
    }
    unit_px(v, &unit, u)
}

/// `calc()` over + - * / with lengths and numbers, kept linear in (px, pct).
fn calc(body: &str, u: &Units) -> Option<Length> {
    #[derive(Clone, Copy)]
    enum V {
        Num(f32),
        Len(f32, f32),
    }
    fn tokens(s: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut depth = 0;
        for c in s.chars() {
            match c {
                '(' => {
                    depth += 1;
                    cur.push(c);
                }
                ')' => {
                    depth -= 1;
                    cur.push(c);
                }
                ' ' | '\t' | '\n' if depth == 0 => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                '*' | '/' if depth == 0 => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                    out.push(c.to_string());
                }
                _ => cur.push(c),
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    }
    fn atom(t: &str, u: &Units) -> Option<V> {
        let t = t.trim();
        if let Some(inner) = t.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
            return expr(&tokens(inner), u);
        }
        if let Some((name, body)) = crate::tokens::function(t)
            && (name == "calc" || name == "var")
        {
            return expr(&tokens(body), u);
        }
        if let Ok(n) = t.parse::<f32>() {
            return Some(V::Num(n));
        }
        match parse_length(t, u)? {
            Length::Calc { px, pct } => Some(V::Len(px, pct)),
            _ => None,
        }
    }
    fn expr(toks: &[String], u: &Units) -> Option<V> {
        // Sum of products.
        let mut total: Option<V> = None;
        let mut sign = 1.0;
        let mut i = 0;
        while i < toks.len() {
            let mut term = atom(&toks[i], u)?;
            i += 1;
            while i + 1 < toks.len() && (toks[i] == "*" || toks[i] == "/") {
                let rhs = atom(&toks[i + 1], u)?;
                term = match (toks[i].as_str(), term, rhs) {
                    ("*", V::Num(a), V::Num(b)) => V::Num(a * b),
                    ("*", V::Len(p, q), V::Num(b)) | ("*", V::Num(b), V::Len(p, q)) => V::Len(p * b, q * b),
                    ("/", V::Num(a), V::Num(b)) if b != 0.0 => V::Num(a / b),
                    ("/", V::Len(p, q), V::Num(b)) if b != 0.0 => V::Len(p / b, q / b),
                    _ => return None,
                };
                i += 2;
            }
            let signed = match term {
                V::Num(n) => V::Num(n * sign),
                V::Len(p, q) => V::Len(p * sign, q * sign),
            };
            total = Some(match (total, signed) {
                (None, v) => v,
                (Some(V::Num(a)), V::Num(b)) => V::Num(a + b),
                (Some(V::Len(a, b)), V::Len(c, d)) => V::Len(a + c, b + d),
                // `0 + 10px` style mixes treat the bare number as px.
                (Some(V::Num(a)), V::Len(c, d)) | (Some(V::Len(c, d)), V::Num(a)) => V::Len(a + c, d),
            });
            if i < toks.len() {
                sign = match toks[i].as_str() {
                    "+" => 1.0,
                    "-" => -1.0,
                    _ => return None,
                };
                i += 1;
            }
        }
        total
    }
    match expr(&tokens(body), u)? {
        V::Len(px, pct) => Some(Length::Calc { px, pct }),
        V::Num(n) => Some(Length::px(n)),
    }
}

/// Whether a CSS dimension or percentage token has a negative non-zero literal magnitude (`-3px`,
/// not `-0px` or `calc(...)`).
pub(crate) fn negative_literal(s: &str) -> bool {
    let Some(rest) = s.trim().strip_prefix('-') else { return false };
    let num = rest.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
    num.parse::<f32>().is_ok_and(|n| n > 0.0)
}
