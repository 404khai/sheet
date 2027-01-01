//! The cascade: which declarations win on each box, `var()` substitution, and the styled tree.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use sheet_model::{Condition, Document, Node, NodeId};

use crate::container::{Container, ContainerQuery, ContainerSizes};
use crate::selector::{AttrOp, Element, Selector, Specificity, matches, parse_element_list};
use crate::shorthand::{expand_into, valid_background};
use crate::style::{ComputedStyle, compute_slice};

/// Reusable flat declaration map that retains String capacities across nodes in a cascade,
/// eliminating tens of thousands of BTreeMap + String heap allocations per layout pass.
#[derive(Default)]
struct DeclMap {
    entries: Vec<(String, String)>,
    len: usize,
}

impl DeclMap {
    fn clear(&mut self) {
        self.len = 0;
    }
    fn slice(&self) -> &[(String, String)] {
        &self.entries[..self.len]
    }
    fn get(&self, key: &str) -> Option<&str> {
        self.entries[..self.len].iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    /// Sets `key`, which then comes last: a later winner of `margin-left` and
    /// `margin-inline-start` overrides the other, as cascade order says.
    fn set(&mut self, key: &str, val: &str) {
        if let Some(pos) = self.entries[..self.len].iter().position(|(k, _)| k == key) {
            let slot = &mut self.entries[pos].1;
            slot.clear();
            slot.push_str(val);
            self.entries[pos..self.len].rotate_left(1);
            return;
        }
        if self.len < self.entries.len() {
            let slot = &mut self.entries[self.len];
            slot.0.clear();
            slot.0.push_str(key);
            slot.1.clear();
            slot.1.push_str(val);
        } else {
            self.entries.push((key.to_owned(), val.to_owned()));
        }
        self.len += 1;
    }
    fn remove(&mut self, key: &str) -> Option<String> {
        let pos = self.entries[..self.len].iter().position(|(k, _)| k == key)?;
        self.len -= 1;
        self.entries.swap(pos, self.len);
        Some(self.entries[self.len].1.clone())
    }
}

mod inspection;
mod probes;
mod supports;
pub use inspection::{Declaration, Inspection, Origin, StyleSource};
pub use probes::{InputSet, StyleProbes};
use inspection::Trace;
use probes::Observe;

/// What a styled box comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The document scope: `:root`, `html` and `body` rules land here.
    Scope,
    Element { id: NodeId, tag: String, svg: bool },
    Text { id: NodeId, text: String },
}

#[derive(Clone, Debug)]
pub struct Styled {
    pub source: Source,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub style: Arc<ComputedStyle>,
    pub attributes: sheet_model::Props,
    /// The custom properties (without `--`) this node's winning declarations name in
    /// `var()`, sorted; empty for most nodes, so it costs no allocation.
    pub uses: Vec<Arc<str>>,
    /// Lets the inspector skip static boxes and unrelated interaction states.
    pub motion: MotionHint,
    /// Set when this box is a query container (`container-type: inline-size` or `size`).
    pub container: Option<Container>,
}

/// The variable names `var(--name…)` references in `value`, without `--`.
fn var_refs<'v>(value: &'v str, out: &mut Vec<&'v str>) {
    let mut rest = value;
    while let Some(at) = rest.find("var(--") {
        let after = &rest[at + 6..];
        let end = after.find(|c: char| c == ')' || c == ',' || c.is_whitespace()).unwrap_or(after.len());
        if end > 0 {
            out.push(&after[..end]);
        }
        rest = &after[end..];
    }
}

impl Styled {
    pub fn node_id(&self) -> Option<&str> {
        match &self.source {
            Source::Scope => None,
            Source::Element { id, .. } | Source::Text { id, .. } => Some(id),
        }
    }
    pub fn tag(&self) -> Option<&str> {
        match &self.source {
            Source::Element { tag, .. } => Some(tag),
            _ => None,
        }
    }
}

/// A document's styled boxes, `nodes[0]` the scope.
#[derive(Clone, Debug)]
pub struct StyledTree {
    /// Immutable nodes and lookup tables survive a style-only splice. A drag
    /// can keep its press-time tree without cloning every unrelated style.
    pub nodes: Vec<Arc<Styled>>,
    pub by_id: Arc<HashMap<NodeId, usize>>,
    /// Whether any `@container` rule could apply, so a caller knows to measure the
    /// containers and style again (`build_in`).
    pub container_queries: bool,
    /// Whether the active sheet can match differently with one root styled in isolation.
    pub sibling_selectors: bool,
}

impl StyledTree {
    /// The containers that `@container` rules query, by node id, sized from `content_box`
    /// (a node's laid-out content box). Empty when the sheets have no container rules.
    pub fn container_sizes(&self, mut content_box: impl FnMut(&str) -> Option<(f32, f32)>) -> ContainerSizes {
        if !self.container_queries {
            return ContainerSizes::new();
        }
        self.nodes.iter().filter(|n| n.container.is_some()).filter_map(|n| n.node_id().and_then(|id| content_box(id).map(|s| (id.to_owned(), s)))).collect()
    }
}

struct CompiledRule {
    sheet: String,
    rule_id: String,
    order: usize,
    selector: String,
    selectors: Vec<Selector>,
    declarations: Vec<(String, String, bool)>,
    motion: MotionHint,
    /// `@container` conditions; each must hold against the nearest container that answers it.
    containers: Vec<ContainerQuery>,
}

/// The cascade still decides whether a candidate declaration wins, including
/// `none`, variables, priorities and longhands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum MotionHint {
    #[default]
    None,
    Declared,
    Interactive,
}

impl MotionHint {
    fn of(key: &str, value: &str) -> Self {
        if matches!(key, "transition" | "animation") || key.starts_with("transition-") || key.starts_with("animation-") {
            if value.contains("var(") { Self::Interactive } else { Self::Declared }
        } else {
            Self::None
        }
    }
}

/// Stable author order, including rules inactive at the current viewport.
pub fn author_rules(doc: &Document) -> impl Iterator<Item = (&sheet_model::StyleSheet, &sheet_model::StyleRule)> {
    doc.ordered_stylesheets().into_iter().flat_map(|sheet| sheet.ordered_rules().into_iter().map(move |rule| (sheet, rule)))
}

/// Stylesheets parsed once per document revision.
pub struct Sheets {
    rules: Vec<CompiledRule>,
    index: RuleIndex,
    siblings: bool,
    containers: bool,
}

/// Rules by the key a non-scope element must have for their subject compound to match it
/// (its id, else its first class, else an exact `[attr="val"]` match, else its first attribute
/// name, else its tag), as browsers bucket them. An element tests only the rules under its own
/// keys and the rules with no key, instead of every rule in the document. Each list is in rule
/// order.
#[derive(Default)]
struct RuleIndex {
    by_id: HashMap<String, Vec<usize>>,
    by_class: HashMap<String, Vec<usize>>,
    /// Exact attribute value matches (`[attr="val"]`), keyed by attribute name then value.
    by_attr_eq: HashMap<String, HashMap<String, Vec<usize>>>,
    /// Non-exact attribute matches (`[attr]`, `[attr^="..."]`, etc.), keyed by attribute name.
    by_attr: HashMap<String, Vec<usize>>,
    /// Lowercase: tags match without regard to ASCII case.
    by_tag: HashMap<String, Vec<usize>>,
    rest: Vec<usize>,
}

impl RuleIndex {
    fn build(rules: &[CompiledRule]) -> RuleIndex {
        let mut index = RuleIndex::default();
        for (r, rule) in rules.iter().enumerate() {
            for selector in &rule.selectors {
                let Some((subject, _)) = selector.parts.first() else { continue };
                let list = if let Some(id) = &subject.id {
                    index.by_id.entry(id.clone()).or_default()
                } else if let Some(class) = subject.classes.first() {
                    index.by_class.entry(class.clone()).or_default()
                } else if let Some((name, val)) = subject.attrs.iter().find_map(|(name, op, insensitive)| match op {
                    AttrOp::Equals(val) if !insensitive => Some((name, val)),
                    _ => None,
                }) {
                    index.by_attr_eq.entry(name.clone()).or_default().entry(val.clone()).or_default()
                } else if let Some((name, _, _)) = subject.attrs.first() {
                    index.by_attr.entry(name.clone()).or_default()
                } else if let Some(tag) = subject.tag.as_deref().filter(|t| *t != "*") {
                    index.by_tag.entry(tag.to_ascii_lowercase()).or_default()
                } else {
                    &mut index.rest
                };
                // Rules arrive in order, so a repeat can only be the last entry.
                if list.last() != Some(&r) {
                    list.push(r);
                }
            }
        }
        index
    }

