//! Lengths. Relative units resolve to px when the style is computed; percentages stay until
//! layout knows the containing block, kept as a linear `px + pct%` so `calc()` survives, or as
//! [`Math`] when `min()`, `max()` or `clamp()` has to compare lengths that depend on it.

use std::fmt;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Length {
    #[default]
    Auto,
    /// `px + pct% of the reference box`.
    Calc { px: f32, pct: f32 },
    /// `min()`, `max()` or `clamp()` of lengths whose order depends on the reference box.
    Math(Arc<Math>),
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
        match self {
            Length::Calc { px, pct } => Some(px + pct / 100.0 * reference),
            Length::Math(math) => Some(math.resolve(reference)),
            _ => None,
        }
    }
    /// Whether this is a number of points or a share of the reference box, unlike `auto`.
    pub fn is_size(&self) -> bool {
        matches!(self, Length::Calc { .. } | Length::Math(_))
    }
    /// The px part when there is no percentage.
    pub fn fixed(&self) -> Option<f32> {
        match *self {
            Length::Calc { px, pct } if pct == 0.0 => Some(px),
            _ => None,
        }
    }
    /// All of `lengths` together, each no less than nothing. `auto` adds nothing.
    pub fn room(lengths: impl IntoIterator<Item = Length>) -> Length {
        let least = |math| Math::pick(true, vec![math, Math::Linear { px: 0.0, pct: 0.0 }]);
        lengths.into_iter().filter_map(Math::from).map(least).reduce(Math::plus).map_or(Length::ZERO, Length::from)
    }
    /// As far from the other end: `100%` minus this.
    pub fn from_end(self) -> Length {
        Math::from(self).map_or(Length::pct(100.0), |math| Math::Linear { px: 0.0, pct: 100.0 }.plus(math.times(-1.0)).into())
    }
}

/// A sum of comparisons over percentages, resolved once the reference box is known. Parts that
/// compare the same whatever the box fold as they are built, so anything fixed ends up a
/// [`Length::Calc`].
#[derive(Clone, Debug, PartialEq)]
pub enum Math {
    Linear { px: f32, pct: f32 },
    /// The smallest of these; `clamp(a, b, c)` is `max(a, min(b, c))`.
    Min(Vec<Math>),
    /// The largest of these.
    Max(Vec<Math>),
    Sum(Vec<Math>),
    Scale(Box<Math>, Vec<f32>),
}

impl Math {
    /// The length as an operand; `auto` and the content keywords are not numbers.
    fn from(length: Length) -> Option<Math> {
        match length {
            Length::Calc { px, pct } => Some(Math::Linear { px, pct }),
            Length::Math(math) => Some(Arc::unwrap_or_clone(math)),
            _ => None,
        }
    }

    pub fn resolve(&self, reference: f32) -> f32 {
        let each = |list: &[Math], pick: fn(f32, f32) -> f32| list.iter().map(|m| m.resolve(reference)).reduce(pick).unwrap_or(0.0);
        match self {
            Math::Linear { px, pct } => px + pct / 100.0 * reference,
            Math::Min(list) => each(list, f32::min),
            Math::Max(list) => each(list, f32::max),
            Math::Sum(list) => list.iter().map(|m| m.resolve(reference)).sum(),
            Math::Scale(math, factors) => factors.iter().fold(math.resolve(reference), |value, &by| value * by),
        }
    }

    /// `max()` (or `min()`) of `args`. Two lengths with the same percentage keep their order in
    /// any box, so only one of them stays.
    fn pick(max: bool, args: Vec<Math>) -> Math {
        let mut kept: Vec<Math> = Vec::with_capacity(args.len());
        for arg in args {
            let twin = kept.iter_mut().find_map(|k| match (k, &arg) {
                (Math::Linear { px, pct }, Math::Linear { px: new, pct: same }) if pct == same => Some((px, *new)),
                _ => None,
            });
            match twin {
                Some((px, new)) => *px = if max { px.max(new) } else { px.min(new) },
                None => kept.push(arg),
            }
        }
        match kept.len() {
            1 => kept.swap_remove(0),
            _ if max => Math::Max(kept),
            _ => Math::Min(kept),
        }
    }

