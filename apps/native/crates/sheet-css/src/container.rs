//! Container queries: which boxes are query containers (`container-type`, `container-name`,
//! the `container` shorthand), and whether an `@container` condition holds for a container
//! of a given size.
//!
//! A container's size comes from layout, which comes after the cascade. So the cascade runs
//! first without sizes. `sheet-render` feeds layout measurements back into the cascade
//! until the sizes settle or the pass limit is reached.

use std::collections::{BTreeMap, HashMap};

use sheet_model::NodeId;

/// The content-box size of each query container, by node id, from a layout pass.
pub type ContainerSizes = HashMap<NodeId, (f32, f32)>;

/// Which axes a container answers queries on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axes {
    /// `container-type: inline-size`: width queries only.
    Inline,
    /// `container-type: size`: width and height.
    Both,
}

/// A box that is a query container.
#[derive(Clone, Debug, PartialEq)]
pub struct Container {
    pub names: Vec<String>,
    pub axes: Axes,
}

impl Container {
    /// The container a box's declared values make it, if any. `container-type: normal` (the
    /// default) is not a size container, so it answers no size query.
    pub fn from_declared(declared: &BTreeMap<String, String>) -> Option<Container> {
        Self::from_parts(declared.get("container-type").map(String::as_str), declared.get("container-name").map(String::as_str))
    }

    pub(crate) fn from_slice(declared: &[(String, String)]) -> Option<Container> {
        let get = |key: &str| declared.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        Self::from_parts(get("container-type"), get("container-name"))
    }

    fn from_parts(kind: Option<&str>, names: Option<&str>) -> Option<Container> {
        let axes = match kind {
            Some("inline-size") => Axes::Inline,
            Some("size") => Axes::Both,
            _ => return None,
        };
        let names = names.map(|n| n.split_whitespace().filter(|n| *n != "none").map(str::to_owned).collect()).unwrap_or_default();
        Some(Container { names, axes })
    }

    /// Whether a query naming `name` (or none) is answered by this container.
    pub fn answers(&self, name: Option<&str>) -> bool {
        name.is_none_or(|n| self.names.iter().any(|m| m == n))
    }
}

/// An `@container` condition: the container name it asks for, and the size test.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerQuery {
    pub name: Option<String>,
    condition: String,
    /// Whether the condition tests the block axis, so only a `size` container answers it.
    /// Worked out once here: the cascade asks for every element a rule matches.
    block_axis: bool,
}

impl ContainerQuery {
    /// `card (min-width: 400px)`, `(width > 30em)`, `sidebar not (width < 200px)`.
    pub fn parse(query: &str) -> ContainerQuery {
        let q = query.trim();
        let first = q.split_whitespace().next().unwrap_or("");
        let named = !first.is_empty() && !first.starts_with('(') && !matches!(first, "not" | "and" | "or");
        let (name, condition) = if named {
            (Some(first.to_owned()), q[first.len()..].trim().to_ascii_lowercase())
        } else {
            (None, q.to_ascii_lowercase())
        };
        let block_axis = condition.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|word| matches!(word, "height" | "min-height" | "max-height" | "block-size" | "min-block-size" | "max-block-size" | "aspect-ratio" | "orientation"));
        ContainerQuery { name, condition, block_axis }
    }

    /// Size-contained ancestors support every axis used by a query, including under negation.
    pub fn supports(&self, axes: Axes) -> bool {
        axes == Axes::Both || !self.block_axis
    }

    #[cfg(test)]
    pub fn matches(&self, size: (f32, f32), axes: Axes) -> bool {
        self.matches_with_units(size, axes, &crate::length::Units { em: 16.0, rem: 16.0, vw: 0.0, vh: 0.0 })
    }

    pub fn matches_with_units(&self, size: (f32, f32), axes: Axes, units: &crate::length::Units) -> bool {
        self.supports(axes) && condition(&self.condition, size, units, 0) == Some(true)
    }
}

/// The first operator outside parentheses. CSS allows whitespace on either side of a keyword.
fn split_top<'a>(s: &'a str, op: &str) -> Option<(&'a str, &'a str)> {
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 && s[i..].starts_with(op) => {
                let (left, right) = (&s[..i], &s[i + op.len()..]);
                if left.ends_with(|c: char| c.is_whitespace() || c == ')')
                    && right.starts_with(|c: char| c.is_whitespace() || c == '(')
                {
                    return Some((left, right));
                }
            }
            _ => {}
        }
    }
    None
}

