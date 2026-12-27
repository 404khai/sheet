//! The stylesheet rules that style one element, for the inspector's CSS list: what an agent
//! or an import wrote as class CSS, Tailwind variants or `:hover` looks, which inline styles
//! don't show.
//!
//! Matching walks the document directly rather than a styled tree, so asking about one element
//! costs one pass over the rules.


use sheet_model::{Condition, Document, Index};

use crate::cascade::media_matches;
use crate::selector::{Element, Pseudo, Selector, matches, parse_list};

/// When a rule applies to the element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Rest,
    /// Only while the pointer is over the element (or a descendant).
    Hover,
}

/// A rule that styles the element.
#[derive(Clone, Debug, PartialEq)]
pub struct Matched {
    /// The name of the stylesheet that holds it.
    pub sheet: String,
    pub selector: String,
    /// `@media`, `@container` or `@supports` around it, as written.
    pub conditions: Vec<String>,
    pub declarations: sheet_model::Props,
    pub state: State,
}

#[derive(Clone, Copy)]
struct DocEl<'a> {
    doc: &'a Document,
    index: &'a Index,
    id: Option<&'a str>,
    roots: &'a [String],
    /// The hovered element, when asking for hover looks.
    hovered: Option<&'a str>,
    interaction: u8,
}

const HOVER: u8 = 1;
const ACTIVE: u8 = 2;
const FOCUS: u8 = 4;
const FOCUS_VISIBLE: u8 = 8;
const FOCUS_WITHIN: u8 = 16;
const TOGGLE_CHECKED: u8 = 32;

// Probe only the states a selector reads, including those under :not().
fn interactions(selector: &Selector) -> u8 {
    selector.parts.iter().flat_map(|(part, _)| &part.pseudos).fold(0, |mask, pseudo| mask | match pseudo {
        Pseudo::Hover => HOVER,
        Pseudo::Active => ACTIVE,
        Pseudo::Focus => FOCUS,
        Pseudo::FocusVisible => FOCUS_VISIBLE,
        Pseudo::FocusWithin => FOCUS_WITHIN,
        Pseudo::Checked => TOGGLE_CHECKED,
        Pseudo::Not(list) | Pseudo::Is(list) | Pseudo::Where(list) | Pseudo::NthChild { of: Some(list), .. } =>
            list.iter().fold(0, |m, s| m | interactions(s)),
        _ => 0,
    })
}

impl<'a> DocEl<'a> {
    fn at(self, id: &'a str) -> DocEl<'a> {
        DocEl { id: Some(id), ..self }
    }
    fn siblings(&self) -> Vec<&'a str> {
        let Some(id) = self.id else { return Vec::new() };
        let ids = if self.roots.iter().any(|root| root == id) {
            self.roots
        } else {
            self.doc.nodes.get(id).and_then(|n| n.parent_id()).map_or(self.roots, |p| self.index.children(p))
        };
        ids.iter().map(String::as_str).filter(|id| self.doc.element(id).is_some()).collect()
    }
}

impl<'a> Element for DocEl<'a> {
    fn tag(&self) -> &str {
        self.id.and_then(|id| self.doc.element(id)).map_or("", |e| e.tag.as_str())
    }
    fn id(&self) -> Option<&str> {
        self.attr("id")
    }
    fn has_class(&self, class: &str) -> bool {
        self.attr("class").is_some_and(|c| c.split_ascii_whitespace().any(|x| x == class))
    }
    fn attr(&self, name: &str) -> Option<&str> {
        self.doc.element(self.id?).and_then(|e| e.attributes.get(name)).map(String::as_str)
    }
    fn parent(&self) -> Option<Self> {
        let id = self.id?;
        if self.roots.iter().any(|root| root == id) {
            return Some(DocEl { id: None, ..*self });
        }
        let p = self.doc.nodes.get(id)?.parent_id()?;
        self.doc.element(p).map(|e| self.at(e.id.as_str()))
    }
    fn prev_sibling(&self) -> Option<Self> {
        let s = self.siblings();
        let i = s.iter().position(|id| Some(*id) == self.id)?;
        i.checked_sub(1).map(|j| self.at(s[j]))
    }
    fn next_sibling(&self) -> Option<Self> {
        let s = self.siblings();
        let i = s.iter().position(|id| Some(*id) == self.id)?;
        s.get(i + 1).map(|id| self.at(id))
    }
    fn is_scope(&self) -> bool {
        self.id.is_none()
    }
    fn has_children(&self) -> bool {
        self.id.map_or(!self.roots.is_empty(), |id| !self.index.children(id).is_empty())
    }
    fn active(&self) -> bool { self.interaction & ACTIVE != 0 }
    fn focused(&self) -> bool { self.interaction & (FOCUS | FOCUS_VISIBLE) != 0 }
    fn focus_visible(&self) -> bool { self.interaction & FOCUS_VISIBLE != 0 }
    fn focus_within(&self) -> bool { self.focused() || self.interaction & FOCUS_WITHIN != 0 }
    fn checked(&self) -> bool {
        let toggled = self.interaction & TOGGLE_CHECKED != 0;
        match self.tag() {
            "input" => matches!(self.attr("type"), Some("checkbox" | "radio")) && (toggled != self.attr("checked").is_some()),
            "option" => toggled != self.attr("selected").is_some(),
            _ => false,
        }
    }
    fn hovered(&self) -> bool {
        if self.interaction & HOVER != 0 { return true; }
        let Some(h) = self.hovered else { return false };
        if self.id.is_none() { return true; }
        let mut at = Some(h);
        while let Some(id) = at {
            if Some(id) == self.id {
                return true;
            }
            at = self.doc.nodes.get(id).and_then(|n| n.parent_id());
        }
        false
    }
}

