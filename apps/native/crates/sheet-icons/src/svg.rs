//! Custom icons from SVG markup: a person pastes or types `<svg …>…</svg>`, or an agent sends
//! it, and it becomes an editable svg node tree tagged `data-icon-library="svg"`, listed with
//! the library icons. The parser is deliberately small and strict: shapes, groups and paint
//! servers only; scripts, foreign content, event handlers and external links are refused.

use std::collections::BTreeMap;

use sheet_model::{Document, ElementNode, Namespace, Node, NodeId};

use crate::{Options, Shape, num};

/// `data-icon-library` for icons made from markup.
pub const CUSTOM_LIBRARY: &str = "svg";

const MAX_BYTES: usize = 256 * 1024;
const MAX_ELEMENTS: usize = 4_000;
const MAX_DEPTH: usize = 32;

/// Elements kept as nodes.
const KEPT: &[&str] = &["svg", "g", "path", "rect", "circle", "ellipse", "line", "polyline", "polygon", "defs", "linearGradient", "radialGradient", "stop", "clipPath", "mask", "symbol"];
/// Elements dropped with their content: metadata with nothing to draw.
const SKIPPED: &[&str] = &["title", "desc", "metadata"];

#[derive(Clone, Debug, PartialEq)]
pub struct SvgElement {
    pub tag: String,
    pub attributes: sheet_model::Props,
    /// From a `style="…"` attribute, as the document's element styles.
    pub styles: sheet_model::Props,
    pub children: Vec<SvgElement>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SvgError {
    Empty,
    TooLarge,
    NotSvg,
    /// `<script>`, `<foreignObject>`, `<image>`, `<use>`, `<style>` and other elements with
    /// behaviour or outside content.
    Unsupported { tag: String },
    Malformed { detail: String },
}

impl std::fmt::Display for SvgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SvgError::Empty => write!(f, "There is no SVG markup to turn into an icon. Paste an <svg>…</svg> element."),
            SvgError::TooLarge => write!(f, "The SVG is over 256 KB or 4000 elements; simplify it (or export it as an image) and try again. Nothing was inserted."),
            SvgError::NotSvg => write!(f, "The markup does not start with an <svg> element. Paste one whole <svg>…</svg>. Nothing was inserted."),
            SvgError::Unsupported { tag } => write!(f, "<{tag}> is not allowed in an icon: only shapes, groups and gradients are. Remove it and try again. Nothing was inserted."),
            SvgError::Malformed { detail } => write!(f, "The SVG could not be read ({detail}). Check that every tag is closed. Nothing was inserted."),
        }
    }
}

impl std::error::Error for SvgError {}

/// Whether `text` reads as SVG markup (an `<svg` element, maybe after an XML prolog), so a
/// text box holding it can become an icon.
pub fn looks_like_svg(text: &str) -> bool {
    let t = skip_prolog(text.trim_start());
    t.len() > 5 && starts_svg(t) && text.trim_end().ends_with('>')
}

fn starts_svg(t: &str) -> bool {
    t.split_at_checked(4).is_some_and(|(tag, rest)| {
        tag.eq_ignore_ascii_case("<svg") && rest.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/')
    })
}

fn skip_prolog(mut t: &str) -> &str {
    loop {
        t = t.trim_start();
        if let Some(rest) = t.strip_prefix("<?") {
            t = rest.split_once("?>").map_or("", |(_, r)| r);
        } else if let Some(rest) = t.strip_prefix("<!--") {
            t = rest.split_once("-->").map_or("", |(_, r)| r);
        } else if t.get(..9).is_some_and(|s| s.eq_ignore_ascii_case("<!doctype")) {
            t = t.split_once('>').map_or("", |(_, r)| r);
        } else {
            return t;
        }
    }
}

fn decode(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut rest = v;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(end) = tail.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Whether an attribute is kept: no event handlers, no namespaces declarations, and links
/// only to fragments in the same icon.
fn keep_attribute(name: &str, value: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("on") || lower == "xmlns" || lower.starts_with("xmlns:") || lower.starts_with("xml:") {
        return false;
    }
    if lower == "href" || lower == "xlink:href" {
        return value.trim().starts_with('#');
    }
    // `url(#id)` paints are fine; any other url is outside content.
    !(value.contains("url(") && !value.split("url(").skip(1).all(|u| u.trim_start().trim_start_matches(['"', '\'']).starts_with('#')))
}

fn style_map(css: &str) -> sheet_model::Props {
    css.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (sheet_model::Key::from(k.trim().to_ascii_lowercase()), v.trim().to_owned()))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty() && keep_attribute(k, v))
        .collect()
}

struct Reader<'a> {
    s: &'a str,
    at: usize,
    count: usize,
}

