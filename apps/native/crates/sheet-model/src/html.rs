//! HTML in: markup and `<style>` blocks become Sheet nodes, rules and component instances,
//! so an agent (or a paste) writes a design the way the web writes it.
//!
//! The parser is forgiving, as browsers are: unknown end tags are ignored, unclosed elements
//! close at their parent's end, `<html>`, `<head>` and `<body>` fold away. HTML stays an
//! interchange format: what lands is ordinary nodes and rules, applied as one transaction.
//!
//! A tag named like a component (`<PricingCard plan="pro">`) becomes an instance: its
//! attributes set props, `style` places it, and its children fill the `children` slot (or the
//! slot an element's `slot="name"` names).

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::components::{PropKind, PropValue};
use crate::ops::Operation;
use crate::{Condition, Document, ElementNode, MAX_ELEMENT_DEPTH, Namespace, Node, NodeId, StyleRule, StyleSheet, TextNode, new_id};

mod rows;

/// At most this many nodes per import, so one call cannot fill the document.
pub const MAX_IMPORT_NODES: usize = 5_000;
/// The stylesheet `<style>` rules go to.
pub const IMPORT_STYLESHEET: &str = "Imported CSS";
/// The renderer's identity attribute: `to_html` writes it, an import reads it back, and no
/// node stores it.
const NODE_ATTRIBUTE: &str = "data-sheet-node";
/// How the attribute that marks a local import's roots starts; its rules match under it.
pub const SCOPE_MARKER: &str = "data-scope_";

pub fn new_scope_marker() -> String {
    new_id(SCOPE_MARKER.trim_end_matches('_'))
}
const GAP: f64 = 80.0;

/// Where imported markup goes.
#[derive(Clone, Copy, Debug)]
pub enum Target<'a> {
    /// After the children of `parent` (Page 1's top level when `None`).
    Append { parent: Option<&'a str> },
    /// In place of node `id`. Markup that names layers of its subtree (`data-sheet-node`)
    /// keeps their ids, and one layer in its place keeps `id`; the rest of it is deleted,
    /// along with the scoped rules only it could match.
    Replace { id: &'a str },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CssScope {
    Global,
    Local,
}

/// The planned import: one transaction's operations, the new top-level node ids, and what
/// was left out.
#[derive(Clone, Debug)]
pub struct Import {
    pub operations: Vec<Operation>,
    pub roots: Vec<NodeId>,
    pub warnings: Vec<String>,
    pub node_count: usize,
    pub rule_count: usize,
}

/// Hosts with a layout engine can resolve stylesheet insets and measure all
/// the new frames before choosing their canvas positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramePositioning {
    Estimate,
    DeferToLayout,
}

/// The host supplies bundled shapes so the model has no icon library dependency.
pub struct InlineIcon {
    pub attributes: crate::Props,
    pub shapes: Vec<(String, crate::Props)>,
}

pub type IconResolver = fn(library: &str, name: &str, variant: Option<&str>) -> Option<InlineIcon>;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Raw {
    El { tag: String, attrs: Vec<(String, String)>, children: Vec<Raw> },
    Text(String),
}

pub const VOID: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
pub(crate) const DROPPED: [&str; 6] = ["script", "noscript", "template", "iframe", "object", "title"];

/// Start tags that end an open `<p>`: HTML Standard 13.1.2.4 lets `</p>` be omitted before these.
const P_CLOSERS: [&str; 32] = [
    "address", "article", "aside", "blockquote", "details", "dialog", "div", "dl", "fieldset",
    "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header",
    "hgroup", "hr", "main", "menu", "nav", "ol", "p", "pre", "search", "section", "table", "ul",
];

/// Whether a tag names a registered component (`<P>`), whose markup the native HTML rules leave alone.
fn is_component_tag(tag: &str, components: &HashSet<String>) -> bool {
    tag.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && components.contains(&squash(tag))
}

const REPEAT: &str = "data-sheet-repeat";
const ROWS: &str = "rows:";

#[derive(Default)]
struct OpenElement {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<Raw>,
    in_row: bool,
}

impl OpenElement {
    fn close(self) -> Raw {
        Raw::El { tag: self.tag, attrs: self.attrs, children: self.children }
    }
}

/// Find the outermost element ended by this start tag within its container.
/// For example, a new `li` can end both a paragraph and the item containing it.
fn implied_close(stack: &[OpenElement], next: &str, components: &HashSet<String>) -> Option<usize> {
    let (ends, boundaries): (&[&str], &[&str]) = match next {
        "li" => (&["p", "li"], &["ul", "ol", "menu"]),
        "dt" | "dd" => (&["p", "dt", "dd"], &["dl"]),
        "option" => (&["option"], &["select", "datalist", "optgroup"]),
        "optgroup" => (&["option", "optgroup"], &["select", "datalist"]),
        "tbody" | "tfoot" => (&["thead", "tbody"], &[]),
        "tr" => (&["tr"], &["thead", "tbody", "tfoot"]),
        "td" | "th" => (&["td", "th"], &["tr"]),
        _ if P_CLOSERS.contains(&next) => (&["p"], &["button"]),
        _ => return None,
    };
    let mut at = None;
    for (i, element) in stack.iter().enumerate().rev() {
        let open = &element.tag;
        if is_component_tag(open, components) || open.eq_ignore_ascii_case("table")
            || boundaries.iter().any(|name| open.eq_ignore_ascii_case(name))
        {
            break;
        }
        if ends.iter().any(|name| open.eq_ignore_ascii_case(name)) {
            at = Some(i);
        }
    }
    at
}

fn expand_icon(attrs: &mut Vec<(String, String)>, children: &mut Vec<Raw>, resolve: IconResolver, remaining: &mut usize) -> Result<(), String> {
    if !children.iter().all(|c| matches!(c, Raw::Text(t) if t.trim().is_empty())) {
        return Err("Use an empty <sheet-icon name='search'/>. Place labels beside it. Nothing was imported.".into());
    }
    let mut take = |key: &str| attrs.iter().position(|(k, _)| k == key).map(|i| attrs.remove(i).1);
    let name = take("name").filter(|s| !s.trim().is_empty() && s.len() <= 128)
        .ok_or("Give sheet-icon a bundled name from searchIcons. Nothing was imported.")?;
    let library = take("library").unwrap_or_else(|| "lucide".into());
    let variant = take("variant");
    let size = take("size").unwrap_or_else(|| "24".into());
    if !size.parse::<f32>().is_ok_and(|n| n > 0. && n <= 2048.) {
        return Err("Use an icon size in pixels above 0 and up to 2048. Nothing was imported.".into());
    }
    let Some(mut icon) = resolve(&library, &name, variant.as_deref()) else {
        let variant = variant.map(|v| format!(" in variant `{v}`")).unwrap_or_default();
        return Err(format!("Unknown sheet-icon `{name}`{variant}. Check library and name with searchIcons. Nothing was imported."));
    };
    *remaining = remaining.checked_sub(1 + icon.shapes.len()).ok_or("Too many icons. Split the import into sections.")?;
    icon.attributes.insert("width".into(), size.clone());
    icon.attributes.insert("height".into(), size);
    for (key, value) in attrs.drain(..) {
        if !matches!(key.as_str(), "viewBox" | "data-icon-library" | "data-icon-name" | "data-icon-variant") {
            icon.attributes.insert(key.into(), value);
        }
    }
    *attrs = icon.attributes.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    *children = icon.shapes.into_iter().map(|(tag, attributes)| Raw::El {
        tag, attrs: attributes.into_iter().map(|(k, v)| (k.to_string(), v)).collect(), children: Vec::new(),
    }).collect();
    Ok(())
}

