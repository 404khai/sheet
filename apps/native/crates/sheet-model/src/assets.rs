//! References to assets stored in the local library.

use crate::{Document, Node};
use std::borrow::Cow;
use std::collections::BTreeSet;

pub fn id(url: &str) -> Option<&str> {
    let id = url.strip_prefix("/api/asset/").or_else(|| url.strip_prefix("asset:"))?
        .split(['?', '#']).next()?;
    (!id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))).then_some(id)
}

/// The asset a shader's params name as its picture, read as `sheet_shaders::read` does.
fn shader_image(params: &str) -> Option<String> {
    let params: serde_json::Value = serde_json::from_str(params).ok()?;
    id(params.get("image")?.as_str()?.trim()).map(str::to_owned)
}

pub fn css_references(value: &str) -> impl Iterator<Item = &str> {
    css_urls(value).map(|(_, id)| id)
}

/// Local references and their exact byte ranges, excluding CSS quotes.
pub fn css_urls(value: &str) -> impl Iterator<Item = (std::ops::Range<usize>, &str)> {
    let mut quote = None;
    let mut escaped = false;
    let mut previous = None;
    value.char_indices().filter_map(move |(at, ch)| {
        let boundary = previous.is_none_or(|c: char| !c.is_alphanumeric() && !matches!(c, '-' | '_'));
        previous = Some(ch);
        if escaped {
            escaped = false;
            return None;
        }
        if ch == '\\' {
            escaped = true;
            return None;
        }
        if let Some(end) = quote {
            if ch == end { quote = None; }
            return None;
        }
        if matches!(ch, '\'' | '"') {
            quote = Some(ch);
            return None;
        }
        if !boundary || !value.get(at..at + 4).is_some_and(|prefix| prefix.eq_ignore_ascii_case("url(")) {
            return None;
        }
        let tail = value[at + 4..].trim_start();
        let url = match tail.as_bytes().first()? {
            b'\'' => tail[1..].split_once('\'')?.0,
            b'"' => tail[1..].split_once('"')?.0,
            _ => tail.split_once(')')?.0.trim_end(),
        };
        let start = value.len() - tail.len() + usize::from(tail.starts_with(['\'', '"']));
        Some((start..start + url.len(), id(url)?))
    })
}

pub fn references(doc: &Document) -> BTreeSet<Cow<'_, str>> {
    let mut ids = BTreeSet::new();
    for node in doc.nodes.values() {
        let Node::Element(element) = node else { continue };
        for (key, value) in &element.attributes {
            match key.as_str() {
                "src" | "href" | "xlink:href" | "poster" => ids.extend(id(value).map(Cow::Borrowed)),
                "srcset" => ids.extend(value.split(',').filter_map(|item| id(item.split_ascii_whitespace().next()?)).map(Cow::Borrowed)),
                "data-shader-params" => ids.extend(shader_image(value).map(Cow::Owned)),
                _ => {}
            }
        }
        for value in element.styles.values() {
            ids.extend(css_references(value).map(Cow::Borrowed));
        }
    }
    for sheet in doc.stylesheets.values() {
        for rule in sheet.rules.values() {
            for value in rule.declarations.values() {
                ids.extend(css_references(value).map(Cow::Borrowed));
            }
        }
    }
    ids
}
