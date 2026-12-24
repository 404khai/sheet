//! One-way serialization: the authored DOM to HTML, the authored rules to CSS.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::{Condition, Document, Namespace, Node, NodeId, Props, StyleRule, StyleSheet, frames, interactions};

fn escape_text(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
}

fn escape_attr(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            _ => out.push(c),
        }
    }
}

/// Tailwind v3's browser build: its scales match the ones Sheet reads and writes.
const TAILWIND_CDN: &str = "https://cdn.tailwindcss.com/3.4.17";

use crate::html::VOID;

fn declarations<K: std::fmt::Display>(map: &std::collections::BTreeMap<K, String>) -> String {
    map.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(";")
}

/// Presentation changes shared by the HTML and React writers. They only apply to
/// the exported roots, never to their descendants or a reusable definition.
#[derive(Clone, Copy)]
pub(crate) enum Placement {
    Viewport,
    Offset(f64, f64),
}

impl Placement {
    fn styles(self) -> Props {
        match self {
            // A definite height lets a 100%-high child fill the page. Let longer
            // content grow or scroll with the document instead of clipping it.
            Self::Viewport => [
                ("position", "relative"), ("inset", "auto"), ("box-sizing", "border-box"), ("margin", "0"),
                ("width", "100%"), ("max-width", "none"), ("height", "100dvh"), ("max-height", "none"),
                ("min-height", "min-content"), ("overflow", "visible"),
            ].into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
            Self::Offset(x, y) => [("left".into(), frames::px(x)), ("top".into(), frames::px(y))].into(),
        }
    }

    fn keep(self, key: &str) -> bool {
        matches!(self, Self::Offset(..)) || !(crate::is_placement(key) || key.starts_with("margin-"))
    }

    pub(crate) fn apply(self, styles: &mut Props) {
        styles.retain(|key, _| self.keep(key));
        styles.extend(self.styles());
    }

    pub(crate) fn apply_override(self, properties: &mut std::collections::BTreeMap<String, Option<String>>) {
        properties.retain(|key, _| self.keep(key));
        properties.extend(self.styles().into_iter().map(|(k, v)| (k.into(), Some(v))));
    }
}

#[derive(Default)]
struct Html {
    include_node_ids: bool,
    tailwind: bool,
    play_ids: bool,
    layout: HashMap<NodeId, Placement>,
}

impl Document {
    pub(crate) fn web_layout(&self, roots: &[NodeId]) -> HashMap<NodeId, Placement> {
        let mut layout = HashMap::new();
        let index = self.index();
        let page = match roots {
            [id] if self.is_page_node(id) => Some(id.clone()),
            _ => None,
        };
        let layers = page.as_ref().map_or(roots, |id| index.children(id));
        let visible: Vec<_> = layers.iter().filter(|id| !self.layer_state(id).hidden).collect();
        if let Some(id) = &page {
            layout.insert(id.clone(), Placement::Viewport);
            // Intentional space inside a bounded page stays in the composition.
            if self.is_bounded_page(&page) && !matches!(visible.as_slice(), [only] if self.covers_page(id, only)) {
                return layout;
            }
        }
        if let [only] = visible.as_slice() {
            layout.insert((*only).clone(), Placement::Viewport);
        } else {
            // Keep a multi-frame composition together, including overlaps.
            let placed: Option<Vec<_>> = visible.iter().map(|id| {
                let styles = &self.element(id)?.styles;
                if styles.get("position")? != "absolute" { return None; }
                Some((*id, frames::pixels(styles.get("left"))?, frames::pixels(styles.get("top"))?))
            }).collect();
            if let Some(placed) = placed {
                let left = placed.iter().map(|(_, x, _)| *x).fold(f64::INFINITY, f64::min);
                let top = placed.iter().map(|(_, _, y)| *y).fold(f64::INFINITY, f64::min);
                for (id, x, y) in placed {
                    layout.insert(id.clone(), Placement::Offset(x - left, y - top));
                }
            }
        }
        layout
    }

    fn covers_page(&self, page: &str, child: &str) -> bool {
        let Some((c, p)) = self.element(child).zip(self.element(page)) else { return false };
        ["left", "top"].iter().all(|k| frames::pixels(c.styles.get(*k)) == Some(0.))
            && ["width", "height"].iter().all(|k| c.styles.get(*k) == p.styles.get(*k))
    }