/// Bound allocations during expansion. Only Builder::node knows which text
/// survives whitespace normalization, including inherited preformatted text.
struct ExpansionBudget {
    elements: usize,
    text_fragments: usize,
}

/// Expand shorthand before assigning IDs, sibling order and component slots.
fn push_raw(out: &mut Vec<Raw>, mut raw: Raw, budget: &mut ExpansionBudget, icons: Option<IconResolver>) -> Result<(), String> {
    let Raw::El { tag, attrs, children } = &mut raw else {
        out.push(raw);
        return Ok(());
    };
    let at = attrs.iter().position(|(key, _)| key.eq_ignore_ascii_case(REPEAT));
    if let Some(at) = at && attrs[at].1.starts_with(ROWS) {
        let (_, spec) = attrs.remove(at);
        return rows::expand(out, &raw, &spec[ROWS.len()..], budget, icons);
    }
    let remaining = &mut budget.elements;
    if tag == "sheet-icon" && let Some(resolve) = icons {
        if at.is_some() { return Err("Use rows: to repeat icons. Nothing was imported.".into()); }
        expand_icon(attrs, children, resolve, remaining)?;
        *tag = "svg".into();
    }
    let Some(at) = at else {
        out.push(raw);
        return Ok(());
    };
    let (_, spec) = attrs.remove(at);
    if !children.iter().all(|c| matches!(c, Raw::Text(t) if t.trim().is_empty()))
        || !matches!(tag.as_str(), "div" | "i" | "span" | "b")
        || attrs.len() > 3
        || attrs.iter().enumerate().any(|(i, (k, _))| attrs[..i].iter().any(|(prev, _)| prev == k))
        || attrs.iter().any(|(k, _)| !matches!(k.as_str(), "class" | "style" | "data-name"))
        || attrs.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() > 1024
    {
        return Err("Use data-sheet-repeat on an empty div, i, span or b with a short class, style or data-name. Nothing was imported.".into());
    }
    children.clear();
    let invalid = "Use data-sheet-repeat with a positive count or a list of sizes like `height:8 24 12` in px or %. Nothing was imported.";
    let limit = "Too many repeated layers. Split the markup into smaller sections. Nothing was imported.";
    let Some((property, sizes)) = spec.split_once(':') else {
        let count = spec.trim().parse::<usize>().ok().filter(|&n| n > 0).ok_or(invalid)?;
        *remaining = remaining.checked_sub(count).ok_or(limit)?;
        out.extend(std::iter::repeat_n(raw, count));
        return Ok(());
    };
    let property = property.trim();
    if !matches!(property, "width" | "height") || sizes.trim().is_empty() { return Err(invalid.into()); }
    let base = attrs.iter().position(|(k, _)| k == "style")
        .map(|i| format!("{};", attrs.remove(i).1)).unwrap_or_default();
    for value in sizes.split_ascii_whitespace() {
        *remaining = remaining.checked_sub(1).ok_or(limit)?;
        let unit = if value.ends_with('%') { "%" } else { "px" };
        let number = value.strip_suffix(unit).unwrap_or(value);
        let size = number.parse::<f32>().ok().filter(|n| n.is_finite() && *n >= 0.).ok_or(invalid)?;
        let mut copy = attrs.clone();
        copy.push(("style".into(), format!("{base}{property}:{size}{unit}")));
        out.push(Raw::El { tag: tag.clone(), attrs: copy, children: Vec::new() });
    }
    Ok(())
}

/// Markup parsed into raw elements, plus the CSS of its `<style>` blocks.
fn parse(html: &str, warnings: &mut Vec<String>, icons: Option<IconResolver>, components: &HashSet<String>) -> Result<(Vec<Raw>, String), String> {
    let lower = html.to_ascii_lowercase();
    let b = html.as_bytes();
    let mut css = String::new();
    // The bottom entry collects top-level nodes.
    let mut stack = vec![OpenElement::default()];
    let mut i = 0;
    let mut budget = ExpansionBudget {
        elements: MAX_IMPORT_NODES,
        // A formatted tree can have text on both sides of each element.
        text_fragments: 2 * MAX_IMPORT_NODES,
    };
    let mut push = |stack: &mut Vec<OpenElement>, raw: Raw| {
        let top = stack.last_mut().ok_or("Missing import root.")?;
        // A row resolves its icons after filling the cells. Leave nested
        // repeats unexpanded so the row validator can reject them.
        if top.in_row {
            top.children.push(raw);
            return Ok(());
        }
        push_raw(&mut top.children, raw, &mut budget, icons)
    };
    while i < b.len() {
        let Some(lt) = html[i..].find('<').map(|o| i + o) else {
            push(&mut stack, Raw::Text(html[i..].to_owned()))?;
            break;
        };
        if lt > i {
            push(&mut stack, Raw::Text(html[i..lt].to_owned()))?;
        }
        i = lt;
        let rest = &html[i..];
        if rest.starts_with("<!--") {
            i = html[i + 4..].find("-->").map_or(b.len(), |o| i + 4 + o + 3);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            i = html[i..].find('>').map_or(b.len(), |o| i + o + 1);
            continue;
        }
        if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>').map_or(after.len(), |o| o);
            let name = after[..end].trim();
            i += 2 + end + 1;
            if let Some(at) = stack.iter().rposition(|e| e.tag.eq_ignore_ascii_case(name))
                && at > 0
            {
                while stack.len() > at {
                    if let Some(element) = stack.pop() {
                        push(&mut stack, element.close())?;
                    }
                }
            }
            continue;
        }
        // A start tag: a name, attributes, then `>` or `/>`.
        let name_len = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | ':' | '_' | '.'))).unwrap_or(rest.len() - 1);
        if name_len == 0 {
            push(&mut stack, Raw::Text("<".into()))?;
            i += 1;
            continue;
        }
        let tag = rest[1..1 + name_len].to_owned();
        let mut j = i + 1 + name_len;
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= b.len() {
                break;
            }
            if b[j] == b'>' {
                j += 1;
                break;
            }
            if b[j] == b'/' {
                self_closing = html[j..].starts_with("/>");
                j += 1;
                continue;
            }
            let start = j;
            while j < b.len() && !b[j].is_ascii_whitespace() && !matches!(b[j], b'=' | b'>' | b'/') {
                j += 1;
            }
            let key = html[start..j].to_owned();
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let mut value = String::new();
            if j < b.len() && b[j] == b'=' {
                j += 1;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
                    let q = b[j] as char;
                    let close = html[j + 1..].find(q).map_or(b.len(), |o| j + 1 + o);
                    value = decode(&html[j + 1..close]);
                    j = (close + 1).min(b.len());
                } else {
                    let s = j;
                    while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' {
                        j += 1;
                    }
                    value = decode(&html[s..j]);
                }
            }
            if !key.is_empty() {
                attrs.push((key, value));
            }
        }
        i = j;
        let low = tag.to_ascii_lowercase();
        if low == "style" || DROPPED.contains(&low.as_str()) {
            let close = format!("</{low}");
            let end = lower[i..].find(&close).map_or(b.len(), |o| i + o);
            if low == "style" {
                css.push_str(&html[i..end]);
                css.push('\n');
            } else if low != "title" {
                warnings.push(format!("<{low}> was left out: Sheet designs hold no scripts or embedded documents."));
            }
            i = html[end..].find('>').map_or(b.len(), |o| end + o + 1);
            continue;
        }
        if low == "link" && attrs.iter().any(|(k, v)| k.eq_ignore_ascii_case("rel") && v.eq_ignore_ascii_case("stylesheet")) {
            warnings.push("A <link rel=stylesheet> was left out: put the CSS in a <style> block.".into());
            continue;
        }
        if !is_component_tag(&tag, components)
            && let Some(at) = implied_close(&stack, &low, components)
        {
            while stack.len() > at {
                if let Some(element) = stack.pop() {
                    push(&mut stack, element.close())?;
                }
            }
        }
        if stack.len() > MAX_ELEMENT_DEPTH {
            return Err(format!("The markup exceeds {MAX_ELEMENT_DEPTH} nested elements. Flatten the wrappers and try again. Nothing was imported."));
        }
        if self_closing || VOID.contains(&low.as_str()) {
            push(&mut stack, Raw::El { tag, attrs, children: Vec::new() })?;
        } else {
            let in_row = stack.last().is_some_and(|e| e.in_row)
                || attrs.iter().any(|(k, v)| k.eq_ignore_ascii_case(REPEAT) && v.starts_with(ROWS));
            stack.push(OpenElement { tag, attrs, children: Vec::new(), in_row });
        }
    }
    while stack.len() > 1 {
        if let Some(element) = stack.pop() {
            push(&mut stack, element.close())?;
        }
    }
    let top = stack.pop().map(|s| s.children).unwrap_or_default();
    Ok((unwrap_document(top), css))
}

