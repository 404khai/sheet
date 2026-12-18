use std::collections::BTreeMap;
use std::fmt::Write;

use sheet_css::Source;
use sheet_model::{Condition, Document};
use sheet_render::fonts::{WEB_FACES, WEB_FONT_LICENSE, WebFace, for_text};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FontRequirement {
    pub family: String,
    pub weight: u16,
    pub style: String,
    pub rendered: Vec<String>,
    pub fallback: bool,
    pub embedded: bool,
}

fn families(stack: &str) -> impl Iterator<Item = &str> {
    sheet_css::tokens::split_top(stack, ',').into_iter()
        .map(|s| s.trim().trim_matches(['"', '\'']).trim())
}

fn supports(face: &WebFace, family: &str, weight: u16) -> bool {
    face.family.eq_ignore_ascii_case(family) && (face.weight.0..=face.weight.1).contains(&weight)
}

pub(super) fn requirements(doc: &Document, embed: bool) -> Vec<FontRequirement> {
    let page = doc.roots.first().filter(|id| doc.is_page_node(id)).cloned();
    let viewport = sheet_render::page_box(doc, &page);
    // Lay out so `@container` rules apply where their containers match, as in a capture.
    let (tree, _) = sheet_render::lay_out_roots(doc, &doc.roots, viewport, &Default::default());
    let mut requirements = BTreeMap::new();
    for node in &tree.nodes {
        let text = match &node.source {
            Source::Text { text, .. } => text,
            Source::Element { tag, .. } if matches!(tag.as_str(), "input" | "textarea") => {
                let Some(text) = node.attributes.get("value").filter(|v| !v.is_empty())
                    .or_else(|| node.attributes.get("placeholder")) else { continue };
                text
            }
            _ => continue,
        };
        if text.trim().is_empty() { continue; }
        let style = &node.style;
        let family = style.font_family.trim();
        let weight = style.font_weight.round() as u16;
        let key = (family, weight, style.italic);
        let font = requirements.entry(key).or_insert_with(|| FontRequirement {
            family: family.to_owned(),
            weight,
            style: if style.italic { "italic" } else { "normal" }.into(),
            rendered: Vec::new(),
            fallback: false,
            embedded: embed && !style.italic && families(family).next()
                .is_some_and(|family| WEB_FACES.iter().any(|face| supports(face, family, weight))),
        });
        for run in for_text(text, style) {
            font.fallback |= run.substituted;
            let label = format!("{} {}", run.family, run.weight);
            if !font.rendered.contains(&label) { font.rendered.push(label); }
        }
    }
    requirements.into_values().collect()
}

/// A face that a retained `@media` or `@container` rule can select at another destination size.
pub(super) struct Responsive {
    family: String,
    /// `None` when the rule leaves the weight to the matched element.
    weight: Option<u16>,
}

fn weight(value: &str) -> Option<u16> {
    match value.trim().to_ascii_lowercase().as_str() {
        "normal" => Some(400),
        "bold" => Some(700),
        other => other.parse::<f32>().ok().filter(|w| (1. ..=1000.).contains(w)).map(|w| w.round() as u16),
    }
}

/// Follow `var()` references through every definition, so a mode or query-scoped value counts.
fn expand(doc: &Document, value: &str, depth: u8, out: &mut String) {
    out.push_str(value);
    out.push(',');
    if depth == 0 { return; }
    for name in value.split("var(").skip(1).filter_map(|rest| rest.split([',', ')']).next()).map(str::trim) {
        for rule in doc.stylesheets.values().flat_map(|sheet| sheet.rules.values()) {
            if let Some(defined) = rule.declarations.get(name) { expand(doc, defined, depth - 1, out); }
        }
    }
}

pub(super) fn responsive(doc: &Document, active: &[FontRequirement]) -> Vec<Responsive> {
    let mut out = Vec::new();
    for rule in doc.stylesheets.values().flat_map(|sheet| sheet.rules.values()) {
        if !rule.conditions.iter().any(|c| matches!(c, Condition::Media { .. } | Condition::Container { .. })) { continue; }
        if rule.declarations.get("font-style").is_some_and(|s| s.trim() != "normal") { continue; }
        let declared = rule.declarations.get("font-weight").map(|w| weight(w));
        let weight = declared.flatten();
        let mut stack = String::new();
        for name in ["font-family", "font"] {
            if let Some(value) = rule.declarations.get(name) { expand(doc, value, 8, &mut stack); }
        }
        if stack.is_empty() {
            if declared.is_none() { continue; }
            out.extend(active.iter().filter(|f| f.style == "normal").map(|f| Responsive { family: f.family.clone(), weight }));
            continue;
        }
        let stack = stack.to_ascii_lowercase();
        out.extend(WEB_FACES.iter().filter(|face| stack.contains(&face.family.to_ascii_lowercase()))
            .map(|face| Responsive { family: face.family.into(), weight }));
    }
    out
}

pub(super) fn embed(page: &mut String, requirements: &[FontRequirement], responsive: &[Responsive]) {
    let mut css = String::new();
    for face in WEB_FACES {
        let active = requirements.iter().any(|font| font.style == "normal" && families(&font.family).any(|family| supports(face, family, font.weight)));
        let reachable = responsive.iter().any(|font| families(&font.family).any(|family| match font.weight {
            Some(weight) => supports(face, family, weight),
            None => face.family.eq_ignore_ascii_case(family),
        }));
        if !active && !reachable {
            continue;
        }
        if css.is_empty() {
            let _ = writeln!(css, "/*\n{WEB_FONT_LICENSE}*/");
        }
        let (min, max) = face.weight;
        let weight = if min == max { min.to_string() } else { format!("{min} {max}") };
        let data = sheet_db::b64::encode(face.data);
        let _ = writeln!(css, "@font-face{{font-family:'{}';font-weight:{weight};font-style:normal;src:url(data:font/ttf;base64,{data}) format('truetype')}}", face.family);
    }
    if !css.is_empty() && let Some(at) = page.find("<style>") {
        page.insert_str(at + "<style>".len(), &css);
    }
}