    fn write_node(&self, index: &crate::Index, id: &str, out: &mut String, html: &Html) {
        if !html.include_node_ids && self.layer_state(id).hidden { return; }
        match self.nodes.get(id) {
            Some(Node::Text(t)) => escape_text(&t.text, out),
            Some(Node::Element(e)) => {
                out.push('<');
                out.push_str(&e.tag);
                if html.include_node_ids {
                    out.push_str(" data-sheet-node=\"");
                    escape_attr(&e.id, out);
                    out.push('"');
                }
                let mut attributes = e.attributes.clone();
                attributes.remove(interactions::ID_ATTRIBUTE);
                if html.play_ids {
                    attributes.insert(interactions::ID_ATTRIBUTE.into(), e.id.clone());
                }
                let mut styles = Cow::Borrowed(&e.styles);
                if let Some(placement) = html.layout.get(id) {
                    placement.apply(styles.to_mut());
                }
                // Tailwind: styles as utilities beside the classes kept for variants.
                if html.tailwind {
                    attributes.remove(crate::tailwind::MARK);
                    let tw = crate::tailwind::classes(&styles);
                    let class = [attributes.remove("class").unwrap_or_default(), tw].into_iter().filter(|c| !c.is_empty()).collect::<Vec<_>>().join(" ");
                    if !class.is_empty() {
                        attributes.insert("class".into(), class);
                    }
                }
                for (k, v) in &attributes {
                    if k == crate::frames::DEVICE_ATTRIBUTE || k == crate::export_presets::ATTRIBUTE {
                        continue;
                    }
                    out.push(' ');
                    out.push_str(k);
                    out.push_str("=\"");
                    escape_attr(v, out);
                    out.push('"');
                }
                if !html.tailwind && !styles.is_empty() {
                    out.push_str(" style=\"");
                    escape_attr(&declarations(&styles), out);
                    out.push('"');
                }
                out.push('>');
                if e.namespace == Namespace::Html && VOID.contains(&e.tag.as_str()) {
                    return;
                }
                let content = out.len();
                for c in index.children(id) {
                    self.write_node(index, c, out, html);
                }
                // HTML drops one newline right after `<pre>`, so text that opens with one needs a spare.
                if e.namespace == Namespace::Html && e.tag == "pre" && out[content..].starts_with('\n') {
                    out.insert(content, '\n');
                }
                out.push_str("</");
                out.push_str(&e.tag);
                out.push('>');
            }
            None => {}
        }
    }

    /// The authored DOM of every root, in order.
    pub fn to_html(&self) -> String {
        self.document_html(true)
    }

    /// The authored DOM without the renderer's identity attributes.
    pub fn portable_html(&self) -> String {
        self.document_html(false)
    }

    fn document_html(&self, include_node_ids: bool) -> String {
        let index = self.index();
        let mut out = String::new();
        let html = Html { include_node_ids, play_ids: self.has_interactions(), ..Default::default() };
        for root in self.ordered_roots() {
            self.write_node(&index, &root, &mut out, &html);
        }
        out
    }

    /// One subtree's authored DOM.
    pub fn node_html(&self, id: &str) -> String {
        let mut out = String::new();
        let html = Html { include_node_ids: true, play_ids: self.has_interactions(), ..Default::default() };
        self.write_node(&self.index(), id, &mut out, &html);
        out
    }

    /// One subtree's DOM as code to paste elsewhere: no `data-sheet-node` ids.
    pub fn portable_node_html(&self, id: &str) -> String {
        if self.hidden_by(id).is_some() { return String::new(); }
        let mut out = String::new();
        let html = Html { play_ids: self.has_interactions(), ..Default::default() };
        self.write_node(&self.index(), id, &mut out, &html);
        out
    }

    /// Every stylesheet in cascade order; rules sharing conditions share one at-rule block.
    /// A declaration that a later rule repeats exactly is written once, where it takes effect.
    pub fn to_css(&self) -> String {
        sheets_css(&self.ordered_stylesheets().into_iter().map(StyleSheet::ordered_rules).collect::<Vec<_>>())
    }

    /// Every stylesheet but Sheet's Tailwind ones, which real Tailwind replaces.
    pub fn css_without_tailwind(&self) -> String {
        self.browser_css(true)
    }

    pub(crate) fn browser_css(&self, tailwind: bool) -> String {
        let sheets: Vec<_> = self.ordered_stylesheets().into_iter().filter(|s| !tailwind || s.name != crate::tailwind::BASE_STYLESHEET).map(|sheet| {
            let mut rules = sheet.ordered_rules();
            if tailwind && sheet.name == crate::tailwind::STYLESHEET {
                rules.retain(|r| r.conditions.iter().any(|c| matches!(c, Condition::Keyframes { .. })));
            }
            rules
        }).collect();
        sheets_css(&sheets)
    }

    /// A self-contained page: the document's CSS (scoped as the editor scopes it) and DOM.
    pub fn to_page(&self) -> String {
        self.page(false)
    }

    /// A self-contained page styled with Tailwind classes (from its CDN) plus the rules no
    /// utility covers.
    pub fn to_tailwind_page(&self) -> String {
        self.page(true)
    }

    pub fn has_interactions(&self) -> bool {
        self.nodes.values().any(|node| node.as_element().is_some_and(|e| e.attributes.contains_key(interactions::ATTRIBUTE)))
    }