/// `<html>`, `<head>` and `<body>` fold into their content; head content other than styles
/// (already taken) is dropped.
fn unwrap_document(nodes: Vec<Raw>) -> Vec<Raw> {
    let mut out = Vec::new();
    for n in nodes {
        match n {
            Raw::El { tag, children, .. } if tag.eq_ignore_ascii_case("html") || tag.eq_ignore_ascii_case("body") => out.extend(unwrap_document(children)),
            Raw::El { tag, .. } if tag.eq_ignore_ascii_case("head") || tag.eq_ignore_ascii_case("meta") || tag.eq_ignore_ascii_case("base") => {}
            other => out.push(other),
        }
    }
    out
}

/// HTML character references in `s`.
pub fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest[1..].find(|c: char| c == ';' || c == '&' || c.is_whitespace() || c == '<').map(|o| o + 1);
        let Some(end) = end.filter(|e| rest.as_bytes().get(*e) == Some(&b';') && *e <= 32) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            "copy" => Some('©'),
            "reg" => Some('®'),
            "trade" => Some('™'),
            "hellip" => Some('…'),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "middot" => Some('·'),
            "bull" => Some('•'),
            "rarr" => Some('→'),
            "larr" => Some('←'),
            "times" => Some('×'),
            _ => name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `a: b; c: d` into a declaration map; `;` inside parentheses or quotes stays in the value.
pub fn parse_declarations(s: &str) -> crate::Props {
    let mut out = crate::Props::new();
    for decl in split_top(s, ';') {
        let Some((k, v)) = decl.split_once(':') else { continue };
        let k = k.trim();
        let v = v.trim();
        if k.is_empty() || v.is_empty() {
            continue;
        }
        let k = if k.starts_with("--") { k.to_owned() } else { k.to_ascii_lowercase() };
        out.remove(k.as_str());
        out.insert(k.into(), v.to_owned());
    }
    out
}

/// `s` split at `sep` outside parentheses and quotes.
fn split_top(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut quote, mut start) = (0i32, None::<char>, 0);
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if std::mem::take(&mut escaped) { continue; }
        if c == '\\' { escaped = true; continue; }
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, c) if c == sep && depth <= 0 => {
                out.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// The index of the `}` closing the block whose `{` is at `open`.
/// Rewrites every `:root` / `:scope` in `selector` to `[marker]`, and reports whether one
/// sits outside any pseudo-class argument (the selector is then already bound to the roots).
fn bind_root(selector: &str, marker: &str) -> (String, bool) {
    let mut out = String::with_capacity(selector.len());
    let (mut depth, mut bracket, mut quote, mut top) = (0usize, false, None, false);
    let mut chars = selector.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if let Some(q) = quote {
            if c == q { quote = None; }
            out.push(c);
            if c == '\\' && let Some((_, next)) = chars.next() { out.push(next); }
            continue;
        }
        match c {
            '\\' => {
                out.push(c);
                if let Some((_, next)) = chars.next() { out.push(next); }
                continue;
            }
            '"' | '\'' => quote = Some(c),
            '[' => bracket = true,
            ']' => bracket = false,
            '(' if !bracket => depth += 1,
            ')' if !bracket => depth = depth.saturating_sub(1),
            ':' if !bracket => {
                let rest = &selector[i + 1..];
                let name = ["root", "scope"].into_iter().find(|name| {
                    rest.get(..name.len()).is_some_and(|n| n.eq_ignore_ascii_case(name))
                        && !rest[name.len()..].starts_with(|c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '(' | '\\'))
                });
                if let Some(name) = name && !out.ends_with(':') {
                    out.push_str(&format!("[{marker}]"));
                    top |= depth == 0;
                    for _ in 0..name.len() { chars.next(); }
                    continue;
                }
            }
            _ => {}
        }
        out.push(c);
    }
    (out, top)
}

/// `selector`, matching only layers marked `marker` and what is inside them. The specificity
/// stays the same.
pub(crate) fn scope_selector(selector: &str, marker: &str) -> String {
    split_top(selector, ',').into_iter().map(|part| {
        let part = part.trim();
        if matches!(part, "html" | "body") {
            return format!(":where([{marker}])");
        }
        let (bound, _) = bind_root(part, marker);
        if bound == format!("[{marker}]") || bound == format!(":where([{marker}])") {
            return bound;
        }
        // Nothing may follow a pseudo-element, so the scope goes before it.
        let end = pseudo_element(&bound);
        format!("{}:where([{marker}], [{marker}] *){}", &bound[..end], &bound[end..])
    }).collect::<Vec<_>>().join(", ")
}

/// Where `selector`'s pseudo-element starts, or its end.
fn pseudo_element(selector: &str) -> usize {
    let parts = split_top(selector, ':');
    let mut at = parts[0].len();
    for part in &parts[1..] {
        // `part` follows a colon; an empty one is the first colon of `::`.
        if part.is_empty() || ["before", "after", "first-line", "first-letter"].iter().any(|n| part.eq_ignore_ascii_case(n)) {
            return at;
        }
        at += 1 + part.len();
    }
    selector.len()
}

fn block_end(s: &str, open: usize) -> usize {
    let mut depth = 0;
    let mut quote = None::<char>;
    for (i, c) in s[open..].char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    return open + i;
                }
            }
            _ => {}
        }
    }
    s.len()
}