impl<'a> Reader<'a> {
    fn bad(&self, detail: impl Into<String>) -> SvgError {
        SvgError::Malformed { detail: detail.into() }
    }

    fn rest(&self) -> &'a str {
        &self.s[self.at..]
    }

    fn skip_ws(&mut self) {
        let r = self.rest();
        self.at += r.len() - r.trim_start().len();
    }

    /// Skips text, comments and processing instructions up to the next tag.
    fn skip_misc(&mut self) -> Result<(), SvgError> {
        loop {
            let r = self.rest();
            match r.find('<') {
                None => {
                    self.at = self.s.len();
                    return Ok(());
                }
                Some(i) => self.at += i,
            }
            let r = self.rest();
            if r.starts_with("<!--") {
                let end = r.find("-->").ok_or_else(|| self.bad("an unclosed comment"))?;
                self.at += end + 3;
            } else if r.starts_with("<?") {
                let end = r.find("?>").ok_or_else(|| self.bad("an unclosed <? … ?>"))?;
                self.at += end + 2;
            } else if r.starts_with("<![CDATA[") {
                return Err(SvgError::Unsupported { tag: "![CDATA[".into() });
            } else if r.starts_with("<!") {
                let end = r.find('>').ok_or_else(|| self.bad("an unclosed declaration"))?;
                self.at += end + 1;
            } else {
                return Ok(());
            }
        }
    }

    fn name(&mut self) -> String {
        let r = self.rest();
        let n = r.find(|c: char| c.is_whitespace() || c == '>' || c == '/' || c == '=').unwrap_or(r.len());
        self.at += n;
        r[..n].to_owned()
    }

    /// One element whose `<` is at the cursor, with its subtree; `None` for a skipped one.
    fn element(&mut self, depth: usize) -> Result<Option<SvgElement>, SvgError> {
        if depth > MAX_DEPTH {
            return Err(self.bad("it nests deeper than 32 levels"));
        }
        self.count += 1;
        if self.count > MAX_ELEMENTS {
            return Err(SvgError::TooLarge);
        }
        self.at += 1;
        let tag = self.name();
        if tag.is_empty() {
            return Err(self.bad("a tag with no name"));
        }
        let local = tag.rsplit(':').next().unwrap_or(&tag).to_owned();
        let skipped = SKIPPED.contains(&local.as_str());
        if !skipped && !KEPT.contains(&local.as_str()) {
            return Err(SvgError::Unsupported { tag: local });
        }
        let mut attributes = sheet_model::Props::new();
        let mut styles = sheet_model::Props::new();
        let closed = loop {
            self.skip_ws();
            let r = self.rest();
            if let Some(rest) = r.strip_prefix("/>") {
                let _ = rest;
                self.at += 2;
                break true;
            }
            if r.starts_with('>') {
                self.at += 1;
                break false;
            }
            if r.is_empty() {
                return Err(self.bad(format!("<{tag}> never ends")));
            }
            let name = self.name();
            if name.is_empty() {
                return Err(self.bad(format!("a stray character in <{tag}>")));
            }
            self.skip_ws();
            let value = if self.rest().starts_with('=') {
                self.at += 1;
                self.skip_ws();
                let r = self.rest();
                let q = r.chars().next().filter(|c| *c == '"' || *c == '\'').ok_or_else(|| self.bad(format!("the value of {name} is not quoted")))?;
                let end = r[1..].find(q).ok_or_else(|| self.bad(format!("the value of {name} is not closed")))?;
                let v = decode(&r[1..1 + end]);
                self.at += end + 2;
                v
            } else {
                String::new()
            };
            if name.eq_ignore_ascii_case("style") {
                styles.extend(style_map(&value));
            } else if keep_attribute(&name, &value) {
                attributes.insert(name.into(), value);
            }
        };
        let mut children = Vec::new();
        if !closed {
            loop {
                self.skip_misc()?;
                let r = self.rest();
                if r.is_empty() {
                    return Err(self.bad(format!("<{tag}> is never closed")));
                }
                if let Some(after) = r.strip_prefix("</") {
                    let n = after.find('>').ok_or_else(|| self.bad(format!("</{tag}> never ends")))?;
                    let found = after[..n].trim();
                    if found != tag {
                        return Err(self.bad(format!("</{found}> closes <{tag}>")));
                    }
                    self.at += 2 + n + 1;
                    break;
                }
                if let Some(child) = self.element(depth + 1)? {
                    children.push(child);
                }
            }
        }
        Ok((!skipped).then_some(SvgElement { tag: local, attributes, styles, children }))
    }
}