    fn page(&self, tailwind: bool) -> String {
        self.html_page(tailwind, None)
    }

    /// An isolated browser preview supplies a nonce for its generated script.
    pub fn preview_page(&self, nonce: &str) -> String {
        self.html_page(false, Some(nonce))
    }

    /// `nonce` marks an isolated browser preview's generated script.
    fn html_page(&self, tailwind: bool, nonce: Option<&str>) -> String {
        let mut page = String::from("<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>");
        escape_text(&self.name, &mut page);
        page.push_str("</title>");
        if tailwind {
            // `dark:` follows Sheet's modes, as on the canvas.
            page.push_str(&format!("<script src=\"{TAILWIND_CDN}\"></script><script>tailwind.config={{darkMode:[\"selector\",'[data-theme=\"dark\"]']}}</script>"));
        }
        page.push_str("<style>body{margin:0;color:#000;font-family:Arial,sans-serif;background:");
        let stage = self.stage_color(&None)
            .filter(|color| color.strip_prefix('#').is_some_and(|hex| matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())))
            .unwrap_or("#fff");
        page.push_str(stage);
        page.push('}');
        if tailwind {
            page.push_str(&self.browser_css(true));
        } else {
            let css = self.browser_css(false);
            if nonce.is_some() {
                // A stylesheet is raw text in HTML. Keep an authored closing tag inside it.
                let mut last = 0;
                for (at, _) in css.to_ascii_lowercase().match_indices("</style") {
                    page.push_str(&css[last..at]);
                    page.push_str("\\3c ");
                    last = at + 1;
                }
                page.push_str(&css[last..]);
            } else {
                page.push_str(&css);
            }
        }
        page.push_str("</style></head><body>");
        let index = self.index();
        let play_ids = self.has_interactions() || nonce.is_some();
        let roots = self.ordered_roots();
        // Play supplies its own device dimensions and navigation layout.
        let layout = if nonce.is_some() { HashMap::new() } else { self.web_layout(&roots) };
        let html = Html { tailwind, play_ids, layout, ..Default::default() };
        for root in roots {
            self.write_node(&index, &root, &mut page, &html);
        }
        if play_ids {
            page.push_str("<script");
            if let Some(nonce) = nonce {
                page.push_str(" nonce=\"");
                escape_attr(nonce, &mut page);
                page.push('"');
            }
            page.push('>');
            page.push_str(interactions::RUNTIME);
            page.push_str("mountSheetPrototype();");
            page.push_str("</script>");
        }
        page.push_str("</body></html>");
        page
    }
}

fn prelude(c: &Condition) -> String {
    match c {
        Condition::Media { query } => format!("@media {query}"),
        Condition::Container { query } => format!("@container {query}"),
        Condition::Supports { query } => format!("@supports {query}"),
        Condition::Keyframes { name, .. } => format!("@keyframes {name}"),
    }
}

type Declaration<'a> = (&'a str, &'a [Condition], &'a str, &'a str);

/// The last rule to make each declaration under one selector and one set of conditions. An
/// earlier copy can never win, since only the order of the two differs. Keyframes are left out:
/// a later `@keyframes` replaces an earlier one whole.
fn last_declared<'a>(rules: impl Iterator<Item = &'a StyleRule>) -> HashMap<Declaration<'a>, usize> {
    let mut last = HashMap::new();
    for (at, rule) in rules.enumerate() {
        for (name, value) in &rule.declarations {
            last.insert((rule.selector.as_str(), rule.conditions.as_slice(), &**name, value.as_str()), at);
        }
    }
    last
}

fn sheets_css(sheets: &[Vec<&StyleRule>]) -> String {
    let last = last_declared(sheets.iter().flatten().copied());
    let mut out = String::new();
    let mut at = 0;
    for rules in sheets {
        for run in rules.chunk_by(|a, b| a.conditions == b.conditions) {
            let conditions = &run[0].conditions;
            let keyframes = conditions.iter().any(|c| matches!(c, Condition::Keyframes { .. }));
            let mut inner = String::new();
            for rule in run {
                let kept: Vec<_> = rule.declarations.iter()
                    .filter(|(name, value)| keyframes || last[&(rule.selector.as_str(), conditions.as_slice(), &***name, value.as_str())] == at)
                    .map(|(name, value)| format!("{name}:{value}")).collect();
                if !kept.is_empty() || rule.declarations.is_empty() {
                    inner.push_str(&format!("{}{{{}}}", rule.selector, kept.join(";")));
                }
                at += 1;
            }
            if !inner.is_empty() {
                out.push_str(&conditions.iter().rev().fold(inner, |wrapped, c| format!("{}{{{wrapped}}}", prelude(c))));
            }
        }
    }
    out
}