/// The index of the bracket closing the one `s` starts with.
fn bracket_end(s: &str) -> Option<usize> {
    let (mut depth, mut quote, mut escaped) = (0, None::<char>, false);
    for (i, c) in s.char_indices() {
        if std::mem::take(&mut escaped) { continue; }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether every alternative of `selector` needs a layer that carries one of `markers`, so it
/// matches nothing once none does. `:not([marker])` needs no such layer.
pub(crate) fn needs_marker(selector: &str, markers: &HashSet<&str>) -> bool {
    split_top(selector, ',').into_iter().all(|mut rest| {
        while let Some(open) = rest.find(['[', '(', '\\']) {
            let (before, group) = rest.split_at(open);
            if group.starts_with('\\') {
                let mut after = group.chars();
                after.nth(1);
                rest = after.as_str();
                continue;
            }
            let Some(close) = bracket_end(group) else { return false };
            let inner = &group[1..close];
            let needed = if group.starts_with('[') {
                markers.contains(inner.trim())
            } else {
                let before = before.to_ascii_lowercase();
                [":where", ":is", ":has"].iter().any(|name| before.ends_with(name)) && needs_marker(inner, markers)
            };
            if needed {
                return true;
            }
            rest = &group[close + 1..];
        }
        false
    })
}

/// `selector` with each run of white space as one space, except where the space counts: in quotes
/// and right after an escape such as `\31 `, which it ends.
fn single_spaced(selector: &str) -> String {
    let mut out = String::with_capacity(selector.len());
    let mut quote = None::<char>;
    let mut chars = selector.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            out.push(c);
            let Some(next) = chars.next() else { break };
            out.push(next);
            if next.is_ascii_hexdigit() {
                for _ in 0..5 {
                    let Some(digit) = chars.next_if(char::is_ascii_hexdigit) else { break };
                    out.push(digit);
                }
                if let Some(end) = chars.next_if(char::is_ascii_whitespace) {
                    if end == '\r' { chars.next_if_eq(&'\n'); }
                    out.push(' ');
                }
            }
        } else if quote.is_none() && c.is_ascii_whitespace() {
            while chars.next_if(char::is_ascii_whitespace).is_some() {}
            out.push(' ');
        } else {
            match quote {
                Some(q) if c == q => quote = None,
                None if matches!(c, '"' | '\'') => quote = Some(c),
                _ => {}
            }
            out.push(c);
        }
    }
    out
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        rest = rest[at + 2..].find("*/").map_or("", |e| &rest[at + 2 + e + 2..]);
    }
    out.push_str(rest);
    out
}

/// A stylesheet's rules: (selector, declarations, conditions), in source order.
pub fn parse_css(css: &str, warnings: &mut Vec<String>) -> Vec<(String, crate::Props, Vec<Condition>)> {
    let css = strip_comments(css);
    let mut out = Vec::new();
    rules_in(&css, &[], &mut out, warnings);
    out
}

fn rules_in(s: &str, conditions: &[Condition], out: &mut Vec<(String, crate::Props, Vec<Condition>)>, warnings: &mut Vec<String>) {
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let skip = rest.len() - rest.trim_start().len();
        i += skip;
        if i >= s.len() {
            break;
        }
        let Some(open) = s[i..].find(['{', ';']).map(|o| i + o) else { break };
        let prelude = s[i..open].trim();
        if s.as_bytes()[open] == b';' {
            if prelude.starts_with('@') {
                warnings.push(format!("`{}` was left out: Sheet keeps CSS inside the design.", prelude.chars().take(60).collect::<String>()));
            }
            i = open + 1;
            continue;
        }
        let close = block_end(s, open);
        let body = &s[open + 1..close.min(s.len())];
        i = (close + 1).min(s.len());
        if let Some(at) = prelude.strip_prefix('@') {
            let (kw, query) = at.split_once(|c: char| c.is_whitespace() || c == '(').map_or((at, ""), |(k, _)| (k, at[k.len()..].trim()));
            let kw = kw.to_ascii_lowercase();
            let cond = match kw.as_str() {
                "media" => Some(Condition::Media { query: query.to_owned() }),
                "container" => Some(Condition::Container { query: query.to_owned() }),
                "supports" => Some(Condition::Supports { query: query.to_owned() }),
                "keyframes" | "-webkit-keyframes" if !query.is_empty() => Some(Condition::Keyframes { name: query.to_owned(), definition: Some(crate::new_id("keyframes")) }),
                _ => None,
            };
            match cond {
                Some(c) => {
                    let mut nested = conditions.to_vec();
                    nested.push(c);
                    rules_in(body, &nested, out, warnings);
                }
                None => warnings.push(format!("@{kw} was left out: Sheet does not keep {} rules.", if kw == "font-face" { "font-face (fonts come from the system)" } else { kw.as_str() })),
            }
            continue;
        }
        if prelude.is_empty() {
            continue;
        }
        let decls = parse_declarations(body);
        if !decls.is_empty() {
            out.push((single_spaced(prelude), decls, conditions.to_vec()));
        }
    }
}

/// Where in a `<pre>` subtree a text sits: inside one its white space is the author's, and
/// `leading` marks the first text of the element, whose one newline HTML drops.
#[derive(Clone, Copy, Default)]
struct Verbatim {
    inside: bool,
    leading: bool,
}

/// A `<pre>` text as written: every space, line break and blank line kept, with the single
/// newline a browser drops right after the start tag left out. Line endings become `\n`, as an
/// HTML parser reads them. Empty text is dropped.
fn verbatim_text(s: &str, leading: bool) -> Option<String> {
    let text = decode(&s.replace("\r\n", "\n").replace('\r', "\n"));
    if leading && let Some(rest) = text.strip_prefix('\n') {
        return (!rest.is_empty()).then(|| rest.to_owned());
    }
    (!text.is_empty()).then_some(text)
}

/// Whitespace runs collapse to one space; indentation (whitespace with a line break) at the
/// ends of a text, and texts that are only that, go.
fn clean_text(s: &str) -> Option<String> {
    let decoded = decode(s);
    let lead = decoded.len() - decoded.trim_start().len();
    let trail = decoded.len() - decoded.trim_end().len();
    let mut t = decoded.as_str();
    if decoded[..lead].contains('\n') {
        t = t.trim_start();
    }
    if t.len() >= trail && decoded[decoded.len() - trail..].contains('\n') {
        t = t.trim_end();
    }
    if t.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(t.len());
    let mut space = false;
    for c in t.chars() {
        if c.is_whitespace() && c != '\u{a0}' {
            if !space {
                out.push(' ');
            }
            space = true;
        } else {
            out.push(c);
            space = false;
        }
    }
    Some(out)
}

/// Letters and digits of `s`, lowercased: `Pricing card` and `PricingCard` match.
fn squash(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

fn remap_imported_interactions(nodes: &mut [Node], operations: &mut [Operation], doc: &Document, warnings: &mut Vec<String>) {
    let slot_nodes = operations.iter_mut().filter_map(|op| match op {
        Operation::InstanceCreate { slots, .. } => Some(slots.values_mut().flatten()),
        _ => None,
    }).flatten();
    let mut nodes: Vec<_> = nodes.iter_mut().map(|node| (node, false))
        .chain(slot_nodes.map(|node| (node, true))).collect();
    let play_ids: HashMap<_, _> = nodes.iter().filter_map(|(node, slot)| {
        let e = node.as_element()?;
        let can_navigate = !slot && e.parent_id.as_deref().is_none_or(|parent| doc.is_page_node(parent));
        Some((e.attributes.get(crate::interactions::ID_ATTRIBUTE)?.clone(), (e.id.clone(), can_navigate)))
    }).collect();
    for (node, _) in &mut nodes {
        let Node::Element(e) = node else { continue };
        e.attributes.remove(crate::interactions::ID_ATTRIBUTE);
        let Some(raw) = e.attributes.remove(crate::interactions::ATTRIBUTE) else { continue };
        let Some(mut interactions) = crate::interactions::decode(&raw) else {
            warnings.push("Invalid prototype interactions were skipped.".into());
            continue;
        };
        interactions.retain_mut(|item| {
            let navigate = matches!(item.action, crate::interactions::Action::Navigate { .. });
            let Some(target) = item.action.target_mut() else { return true };
            if let Some((id, frame)) = play_ids.get(target) {
                if navigate && !frame {
                    warnings.push(format!("Interaction `{}` needs a top-level frame to navigate to.", item.id));
                    return false;
                }
                target.clone_from(id);
                true
            } else {
                warnings.push(format!("Interaction `{}` targets a layer outside this import.", item.id));
                false
            }
        });
        if !interactions.is_empty()
            && let Ok(json) = serde_json::to_string(&interactions)
        {
            e.attributes.insert(crate::interactions::ATTRIBUTE.into(), json);
        }
    }
}

/// Whether `raw` or markup inside it names layer `id`.
fn names_layer(raw: &Raw, id: &str) -> bool {
    let Raw::El { attrs, children, .. } = raw else { return false };
    attrs.iter().any(|(k, v)| k.eq_ignore_ascii_case(NODE_ATTRIBUTE) && v == id) || children.iter().any(|c| names_layer(c, id))
}

/// The local imports `node` is a root of, by their marker attributes.
pub(crate) fn scope_markers(node: &Node) -> impl Iterator<Item = &str> {
    node.as_element().into_iter().flat_map(|e| e.attributes.keys()).map(|k| k.as_str()).filter(|k| k.starts_with(SCOPE_MARKER))
}

/// The layers instance creations carry for their slots.
fn slot_layers(operations: &[Operation]) -> impl Iterator<Item = &Node> {
    operations.iter().filter_map(|op| if let Operation::InstanceCreate { slots, .. } = op { Some(slots.values().flatten()) } else { None }).flatten()
}

fn px(v: Option<&String>) -> Option<f64> {
    v.and_then(|v| v.trim().strip_suffix("px")).and_then(|n| n.trim().parse().ok())
}

struct Builder<'d> {
    doc: &'d Document,
    components: HashMap<String, Option<String>>,
    /// Plain nodes, parents first.
    nodes: Vec<Node>,
    /// Instance creations, after the nodes they sit in.
    later: Vec<Operation>,
    /// Each instance's root, record id and inline `style` (its placement override).
    placed: Vec<(NodeId, String, crate::Props)>,
    /// Element ids the replaced subtree frees, each for the first element that names it.
    freed: HashSet<NodeId>,
    /// The replaced layer's id, while the layer that takes its place is built.
    successor: Option<NodeId>,
    count: usize,
    warnings: Vec<String>,
}