    /// The rules that may match element `e`, in rule order, into `out`. The scope gets every
    /// rule: `:root`, `html` and `body` reach it whatever their tag says.
    fn candidates(&self, e: El<'_, '_>, rules: usize, out: &mut Vec<usize>) {
        out.clear();
        if e.is_scope() {
            out.extend(0..rules);
            return;
        }
        let mut add = |list: Option<&Vec<usize>>| out.extend(list.into_iter().flatten().copied());
        add(e.id().and_then(|id| self.by_id.get(id)));
        if !self.by_class.is_empty() && let Some(classes) = e.attr("class") {
            // Each class once: `class="a a a"` would copy the same bucket again per repeat.
            let mut classes = classes.split_ascii_whitespace();
            if let Some(first) = classes.next() {
                add(self.by_class.get(first));
                if let Some(second) = classes.next() {
                    let mut seen = HashSet::from([first]);
                    for class in std::iter::once(second).chain(classes) {
                        if seen.insert(class) {
                            add(self.by_class.get(class));
                        }
                    }
                }
            }
        }
        if (!self.by_attr_eq.is_empty() || !self.by_attr.is_empty())
            && let Some(attrs) = e.shape.attrs[e.i]
        {
            for (name, val) in attrs {
                add(self.by_attr.get(name.as_str()));
                if let Some(vals) = self.by_attr_eq.get(name.as_str()) {
                    add(vals.get(val.as_str()));
                }
            }
        }
        let tag = e.tag();
        if tag.bytes().any(|b| b.is_ascii_uppercase()) {
            add(self.by_tag.get(&tag.to_ascii_lowercase()));
        } else {
            add(self.by_tag.get(tag));
        }
        out.extend_from_slice(&self.rest);
        out.sort_unstable();
        out.dedup();
    }
}

fn split_important_ref(v: &str) -> (&str, bool) {
    let t = v.trim();
    if t.len() >= 10 {
        let start = t.len() - 10;
        if t.is_char_boundary(start) && t[start..].eq_ignore_ascii_case("!important") {
            return (t[..start].trim_end(), true);
        }
    }
    (t, false)
}

pub fn split_important(v: &str) -> (String, bool) {
    let (val, imp) = split_important_ref(v);
    (val.to_owned(), imp)
}

/// Whether `query` holds for node `i`: tested against its nearest ancestor container that
/// answers the query's name, at the size an earlier layout measured. No such container, or
/// no measurement yet, means the rule does not apply.
fn container_holds(query: &ContainerQuery, nodes: &[Arc<Styled>], mut at: Option<usize>, sizes: &ContainerSizes, root_units: crate::length::Units) -> bool {
    while let Some(p) = at {
        if let Some(c) = nodes.get(p).and_then(|n| n.container.as_ref())
            && c.answers(query.name.as_deref()) && query.supports(c.axes)
        {
            return nodes[p].node_id().and_then(|id| sizes.get(id)).is_some_and(|&size| query.matches_with_units(size, c.axes, &crate::length::Units { em: nodes[p].style.font_size, ..root_units }));
        }
        at = nodes[p].parent;
    }
    false
}

pub use supports::{supports_declaration, supports_matches};

/// `(min-width: 600px)` and friends against the page box.
pub fn media_matches(query: &str, viewport: (f32, f32), dark: bool) -> bool {
    let q = query.to_ascii_lowercase();
    // A comma list matches when any part does.
    q.split(',').any(|part| {
        let part = part.trim();
        let (negate, part) = match part.strip_prefix("not ") {
            Some(rest) => (true, rest),
            None => (false, part),
        };
        let mut ok = true;
        for clause in part.split(" and ") {
            let c = clause.trim().trim_start_matches("only ").trim();
            if c.is_empty() || matches!(c, "all" | "screen") {
                continue;
            }
            if c == "print" {
                ok = false;
                continue;
            }
            let inner = c.trim_start_matches('(').trim_end_matches(')');
            let Some((feature, value)) = inner.split_once(':') else {
                // `(hover)` and similar boolean features: a desktop pointer has them.
                ok &= matches!(inner.trim(), "hover" | "pointer" | "color");
                continue;
            };
            let value = value.trim();
            let px = || crate::length::parse_length(value, &crate::length::Units { em: 16.0, rem: 16.0, vw: viewport.0, vh: viewport.1 }).and_then(|l| l.fixed());
            ok &= match feature.trim() {
                "min-width" => px().is_some_and(|v| viewport.0 >= v),
                "max-width" => px().is_some_and(|v| viewport.0 <= v),
                "min-height" => px().is_some_and(|v| viewport.1 >= v),
                "max-height" => px().is_some_and(|v| viewport.1 <= v),
                "prefers-color-scheme" => (value == "dark") == dark,
                "prefers-reduced-motion" => value == "no-preference",
                "hover" => value == "hover",
                "pointer" | "any-pointer" => value == "fine",
                "orientation" => (value == "landscape") == (viewport.0 >= viewport.1),
                _ => false,
            };
        }
        ok != negate
    })
}

impl Sheets {
    pub fn uses_siblings(&self) -> bool {
        self.siblings
    }

    pub fn uses_containers(&self) -> bool {
        self.containers
    }

    /// Whether what stands beside `e` could decide how a rule matches it or anything in it.
    /// Conservative: state, attribute values and ancestors are not looked at.
    pub fn reads_siblings_of(&self, e: &sheet_model::ElementNode) -> bool {
        self.siblings && self.rules.iter().flat_map(|r| &r.selectors).any(|s| s.reads_siblings_of(e))
    }

    /// Whether pointing at, pressing or focusing `e` could restyle what stands beside it.
    pub fn input_reaches_siblings_of(&self, e: &sheet_model::ElementNode) -> bool {
        self.siblings && self.rules.iter().flat_map(|r| &r.selectors).any(|s| s.reaches_siblings_of(e, true))
    }

    /// Whether pointing at or focusing something in one frame could restyle `page` itself or
    /// other frames on it.
    pub fn input_reaches_page(&self, page: Option<&sheet_model::ElementNode>) -> bool {
        self.rules.iter().flat_map(|r| &r.selectors).any(|s| s.input_reaches_page(page))
    }

    /// Whether `e` and what stands beside it can decide each other's rules.
    pub fn ties_siblings_of(&self, e: &sheet_model::ElementNode) -> bool {
        self.siblings && self.rules.iter().flat_map(|r| &r.selectors).any(|s| s.reads_siblings_of(e) || s.reaches_siblings_of(e, false))
    }

    /// Caches compiled stylesheets on this thread so repeated live resizes, hover
    /// previews, and single-frame splices skip reparsing unchanged CSS rules.
    pub fn compile_cached(doc: &Document, viewport: (f32, f32)) -> Arc<Sheets> {
        if doc.stylesheets.is_empty() {
            static EMPTY: std::sync::OnceLock<Arc<Sheets>> = std::sync::OnceLock::new();
            return EMPTY.get_or_init(|| Arc::new(Sheets { rules: Vec::new(), index: RuleIndex::default(), siblings: false, containers: false })).clone();
        }
        struct Entry {
            viewport: (u32, u32),
            order: Vec<String>,
            sheets: sheet_model::Shared<BTreeMap<String, sheet_model::StyleSheet>>,
            compiled: Arc<Sheets>,
        }
        thread_local! {
            static CACHE: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
        }
        let vp = (viewport.0.to_bits(), viewport.1.to_bits());
        CACHE.with_borrow_mut(|cache| {
            if let Some(pos) = cache.iter().position(|e| {
                e.viewport == vp && e.order == doc.stylesheet_order && e.sheets == doc.stylesheets
            }) {
                let entry = cache.remove(pos);
                let compiled = entry.compiled.clone();
                cache.push(entry);
                return compiled;
            }
            let compiled = Arc::new(Sheets::compile(doc, viewport));
            if cache.len() >= 4 {
                cache.remove(0);
            }
            cache.push(Entry {
                viewport: vp,
                order: doc.stylesheet_order.clone(),
                sheets: doc.stylesheets.clone(),
                compiled: compiled.clone(),
            });
            compiled
        })
    }