/// Reads one `<svg>` element (an XML prolog, comments and a doctype may come first).
pub fn parse(markup: &str) -> Result<SvgElement, SvgError> {
    let text = markup.trim();
    if text.is_empty() {
        return Err(SvgError::Empty);
    }
    if text.len() > MAX_BYTES {
        return Err(SvgError::TooLarge);
    }
    let mut r = Reader { s: text, at: 0, count: 0 };
    r.skip_misc()?;
    if !starts_svg(r.rest()) {
        return Err(SvgError::NotSvg);
    }
    let root = r.element(0)?.ok_or(SvgError::NotSvg)?;
    r.skip_misc()?;
    if !r.rest().trim().is_empty() {
        return Err(r.bad("there is markup after </svg>"));
    }
    Ok(root)
}

fn length(v: Option<&String>) -> Option<f64> {
    v.and_then(|x| x.trim().trim_end_matches("px").parse::<f64>().ok()).filter(|n| *n > 0.0)
}

/// The svg node and its subtree as `node.insert` nodes, tagged as the custom icon `name`.
/// The icon is `opts.size` px square when given, else its own width and height (or viewBox),
/// at most 2048 px; it draws in `currentColor` where the markup says so.
pub fn custom_nodes(root: &SvgElement, name: &str, opts: &Options) -> Vec<Node> {
    let mut attributes = root.attributes.clone();
    let (w_attr, h_attr) = (attributes.remove("width"), attributes.remove("height"));
    let vb: Vec<f64> = attributes.get("viewBox").map(|v| v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
    let (iw, ih) = match (length(w_attr.as_ref()), length(h_attr.as_ref())) {
        (Some(w), Some(h)) => (w, h),
        _ if vb.len() == 4 && vb[2] > 0.0 && vb[3] > 0.0 => (vb[2], vb[3]),
        _ => (24.0, 24.0),
    };
    if vb.len() != 4 {
        attributes.insert("viewBox".into(), format!("0 0 {} {}", num(iw), num(ih)));
    }
    let (w, h) = match opts.size {
        Some(s) => {
            let k = s / iw.max(ih);
            (iw * k, ih * k)
        }
        None => (iw, ih),
    };
    let k = (2048.0 / w.max(h)).min(1.0);
    let (w, h) = (w * k, h * k);
    let name = name.trim();
    let name = if name.is_empty() { "Icon" } else { name };
    for (k, v) in [("aria-label", name), ("data-icon-library", CUSTOM_LIBRARY), ("data-icon-name", name)] {
        attributes.insert(k.into(), v.into());
    }
    if let Some(sw) = opts.stroke_width {
        attributes.insert("stroke-width".into(), num(sw));
    }
    let mut styles = root.styles.clone();
    if let Some((x, y)) = opts.at {
        styles.insert("position".into(), "absolute".into());
        styles.insert("left".into(), format!("{}px", num(x)));
        styles.insert("top".into(), format!("{}px", num(y)));
    }
    styles.insert("width".into(), format!("{}px", num(w)));
    styles.insert("height".into(), format!("{}px", num(h)));
    if let Some(c) = &opts.color {
        styles.insert("color".into(), c.clone());
    }
    let id = sheet_model::new_id("element");
    let mut out = vec![Node::Element(ElementNode { id: id.clone(), parent_id: opts.parent.clone(), order: opts.order, namespace: Namespace::Svg, tag: "svg".into(), attributes, styles })];
    push_children(&root.children, &id, &mut out);
    out
}

fn push_children(children: &[SvgElement], parent: &NodeId, out: &mut Vec<Node>) {
    for (i, c) in children.iter().enumerate() {
        let id = sheet_model::new_id("element");
        out.push(Node::Element(ElementNode {
            id: id.clone(),
            parent_id: Some(parent.clone()),
            order: (i as f64 + 1.0) * 1024.0,
            namespace: Namespace::Svg,
            tag: c.tag.clone(),
            attributes: c.attributes.clone(),
            styles: c.styles.clone(),
        }));
        push_children(&c.children, &id, out);
    }
}

/// Parsed markup's shapes flattened for a preview, as `preview` does for a placed icon.
pub fn markup_preview(root: &SvgElement) -> (Vec<Shape>, (f32, f32)) {
    fn walk(e: &SvgElement, inherited: &sheet_model::Props, out: &mut Vec<Shape>) {
        if matches!(e.tag.as_str(), "defs" | "clipPath" | "mask" | "linearGradient" | "radialGradient" | "symbol") {
            return;
        }
        let mut here = inherited.clone();
        for k in ["fill", "stroke", "stroke-width"] {
            if let Some(v) = e.styles.get(k).or_else(|| e.attributes.get(k)) {
                here.insert(k.into(), v.clone());
            }
        }
        if matches!(e.tag.as_str(), "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon") {
            let mut attrs = e.attributes.clone();
            for (k, v) in &here {
                attrs.entry(k.clone()).or_insert_with(|| v.clone());
            }
            attrs.entry("fill".into()).or_insert_with(|| "currentColor".into());
            out.push((e.tag.clone(), attrs));
        }
        for c in &e.children {
            walk(c, &here, out);
        }
    }
    let vb: Vec<f32> = root.attributes.get("viewBox").map(|v| v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
    let size = if vb.len() == 4 && vb[2] > 0.0 && vb[3] > 0.0 {
        (vb[2], vb[3])
    } else {
        let n = |k: &str| root.attributes.get(k).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).filter(|v| *v > 0.0);
        (n("width").unwrap_or(24.0), n("height").unwrap_or(24.0))
    };
    let mut out = Vec::new();
    walk(root, &BTreeMap::new(), &mut out);
    (out, size)
}

/// A custom icon's shapes flattened for a small monochrome preview, with the fill and stroke
/// they inherit from their groups, and its viewBox size.
pub fn preview(doc: &Document, svg: &str) -> (Vec<Shape>, (f32, f32)) {
    let vb: Vec<f32> = doc
        .element(svg)
        .and_then(|e| e.attributes.get("viewBox"))
        .map(|v| v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.parse().ok()).collect())
        .unwrap_or_default();
    let size = if vb.len() == 4 && vb[2] > 0.0 && vb[3] > 0.0 { (vb[2], vb[3]) } else { (24.0, 24.0) };
    let index = doc.index();
    let mut out = Vec::new();
    collect(doc, &index, svg, &BTreeMap::new(), &mut out);
    (out, size)
}