impl Builder<'_> {
    fn new(doc: &Document) -> Builder<'_> {
        let mut components = HashMap::new();
        for component in doc.components.values() {
            components.entry(squash(&component.name)).and_modify(|id| *id = None).or_insert_with(|| Some(component.id.clone()));
        }
        Builder { doc, components, nodes: Vec::new(), later: Vec::new(), placed: Vec::new(), freed: HashSet::new(), successor: None, count: 0, warnings: Vec::new() }
    }

    /// Lets `raws` keep the ids of the layers in the subtree of `old`, which this import
    /// deletes. A component answers for the ids in its template and its instances, so those
    /// are never handed on: the layers that replace them are new.
    ///
    /// Returns which of `raws` takes the place of `old` and so its id: the only layer, when it
    /// is of the same kind and the markup does not put `old` elsewhere (inside a wrapper, say).
    fn replacing(&mut self, old: &Node, raws: &[Raw]) -> Option<usize> {
        if self.doc.template_owner(old.id()).is_some() {
            return None;
        }
        let bound = self.doc.bound_index();
        self.freed = crate::components::subtree(self.doc, old.id()).into_iter()
            .filter(|id| self.doc.element(id).is_some() && !bound.contains_key(id)).collect();
        let mut layers = raws.iter().enumerate().filter(|(_, raw)| !matches!(raw, Raw::Text(t) if t.trim().is_empty()));
        let (Some((at, raw)), None) = (layers.next(), layers.next()) else { return None };
        match (old, raw) {
            (Node::Element(e), Raw::El { children, .. }) => self.freed.contains(&e.id) && !children.iter().any(|c| names_layer(c, &e.id)),
            (Node::Text(_), Raw::Text(_)) => true,
            _ => false,
        }
        .then_some(at)
    }

    /// The id for an element with `attrs`: the freed one it names, else `successor`, else new.
    fn element_id(&mut self, attrs: &[(String, String)], successor: Option<NodeId>) -> NodeId {
        attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(NODE_ATTRIBUTE))
            .and_then(|(_, id)| self.freed.take(id))
            .or(successor)
            .unwrap_or_else(|| new_id("element"))
    }

    /// Markup cannot name a text, so the texts of element `id`, which kept its id, are matched
    /// to the ones it held: first those that read the same, then the rest in order.
    fn keep_text_ids(&mut self, id: &str, from: usize) {
        let mut old: Vec<&TextNode> = self.doc.index().children(id).iter()
            .filter_map(|child| if let Some(Node::Text(t)) = self.doc.nodes.get(child) { Some(t) } else { None }).collect();
        let mut new: Vec<&mut TextNode> = self.nodes[from..].iter_mut()
            .filter_map(|node| if let Node::Text(t) = node { Some(t) } else { None })
            .filter(|t| t.parent_id.as_deref() == Some(id)).collect();
        new.retain_mut(|text| {
            let Some(same) = old.iter().position(|t| t.text == text.text) else { return true };
            text.id.clone_from(&old.remove(same).id);
            false
        });
        for (text, was) in new.into_iter().zip(old) {
            text.id.clone_from(&was.id);
        }
    }

    /// Keeps existing `order` values for surviving direct children of `parent_id` whose relative
    /// order is unchanged (preferring locked siblings if orders invert), and allocates orders for
    /// new or reordered siblings around them so `check_locks` sees unchanged locked layers.
    fn keep_child_orders(&mut self, parent_id: &str, first_node: usize, first_later: usize) {
        #[derive(Clone, Copy)]
        enum Slot {
            Node(usize),
            Instance(usize),
        }
        let mut items: Vec<(f64, Slot, String)> = Vec::new();
        for (idx, node) in self.nodes[first_node..].iter().enumerate() {
            if node.parent_id() == Some(parent_id) {
                items.push((node.order(), Slot::Node(first_node + idx), node.id().to_owned()));
            }
        }
        for (idx, op) in self.later[first_later..].iter().enumerate() {
            if let Operation::InstanceCreate { root_id: Some(rid), parent_id: Some(pid), order, .. } = op
                && pid == parent_id
            {
                items.push((*order, Slot::Instance(first_later + idx), rid.clone()));
            }
        }
        if items.is_empty() {
            return;
        }
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        let candidates: Vec<Option<(f64, (usize, usize))>> = items
            .iter()
            .map(|(_, _, id)| {
                let old = self.doc.nodes.get(id)?;
                if old.parent_id() != Some(parent_id) {
                    return None;
                }
                let locked = usize::from(self.doc.layer_state(id).locked);
                Some((old.order(), (locked, 1)))
            })
            .collect();
        let can_fit = |oj: f64, oi: f64, j: usize, i: usize| -> bool {
            if oj == oi {
                return i == j + 1 && items[j].2 < items[i].2;
            }
            if oj > oi {
                return false;
            }
            let gap = i - j - 1;
            if gap == 0 {
                return true;
            }
            let step = (oi - oj) / (gap + 1) as f64;
            let max_ulp = oi.abs().max(oj.abs()) * f64::EPSILON + f64::MIN_POSITIVE;
            if step > 4.0 * max_ulp && oj + step > oj && oj + step * (gap as f64) < oi {
                return true;
            }
            let mut prev = oj;
            for k in 1..=gap {
                let next = oj + step * k as f64;
                if !(next > prev && next < oi) {
                    return false;
                }
                prev = next;
            }
            true
        };
        let n = items.len();
        let mut best_w = vec![(0usize, 0usize); n];
        let mut prev = vec![None::<usize>; n];
        let mut best_end = None::<usize>;
        for i in 0..n {
            let Some((oi, wi)) = candidates[i] else { continue };
            best_w[i] = wi;
            for j in (0..i).rev() {
                let Some((oj, _)) = candidates[j] else { continue };
                let score = (best_w[j].0 + wi.0, best_w[j].1 + wi.1);
                if score > best_w[i] && can_fit(oj, oi, j, i) {
                    best_w[i] = score;
                    prev[i] = Some(j);
                }
            }
            if best_end.is_none_or(|e| best_w[i] > best_w[e]) {
                best_end = Some(i);
            }
        }
        let Some(mut cur) = best_end else { return };
        let mut anchors: Vec<Option<f64>> = vec![None; n];
        loop {
            if let Some((order, _)) = candidates[cur] {
                anchors[cur] = Some(order);
            }
            match prev[cur] {
                Some(p) => cur = p,
                None => break,
            }
        }
        let anchor_positions: Vec<usize> = anchors.iter().enumerate().filter_map(|(i, a)| a.map(|_| i)).collect();
        let mut assigned = vec![0.0_f64; n];
        for &pos in &anchor_positions {
            if let Some(order) = anchors[pos] {
                assigned[pos] = order;
            }
        }
        if let Some(&first_pos) = anchor_positions.first() {
            let a = assigned[first_pos];
            for (k, slot) in assigned[..first_pos].iter_mut().enumerate() {
                *slot = a - (first_pos - k) as f64;
            }
        }
        for pair in anchor_positions.windows(2) {
            let (left, right) = (pair[0], pair[1]);
            let gap = right - left - 1;
            if gap > 0 {
                let (a, b) = (assigned[left], assigned[right]);
                let step = (b - a) / (gap + 1) as f64;
                for (k, slot) in assigned[(left + 1)..right].iter_mut().enumerate() {
                    *slot = a + step * (k + 1) as f64;
                }
            }
        }
        if let Some(&last_pos) = anchor_positions.last() {
            let a = assigned[last_pos];
            for (k, slot) in assigned[(last_pos + 1)..].iter_mut().enumerate() {
                *slot = a + (k + 1) as f64;
            }
        }
        for ((_, slot, _), order) in items.into_iter().zip(assigned) {
            match slot {
                Slot::Node(idx) => match &mut self.nodes[idx] {
                    Node::Element(e) => e.order = order,
                    Node::Text(t) => t.order = order,
                },
                Slot::Instance(idx) => {
                    if let Operation::InstanceCreate { order: slot_order, .. } = &mut self.later[idx] {
                        *slot_order = order;
                    }
                }
            }
        }
    }

    fn too_many(&mut self) -> bool {
        self.count += 1;
        self.count > MAX_IMPORT_NODES
    }

    /// Element attributes split into attributes and inline styles, dropping what Sheet does
    /// not keep (event handlers, its own node ids: see `element_id`).
    fn attributes(&mut self, attrs: &[(String, String)], svg: bool) -> (crate::Props, crate::Props) {
        let mut a = crate::Props::new();
        let mut styles = crate::Props::new();
        for (k, v) in attrs {
            let key = if svg { k.clone() } else { k.to_ascii_lowercase() };
            if key.eq_ignore_ascii_case("style") {
                styles = parse_declarations(v);
            } else if key.to_ascii_lowercase().starts_with("on") {
                self.warnings.push(format!("The {key} handler was left out: designs hold no scripts."));
            } else if key.eq_ignore_ascii_case(NODE_ATTRIBUTE) {
            } else if key == "layer-name" {
                a.entry(crate::NAME_ATTRIBUTE.into()).or_insert_with(|| v.clone());
            } else {
                a.insert(key.into(), v.clone());
            }
        }
        (a, styles)
    }

    /// Adds `raw` under `parent` at `order`; returns the new node's id.
    fn node(&mut self, raw: &Raw, parent: Option<NodeId>, order: f64, svg: bool, verbatim: Verbatim) -> Option<NodeId> {
        let successor = self.successor.take();
        match raw {
            Raw::Text(t) => {
                let text = if verbatim.inside { verbatim_text(t, verbatim.leading)? } else { clean_text(t)? };
                if self.too_many() {
                    return None;
                }
                let id = successor.unwrap_or_else(|| new_id("text"));
                self.nodes.push(Node::Text(TextNode { id: id.clone(), parent_id: parent, order, text }));
                Some(id)
            }
            Raw::El { tag, attrs, children } => {
                if !svg && tag.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                    if let Some(candidate) = self.components.get(&squash(tag)).cloned() {
                        let Some(component) = candidate else {
                            self.warnings.push(format!("Several components match <{tag}>. Use instance.create with its componentId or rename one. This tag was skipped."));
                            return None;
                        };
                        return self.instance(&component, attrs, children, parent, order);
                    }
                    self.warnings.push(format!("No component is called {tag}; it was imported as a plain <{}> element.", tag.to_ascii_lowercase()));
                }
                if self.too_many() {
                    return None;
                }
                let svg = svg || tag.eq_ignore_ascii_case("svg");
                let tag_name = if svg { tag.clone() } else { tag.to_ascii_lowercase() };
                let (attributes, styles) = self.attributes(attrs, svg);
                let id = self.element_id(attrs, successor);
                let first = self.nodes.len();
                let first_later = self.later.len();
                let namespace = if svg { Namespace::Svg } else { Namespace::Html };
                let pre_tag = !svg && tag_name == "pre";
                let white_space_pre = !svg && styles.get("white-space").is_some_and(|v| {
                    let v = v.split("!important").next().unwrap_or(v).trim();
                    matches!(v.to_ascii_lowercase().as_str(), "pre" | "pre-wrap" | "break-spaces")
                });
                let pre = pre_tag || white_space_pre;
                self.nodes.push(Node::Element(ElementNode { id: id.clone(), parent_id: parent, order, namespace, tag: tag_name, attributes, styles }));
                let mut n = 0.0;
                for (i, child) in children.iter().enumerate() {
                    n += 1.0;
                    let verbatim = if pre {
                        Verbatim { inside: true, leading: pre_tag && i == 0 }
                    } else {
                        Verbatim { inside: verbatim.inside, leading: false }
                    };
                    self.node(child, Some(id.clone()), n, svg, verbatim);
                }
                if self.doc.nodes.contains_key(&id) {
                    self.keep_text_ids(&id, first);
                    self.keep_child_orders(&id, first, first_later);
                }
                Some(id)
            }
        }
    }

    /// An instance of `component` from a component tag: attributes are props, `style` is its
    /// placement, children fill slots.
    fn instance(&mut self, component_id: &str, attrs: &[(String, String)], children: &[Raw], parent: Option<NodeId>, order: f64) -> Option<NodeId> {
        let component = self.doc.components.get(component_id)?.clone();
        let root = new_id("element");
        let mut props = BTreeMap::new();
        let mut placement = crate::Props::new();
        for (k, v) in attrs {
            if k.eq_ignore_ascii_case("style") {
                placement = parse_declarations(v);
                continue;
            }
            let Some(def) = component.props.iter().find(|p| p.name.eq_ignore_ascii_case(k)) else {
                self.warnings.push(format!("{} has no prop {k}; it was ignored.", component.name));
                continue;
            };
            let value = match &def.kind {
                PropKind::Boolean { .. } => PropValue::Bool(!v.eq_ignore_ascii_case("false")),
                PropKind::Number { .. } => match v.parse() {
                    Ok(n) => PropValue::Number(n),
                    Err(_) => {
                        self.warnings.push(format!("{}.{} needs a number, not `{v}`.", component.name, def.name));
                        continue;
                    }
                },
                PropKind::Slot { .. } => continue,
                _ => PropValue::Text(v.clone()),
            };
            match component.check_value(&def.name, &value) {
                Ok(()) => {
                    props.insert(def.name.clone(), value);
                }
                Err(e) => self.warnings.push(format!("{e}; it was ignored.")),
            }
        }
        // Children go to the slot their `slot` attribute names, else to `children` (or the
        // only slot).
        let slots: Vec<(String, NodeId)> = component.props.iter().filter_map(|p| if let PropKind::Slot { target } = &p.kind { Some((p.name.clone(), target.clone())) } else { None }).collect();
        let default_slot = slots.iter().find(|(n, _)| n == "children").or(if slots.len() == 1 { slots.first() } else { None }).map(|(n, _)| n.clone());
        let mut by_slot: BTreeMap<String, Vec<Raw>> = BTreeMap::new();
        for child in children {
            let named = match child {
                Raw::El { attrs, .. } => attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case("slot")).map(|(_, v)| v.clone()),
                Raw::Text(_) => None,
            };
            let slot = named.clone().or_else(|| default_slot.clone());
            match slot {
                Some(s) if slots.iter().any(|(n, _)| *n == s) => {
                    let child = match (child, named.is_some()) {
                        (Raw::El { tag, attrs, children }, true) => Raw::El { tag: tag.clone(), attrs: attrs.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("slot")).cloned().collect(), children: children.clone() },
                        _ => child.clone(),
                    };
                    by_slot.entry(s).or_default().push(child);
                }
                _ if matches!(child, Raw::Text(t) if t.trim().is_empty()) => {}
                _ => self.warnings.push(format!("{} has no slot for some of its children; they were left out. Add a slot prop to the component first.", component.name)),
            }
        }
        // Slot content is planned on its own so its nodes travel inside instance.create.
        let instance_id = new_id("instance");
        let mut slot_nodes: BTreeMap<String, Vec<Node>> = BTreeMap::new();
        let mut nested_later = Vec::new();
        for (name, raws) in by_slot {
            let saved_nodes = std::mem::take(&mut self.nodes);
            let saved_later = std::mem::take(&mut self.later);
            let target = slots.iter().find(|(n, _)| *n == name).map(|(_, t)| {
                if component.template_root_ids.first() == Some(t) { root.clone() } else { format!("{root}-{t}") }
            }).unwrap_or_default();
            let mut n = 0.0;
            for raw in &raws {
                n += 1.0;
                // Direct children are parentless here; instance.create puts them in the slot.
                self.node(raw, None, n, false, Verbatim::default());
            }
            slot_nodes.insert(name, std::mem::replace(&mut self.nodes, saved_nodes));
            // An instance directly in a slot goes under the slot's live element, named after
            // the outer root (see `fill_instance`).
            for op in std::mem::replace(&mut self.later, saved_later) {
                nested_later.push(match op {
                    Operation::InstanceCreate { id, root_id, component_id, parent_id: None, order, props, slots } => Operation::InstanceCreate { id, root_id, component_id, parent_id: Some(target.clone()), order, props, slots },
                    other => other,
                });
            }
        }
        self.later.push(Operation::InstanceCreate {
            id: Some(instance_id.clone()),
            root_id: Some(root.clone()),
            component_id: component.id.clone(),
            parent_id: parent,
            order,
            props,
            slots: slot_nodes,
        });
        self.later.extend(nested_later);
        self.placed.push((root.clone(), instance_id, placement));
        Some(root)
    }
}

