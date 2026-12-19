//! One-way serialization: the authored DOM to HTML, the authored rules to CSS.

use crate::{Condition, Document, Namespace, Node, StyleSheet};
use crate::interactions;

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

const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

fn declarations<K: std::fmt::Display>(map: &std::collections::BTreeMap<K, String>) -> String {
    map.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(";")
}

impl Document {
    fn write_node(&self, index: &crate::Index, id: &str, out: &mut String, include_node_ids: bool, tailwind: bool, play_ids: bool) {
        if !include_node_ids && self.layer_state(id).hidden { return; }
        match self.nodes.get(id) {
            Some(Node::Text(t)) => escape_text(&t.text, out),
            Some(Node::Element(e)) => {
                out.push('<');
                out.push_str(&e.tag);
                if include_node_ids {
                    out.push_str(" data-sheet-node=\"");
                    escape_attr(&e.id, out);
                    out.push('"');
                }
                let mut attributes = e.attributes.clone();
                attributes.remove(interactions::ID_ATTRIBUTE);
                if play_ids {
                    attributes.insert(interactions::ID_ATTRIBUTE.into(), e.id.clone());
                }
                // Tailwind: styles as utilities beside the classes kept for variants.
                if tailwind {
                    attributes.remove(crate::tailwind::MARK);
                    let tw = crate::tailwind::classes(&e.styles);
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
                if !tailwind && !e.styles.is_empty() {
                    out.push_str(" style=\"");
                    escape_attr(&declarations(&e.styles), out);
                    out.push('"');
                }
                out.push('>');
                if e.namespace == Namespace::Html && VOID.contains(&e.tag.as_str()) {
                    return;
                }
                for c in index.children(id) {
                    self.write_node(index, c, out, include_node_ids, tailwind, play_ids);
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
        let play_ids = self.has_interactions();
        for root in self.ordered_roots() {
            self.write_node(&index, &root, &mut out, include_node_ids, false, play_ids);
        }
        out
    }

    /// One subtree's authored DOM.
    pub fn node_html(&self, id: &str) -> String {
        let mut out = String::new();
        self.write_node(&self.index(), id, &mut out, true, false, self.has_interactions());
        out
    }

    /// One subtree's DOM as code to paste elsewhere: no `data-sheet-node` ids.
    pub fn portable_node_html(&self, id: &str) -> String {
        if self.hidden_by(id).is_some() { return String::new(); }
        let mut out = String::new();
        self.write_node(&self.index(), id, &mut out, false, false, self.has_interactions());
        out
    }

    /// Every stylesheet in cascade order; rules sharing conditions share one at-rule block.
    pub fn to_css(&self) -> String {
        self.ordered_stylesheets().into_iter().map(sheet_css).collect()
    }

    /// Every stylesheet but Sheet's Tailwind ones, which real Tailwind replaces.
    pub fn css_without_tailwind(&self) -> String {
        self.browser_css(true)
    }

    pub(crate) fn browser_css(&self, tailwind: bool) -> String {
        self.ordered_stylesheets().into_iter().filter(|s| !tailwind || s.name != crate::tailwind::BASE_STYLESHEET).map(|sheet| {
            if !tailwind || sheet.name != crate::tailwind::STYLESHEET {
                return sheet_css(sheet);
            }
            let rules: Vec<_> = sheet.ordered_rules().into_iter().filter(|r| r.conditions.iter().any(|c| matches!(c, Condition::Keyframes { .. }))).collect();
            rule_css(&rules)
        }).collect()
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
        for root in self.ordered_roots() {
            self.write_node(&index, &root, &mut page, false, tailwind, play_ids);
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

fn sheet_css(sheet: &StyleSheet) -> String {
    rule_css(&sheet.ordered_rules())
}

fn rule_css(rules: &[&crate::StyleRule]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < rules.len() {
        let conditions = &rules[i].conditions;
        let mut j = i;
        let mut inner = String::new();
        while j < rules.len() && &rules[j].conditions == conditions {
            let styles = &rules[j].declarations;
            let css = declarations(styles);
            inner.push_str(&format!("{}{{{css}}}", rules[j].selector));
            j += 1;
        }
        out.push_str(&conditions.iter().rev().fold(inner, |wrapped, c| format!("{}{{{wrapped}}}", prelude(c))));
        i = j;
    }
    out
}