    pub fn compile(doc: &Document, viewport: (f32, f32)) -> Sheets {
        let mut rules = Vec::new();
        for (order, (sheet, rule)) in author_rules(doc).enumerate() {
            let applies = rule.conditions.iter().all(|c| match c {
                Condition::Media { query } => media_matches(query, viewport, false),
                // Container conditions are tested per element, against its container.
                Condition::Supports { query } => supports_matches(query),
                Condition::Container { .. } => true,
                // Keyframe blocks style no element; motion previews read them.
                Condition::Keyframes { .. } => false,
            });
            if !applies {
                continue;

            }
            let containers = rule.conditions.iter().filter_map(|c| match c {
                Condition::Container { query } => Some(ContainerQuery::parse(query)),
                _ => None,
            }).collect();
            let Some(selectors) = parse_element_list(&rule.selector) else { continue };
            let declarations: Vec<_> = rule
                .declarations
                .iter()
                .map(|(k, v)| {
                    let (v, imp) = split_important(v);
                    (k.trim().to_ascii_lowercase_keep_custom(), v, imp)
                })
                .collect();
            let mut motion = declarations.iter().map(|(key, value, _)| MotionHint::of(key, value)).max().unwrap_or_default();
            if motion != MotionHint::None && selectors.iter().any(Selector::uses_input) {
                motion = MotionHint::Interactive;
            }
            rules.push(CompiledRule { order, sheet: sheet.id.clone(), rule_id: rule.id.clone(), selector: rule.selector.clone(), selectors, declarations, motion, containers });
        }
        let index = RuleIndex::build(&rules);
        let siblings = rules.iter().flat_map(|r| &r.selectors).any(Selector::uses_siblings);
        let containers = rules.iter().any(|r| !r.containers.is_empty());
        Sheets { rules, index, siblings, containers }
    }
}

trait KeepCustom {
    fn to_ascii_lowercase_keep_custom(&self) -> String;
}

impl KeepCustom for str {
    /// Property names are case-insensitive; custom property names are not.
    fn to_ascii_lowercase_keep_custom(&self) -> String {
        if self.starts_with("--") { self.to_owned() } else { self.to_ascii_lowercase() }
    }
}

/// Replaces `var(--x, fallback)` with values from `vars`. `None` when a reference has no
/// value and no fallback, which makes the declaration invalid at computed-value time.
pub fn substitute<'a>(value: &'a str, vars: &HashMap<String, Rc<str>>, depth: u8) -> Option<Cow<'a, str>> {
    substitute_traced(value, vars, depth, None)
}