    fn plus(self, other: Math) -> Math {
        match (self, other) {
            (Math::Linear { px, pct }, Math::Linear { px: p, pct: q }) => Math::Linear { px: px + p, pct: pct + q },
            (Math::Sum(mut a), Math::Sum(b)) => {
                a.extend(b);
                Math::Sum(a)
            }
            (Math::Sum(mut a), b) => {
                a.push(b);
                Math::Sum(a)
            }
            (a, Math::Sum(mut b)) => {
                b.insert(0, a);
                Math::Sum(b)
            }
            (a, b) => Math::Sum(vec![a, b]),
        }
    }

    fn times(self, by: f32) -> Math {
        match self {
            Math::Linear { px, pct } => Math::Linear { px: px * by, pct: pct * by },
            Math::Scale(math, mut factors) => {
                if let Some(prev) = factors.last_mut() {
                    let combined = *prev * by;
                    if combined.is_finite() && (combined != 0.0 || *prev == 0.0 || by == 0.0) {
                        *prev = combined;
                        return Math::Scale(math, factors);
                    }
                }
                factors.push(by);
                Math::Scale(math, factors)
            }
            math => Math::Scale(Box::new(math), vec![by]),
        }
    }

    fn over(self, by: f32) -> Math {
        match self {
            Math::Linear { px, pct } => Math::Linear { px: px / by, pct: pct / by },
            math => math.times(1.0 / by),
        }
    }
}

impl From<Math> for Length {
    fn from(math: Math) -> Length {
        match math {
            Math::Linear { px, pct } => Length::Calc { px, pct },
            math => Length::Math(Arc::new(math)),
        }
    }
}

/// CSS text, as it reads inside another math function.
impl fmt::Display for Math {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let call = |f: &mut fmt::Formatter<'_>, name: &str, list: &[Math]| {
            write!(f, "{name}(")?;
            for (i, math) in list.iter().enumerate() {
                if i > 0 { f.write_str(", ")?; }
                write!(f, "{math}")?;
            }
            f.write_str(")")
        };
        match self {
            Math::Linear { px, pct } if *pct == 0.0 => write!(f, "{px}px"),
            Math::Linear { px, pct } if *px == 0.0 => write!(f, "{pct}%"),
            Math::Linear { px, pct } => write!(f, "({px}px + {pct}%)"),
            Math::Min(list) => call(f, "min", list),
            Math::Max(list) => call(f, "max", list),
            Math::Sum(list) => {
                f.write_str("(")?;
                for (i, math) in list.iter().enumerate() {
                    if i > 0 { f.write_str(" + ")?; }
                    write!(f, "{math}")?;
                }
                f.write_str(")")
            }
            Math::Scale(math, factors) => {
                write!(f, "({math}")?;
                for by in factors {
                    write!(f, " * {by}")?;
                }
                f.write_str(")")
            }
        }
    }
}

