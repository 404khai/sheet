//! One-way serialization: the authored DOM to HTML, the authored rules to CSS.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::{Condition, Document, Namespace, Node, NodeId, Props, StyleRule, StyleSheet, frames, interactions};

fn editor_attribute(key: &str) -> bool {
    matches!(key, frames::DEVICE_ATTRIBUTE | frames::SCREEN_PRESET_ATTRIBUTE | crate::export_presets::ATTRIBUTE)
        || frames::status::attribute(key)
}

fn escape_text(s: &str, out: &mut String) {
    let mut last = 0;
    for (i, b) in s.bytes().enumerate() {
        let esc = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            _ => continue,
        };
        out.push_str(&s[last..i]);
        out.push_str(esc);
        last = i + 1;
    }
    out.push_str(&s[last..]);
}

fn escape_attr(s: &str, out: &mut String) {
    let mut last = 0;
    for (i, b) in s.bytes().enumerate() {
        let esc = match b {
            b'&' => "&amp;",
            b'"' => "&quot;",
            b'<' => "&lt;",
            _ => continue,
        };
        out.push_str(&s[last..i]);
        out.push_str(esc);
        last = i + 1;
    }
    out.push_str(&s[last..]);
}

/// Tailwind v3's browser build: its scales match the ones Sheet reads and writes.
const TAILWIND_CDN: &str = "https://cdn.tailwindcss.com/3.4.17";

use crate::html::VOID;

fn write_escaped_declarations(map: &Props, out: &mut String) {
    for (i, (k, v)) in map.iter().enumerate() {
        if i > 0 { out.push(';'); }
        escape_attr(k.as_ref(), out);
        out.push(':');
        escape_attr(v, out);
    }
}

