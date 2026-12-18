use std::collections::BTreeMap;
use std::fmt::Write;

use sheet_css::{Env, Source, StyledTree};
use sheet_model::Document;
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
    let tree = StyledTree::build(doc, &doc.roots, Env { viewport });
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

pub(super) fn embed(page: &mut String, requirements: &[FontRequirement]) {
    let mut css = String::new();
    for face in WEB_FACES {
        if !requirements.iter().any(|font| font.style == "normal" && families(&font.family).any(|family| supports(face, family, font.weight))) {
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