impl fmt::Display for Length {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Length::Calc { px, pct } if *pct == 0.0 => write!(f, "{px}px"),
            Length::Calc { px, pct } if *px == 0.0 => write!(f, "{pct}%"),
            Length::Calc { px, pct } => write!(f, "calc({px}px + {pct}%)"),
            Length::Math(math) => match &**math {
                Math::Sum(_) | Math::Scale(..) => write!(f, "calc{math}"),
                math => write!(f, "{math}"),
            },
            Length::Auto => f.write_str("auto"),
            Length::MinContent => f.write_str("min-content"),
            Length::MaxContent => f.write_str("max-content"),
            Length::FitContent => f.write_str("fit-content"),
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
            "calc" | "-webkit-calc" | "min" | "max" | "clamp" => math(&name, s, u),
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

/// Whether `s` is a math function, which a length may be written with.
pub(crate) fn is_math(s: &str) -> bool {
    crate::tokens::function(s).is_some_and(|(name, _)| matches!(name.as_str(), "calc" | "-webkit-calc" | "min" | "max" | "clamp"))
}

/// `calc()`, `min()`, `max()` and `clamp()` over + - * / with lengths and numbers.
fn math(name: &str, s: &str, u: &Units) -> Option<Length> {
    enum V {
        Num(f32),
        Len(Math),
    }
    impl V {
        fn length(self) -> Math {
            match self {
                // Bare numbers read as px.
                V::Num(px) => Math::Linear { px, pct: 0.0 },
                V::Len(math) => math,
            }
        }
        fn times(self, by: f32) -> V {
            match self {
                V::Num(n) => V::Num(n * by),
                V::Len(math) => V::Len(math.times(by)),
            }
        }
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
    const MAX_MATH_DEPTH: usize = 32;
    /// `min()`, `max()` or `clamp()` of sums, which are all lengths or all numbers.
    fn compare(name: &str, body: &str, u: &Units, depth: usize) -> Option<V> {
        if depth > MAX_MATH_DEPTH {
            return None;
        }
        let args: Vec<V> = crate::tokens::split_top(body, ',').into_iter().map(|arg| expr(&tokens(arg), u, depth)).collect::<Option<_>>()?;
        let numbers = matches!(args.first()?, V::Num(_));
        let args: Vec<Math> = args.into_iter().map(|arg| (matches!(arg, V::Num(_)) == numbers).then(|| arg.length())).collect::<Option<_>>()?;
        let math = match name {
            "min" => Math::pick(false, args),
            "max" => Math::pick(true, args),
            _ => {
                let [low, value, high]: [Math; 3] = args.try_into().ok()?;
                Math::pick(true, vec![low, Math::pick(false, vec![value, high])])
            }
        };
        Some(match math {
            Math::Linear { px, .. } if numbers => V::Num(px),
            math => V::Len(math),
        })
    }
    fn atom(t: &str, u: &Units, depth: usize) -> Option<V> {
        if depth > MAX_MATH_DEPTH {
            return None;
        }
        let t = t.trim();
        if let Some(inner) = t.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
            return expr(&tokens(inner), u, depth + 1);
        }
        if let Some((name, body)) = crate::tokens::function(t) {
            return match name.as_str() {
                "calc" | "-webkit-calc" | "var" => expr(&tokens(body), u, depth + 1),
                "min" | "max" | "clamp" => compare(&name, body, u, depth + 1),
                _ => None,
            };
        }
        if let Ok(n) = t.parse::<f32>() {
            return Some(V::Num(n));
        }
        Math::from(parse_length(t, u)?).map(V::Len)
    }
    fn expr(toks: &[String], u: &Units, depth: usize) -> Option<V> {
        if depth > MAX_MATH_DEPTH {
            return None;
        }
        // Sum of products.
        let mut total: Option<V> = None;
        let mut sign = 1.0;
        let mut i = 0;
        while i < toks.len() {
            let mut term = atom(&toks[i], u, depth)?;
            i += 1;
            while i + 1 < toks.len() && (toks[i] == "*" || toks[i] == "/") {
                let rhs = atom(&toks[i + 1], u, depth)?;
                term = match (toks[i].as_str(), term, rhs) {
                    ("*", V::Len(math), V::Num(by)) | ("*", V::Num(by), V::Len(math)) => V::Len(math.times(by)),
                    ("*", V::Num(a), V::Num(b)) => V::Num(a * b),
                    ("/", V::Num(a), V::Num(b)) if b != 0.0 => V::Num(a / b),
                    ("/", V::Len(math), V::Num(by)) if by != 0.0 => V::Len(math.over(by)),
                    _ => return None,
                };
                i += 2;
            }
            let signed = if sign < 0.0 { term.times(-1.0) } else { term };
            total = Some(match (total, signed) {
                (None, v) => v,
                (Some(V::Num(a)), V::Num(b)) => V::Num(a + b),
                (Some(V::Len(a)), V::Len(b)) => V::Len(a.plus(b)),
                _ => return None,
            });
            if i < toks.len() {
                sign = match toks[i].as_str() {
                    "+" => 1.0,
                    "-" => -1.0,
                    _ => return None,
                };
                i += 1;
                if i == toks.len() {
                    return None;
                }
            }
        }
        total
    }
    match atom(s, u, 0)? {
        V::Num(_) if !name.ends_with("calc") => None,
        value => Some(value.length().into()),
    }
}

/// Whether a CSS dimension or percentage token has a negative non-zero literal magnitude (`-3px`,
/// not `-0px` or `calc(...)`).
pub(crate) fn negative_literal(s: &str) -> bool {
    let Some(rest) = s.trim().strip_prefix('-') else { return false };
    let num = rest.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
    num.parse::<f32>().is_ok_and(|n| n > 0.0)
}