/// `None` is unknown and stays unknown under negation.
fn condition(s: &str, size: (f32, f32), units: &crate::length::Units, depth: usize) -> Option<bool> {
    if depth >= 128 { return None; }
    let s = s.trim();
    if s.is_empty() { return Some(true); }
    for (op, decisive) in [("or", true), ("and", false)] {
        if let Some((left, right)) = split_top(s, op) {
            let left = condition(left, size, units, depth + 1);
            if left == Some(decisive) { return left; }
            let right = condition(right, size, units, depth + 1);
            return if right == Some(decisive) { right } else { left.zip(right).map(|(l, _)| l) };
        }
    }
    if let Some(rest) = s.strip_prefix("not").filter(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '(')) {
        return condition(rest, size, units, depth + 1).map(|v| !v);
    }
    if let Some(inner) = s.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        return condition(inner, size, units, depth + 1);
    }
    if let Some((feature, value)) = s.split_once(':') {
        let feature = feature.trim();
        let (op, axis) = if let Some(axis) = feature.strip_prefix("min-") { (">=", axis) }
            else if let Some(axis) = feature.strip_prefix("max-") { ("<=", axis) }
            else { ("=", feature) };
        return compare(axis_size(axis, size)?, op, px(value.trim(), units)?);
    }
    let tokens = split_range(s);
    if tokens.len() < 3 || tokens.len().is_multiple_of(2) { return None; }
    let operand = |t: &str| axis_size(t, size).or_else(|| px(t, units));
    let mut holds = true;
    for i in (0..tokens.len() - 2).step_by(2) {
        holds &= compare(operand(&tokens[i])?, &tokens[i + 1], operand(&tokens[i + 2])?)?;
    }
    Some(holds)
}

fn axis_size(axis: &str, (w, h): (f32, f32)) -> Option<f32> {
    match axis {
        "width" | "inline-size" => Some(w),
        "height" | "block-size" => Some(h),
        _ => None,
    }
}

fn compare(a: f32, op: &str, b: f32) -> Option<bool> {
    Some(match op {
        "<" => a < b,
        "<=" => a <= b,
        ">" => a > b,
        ">=" => a >= b,
        "=" => (a - b).abs() < 0.5,
        _ => return None,
    })
}

/// `200px<width<=600px` into `["200px", "<", "width", "<=", "600px"]`.
fn split_range(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '<' | '>' | '=') {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_owned());
            }
            cur.clear();
            let mut op = c.to_string();
            if c != '=' && chars.peek() == Some(&'=') {
                chars.next();
                op.push('=');
            }
            out.push(op);
        } else {
            cur.push(c);
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_owned());
    }
    out
}

fn px(value: &str, units: &crate::length::Units) -> Option<f32> {
    crate::length::parse_length(value, units).and_then(|l| l.fixed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_test_feature_and_range_forms_against_the_size() {
        let q = |s: &str, w: f32| ContainerQuery::parse(s).matches((w, 300.0), Axes::Inline);
        assert!(q("card (min-width: 400px)", 500.0));
        assert!(!q("not (unknown: 10px)", 500.0));
        assert!(!q("not (min-height: 10px)", 500.0));
        assert!(!q("(min-width: 400px)", 300.0));
        assert!(q("(max-width: 25em)", 400.0), "25em is 400px");
        assert!(q("(width > 400px)", 401.0));
        assert!(!q("(width > 400px)", 400.0));
        assert!(q("(400px <= width)", 400.0));
        assert!(q("(200px < width < 600px)", 300.0));
        assert!(!q("(200px < width < 600px)", 700.0));
        assert!(q("(min-width: 100px) and (max-width: 200px)", 150.0));
        assert!(q("(max-width: 100px) or (min-width: 600px)", 700.0));
        assert!(q("not (min-width: 400px)", 300.0));
        assert!(!q("(min-height: 10px)", 500.0), "an inline-size container has no height to test");
        assert!(ContainerQuery::parse("(min-height: 10px)").matches((500.0, 300.0), Axes::Both));
    }
}