fn substitute_traced<'a>(value: &'a str, vars: &HashMap<String, Rc<str>>, depth: u8, mut trace: Option<&mut Vec<String>>) -> Option<Cow<'a, str>> {
    if !value.contains("var(") {
        return Some(Cow::Borrowed(value));
    }
    if depth > 16 {
        return None;
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find("var(") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        let mut level = 1;
        let mut end = None;
        for (i, c) in after.char_indices() {
            match c {
                '(' => level += 1,
                ')' => {
                    level -= 1;
                    if level == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
        let inner = &after[..end];
        let (name, fallback) = match inner.find(',') {
            Some(i) => (inner[..i].trim(), Some(inner[i + 1..].trim())),
            None => (inner.trim(), None),
        };
        let start = trace.as_ref().map_or(0, |t| t.len());
        let resolved = vars.get(name).and_then(|v| {
            // An unregistered custom property's initial value is guaranteed
            // invalid. Resetting it exposes the fallback in var(--x, ...).
            if v.trim().eq_ignore_ascii_case("initial") { return None; }
            if let Some(t) = trace.as_deref_mut() && !t.iter().any(|n| n == name) { t.push(name.to_owned()); }
            substitute_traced(v, vars, depth + 1, trace.as_deref_mut())
        }).or_else(|| {
            if let Some(t) = trace.as_deref_mut() { t.truncate(start); }
            substitute_traced(fallback?, vars, depth + 1, trace.as_deref_mut())
        })?;
        out.push_str(&resolved);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(Cow::Owned(out))
}

/// The tree shape selectors walk before any style exists.
struct Shape<'a> {
    tags: Vec<&'a str>,
    attrs: Vec<Option<&'a sheet_model::Props>>,
    parent: Vec<Option<usize>>,
    prev: Vec<Option<usize>>,
    next: Vec<Option<usize>>,
    sibling_index: Vec<i32>,
    sibling_from_end: Vec<i32>,
    first_of_type: Vec<bool>,
    last_of_type: Vec<bool>,
    has_children: Vec<bool>,
    /// The hovered node and its ancestors, for `:hover`.
    hovered: Vec<bool>,
    active: Vec<bool>,
    focus_path: Vec<bool>,
    focus: Option<usize>,
    focus_visible: bool,
    observed: Option<RefCell<Vec<(usize, InputSet)>>>,
}

/// During a probe only the affected paths need styles. Selectors still use
/// their positions in the original tree, including every element sibling.
struct StyleRows<'a> {
    order: Vec<(Option<&'a Node>, Option<usize>)>,
    children: Vec<Vec<usize>>,
    positions: Vec<usize>,
    sibling_selectors: bool,
}

#[derive(Clone, Copy)]
struct El<'s, 'a> {
    shape: &'s Shape<'a>,
    i: usize,
}

impl Element for El<'_, '_> {
    fn tag(&self) -> &str {
        self.shape.tags[self.i]
    }
    fn id(&self) -> Option<&str> {
        self.attr("id")
    }
    fn has_class(&self, class: &str) -> bool {
        self.attr("class").is_some_and(|c| c.split_ascii_whitespace().any(|x| x == class))
    }
    fn attr(&self, name: &str) -> Option<&str> {
        self.shape.attrs[self.i].and_then(|a| a.get(name)).map(String::as_str)
    }
    fn parent(&self) -> Option<Self> {
        self.shape.parent[self.i].map(|i| El { shape: self.shape, i })
    }
    fn prev_sibling(&self) -> Option<Self> {
        self.shape.prev[self.i].map(|i| El { shape: self.shape, i })
    }
    fn next_sibling(&self) -> Option<Self> {
        self.shape.next[self.i].map(|i| El { shape: self.shape, i })
    }
    fn sibling_index(&self) -> Option<i32> {
        Some(self.shape.sibling_index[self.i])
    }
    fn sibling_index_from_end(&self) -> Option<i32> {
        Some(self.shape.sibling_from_end[self.i])
    }
    fn is_first_of_type(&self) -> Option<bool> {
        Some(self.shape.first_of_type[self.i])
    }
    fn is_last_of_type(&self) -> Option<bool> {
        Some(self.shape.last_of_type[self.i])
    }
    fn is_scope(&self) -> bool {
        self.i == 0
    }
    fn has_children(&self) -> bool {
        self.shape.has_children[self.i]
    }
    fn observe_inputs(&self, pseudos: &[crate::selector::Pseudo]) {
        if let Some(reads) = &self.shape.observed && let Some(inputs) = InputSet::of(pseudos) {
            reads.borrow_mut().push((self.i, inputs));
        }
    }
    fn hovered(&self) -> bool { self.shape.hovered[self.i] }
    fn active(&self) -> bool { self.shape.active[self.i] }
    fn focused(&self) -> bool { self.shape.focus == Some(self.i) }
    fn focus_visible(&self) -> bool { self.shape.focus == Some(self.i) && self.shape.focus_visible }
    fn focus_within(&self) -> bool { self.shape.focus_path[self.i] }
}

/// Inputs that change what the cascade yields.
#[derive(Clone, Copy, Debug)]
pub struct Env {
    pub viewport: (f32, f32),
}

/// Pointer and keyboard state for a live frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct DynamicState<'a> {
    pub hovered: Option<&'a str>,
    pub active: Option<&'a str>,
    pub focus: Option<&'a str>,
    pub focus_visible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LiveInput {
    Hover,
    Active,
    Focus,
    FocusVisible,
    FocusWithin,
}

pub type LiveInputs = HashMap<NodeId, HashMap<LiveInput, HashSet<NodeId>>>;

pub struct LiveStyles {
    pub tree: StyledTree,
    pub declarations: HashMap<NodeId, BTreeMap<String, String>>,
    pub inputs: LiveInputs,
}

/// Custom properties in scope at each inspected element. Siblings with no
/// local declarations share their parent's map.
pub type VariableScopes = HashMap<NodeId, Rc<HashMap<String, Rc<str>>>>;

struct Capture<'a> {
    root: &'a str,
    ids: &'a HashSet<NodeId>,
    snapshots: &'a mut HashMap<NodeId, BTreeMap<String, String>>,
    trace: Option<&'a mut Trace>,
    scopes: Option<&'a mut VariableScopes>,
}

impl<'a> Capture<'a> {
    fn new(ids: &'a HashSet<NodeId>, snapshots: &'a mut HashMap<NodeId, BTreeMap<String, String>>) -> Self {
        Self { root: "", ids, snapshots, trace: None, scopes: None }
    }
}

impl StyledTree {
    pub fn build_live(doc: &Document, roots: &[NodeId], env: Env, sizes: &ContainerSizes, state: DynamicState<'_>) -> StyledTree {
        Self::build_inner(doc, roots, env, sizes, state, None, None)
    }

    pub fn live_styles(doc: &Document, roots: &[NodeId], env: Env, sizes: &ContainerSizes, state: DynamicState<'_>, ids: &HashSet<NodeId>) -> LiveStyles {
        let mut declarations = HashMap::new();
        let mut inputs = LiveInputs::new();
        let mut observe = |source: &str, group: InputSet, subject: &str| {
            let events = inputs.entry(source.to_owned()).or_default();
            for input in group.iter() {
                events.entry(input).or_default().insert(subject.to_owned());
            }
        };
        let tree = Self::build_inner(doc, roots, env, sizes, state, Some(Capture::new(ids, &mut declarations)), Some(&mut observe));
        LiveStyles { tree, declarations, inputs }
    }

    pub fn live_declarations(doc: &Document, roots: &[NodeId], env: Env, sizes: &ContainerSizes, state: DynamicState<'_>, ids: &HashSet<NodeId>) -> HashMap<NodeId, BTreeMap<String, String>> {
        let mut declarations = HashMap::new();
        Self::build_inner(doc, roots, env, sizes, state, Some(Capture::new(ids, &mut declarations)), None);
        declarations
    }

    /// Styles `roots` (one page's top-level nodes) under the document scope.
    /// No `@container` rule applies here; see [`StyledTree::build_in`].
    pub fn build(doc: &Document, roots: &[NodeId], env: Env) -> StyledTree {
        Self::build_inner(doc, roots, env, &ContainerSizes::new(), DynamicState::default(), None, None)
    }

    /// [`StyledTree::build`] with the containers measured by a layout of an earlier pass, so
    /// `@container` rules apply where their container's size matches.
    pub fn build_in(doc: &Document, roots: &[NodeId], env: Env, sizes: &ContainerSizes) -> StyledTree {
        Self::build_inner(doc, roots, env, sizes, DynamicState::default(), None, None)
    }

    /// CSS overrides for declarations that change when a subtree is reparented.
    pub fn reparented_styles(before: &Document, after: &Document, page: &sheet_model::PageId, env: Env, root: &str, sizes: (&ContainerSizes, &ContainerSizes)) -> BTreeMap<NodeId, BTreeMap<String, Option<String>>> {
        let mut ids: HashSet<_> = before.descendants(&before.index(), root).into_iter().collect();
        ids.insert(root.to_owned());
        let old = Self::subtree_declarations(before, page, env, root, &ids, sizes.0);
        let mut new = Self::subtree_declarations(after, page, env, root, &ids, sizes.1);
        let mut overrides = BTreeMap::new();
        for (id, old) in old {
            let Some(mut new) = new.remove(&id) else { continue };
            let mut changed = BTreeMap::new();
            for (name, mut value) in old {
                let next = new.remove(&name);
                let (old_value, important) = split_important(&value);
                if next.as_ref().is_some_and(|next| split_important(next).0 == old_value) {
                    continue;
                }
                if !important && next.is_some_and(|next| split_important(&next).1) {
                    value.push_str(" !important");
                }
                changed.insert(name, Some(value));
            }
            for (name, value) in new {
                let (_, important) = split_important(&value);
                changed.insert(name, Some(if important { "revert !important" } else { "revert" }.into()));
            }
            if !changed.is_empty() {
                overrides.insert(id, changed);
            }
        }
        overrides
    }

    /// The declarations that win for each of `ids` on `page`: rules and inline styles in
    /// cascade order, shorthands expanded and `var()` resolved (what devtools calls computed,
    /// before units are resolved).
    pub fn matched_declarations(doc: &Document, page: &sheet_model::PageId, env: Env, ids: &HashSet<NodeId>, sizes: &ContainerSizes) -> HashMap<NodeId, BTreeMap<String, String>> {
        let mut declarations = HashMap::new();
        Self::build_inner(doc, &doc.visible_root_ids(page), env, sizes, DynamicState::default(), Some(Capture::new(ids, &mut declarations)), None);
        declarations
    }

    /// The declarations that win for `id` at rest and while the pointer is over it, so a
    /// preview can play a transition between the two.
    pub fn hover_declarations(doc: &Document, page: &sheet_model::PageId, env: Env, id: &str, sizes: &ContainerSizes) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let ids = HashSet::from([id.to_owned()]);
        let roots = doc.visible_roots(page);
        let mut rest = HashMap::new();
        let mut hovered = HashMap::new();
        let rest_tree = Self::build_inner(doc, &roots, env, sizes, DynamicState::default(), Some(Capture::new(&ids, &mut rest)), None);
        let hover_tree = Self::build_inner(doc, &roots, env, sizes, DynamicState { hovered: Some(id), ..DynamicState::default() }, Some(Capture::new(&ids, &mut hovered)), None);
        let colors = |tree: &StyledTree, mut values: BTreeMap<String, String>| {
            if let Some(&i) = tree.by_id.get(id) {
                let (value, important) = values.get("color").map_or_else(|| (String::new(), false), |v| split_important(v));
                if !matches!(crate::color::parse_color(&value), Some(crate::color::ColorValue::Rgba(_))) {
                    let color = tree.nodes[i].style.color.to_hex();
                    values.insert("color".into(), if important { format!("{color} !important") } else { color });
                }
            }
            values
        };
        (colors(&rest_tree, rest.remove(id).unwrap_or_default()), colors(&hover_tree, hovered.remove(id).unwrap_or_default()))
    }

    fn subtree_declarations(doc: &Document, page: &sheet_model::PageId, env: Env, root: &str, ids: &HashSet<NodeId>, sizes: &ContainerSizes) -> HashMap<NodeId, BTreeMap<String, String>> {
        let mut declarations = HashMap::new();
        let capture = Capture { root, ..Capture::new(ids, &mut declarations) };
        Self::build_inner(doc, &doc.visible_root_ids(page), env, sizes, DynamicState::default(), Some(capture), None);
        declarations
    }

    fn build_inner(
        doc: &Document,
        roots: &[NodeId],
        env: Env,
        sizes: &ContainerSizes,
        state: DynamicState<'_>,
        capture: Option<Capture<'_>>,
        inputs: Option<&mut Observe<'_>>,
    ) -> StyledTree {
        let sheets = Sheets::compile_cached(doc, env.viewport);
        Self::cascade(doc, roots, None, env, &sheets, sizes, state, capture, inputs).0
    }

    /// Styles part of a page: some of its roots or, for an added page, `only`
    /// some of the page node's children.
    pub fn build_part(doc: &Document, roots: &[NodeId], only: Option<&[NodeId]>, env: Env, sheets: &Sheets, sizes: &ContainerSizes) -> StyledTree {
        Self::cascade(doc, roots, only, env, sheets, sizes, Default::default(), None, None).0
    }

    #[expect(clippy::too_many_arguments)]
    fn cascade<'a>(
        doc: &'a Document,
        roots: &[NodeId],
        only: Option<&[NodeId]>,
        env: Env,
        sheets: &Sheets,
        sizes: &ContainerSizes,
        state: DynamicState<'_>,
        capture: Option<Capture<'_>>,
        inputs: Option<&mut Observe<'_>>,
    ) -> (StyledTree, Shape<'a>) {
        let index = doc.index();
        let uses_siblings = sheets.uses_siblings();
        let sibling_selectors = roots.len() > 1 && uses_siblings
            && roots.iter().any(|id| doc.element(id).is_some_and(|e| sheets.reads_siblings_of(e)));

        // A declaration read needs the requested elements and their ancestors
        // (inheritance, variables, query containers and dynamic state). Preserve
        // sibling positions for combinators and :nth-child, and read :empty from
        // the full index (through the same child policy) even where descendants are pruned.
        let paths = capture.as_ref().filter(|c| c.ids.len() < doc.nodes.len() / 2).map(|c| {
            let mut paths = HashSet::new();
            for target in c.ids.iter().map(String::as_str).chain([state.hovered, state.active, state.focus].into_iter().flatten()) {
                let mut at = Some(target);
                while let Some(id) = at {
                    if !paths.insert(id) { break; }
                    at = doc.nodes.get(id).and_then(Node::parent_id);
                }
            }
            paths
        });
        let on_path = |id: &str| paths.as_ref().is_none_or(|path| path.contains(id));
        let selector_child = |id: &str| !doc.layer_state(id).hidden && doc.nodes.contains_key(id);
        // For a single inspector target, only one child per ancestor can
        // contribute. In particular an added page can have 100k children.
        // Keep the full index below for :empty, and all siblings for any
        // combinator or pseudo-class whose match depends on their order.
        let single_path = paths.as_ref().filter(|_| {
            !uses_siblings && capture.as_ref().is_some_and(|c| c.ids.len() == 1
                && [state.hovered, state.active, state.focus].into_iter().flatten().all(|id| c.ids.contains(id)))
        });

        // Flatten: scope first, then depth-first in document order.
        let mut order: Vec<(Option<&Node>, Option<usize>)> = vec![(None, None)];
        let mut children_of: Vec<Vec<usize>> = vec![Vec::new()];
        let mut stack: Vec<(&str, usize)> = roots.iter().rev().map(|r| (r.as_str(), 0usize)).collect();
        while let Some((id, parent)) = stack.pop() {
            let visit = on_path(id);
            if !visit && !uses_siblings { continue; }
            if doc.layer_state(id).hidden { continue; }
            let Some(node) = doc.nodes.get(id) else { continue };
            let i = order.len();
            order.push((Some(node), Some(parent)));
            children_of.push(Vec::new());
            children_of[parent].push(i);
            if visit && matches!(node, Node::Element(_)) {
                let children = only.filter(|_| parent == 0).unwrap_or_else(|| index.children(id));
                if let Some(path) = single_path.filter(|path| children.len() > path.len().max(64)) {
                    if let Some(&next) = path.iter().find(|&&child| {
                        doc.nodes.get(child).is_some_and(|n| n.id() == child && n.parent_id() == Some(id))
                    }) {
                        stack.push((next, i));
                    }
                } else {
                    for child in children.iter().rev() {
                        stack.push((child, i));
                    }
                }
            }
        }
        // `stack` pops children in order, so `children_of` lists are already document order.

        let n = order.len();
        let mut shape = Shape {
            tags: Vec::with_capacity(n),
            attrs: Vec::with_capacity(n),
            parent: Vec::with_capacity(n),
            prev: vec![None; n],
            next: vec![None; n],
            sibling_index: vec![1; n],
            sibling_from_end: vec![1; n],
            first_of_type: vec![true; n],
            last_of_type: vec![true; n],
            has_children: vec![false; n],
            hovered: vec![false; n],
            active: vec![false; n],
            focus_path: vec![false; n],
            focus: None,
            focus_visible: state.focus_visible,
            observed: inputs.as_ref().map(|_| RefCell::default()),
        };
        for (node, parent) in &order {
            match node {
                Some(Node::Element(e)) => {
                    shape.tags.push(e.tag.as_str());
                    shape.attrs.push(Some(&e.attributes));
                }
                _ => {
                    shape.tags.push("");
                    shape.attrs.push(None);
                }
            }
            shape.parent.push(*parent);
        }
        let (mut hovered_idx, mut active_idx, mut focus_idx) = (None, None, None);
        if state.hovered.is_some() || state.active.is_some() || state.focus.is_some() {
            for (idx, (node, _)) in order.iter().enumerate() {
                let Some(id) = node.map(Node::id) else { continue };
                if state.hovered == Some(id) { hovered_idx = Some(idx); }
                if state.active == Some(id) { active_idx = Some(idx); }
                if state.focus == Some(id) { focus_idx = Some(idx); }
            }
        }
        shape.focus = focus_idx;
        for (mut at, states) in [
            (hovered_idx, &mut shape.hovered),
            (active_idx, &mut shape.active),
            (shape.focus, &mut shape.focus_path),
        ] {
            while let Some(i) = at {
                states[i] = true;
                at = shape.parent[i];
            }
        }
        let mut last_seen_tag: HashMap<Cow<'_, str>, usize> = HashMap::new();
        for (i, kids) in children_of.iter().enumerate() {
            // Part of a page still has the whole page's children for `:empty`.
            let part = only.is_some() && order[i].1 == Some(0);
            shape.has_children[i] = if paths.is_some() || part {
                let children = order[i].0.map_or(roots, |node| index.children(node.id()));
                children.iter().any(|child| selector_child(child))
            } else {
                !kids.is_empty()
            };
            let mut prev = None;
            let mut count = 0i32;
            for &child in kids {
                if !matches!(order[child].0, Some(Node::Element(_))) { continue; }
                count = count.saturating_add(1);
                shape.sibling_index[child] = count;
                if let Some(p) = prev {
                    shape.next[p] = Some(child);
                    shape.prev[child] = Some(p);
                }
                prev = Some(child);
            }
            if uses_siblings && count > 1 {
                last_seen_tag.clear();
                for &child in kids {
                    if !matches!(order[child].0, Some(Node::Element(_))) { continue; }
                    shape.sibling_from_end[child] = count - shape.sibling_index[child] + 1;
                    let tag = shape.tags[child];
                    let key = if tag.bytes().any(|b| b.is_ascii_uppercase()) {
                        Cow::Owned(tag.to_ascii_lowercase())
                    } else {
                        Cow::Borrowed(tag)
                    };
                    if let Some(prev_same) = last_seen_tag.insert(key, child) {
                        shape.first_of_type[child] = false;
                        shape.last_of_type[prev_same] = false;
                    }
                }
            }
        }

        let rows = StyleRows { order, children: children_of, positions: Vec::new(), sibling_selectors };
        let tree = Self::resolve(doc, env, sheets, sizes, &shape, rows, capture, inputs);
        (tree, shape)
    }

    #[expect(clippy::too_many_arguments)]
    fn resolve(
        doc: &Document, env: Env, sheets: &Sheets, sizes: &ContainerSizes, shape: &Shape<'_>,
        rows: StyleRows<'_>, mut capture: Option<Capture<'_>>, mut inputs: Option<&mut Observe<'_>>,
    ) -> StyledTree {
        let StyleRows { order, mut children, positions, sibling_selectors } = rows;
        let n = order.len();
        let index = doc.index();
        let mut nodes: Vec<Arc<Styled>> = Vec::with_capacity(n);
        let mut vars: Vec<Rc<HashMap<String, Rc<str>>>> = Vec::with_capacity(n);
        let mut container_properties: Vec<[Option<String>; 2]> = Vec::with_capacity(n);
        let mut by_id = HashMap::with_capacity(n.saturating_sub(1));
        let mut shared = SharedStyles::default();
        let mut repeated = RepeatedElements::default();
        let root_style = ComputedStyle::root();
        let mut candidates = Vec::new();
        let mut decls: Vec<((bool, u8, Specificity, usize), Cow<'_, str>, &str, Option<&CompiledRule>)> = Vec::with_capacity(32);
        let mut declared = DeclMap::default();
        let mut refs: Vec<&str> = Vec::new();
        let mut rem = 16.0;
        for i in 0..n {
            let (node, parent) = order[i];
            let parent_style = parent.map_or(&root_style, |p| &nodes[p].style);
            let parent_vars = parent.map(|p| vars[p].clone()).unwrap_or_default();
            let mut container_values = [None, None];
            let mut motion = MotionHint::None;
            let (source, attributes, style, own_vars, uses, container) = match node {
                None | Some(Node::Element(_)) => 'element: {
                    let el = El { shape, i: positions.get(i).copied().unwrap_or(i) };
                    let svg = matches!(node, Some(Node::Element(e)) if e.namespace == sheet_model::Namespace::Svg);
                    repeated.rules.clear();
                    sheets.index.candidates(el, sheets.rules.len(), &mut candidates);
                    for &r in &candidates {
                        let rule = &sheets.rules[r];
                        // Container conditions first: one walk up the ancestors, while a
                        // selector with many descendant combinators can try far more paths.
                        // Most rules have none, so this costs nothing for them.
                        if !rule.containers.iter().all(|q| container_holds(q, &nodes, parent, sizes, crate::length::Units { em: rem, rem, vw: env.viewport.0, vh: env.viewport.1 })) {
                            continue;
                        }
                        let best = rule.selectors.iter().filter(|s| matches(s, el)).map(|s| s.specificity).max();
                        if best.is_some() || rule.motion == MotionHint::Interactive { motion = motion.max(rule.motion); }
                        if let Some(spec) = best {
                            repeated.rules.push((r, spec));
                        }
                    }
                    if let (Some(inputs), Some(reads)) = (inputs.as_deref_mut(), &shape.observed) {
                        let subject = node.map_or("", Node::id);
                        for (source, input) in reads.borrow_mut().drain(..) {
                            let source = order[source].0.map_or("", Node::id);
                            inputs(source, input, subject);
                        }
                    }
                    let auto_dir = match node {
                        Some(Node::Element(e)) if !svg => dir_from_attribute(e, || auto_direction(doc, &index, e)),
                        _ => None,
                    };
                    if !svg && capture.is_none() && !auto_dir.is_some_and(|d| d.auto)
                        && let (Some(Node::Element(e)), Some(p)) = (node, parent)
                        && let Some(hit) = repeated.find_or_insert(i, e, p, |q| {
                            p == q || (Arc::ptr_eq(&nodes[p].style, &nodes[q].style)
                                && Rc::ptr_eq(&vars[p], &vars[q])
                                && container_properties[p] == container_properties[q])
                        })
                    {
                        let prev = &nodes[hit];
                        motion = motion.max(prev.motion);
                        container_values = container_properties[hit].clone();
                        let source = Source::Element { id: e.id.clone(), tag: e.tag.to_ascii_lowercase(), svg };
                        break 'element (source, e.attributes.clone(), prev.style.clone(), vars[hit].clone(), prev.uses.clone(), prev.container.clone());
                    }
                    // (important, origin, specificity, order) → later wins.
                    decls.clear();
                    let mut seq = 0usize;
                    if let Some(Node::Element(e)) = node.filter(|_| svg) {
                        for &property in sheet_model::variables::SVG_PAINT_ATTRIBUTES {
                            if let Some(value) = e.attributes.get(property) {
                                decls.push(((false, 0, Specificity::default(), seq), Cow::Borrowed(property), value, None));
                                seq += 1;
                            }
                        }
                    }
                    if let Some(dir) = auto_dir {
                        // The user-agent sheet's `[dir]` and `bdi`: below every author rule.
                        decls.push(((false, 0, Specificity::default(), seq), Cow::Borrowed("direction"), if dir.rtl { "rtl" } else { "ltr" }, None));
                        decls.push(((false, 0, Specificity::default(), seq + 1), Cow::Borrowed("unicode-bidi"), "isolate", None));
                        seq += 2;
                    }
                    for &(r, spec) in &repeated.rules {
                        let rule = &sheets.rules[r];
                        for (k, v, imp) in &rule.declarations {
                            decls.push(((*imp, 0, spec, seq), Cow::Borrowed(k.as_str()), v.as_str(), Some(rule)));
                            seq += 1;
                        }
                    }
                    if let Some(Node::Element(e)) = node {
                        for (k, v) in &e.styles {
                            let (val, imp) = split_important_ref(v);
                            let key = if k.starts_with("--") || !k.bytes().any(|b| b.is_ascii_uppercase()) {
                                Cow::Borrowed(k.as_str())
                            } else {
                                Cow::Owned(k.to_ascii_lowercase())
                            };
                            motion = motion.max(MotionHint::of(&key, val));
                            decls.push(((imp, 1, Specificity::default(), seq), key, val, None));
                            seq += 1;
                        }
                    }
                    if decls.len() > 1 {
                        decls.sort_by_key(|a| a.0);
                    }

                    // Most descendants simply inherit the same variables.
                    let mut own_vars = parent_vars;
                    let mut uses_vars = false;
                    for (_, k, v, _) in &decls {
                        if k.starts_with("--") {
                            Rc::make_mut(&mut own_vars).insert(k.as_ref().to_owned(), Rc::from(*v));
                        } else {
                            uses_vars |= v.contains("var(");
                        }
                    }
                    refs.clear();
                    if uses_vars {
                        let mut seen_vars: HashSet<&str> = HashSet::new();
                        for (_, k, v, _) in decls.iter().rev() {
                            if !k.starts_with("--") && seen_vars.insert(k.as_ref()) {
                                var_refs(v, &mut refs);
                            }
                        }
                        refs.sort_unstable();
                        refs.dedup();
                    }
                    let uses: Vec<Arc<str>> = if refs.is_empty() { Vec::new() } else { refs.iter().copied().map(Arc::from).collect() };

                    declared.clear();
                    let mut captured = match (node, capture.as_mut()) {
                        (Some(Node::Element(e)), Some(c)) if c.ids.contains(&e.id) => Some(BTreeMap::new()),
                        _ => None,
                    };
                    let mut trace = capture.as_mut().and_then(|c| c.trace.as_deref_mut());
                    for ((important, inline, specificity, _), k, raw, rule) in &decls {
                        let k = k.as_ref();
                        let source = || Declaration::new(doc, node, k, raw, *important, *inline == 1, rule.map(|r| (r, *specificity)));
                        if k.starts_with("--") {
                            if let Some(t) = &mut trace { t.insert(i, k, source(), Vec::new()); }
                            continue;
                        }
                        let mut bindings = Vec::new();
                        // Failed substitution is invalid at computed-value time.
                        // The winning declaration still replaces earlier values.
                        let v = substitute_traced(raw, &own_vars, 0, trace.is_some().then_some(&mut bindings))
                            .unwrap_or(Cow::Borrowed("unset"));
                        // An SVG attribute may leave out the unit CSS asks for.
                        let attribute = svg && *inline == 0 && rule.is_none();
                        let v = if attribute && matches!(k, "font-size" | "letter-spacing") && v.trim().parse::<f32>().is_ok_and(f32::is_finite) {
                            Cow::Owned(format!("{}px", v.trim()))
                        } else {
                            v
                        };
                        let v = match drops_declaration(k, &v) {
                            true if raw.contains("var(") => Cow::Borrowed("unset"),
                            true => continue,
                            false => v,
                        };
                        expand_into(k, &v, |lk, lv| {
                            let invalid = matches!(lk, "font-variant-numeric" | "font-feature-settings") && !supports_declaration(lk, lv);
                            // CSS drops an invalid declaration, so the one before it still applies.
                            // One that only its variables make invalid is `unset` instead.
                            let lv = match invalid {
                                true if raw.contains("var(") => "unset",
                                true => return,
                                false => lv,
                            };
                            if let Some(t) = &mut trace { t.insert(i, lk, source(), bindings.clone()); }
                            if let Some(captured) = &mut captured {
                                if matches!(lk, "animation" | "transition") {
                                    captured.retain(|key: &String, _| !key.strip_prefix(lk).is_some_and(|suffix| suffix.starts_with('-')));
                                }
                                captured.insert(lk.to_owned(), if *important { format!("{lv} !important") } else { lv.to_owned() });
                            }
                            if lv.eq_ignore_ascii_case("revert") {
                                declared.remove(lk);
                            } else {
                                declared.set(lk, lv);
                            }
                        });
                    }
                    for (slot, key) in ["container-type", "container-name"].into_iter().enumerate() {
                        if declared.get(key).is_some_and(|value| value.eq_ignore_ascii_case("inherit")) {
                            if let Some(value) = parent.and_then(|p| container_properties[p][slot].as_deref()) {
                                declared.set(key, value);
                            } else {
                                declared.remove(key);
                            }
                        }
                        container_values[slot] = declared.get(key).map(str::to_owned);
                    }
                    let mut style = compute_slice(declared.slice(), parent_style, rem, env.viewport);
                    let container = node.and_then(|_| Container::from_slice(declared.slice()));
                    let (source, attributes) = match node {
                        Some(Node::Element(e)) => {
                            let mut defaults = Vec::new();
                            ua_defaults(e, &declared, &mut style, &mut defaults);
                            if let Some(t) = capture.as_mut().and_then(|c| c.trace.as_deref_mut()) { t.user_agent(i, defaults); }
                            if let (Some(mut values), Some(c)) = (captured, capture.as_mut()) {
                                if e.id == c.root {
                                    capture_inherited_text(&style, &mut values);
                                }
                                if let Some(scopes) = &mut c.scopes {
                                    scopes.insert(e.id.clone(), own_vars.clone());
                                }
                                c.snapshots.insert(e.id.clone(), values);
                            }
                            let mut attributes = e.attributes.clone();
                            if svg {
                                for &property in sheet_model::variables::SVG_PAINT_ATTRIBUTES {
                                    if let Some(value) = declared.remove(property) {
                                        attributes.insert(property.into(), value);
                                    }
                                }
                            }
                            (Source::Element { id: e.id.clone(), tag: e.tag.to_ascii_lowercase(), svg }, attributes)
                        }
                        _ => {
                            rem = style.font_size;
                            (Source::Scope, Default::default())
                        }
                    };
                    (source, attributes, shared.share(style), own_vars, uses, container)
                }
                Some(Node::Text(t)) => {
                    let mut style = parent_style.inherit();
                    style.display = crate::style::Display::Inline;
                    (Source::Text { id: t.id.clone(), text: t.text.clone() }, Default::default(), shared.share(style), parent_vars, Vec::new(), None)
                }
            };
            if let Some(id) = match &source {
                Source::Element { id, .. } | Source::Text { id, .. } => Some(id.clone()),
                Source::Scope => None,
            } {
                by_id.insert(id, i);
            }
            vars.push(own_vars);
            container_properties.push(container_values);
            let children = children.get_mut(i).map(std::mem::take).unwrap_or_default();
            nodes.push(Arc::new(Styled { source, parent, children, style, attributes, uses, motion, container }));
        }
        StyledTree { nodes, by_id: Arc::new(by_id), container_queries: sheets.uses_containers(), sibling_selectors }
    }
}