impl Document {
    /// Adds `rules` to the stylesheet called `name` (made last when missing), after its rules.
    fn add_rules(&self, operations: &mut Vec<Operation>, name: &str, rules: Vec<(String, crate::Props, Vec<Condition>)>) {
        if rules.is_empty() {
            return;
        }
        let existing = self.stylesheets.values().find(|s| s.name == name);
        let sheet_id = match existing {
            Some(s) => s.id.clone(),
            None => {
                let id = new_id("stylesheet");
                let pending = operations.iter().filter_map(|op| if let Operation::StylesheetInsert { stylesheet } = op { Some(stylesheet.order) } else { None });
                let orders: Vec<f64> = self.stylesheets.values().map(|s| s.order).chain(pending).collect();
                let order = orders.iter().copied().fold(0.0, f64::max) + 1.0;
                operations.push(Operation::StylesheetInsert { stylesheet: StyleSheet { id: id.clone(), name: name.into(), order, rules: Default::default(), rule_order: Vec::new() } });
                id
            }
        };
        let mut order = existing.map(|s| s.rules.values().map(|r| r.order).fold(0.0, f64::max)).unwrap_or(0.0);
        for (selector, declarations, conditions) in rules {
            order += 1.0;
            operations.push(Operation::RuleInsert { stylesheet_id: sheet_id.clone(), rule: StyleRule { id: new_id("rule"), selector, declarations, conditions, order } });
        }
    }

