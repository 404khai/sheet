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
    urls(value).filter_map(|(range, url)| Some((range, id(url)?)))
}

pub fn urls(value: &str) -> impl Iterator<Item = (std::ops::Range<usize>, &str)> {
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
        Some((start..start + url.len(), url))
    })
}

/// Points every reference to asset `from` in `value` at `to`.
fn swap(value: &mut String, from: &str, to: &str) {
    for prefix in ["/api/asset/", "asset:"] {
        let mut at = 0;
        while let Some(found) = value[at..].find(&format!("{prefix}{from}")) {
            let start = at + found + prefix.len();
            at = start + from.len();
            // A longer ID can start with this one.
            if !value[at..].starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
                value.replace_range(start..at, to);
                at = start + to.len();
            }
        }
    }
}

/// Points everything [`references`] finds under `from` at `to`.
pub fn replace(doc: &mut Document, from: &str, to: &str) {
    for (_, node) in doc.nodes.iter_mut() {
        let Node::Element(element) = node else { continue };
        for (key, value) in &mut element.attributes {
            if matches!(key.as_str(), "src" | "href" | "xlink:href" | "poster" | "srcset" | "data-shader-params") {
                swap(value, from, to);
            }
        }
        element.styles.values_mut().for_each(|value| swap(value, from, to));
    }
    for sheet in doc.stylesheets.values_mut() {
        for rule in sheet.rules.values_mut() {
            rule.declarations.values_mut().for_each(|value| swap(value, from, to));
        }
    }
}

/// What a custom property holds, when `url()` could take it as a picture's address.
fn held<'a>(key: &str, value: &'a str) -> Option<&'a str> {
    let value = value.trim().trim_matches(['"', '\'']).trim();
    (key.starts_with("--") && value.contains(['/', '\\', '.'])).then_some(value)
}

/// Every picture `doc` names that is neither an asset nor written into it: web addresses and
/// paths, also ones a custom property holds.
pub fn outside(doc: &Document) -> BTreeSet<Cow<'_, str>> {
    let mut found: BTreeSet<Cow<'_, str>> = BTreeSet::new();
    for node in doc.nodes.values() {
        let Node::Element(element) = node else { continue };
        for (key, value) in &element.attributes {
            match key.as_str() {
                "src" | "poster" => { found.insert(value.trim().into()); }
                "href" | "xlink:href" if element.tag == "image" => { found.insert(value.trim().into()); }
                "srcset" => found.extend(value.split(',').filter_map(|item| Some(item.split_ascii_whitespace().next()?.into()))),
                "data-shader-params" => {
                    let params = serde_json::from_str::<serde_json::Value>(value).ok();
                    found.extend(params.as_ref().and_then(|p| p.get("image")?.as_str()).map(|src| Cow::Owned(src.trim().to_owned())));
                }
                _ => {}
            }
        }
        for (key, value) in &element.styles {
            found.extend(urls(value).map(|(_, url)| url.trim().into()));
            found.extend(held(key, value).map(Cow::Borrowed));
        }
    }
    for rule in doc.stylesheets.values().flat_map(|sheet| sheet.rules.values()) {
        for (key, value) in &rule.declarations {
            found.extend(urls(value).map(|(_, url)| url.trim().into()));
            found.extend(held(key, value).map(Cow::Borrowed));
        }
    }
    found.retain(|src| !src.is_empty() && !src.starts_with(['#']) && !src.starts_with("data:") && id(src).is_none());
    found
}

pub fn references(doc: &Document) -> BTreeSet<Cow<'_, str>> {
    named(doc, id)
}

/// Whether `doc` can draw `asset`. Unlike [`references`], this counts an address with spaces around it
/// and one a custom property holds, since the renderer reads both.
pub fn draws(doc: &Document, asset: &str) -> bool {
    let styles = doc.nodes.values().filter_map(Node::as_element).map(|element| &element.styles);
    let rules = doc.stylesheets.values().flat_map(|sheet| sheet.rules.values()).map(|rule| &rule.declarations);
    named(doc, |url| id(url.trim())).contains(asset)
        || styles.chain(rules).flatten().any(|(key, value)| {
            key.starts_with("--") && id(value.trim().trim_matches(['"', '\'']).trim()) == Some(asset)
        })
}

fn named(doc: &Document, id: fn(&str) -> Option<&str>) -> BTreeSet<Cow<'_, str>> {
    let css = |value| urls(value).filter_map(move |(_, url)| id(url)).map(Cow::Borrowed);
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
            ids.extend(css(value));
        }
    }
    for sheet in doc.stylesheets.values() {
        for rule in sheet.rules.values() {
            for value in rule.declarations.values() {
                ids.extend(css(value));
            }
        }
    }
    ids
}