/// Presentation changes shared by the HTML and React writers. They only apply to
/// the exported roots, never to their descendants or a reusable definition.
#[derive(Clone, Copy)]
pub(crate) enum Placement {
    Viewport,
    /// A sized instance keeps its layout and clipping, but leaves the canvas behind.
    Instance,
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
            Self::Instance => [("position", "relative"), ("inset", "auto")].into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
            Self::Offset(x, y) => [("left", frames::px(x)), ("top", frames::px(y))].into_iter().map(|(k, v)| (k.into(), v)).collect(),
        }
    }

    fn keep(self, key: &str) -> bool {
        match self {
            Self::Viewport => !crate::is_placement(key) && !key.starts_with("margin-"),
            Self::Instance => !crate::is_placement(key),
            Self::Offset(..) => true,
        }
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
    /// Only the component's own stylesheet belongs in a standalone copy.
    /// Page exports collect the entire reachable cascade instead.
    pub fn component_css(&self, id: &str) -> String {
        let Some(sheet) = self.component_sheet(id) else { return String::new() };
        sheets_css(&[sheet.ordered_rules()])
    }

    fn component_sheet(&self, id: &str) -> Option<&StyleSheet> {
        self.stylesheets.get(self.components.get(id)?.stylesheet_id.as_ref()?)
    }

    pub fn responsive_component(&self, id: &str) -> bool {
        self.component_sheet(id).is_some_and(|sheet| {
            sheet.rules.values().any(|rule| rule.conditions.iter().any(|c| matches!(c, Condition::Container { .. })))
        })
    }

    /// An instance with its own dimensions or container breakpoints is a
    /// resizable widget even when it is the only layer in the exported file.
    fn sized_instance(&self, id: &str) -> bool {
        let Some(instance) = self.instance_rooted_at(id) else { return false };
        if instance.overrides.get(id).and_then(crate::Override::styles).is_some_and(|styles| {
            ["width", "height"].iter().any(|key| styles.get(*key).is_some_and(Option::is_some))
        }) {
            return true;
        }
        if let Some(e) = self.element(id) {
            let kind = e.styles.get("container-type").map(String::as_str)
                .or_else(|| e.styles.get("container")?.split_once('/').map(|(_, kind)| kind.trim()));
            if matches!(kind, Some("size" | "inline-size")) { return true; }
        }
        self.responsive_component(&instance.component_id)
    }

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
            // Stretching a resized instance would discard the edited dimensions and
            // could select a completely different set of container rules in a browser.
            layout.insert((*only).clone(), if self.sized_instance(only) { Placement::Instance } else { Placement::Viewport });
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
                let mut styles = Cow::Borrowed(&e.styles);
                if let Some(placement) = html.layout.get(id) {
                    placement.apply(styles.to_mut());
                }
                if !html.tailwind && !html.play_ids {
                    for (k, v) in &e.attributes {
                        let k = k.as_str();
                        if k == interactions::ID_ATTRIBUTE || editor_attribute(k) {
                            continue;
                        }
                        out.push(' ');
                        out.push_str(k);
                        out.push_str("=\"");
                        escape_attr(v, out);
                        out.push('"');
                    }
                } else {
                    let mut attributes = e.attributes.clone();
                    attributes.remove(interactions::ID_ATTRIBUTE);
                    if html.play_ids {
                        attributes.insert(interactions::ID_ATTRIBUTE.into(), e.id.clone());
                    }
                    // Tailwind: styles as utilities beside the classes kept for variants.
                    let tailwind = html.tailwind && !crate::tailwind::ambiguous(&styles);
                    if tailwind {
                        attributes.remove(crate::tailwind::MARK);
                        let tw = crate::tailwind::classes(&styles);
                        let class = [attributes.remove("class").unwrap_or_default(), tw].into_iter().filter(|c| !c.is_empty()).collect::<Vec<_>>().join(" ");
                        if !class.is_empty() {
                            attributes.insert("class".into(), class);
                        }
                    }
                    for (k, v) in &attributes {
                        if editor_attribute(k) {
                            continue;
                        }
                        out.push(' ');
                        out.push_str(k);
                        out.push_str("=\"");
                        escape_attr(v, out);
                        out.push('"');
                    }
                }
                if (!html.tailwind || crate::tailwind::ambiguous(&styles)) && !styles.is_empty() {
                    out.push_str(" style=\"");
                    write_escaped_declarations(&styles, out);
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

    /// Copy an instance or a template with the size rules its parts depend on.
    /// Keep the plain DOM writer unchanged for slot comparisons and serialization.
    pub fn clipboard_html(&self, ids: &[NodeId]) -> String {
        let index = self.index();
        let roots: HashMap<_, _> = self.instances.values().map(|i| (i.root_id.as_str(), i.component_id.as_str()))
            .chain(self.components.values().flat_map(|c| c.template_root_ids.iter().map(|r| (r.as_str(), c.id.as_str()))))
            .collect();
        let mut sheets = HashSet::new();
        let mut body = String::new();
        let html = Html { play_ids: self.has_interactions(), ..Default::default() };
        for id in ids {
            if self.hidden_by(id).is_some() { continue; }
            self.write_node(&index, id, &mut body, &html);
            if roots.is_empty() { continue; }
            let mut stack = vec![id];
            while let Some(node) = stack.pop() {
                if self.layer_state(node).hidden { continue; }
                let Some(element) = self.element(node) else { continue };
                if let Some(component) = roots.get(node.as_str())
                    && let Some(sheet) = self.component_sheet(component)
                    && !sheets.contains(sheet.id.as_str()) && self.responsive_component(component)
                {
                    sheets.insert(sheet.id.as_str());
                }
                if element.namespace != Namespace::Html || !VOID.contains(&element.tag.as_str()) {
                    stack.extend(index.children(node));
                }
            }
        }
        if sheets.is_empty() { return body; }
        let css = sheets_css(&self.ordered_stylesheets().into_iter()
            .filter(|s| sheets.contains(s.id.as_str())).map(StyleSheet::ordered_rules).collect::<Vec<_>>());
        let mut html = String::from("<style>");
        write_style_text(&css, &mut html);
        html.push_str("</style>");
        html.push_str(&body);
        html
    }

    /// Every stylesheet in cascade order; rules sharing conditions share one at-rule block.
    /// A declaration that a later rule repeats exactly is written once, where it takes effect.
    pub fn to_css(&self) -> String {
        sheets_css(&self.ordered_stylesheets().into_iter().map(StyleSheet::ordered_rules).collect::<Vec<_>>())
    }

    /// Like `to_css`, keeping only rules and declarations accepted by the filters without
    /// cloning the document or its stylesheets.
    pub fn to_css_filtered(
        &self,
        keep_rule: impl Fn(&StyleRule) -> bool,
        keep_decl: impl Fn(&StyleRule, &str) -> bool,
    ) -> String {
        let sheets: Vec<Vec<&StyleRule>> = self.ordered_stylesheets().into_iter().map(|sheet| {
            sheet.ordered_rules().into_iter().filter(|r| keep_rule(r)).collect()
        }).collect();
        sheets_css_filtered(&sheets, &keep_decl)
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
        self.nodes.values().any(|node| node.as_element().is_some_and(|e| e.attributes.contains_key(interactions::ATTRIBUTE) || crate::controls::is_control(e)))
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
                write_style_text(&css, &mut page);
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

// A stylesheet is raw text in HTML. Keep an authored closing tag inside it.
fn write_style_text(css: &str, out: &mut String) {
    let mut last = 0;
    for (at, _) in css.to_ascii_lowercase().match_indices("</style") {
        out.push_str(&css[last..at]);
        out.push_str("\\3c ");
        last = at + 1;
    }
    out.push_str(&css[last..]);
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

fn is_keyframes(conditions: &[Condition]) -> bool {
    conditions.iter().any(|c| matches!(c, Condition::Keyframes { .. }))
}

/// The last rule to make each declaration under a repeated (selector, conditions) pair. An
/// earlier copy can never win, since only the order of the two differs. Keyframes are left out:
/// a later `@keyframes` replaces an earlier one whole. Returns empty when no selector repeats.
fn last_declared<'a>(
    sheets: &[Vec<&'a StyleRule>],
    keep_decl: &impl Fn(&StyleRule, &str) -> bool,
) -> HashMap<Declaration<'a>, usize> {
    let total: usize = sheets.iter().map(Vec::len).sum();
    if total <= 1 { return HashMap::new(); }
    let mut seen = HashSet::<(&'a str, &'a [Condition])>::with_capacity(total);
    let mut repeated = HashSet::<(&'a str, &'a [Condition])>::new();
    for rule in sheets.iter().flatten() {
        if is_keyframes(&rule.conditions) { continue; }
        let key = (rule.selector.as_str(), rule.conditions.as_slice());
        if !seen.insert(key) {
            repeated.insert(key);
        }
    }
    if repeated.is_empty() { return HashMap::new(); }
    let mut last = HashMap::new();
    for (at, rule) in sheets.iter().flatten().enumerate() {
        let key = (rule.selector.as_str(), rule.conditions.as_slice());
        if !repeated.contains(&key) { continue; }
        for (name, value) in &rule.declarations {
            if keep_decl(rule, name.as_str()) {
                last.insert((key.0, key.1, name.as_str(), value.as_str()), at);
            }
        }
    }
    last
}

fn write_rule(
    rule: &StyleRule,
    at: usize,
    last: &HashMap<Declaration<'_>, usize>,
    keep_decl: &impl Fn(&StyleRule, &str) -> bool,
    keep_originally_empty: bool,
    out: &mut String,
) {
    let start = out.len();
    let dedup = !last.is_empty() && !is_keyframes(&rule.conditions);
    let mut wrote = false;
    for (name, value) in &rule.declarations {
        if !keep_decl(rule, name.as_str()) { continue; }
        if dedup && last.get(&(rule.selector.as_str(), rule.conditions.as_slice(), name.as_str(), value.as_str()))
            .is_some_and(|&latest| latest != at)
        {
            continue;
        }
        if !wrote {
            out.push_str(&rule.selector);
            out.push('{');
            wrote = true;
        } else {
            out.push(';');
        }
        out.push_str(name.as_str());
        out.push(':');
        out.push_str(value);
    }
    if wrote {
        out.push('}');
    } else if keep_originally_empty && rule.declarations.is_empty() {
        out.push_str(&rule.selector);
        out.push_str("{}");
    } else {
        out.truncate(start);
    }
}

fn sheets_css(sheets: &[Vec<&StyleRule>]) -> String {
    sheets_css_inner(sheets, &|_, _| true, true)
}

fn sheets_css_filtered(sheets: &[Vec<&StyleRule>], keep_decl: &impl Fn(&StyleRule, &str) -> bool) -> String {
    sheets_css_inner(sheets, keep_decl, false)
}

fn sheets_css_inner(
    sheets: &[Vec<&StyleRule>],
    keep_decl: &impl Fn(&StyleRule, &str) -> bool,
    keep_originally_empty: bool,
) -> String {
    let last = last_declared(sheets, keep_decl);
    let mut out = String::new();
    let mut at = 0;
    for rules in sheets {
        for run in rules.chunk_by(|a, b| a.conditions == b.conditions) {
            let conditions = &run[0].conditions;
            if conditions.is_empty() {
                for rule in run {
                    write_rule(rule, at, &last, keep_decl, keep_originally_empty, &mut out);
                    at += 1;
                }
            } else {
                let mut inner = String::new();
                for rule in run {
                    write_rule(rule, at, &last, keep_decl, keep_originally_empty, &mut inner);
                    at += 1;
                }
                if !inner.is_empty() {
                    for c in conditions {
                        out.push_str(&prelude(c));
                        out.push('{');
                    }
                    out.push_str(&inner);
                    for _ in conditions {
                        out.push('}');
                    }
                }
            }
        }
    }
    out
}