/// The rules that style `id` in a `viewport`, in cascade order: those that apply now, then
/// those that apply only under the pointer. `@keyframes` blocks style no element and are left
/// out; `@container` rules are listed whatever the container's size.
pub fn rules_for(doc: &Document, viewport: (f32, f32), id: &str) -> Vec<Matched> {
    let index = doc.index();
    let mut top = id;
    while let Some(parent) = doc.nodes.get(top).and_then(|node| node.parent_id()) {
        top = parent;
    }
    let page = doc.is_page_node(top).then(|| top.to_owned());
    let roots = doc.visible_roots(&page);
    let rest = DocEl { doc, index: &index, id: Some(id), roots: &roots, hovered: None, interaction: 0 };
    let hover = DocEl { hovered: Some(id), ..rest };
    let mut out = Vec::new();
    for sheet in doc.ordered_stylesheets() {
        for rule in sheet.ordered_rules() {
            let applies = rule.conditions.iter().all(|c| match c {
                Condition::Media { query } => media_matches(query, viewport, false),
                Condition::Container { .. } => true,
                Condition::Supports { query } => crate::cascade::supports_matches(query),
                Condition::Keyframes { .. } => false,
            });
            if !applies {
                continue;
            }
            let Some(selectors) = parse_list(&rule.selector) else { continue };
            let state = if selectors.iter().any(|s| matches(s, rest)) {
                State::Rest
            } else if selectors.iter().any(|s| matches(s, hover)) {
                State::Hover
            } else {
                continue;
            };
            let conditions = rule.conditions.iter().map(|c| match c {
                Condition::Media { query } => format!("@media {query}"),
                Condition::Container { query } => format!("@container {query}"),
                Condition::Supports { query } => format!("@supports {query}"),
                Condition::Keyframes { name, .. } => format!("@keyframes {name}"),
            }).collect();
            out.push(Matched { sheet: sheet.name.clone(), selector: rule.selector.clone(), conditions, declarations: rule.declarations.clone(), state });
        }
    }
    out.sort_by_key(|m| m.state == State::Hover);
    out
}

/// Tests selectors against the reachable preview tree, including interaction states.
pub fn preview_selector_matches(doc: &Document, index: &Index, selector: &str) -> bool {
    let Some(list) = parse_list(selector) else { return false };
    preview_matches_scope(doc, index, &list) || doc.nodes.values().filter_map(|node| node.as_element())
        .any(|element| preview_matches_element(doc, index, &list, &element.id))
}

/// A custom property on the synthetic root can supply every exported box.
pub fn preview_matches_scope(doc: &Document, index: &Index, list: &[Selector]) -> bool {
    preview_matches(list, DocEl { doc, index, id: None, roots: &doc.roots, hovered: None, interaction: 0 })
}

/// Whether a selector could apply to this box at rest or during interaction.
/// The receiving browser still evaluates the selector and its conditions.
pub fn preview_matches_element(doc: &Document, index: &Index, list: &[Selector], id: &str) -> bool {
    preview_matches(list, DocEl { doc, index, id: Some(id), roots: &doc.roots, hovered: None, interaction: 0 })
}

fn preview_matches(list: &[Selector], rest: DocEl<'_>) -> bool {
    list.iter().any(|selector| {
        if matches(selector, rest) { return true; }
        let mask = interactions(selector);
        let mut interaction = mask;
        // Walk all non-empty subsets. A simple :hover needs just one extra match.
        while interaction != 0 {
            if matches(selector, DocEl { interaction, ..rest }) { return true; }
            interaction = (interaction - 1) & mask;
        }
        false
    })
}