    /// Deletions for the scoped rules that can match nothing once `planned` has replaced `root`
    /// (including plain nodes, slot layers, and rendered component instances). Only markers that
    /// leave with `root`'s subtree count, and a rule that also names a marker still in use stays.
    fn dead_rules(&self, root: &str, planned: &[Operation]) -> Vec<Operation> {
        let removed = crate::components::subtree(self, root);
        let mut gone: HashSet<&str> = removed.iter().filter_map(|id| self.nodes.get(id)).flat_map(scope_markers).collect();
        if gone.is_empty() {
            return Vec::new();
        }
        // Apply the planned replacement on a scratch copy so template deletions, rendered
        // component instances, and root overrides all reflect the final live markers. Locks are
        // judged on the whole transaction once it is applied.
        let mut left = self.clone();
        left.metadata.layer_states.clear();
        let Ok(left) = left.apply_owned(&crate::Transaction::new("Probe", planned.to_vec())) else { return Vec::new() };
        let live: HashSet<&str> = left.document.nodes.values().flat_map(scope_markers).collect();
        gone.retain(|marker| !live.contains(marker));
        self.stylesheets.values().flat_map(|sheet| sheet.rules.values().map(move |rule| (sheet, rule)))
            .filter(|(_, rule)| needs_marker(&rule.selector, &gone) && !live.iter().any(|marker| rule.selector.contains(marker)))
            .map(|(sheet, rule)| Operation::RuleDelete { stylesheet_id: sheet.id.clone(), id: rule.id.clone() })
            .collect()
    }

    /// Plans `html` (markup with optional `<style>` blocks) as one transaction at `target`.
    pub fn import_html(&self, html: &str, target: Target<'_>) -> Result<Import, String> {
        self.import_html_with_scope(html, target, CssScope::Global)
    }

    pub fn import_html_with_scope(&self, html: &str, target: Target<'_>, scope: CssScope) -> Result<Import, String> {
        self.import_html_with_icons(html, target, scope, None)
    }

    pub fn import_html_with_icons(&self, html: &str, target: Target<'_>, scope: CssScope, icons: Option<IconResolver>) -> Result<Import, String> {
        self.plan_html(html, target, scope, icons, FramePositioning::Estimate)
    }

    pub fn plan_html(&self, html: &str, target: Target<'_>, scope: CssScope, icons: Option<IconResolver>, positioning: FramePositioning) -> Result<Import, String> {
        let mut warnings = Vec::new();
        let components: HashSet<String> = self.components.values().map(|c| squash(&c.name)).collect();
        let (raws, css) = parse(html, &mut warnings, icons, &components)?;
        self.import_raw(&raws, &css, target, scope, warnings, positioning)
    }

