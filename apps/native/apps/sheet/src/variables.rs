//! A design's variables: the CSS custom properties (`--name: value`) its stylesheets declare,
//! grouped the way the Variables panel lists them.

use std::collections::BTreeMap;

use sheet_css::Rgba;
use sheet_model::Document;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Color,
    Dimension,
    FontFamily,
    FontWeight,
    Other,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Kind::Color => tr!("Colors"),
            Kind::Dimension => tr!("Dimensions"),
            Kind::FontFamily => tr!("Font family"),
            Kind::FontWeight => tr!("Font weight"),
            Kind::Other => tr!("Other"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    /// Without the leading `--`.
    pub name: String,
    /// As authored.
    pub value: String,
    pub kind: Kind,
    /// The resolved colour, for `Kind::Color`.
    pub color: Option<Rgba>,
}

impl Variable {
    /// Whether the panel's search `query` finds this variable (name or value, any case).
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_ascii_lowercase();
        q.is_empty() || self.name.to_ascii_lowercase().contains(&q) || self.value.to_ascii_lowercase().contains(&q) || self.display().to_ascii_lowercase().contains(&q)
    }

    /// The value as the panel shows it: `#RRGGBB(AA)` for colours, the first family for
    /// fonts, otherwise as authored.
    pub fn display(&self) -> String {
        match (self.kind, self.color) {
            (Kind::Color, Some(c)) => c.to_hex().to_uppercase(),
            (Kind::FontFamily, _) => self.value.split(',').next().unwrap_or("").trim().trim_matches(['"', '\'']).to_owned(),
            _ => self.value.clone(),
        }
    }

    /// Every variable the document declares (`Document::variables`), sorted by group then
    /// name; `var(--other)` values resolve through their target for classification.
    pub fn collect(doc: &Document) -> Vec<Variable> {
        Self::collect_in(doc, None)
    }

    /// As `collect`, with `mode`'s overrides in place of the default values.
    pub fn collect_in(doc: &Document, mode: Option<&str>) -> Vec<Variable> {
        let mut plain = doc.variables();
        if let Some(m) = mode {
            plain.extend(doc.mode_variables(m));
        }
        let mut out: Vec<Variable> = plain
            .iter()
            .map(|(name, value)| {
                let resolved = resolve(&plain, value);
                let color = sheet_css::color::parse_color(&resolved).map(|c| c.resolve(Rgba::BLACK));
                Variable { name: name.clone(), value: value.clone(), kind: classify(name, &resolved, color.is_some()), color }
            })
            .collect();
        out.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
        out
    }
}

/// The variables layer `root` and everything inside it use (as the cascade recorded them in
/// `styled`), following `var()` chains to the tokens they lean on, in panel order.
pub fn used_by(all: &[Variable], doc: &Document, index: &sheet_model::Index, styled: &sheet_css::cascade::StyledTree, root: &str) -> Vec<Variable> {
    if all.is_empty() {
        return Vec::new();
    }
    let mut ids = vec![root.to_owned()];
    ids.extend(doc.descendants(index, root));
    let mut names: std::collections::HashSet<String> = ids
        .iter()
        .filter_map(|id| styled.by_id.get(id))
        .flat_map(|&i| styled.nodes[i].uses.iter().map(|s| s.to_string()))
        .collect();
    // `--text: var(--ink)` used means `--ink` is used too.
    let values: std::collections::HashMap<&str, &str> = all.iter().map(|v| (v.name.as_str(), v.value.as_str())).collect();
    let mut todo: Vec<String> = names.iter().cloned().collect();
    while let Some(n) = todo.pop() {
        let Some(v) = values.get(n.as_str()) else { continue };
        let mut rest = *v;
        while let Some(at) = rest.find("var(--") {
            let after = &rest[at + 6..];
            let end = after.find(|c: char| c == ')' || c == ',' || c.is_whitespace()).unwrap_or(after.len());
            if names.insert(after[..end].to_owned()) {
                todo.push(after[..end].to_owned());
            }
            rest = &after[end..];
        }
    }
    all.iter().filter(|v| names.contains(&v.name)).cloned().collect()
}

/// What the Variables panel is editing: one variable's value, one's name, or a new one.
pub enum Edit {
    Value { name: String, field: rune::TextEdit },
    Name { name: String, field: rune::TextEdit },
    New { name: rune::TextEdit, value: rune::TextEdit },
}

/// Follows `var(--x)` (with or without a fallback) a few levels.
fn resolve(all: &BTreeMap<String, String>, value: &str) -> String {
    let mut v = value.trim().to_owned();
    for _ in 0..8 {
        let Some(inner) = v.strip_prefix("var(").and_then(|r| r.strip_suffix(')')) else { break };
        let (name, fallback) = inner.split_once(',').map_or((inner, None), |(n, f)| (n, Some(f)));
        match all.get(name.trim().trim_start_matches("--")) {
            Some(next) => v = next.trim().to_owned(),
            None => {
                v = fallback.unwrap_or("").trim().to_owned();
                break;
            }
        }
    }
    v
}

fn classify(name: &str, value: &str, is_color: bool) -> Kind {
    let lower = name.to_ascii_lowercase();
    let number = value.parse::<f32>().ok();
    if lower.contains("weight") || (number.is_some_and(|n| (100.0..=900.0).contains(&n) && n % 100.0 == 0.0) && lower.contains("font")) {
        return Kind::FontWeight;
    }
    if lower.starts_with("font") && !lower.contains("size") && number.is_none() && !is_color {
        return Kind::FontFamily;
    }
    // A font stack by its shape: a generic family last, or quoted names in a list.
    let generic = ["serif", "sans-serif", "monospace", "system-ui", "ui-monospace", "ui-sans-serif", "ui-serif", "cursive", "-apple-system"];
    let last = value.rsplit(',').next().unwrap_or("").trim().to_ascii_lowercase();
    if !is_color && (generic.contains(&last.as_str()) || (value.contains(',') && (value.contains('\'') || value.contains('"')))) {
        return Kind::FontFamily;
    }
    if is_color {
        return Kind::Color;
    }
    let unit = ["px", "rem", "em", "%", "vh", "vw", "pt", "ch"].iter().any(|u| value.strip_suffix(u).is_some_and(|n| n.trim().parse::<f32>().is_ok()));
    if unit || value == "0" {
        return Kind::Dimension;
    }
    Kind::Other
}