/// Whether `name: value` is invalid, so that the declaration before it still applies. Ask before
/// expanding a shorthand: none of its longhands count then. Only drop properties
/// whose entire value we can validate.
pub fn drops_declaration(name: &str, value: &str) -> bool {
    match name {
        "background" => !valid_background(value),
        "grid-template-areas" => !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "inherit" | "initial" | "unset" | "revert" | "revert-layer"
        ) && crate::style::grid_areas(value).is_none(),
        crate::effects::PROPERTY | sheet_model::material::PROPERTY | "object-position" | "background-size" | "mask-size" | "-webkit-mask-size" => !supports_declaration(name, value),
        _ if name.starts_with("border-") && name.ends_with("-radius") => !supports_declaration(name, value),
        _ => false,
    }
}

#[derive(Default)]
struct RepeatedElements<'a> {
    rules: Vec<(usize, Specificity)>,
    recent: Vec<MatchedElement<'a>>,
    next: usize,
}

struct MatchedElement<'a> {
    index: usize,
    element: &'a sheet_model::ElementNode,
    parent: usize,
    rules: Vec<(usize, Specificity)>,
}

impl<'a> RepeatedElements<'a> {
    fn find_or_insert(&mut self, index: usize, element: &'a sheet_model::ElementNode, parent: usize, same_parent: impl Fn(usize) -> bool) -> Option<usize> {
        if self.rules.len() > 16 {
            return None;
        }
        for prev in &self.recent {
            if prev.element.tag == element.tag && prev.rules == self.rules && same_parent(prev.parent)
                && prev.element.attributes == element.attributes && prev.element.styles == element.styles
            {
                return Some(prev.index);
            }
        }
        if self.recent.len() < 16 {
            self.recent.push(MatchedElement { index, element, parent, rules: self.rules.clone() });
        } else {
            let slot = &mut self.recent[self.next];
            slot.index = index;
            slot.element = element;
            slot.parent = parent;
            slot.rules.clone_from(&self.rules);
            self.next = (self.next + 1) % self.recent.len();
        }
        None
    }
}