    /// Plans parsed markup and its CSS as one transaction at `target`.
    fn import_raw(&self, raws: &[Raw], css: &str, target: Target<'_>, scope: CssScope, mut warnings: Vec<String>, positioning: FramePositioning) -> Result<Import, String> {
        let (parent, base_order, replaced) = match target {
            Target::Append { parent } => {
                if let Some(p) = parent {
                    match self.nodes.get(p) {
                        Some(Node::Element(_)) => {}
                        Some(Node::Text(_)) => return Err(format!("`{p}` is a text node, which holds no children. Pass an element id. Nothing was imported.")),
                        None => return Err(format!("`{p}` is not in this design. Read the document for current ids. Nothing was imported.")),
                    }
                    if !self.accepts_children(p) {
                        return Err(format!("`{p}` is part of a component instance; import beside it, into one of its slots, or into the component's template. Nothing was imported."));
                    }
                }
                (parent.map(str::to_owned), self.next_order(parent), None)
            }
            Target::Replace { id } => {
                let node = self.nodes.get(id).ok_or_else(|| format!("`{id}` is not in this design. Read the document for current ids. Nothing was imported."))?;
                if self.bound_index().contains_key(id) && self.instance_rooted_at(id).is_none() {
                    return Err(format!("`{id}` is part of a component instance and cannot be replaced on its own. Nothing was imported."));
                }
                (node.parent_id().map(str::to_owned), node.order(), Some(node.clone()))
            }
        };
        let mut rules = parse_css(css, &mut warnings);
        let mut b = Builder::new(self);
        let mut roots = Vec::new();
        let step = if let Some(old) = &replaced {
            let index = self.index();
            let siblings = match parent.as_deref() {
                Some(p) => index.children(p),
                None => self.roots.as_slice(),
            };
            let gap = siblings
                .iter()
                .position(|id| id == old.id())
                .and_then(|pos| siblings.get(pos + 1))
                .and_then(|next| self.nodes.get(next))
                .map(|next| next.order() - base_order)
                .filter(|g| *g > 0.0)
                .map_or(1.0, |g| g.min(1.0));
            gap / (raws.len() as f64 + 1.0)
        } else {
            1024.0
        };
        let mut order = base_order;
        let successor = replaced.as_ref().and_then(|old| b.replacing(old, raws));
        for (i, raw) in raws.iter().enumerate() {
            b.successor = replaced.as_ref().filter(|_| successor == Some(i)).map(|old| old.id().to_owned());
            let len = b.nodes.len() + b.later.len();
            if let Some(id) = b.node(raw, parent.clone(), order, false, Verbatim::default()) {
                roots.push(id);
                order += step;
            } else if b.nodes.len() + b.later.len() != len {
                order += step;
            }
        }
        warnings.append(&mut b.warnings);
        if b.count > MAX_IMPORT_NODES {
            return Err(format!("The markup has more than {MAX_IMPORT_NODES} nodes; import it in parts (one section at a time). Nothing was imported."));
        }
        // Without a new root (beyond collapsed whitespace text) the plan would only delete or blank the old layer.
        let has_replacement = roots.iter().any(|id| {
            !matches!(
                b.nodes.iter().find(|n| n.id() == id),
                Some(Node::Text(t)) if t.text.trim().is_empty()
            )
        });
        if let Some(old) = &replaced && !has_replacement {
            let skipped: String = warnings.iter().map(|w| format!(" {w}")).collect();
            return Err(format!("Replacing `{}` needs replacement markup: an element, text or component. This has none, so nothing was changed. To add only CSS, import it without a replace target.{skipped}", old.id()));
        }
        let node_count = b.nodes.len();
        let mut nodes = b.nodes;
        remap_imported_interactions(&mut nodes, &mut b.later, self, &mut warnings);
        let marker = if scope == CssScope::Local && !rules.is_empty() {
            if roots.is_empty() || nodes.iter().any(|node| matches!(node, Node::Text(_)) && roots.contains(&node.id().to_owned())) {
                return Err("Local CSS needs element roots. Wrap the markup in an element or explicitly choose global CSS.".into());
            }
            let marker = new_scope_marker();
            for (selector, _, conditions) in &mut rules {
                if conditions.iter().any(|c| matches!(c, Condition::Keyframes { .. })) {
                    return Err("Keyframes are document-wide. Remove them or explicitly choose global CSS.".into());
                }
                *selector = scope_selector(selector, &marker);
            }
            Some(marker)
        } else { None };

        // A positioning context (e.g. position:relative for absolute children)
        // is not a canvas location. Only authored insets pin an axis.
        let on_page = parent.as_deref().is_none_or(|p| self.is_page_node(p));
        let mut spot = (on_page && replaced.is_none() && positioning == FramePositioning::Estimate)
            .then(|| self.free_frame_spot(parent.as_deref()));
        let replaced_place: Option<crate::Props> = replaced.as_ref().and_then(Node::as_element).map(|e| e.styles.iter().filter(|(k, _)| matches!(k.as_str(), "position" | "left" | "top")).map(|(k, v)| (k.clone(), v.clone())).collect());
        let mut place = |styles: &mut crate::Props, fallback_width: f64| {
            if let Some(old) = replaced_place.as_ref().filter(|p| !p.is_empty()) {
                if !styles.contains_key("position") {
                    styles.extend(old.clone());
                }
                return;
            }
            if !on_page || replaced.is_some() {
                return;
            }
            if styles.get("position").is_some_and(|v| !v.eq_ignore_ascii_case("relative")) {
                return;
            }
            styles.insert("position".into(), "absolute".into());
            if let Some(spot) = &mut spot {
                if !styles.contains_key("right") && !styles.contains_key("inset") {
                    styles.entry("left".into()).or_insert_with(|| format!("{}px", spot.0));
                }
                if !styles.contains_key("bottom") && !styles.contains_key("inset") {
                    styles.entry("top".into()).or_insert_with(|| format!("{}px", spot.1));
                }
                spot.0 += px(styles.get("width")).unwrap_or(fallback_width) + GAP;
            }
        };
        for node in nodes.iter_mut() {
            let Node::Element(e) = node else { continue };
            if !roots.contains(&e.id) {
                continue;
            }
            if let Some(attribute) = &marker {
                e.attributes.insert(attribute.clone().into(), String::new());
            }
            place(&mut e.styles, 1440.);
        }
        let mut operations = Vec::new();
        let mut states = Vec::new();
        if let Some(old) = &replaced {
            let removal = match self.instance_rooted_at(old.id()) {
                Some(inst) => Operation::InstanceDelete { id: inst.id.clone() },
                None => Operation::NodeDelete { id: old.id().to_owned() },
            };
            operations.push(removal);
            // Deleting a layer drops its lock and visibility; one that stays takes them back.
            states.extend(nodes.iter().chain(slot_layers(&b.later)).filter_map(|node| {
                let state = *self.metadata.layer_states.get(node.id())?;
                Some(Operation::LayerSetState { id: node.id().to_owned(), state })
            }));
        }

        // Rules go to the import stylesheet, after its rules.
        let rule_count = rules.len();
        self.add_rules(&mut operations, IMPORT_STYLESHEET, rules);
        operations.extend(nodes.into_iter().map(|node| Operation::NodeInsert { node }));
        operations.extend(b.later);
        // Instances are placed by an override on their root, as the editor places them.
        for (root, instance_id, mut placement) in b.placed {
            if roots.contains(&root) {
                place(&mut placement, 480.);
            }
            let attribute = marker.as_ref().filter(|_| roots.contains(&root));
            if !placement.is_empty() || attribute.is_some() {
                let properties = placement.into_iter().map(|(k, v)| (k.to_string(), Some(v))).collect();
                let value = match attribute {
                    Some(key) => crate::Override::Attributes { properties, attributes: [(key.clone(), Some(String::new()))].into() },
                    None => crate::Override::CustomProperties { properties },
                };
                operations.push(Operation::InstanceSetOverride { instance_id, id: root, value });
            }
        }
        if let Some(old) = &replaced {
            operations.extend(self.dead_rules(old.id(), &operations));
        }
        operations.extend(states);
        if operations.is_empty() {
            return Err("The markup holds nothing to import (no elements, text or CSS rules). Nothing was imported.".into());
        }
        Ok(Import { operations, roots, warnings, node_count, rule_count })
    }
}