fn collect(doc: &Document, index: &sheet_model::Index, id: &str, inherited: &sheet_model::Props, out: &mut Vec<Shape>) {
    let Some(e) = doc.element(id) else { return };
    if matches!(e.tag.as_str(), "defs" | "clipPath" | "mask" | "linearGradient" | "radialGradient" | "symbol") {
        return;
    }
    let mut here = inherited.clone();
    for k in ["fill", "stroke", "stroke-width"] {
        if let Some(v) = e.styles.get(k).or_else(|| e.attributes.get(k)) {
            here.insert(k.into(), v.clone());
        }
    }
    if matches!(e.tag.as_str(), "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon") {
        let mut attrs = e.attributes.clone();
        for (k, v) in &here {
            attrs.entry(k.clone()).or_insert_with(|| v.clone());
        }
        // SVG fills black by default; the preview draws that in its ink.
        attrs.entry("fill".into()).or_insert_with(|| "currentColor".into());
        out.push((e.tag.clone(), attrs));
    }
    for c in index.children(id) {
        collect(doc, index, c, &here, out);
    }
}

/// Authored SVG is copied verbatim. Allow the icon geometry subset and
/// local paint references, but no external CSS image sources or behaviour.
pub fn portable_subtree(doc: &Document, root: &str) -> bool {
    let ids = doc.descendants(&doc.index(), root);
    std::iter::once(root).chain(ids.iter().map(String::as_str)).all(|id| {
        match doc.nodes.get(id) {
            Some(Node::Text(t)) => t.text.trim().is_empty(),
            Some(Node::Element(e)) => KEPT.contains(&e.tag.as_str())
                && e.attributes.iter().all(|(name, value)| portable_attribute(name.as_str(), value, false))
                && e.styles.iter().all(|(name, value)| portable_attribute(name.as_str(), value, true)),
            None => false,
        }
    })
}

fn portable_attribute(key: &str, value: &str, css: bool) -> bool {
    if key == "xmlns" && value == "http://www.w3.org/2000/svg" { return true; }
    if key == "xmlns:xlink" && value == "http://www.w3.org/1999/xlink" { return true; }
    let lower = value.to_ascii_lowercase();
    (key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        || (css && key.starts_with("--") && key.len() > 2))
        && (key == "xlink:href" || key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
        && !matches!(key.to_ascii_lowercase().as_str(), "src" | "srcset" | "style")
        && !lower.contains('\\') && !lower.contains("/*")
        && !["image-set(", "image(", "src(", "cross-fade(", "expression(", "@import"].iter().any(|f| lower.contains(f))
        && keep_attribute(key, &lower)
}

#[test]
fn portable_styles_keep_custom_properties_without_allowing_duplicate_attributes() {
    assert!(portable_attribute("--ink", "#111", true));
    assert!(!portable_attribute("--ink", "#111", false));
    assert!(!portable_attribute("style", "fill:red", false));
    for value in ["image-set('a.png' 1x)", "-webkit-image-set('a.png' 1x)", "cross-fade(a,b)", "expression(x)", "@import 'a.css'"] {
        assert!(!portable_attribute("--paint", value, true), "{value}");
    }
}