/// The last few distinct computed styles, so repeated cards, rows and their parts share one
/// allocation: a 10k-node design repeats a few hundred styles many times over.
#[derive(Default)]
struct SharedStyles {
    recent: [Option<Arc<ComputedStyle>>; 16],
    next: usize,
    positioned: Option<Arc<crate::style::StyleProperties>>,
}

impl SharedStyles {
    fn share(&mut self, mut style: ComputedStyle) -> Arc<ComputedStyle> {
        if let Some(hit) = self.recent.iter().flatten().find(|s| ***s == style) {
            return hit.clone();
        }
        // A row of frames can have entirely different insets and sizes,
        // with ordinary in-flow children between them. Compare the computed
        // values, so selectors, variables and inheritance still take effect.
        if matches!(style.position, crate::style::Position::Absolute | crate::style::Position::Fixed) {
            if let Some(common) = &self.positioned && *common == style.properties {
                style.properties = common.clone();
            } else {
                self.positioned = Some(style.properties.clone());
            }
        }
        let style = Arc::new(style);
        self.recent[self.next] = Some(style.clone());
        self.next = (self.next + 1) % self.recent.len();
        style
    }
}

/// Seed the moved subtree's inherited typography from its root's current values.
fn capture_inherited_text(style: &ComputedStyle, values: &mut BTreeMap<String, String>) {
    use crate::style::{LineHeight, TextAlign, TextTransform, WhiteSpace};
    let line_height = match style.line_height {
        LineHeight::Normal => "normal".to_owned(),
        LineHeight::Px(px) => format!("{px}px"),
        LineHeight::Factor(factor) => factor.to_string(),
    };
    let align = match style.text_align {
        TextAlign::Start => "start",
        TextAlign::Center => "center",
        TextAlign::End => "end",
        TextAlign::Justify => "justify",
        TextAlign::Left => "left",
        TextAlign::Right => "right",
    };
    let transform = match style.text_transform {
        TextTransform::None => "none",
        TextTransform::Upper => "uppercase",
        TextTransform::Lower => "lowercase",
        TextTransform::Capitalize => "capitalize",
    };
    let white_space = match style.white_space {
        WhiteSpace::Normal => "normal",
        WhiteSpace::NoWrap => "nowrap",
        WhiteSpace::Pre => "pre",
        WhiteSpace::PreWrap => "pre-wrap",
        WhiteSpace::PreLine => "pre-line",
    };
    for (name, value) in [
        ("font-family", style.font_family.to_string()),
        ("font-size", format!("{}px", style.font_size)),
        ("font-weight", style.font_weight.to_string()),
        ("font-style", if style.italic { "italic".into() } else { "normal".into() }),
        ("line-height", line_height),
        ("letter-spacing", format!("{}px", style.letter_spacing)),
        ("font-variant-numeric", style.numeric.css()),
        ("font-feature-settings", style.font_features.as_deref().unwrap_or("normal").to_owned()),
        ("color", style.color.to_hex()),
        ("text-align", align.into()),
        ("direction", if style.direction.is_rtl() { "rtl".into() } else { "ltr".into() }),
        ("text-transform", transform.into()),
        ("white-space", white_space.into()),
    ] {
        values.entry(name.to_owned()).or_insert(value);
    }
}

#[derive(Clone, Copy)]
struct DirAttribute {
    rtl: bool,
    /// Resolved from the element's text (`dir="auto"`, `<bdi>`), so it can't share a sibling's style.
    auto: bool,
}

/// What HTML's `dir` attribute (and `<bdi>`, which isolates as `dir="auto"` does) gives an
/// element: `direction` and `unicode-bidi: isolate`, under every author rule.
fn dir_from_attribute(element: &sheet_model::ElementNode, text: impl FnOnce() -> Option<crate::style::Direction>) -> Option<DirAttribute> {
    let dir = element.attributes.get("dir").map(|d| d.trim().to_ascii_lowercase());
    match dir.as_deref() {
        Some("rtl") => Some(DirAttribute { rtl: true, auto: false }),
        Some("ltr") => Some(DirAttribute { rtl: false, auto: false }),
        Some("auto") => Some(DirAttribute { rtl: text().is_some_and(|d| d.is_rtl()), auto: true }),
        _ if element.tag.eq_ignore_ascii_case("bdi") => Some(DirAttribute { rtl: text().is_some_and(|d| d.is_rtl()), auto: true }),
        _ => None,
    }
}

/// What `dir="auto"` reads: a field's value (or, empty, its placeholder), else the element's text.
fn auto_direction(doc: &Document, index: &sheet_model::Index, element: &sheet_model::ElementNode) -> Option<crate::style::Direction> {
    if element.tag.eq_ignore_ascii_case("input") {
        let first = |attr: &str| element.attributes.get(attr).filter(|v| !v.is_empty()).and_then(|v| v.chars().find_map(crate::style::strong_direction));
        return element.attributes.get("value").filter(|v| !v.is_empty()).map_or_else(|| first("placeholder"), |_| first("value"));
    }
    text_direction(doc, index, element.id.as_str())
}

/// The direction of the first strong character in an element's text, skipping descendants
/// that set their own `dir` and those that hold no text, as `dir="auto"` reads it.
fn text_direction(doc: &Document, index: &sheet_model::Index, id: &str) -> Option<crate::style::Direction> {
    for child in index.children(id) {
        match doc.nodes.get(child.as_str()) {
            Some(Node::Text(t)) => {
                if let Some(d) = t.text.chars().find_map(crate::style::strong_direction) {
                    return Some(d);
                }
            }
            Some(Node::Element(e)) => {
                let tag = e.tag.to_ascii_lowercase();
                if e.attributes.contains_key("dir") || tag == "bdi" || matches!(tag.as_str(), "script" | "style" | "textarea") {
                    continue;
                }
                if let Some(d) = text_direction(doc, index, child) {
                    return Some(d);
                }
            }
            None => {}
        }
    }
    None
}

/// The user-agent sheet, as far as designs lean on it: block tags, headings, buttons.
/// `own` collects the inherited properties it sets, which the element then no longer inherits.
fn ua_defaults(element: &sheet_model::ElementNode, declared: &DeclMap, s: &mut ComputedStyle, own: &mut Vec<&'static str>) {
    use crate::length::Length;
    use crate::style::Display;
    let rtl = s.direction;
    let set = |k: &str| {
        declared.slice().iter().any(|(name, _)| name == k || crate::style::physical_property(name, rtl).is_some_and(|p| p == k))
    };
    let tag = element.tag.to_ascii_lowercase();
    let block = matches!(
        tag.as_str(),
        "div" | "section" | "article" | "main" | "header" | "footer" | "nav" | "aside" | "form" | "ul" | "ol" | "li"
            | "figure" | "figcaption" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre" | "hr"
            | "address" | "fieldset" | "details" | "summary" | "dl" | "dt" | "dd" | "table" | "tr" | "td" | "th"
            | "thead" | "tbody" | "tfoot" | "caption"
    );
    if !set("display") {
        if element.attributes.contains_key("hidden")
            || (tag == "input" && element.attributes.get("type").is_some_and(|kind| kind == "hidden"))
        {
            s.display = Display::None;
        } else if block {
            s.display = Display::Block;
        } else if matches!(tag.as_str(), "button" | "input" | "select" | "textarea" | "img" | "svg" | "canvas" | "video" | "iframe" | "progress" | "meter") {
            s.display = Display::InlineBlock;
        } else if matches!(tag.as_str(), "script" | "style" | "template" | "head" | "title" | "meta" | "link") {
            s.display = Display::None;
        }
    }
    let heading = match tag.as_str() {
        "h1" => Some((2.0, 0.67)),
        "h2" => Some((1.5, 0.83)),
        "h3" => Some((1.17, 1.0)),
        "h4" => Some((1.0, 1.33)),
        "h5" => Some((0.83, 1.67)),
        "h6" => Some((0.67, 2.33)),
        _ => None,
    };
    if let Some((size, _)) = heading
        && !set("font-size")
    {
        s.font_size *= size;
        own.push("font-size");
    }
    let font_size = s.font_size;
    let em = |f: f32| Length::px(f * font_size);
    if let Some((_, margin)) = heading {
        if !set("font-weight") {
            s.font_weight = 700.0;
            own.push("font-weight");
        }
        if !set("margin-top") {
            s.margin.top = em(margin);
        }
        if !set("margin-bottom") {
            s.margin.bottom = em(margin);
        }
    }
    match tag.as_str() {
        "svg" => {
            for (key, size) in [("width", &mut s.width), ("height", &mut s.height)] {
                if !set(key)
                    && let Some(value) = element.attributes.get(key).map(|s| s.trim())
                    && let Ok(px) = value.strip_suffix("px").unwrap_or(value).parse::<f32>()
                    && px.is_finite() && px >= 0.0
                {
                    *size = Length::px(px);
                }
            }
        }
        "p" | "blockquote" | "ul" | "ol" | "dl" | "figure" | "pre" => {
            if !set("margin-top") {
                s.margin.top = em(1.0);
            }
            if !set("margin-bottom") {
                s.margin.bottom = em(1.0);
            }
            if matches!(tag.as_str(), "ul" | "ol") {
                // `padding-inline-start: 40px`.
                if rtl.is_rtl() {
                    if !set("padding-right") {
                        s.padding.right = Length::px(40.0);
                    }
                } else if !set("padding-left") {
                    s.padding.left = Length::px(40.0);
                }
            }
            if tag == "pre" {
                if !set("font-family") {
                    s.font_family = crate::style::monospace_font_family();
                    own.push("font-family");
                }
                if !set("white-space") {
                    s.white_space = crate::style::WhiteSpace::Pre;
                    own.push("white-space");
                }
            }
        }
        "strong" | "b" | "th" if !set("font-weight") => {
            s.font_weight = 700.0;
            own.push("font-weight");
        }
        "em" | "i" | "cite" if !set("font-style") => {
            s.italic = true;
            own.push("font-style");
        }
        "small" if !set("font-size") => {
            s.font_size *= 0.83;
            own.push("font-size");
        }
        "code" | "kbd" | "samp" if !set("font-family") => {
            s.font_family = crate::style::monospace_font_family();
            own.push("font-family");
        }
        "u" | "ins" | "a" if !set("text-decoration-line") => {
            s.underline = true;
            own.push("text-decoration-line");
        }
        "s" | "del" | "strike" if !set("text-decoration-line") => {
            s.line_through = true;
            own.push("text-decoration-line");
        }
        _ => {}
    }
    if matches!(tag.as_str(), "button" | "input" | "select" | "textarea") {
        if !s.appearance_none && let Some(input) = sheet_model::controls::Input::of(&tag, &element.attributes) {
            let [w, h] = input.size();
            if !set("width") { s.width = Length::px(w); }
            if !set("height") { s.height = Length::px(h); }
            if !set("box-sizing") { s.box_sizing_border = true; }
        }
        if !set("font-size") {
            s.font_size = 13.333;
            own.push("font-size");
        }
        if tag == "button" {
            if !set("box-sizing") {
                s.box_sizing_border = true;
            }
            if !set("text-align") {
                s.text_align = crate::style::TextAlign::Center;
                own.push("text-align");
            }
            if !set("align-content") && matches!(s.display, Display::Block | Display::InlineBlock) {
                s.align_content = Some(crate::style::Align::Center);
            }
        }
    }
}
