//! The web document: what a Sheet design is.
//!
//! The JSON shape matches `@sheet/canvas/web-model` exactly, so a document saved by the
//! TypeScript app opens here and a document saved here opens there. Components and
//! instances live in `components`.

#![forbid(unsafe_code)]

pub mod annotations;
pub mod assets;
pub mod clipboard;
pub mod code;
pub mod effect_ui;
mod component_edits;
pub mod component_pack;
pub mod components;
pub mod controls;
pub mod relink;
pub mod diff;
mod export;
pub mod export_presets;
pub mod html;
pub mod interactions;
pub mod jsx;
mod key;
pub mod component_sync;
pub mod merge;
pub mod frames;
pub mod guest;
mod layer_state;
pub mod material;
mod nodes;
mod cores;
mod read;
mod shared;
pub use shared::Shared;
pub mod ops;
pub mod pages;
pub mod tailwind;
pub mod text_range;
pub mod three;
pub mod variables;

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub use components::{Binding, Component, Instance, Override, PropDef, PropKind, PropValue};
pub use component_edits::{ResetChange, TextBinding, is_placement};
pub use layer_state::LayerState;
pub use nodes::Nodes;
pub use ops::{ApplyError, Operation, Transaction, TransactionResult};
pub use pages::{Page, PageId};
pub use key::{Key, Props, PropsPatch, is_shorthand, standard_name};

pub const SCHEMA_VERSION: u32 = 3;
/// Per design, across all pages, component templates and expanded instances.
/// Imports, edits, parsing and repository snapshots share this ceiling.
pub const MAX_NODES: usize = 1_000_000;
pub const MAX_ELEMENT_DEPTH: usize = 128;
pub const PAGE_ATTRIBUTE: &str = "data-sheet-page";
pub const NAME_ATTRIBUTE: &str = "data-name";
pub const STAGE_MAIN_KEY: &str = "main";

pub type NodeId = String;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Namespace {
    #[default]
    Html,
    Svg,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementNode {
    pub id: NodeId,
    pub parent_id: Option<NodeId>,
    pub order: f64,
    pub namespace: Namespace,
    pub tag: String,
    #[serde(default)]
    pub attributes: Props,
    #[serde(default)]
    pub styles: Props,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextNode {
    pub id: NodeId,
    pub parent_id: Option<NodeId>,
    pub order: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Node {
    Element(ElementNode),
    Text(TextNode),
}

impl Node {
    pub fn id(&self) -> &str {
        match self {
            Node::Element(e) => &e.id,
            Node::Text(t) => &t.id,
        }
    }
    pub fn parent_id(&self) -> Option<&str> {
        match self {
            Node::Element(e) => e.parent_id.as_deref(),
            Node::Text(t) => t.parent_id.as_deref(),
        }
    }
    pub fn order(&self) -> f64 {
        match self {
            Node::Element(e) => e.order,
            Node::Text(t) => t.order,
        }
    }
    fn set_id(&mut self, id: NodeId) {
        match self {
            Node::Element(e) => e.id = id,
            Node::Text(t) => t.id = id,
        }
    }
    fn set_place(&mut self, parent: Option<NodeId>, order: f64) {
        match self {
            Node::Element(e) => {
                e.parent_id = parent;
                e.order = order;
            }
            Node::Text(t) => {
                t.parent_id = parent;
                t.order = order;
            }
        }
    }
    pub fn as_element(&self) -> Option<&ElementNode> {
        match self {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Condition {
    Media { query: String },
    Container { query: String },
    Supports { query: String },
    /// A block of `@keyframes name`: the rule's selector is its offsets (`from`, `50%`, `to`).
    Keyframes {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        definition: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleRule {
    pub id: String,
    pub selector: String,
    #[serde(default)]
    pub declarations: Props,
    #[serde(default)]
    pub conditions: Vec<Condition>,
    pub order: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleSheet {
    pub id: String,
    pub name: String,
    pub order: f64,
    #[serde(default)]
    pub rules: BTreeMap<String, StyleRule>,
    #[serde(default)]
    pub rule_order: Vec<String>,
}

// Avoid a quadratic scan for imported CSS while keeping small lists allocation-free.
fn order_contains(order: &[String]) -> impl Fn(&String) -> bool {
    let index = (order.len() > 16).then(|| order.iter().collect::<HashSet<_>>());
    move |id| match &index {
        Some(ids) => ids.contains(id),
        None => order.contains(id),
    }
}

impl StyleSheet {
    /// Rules in cascade order: `ruleOrder` first, then any rule it misses by `order`.
    pub fn ordered_rules(&self) -> Vec<&StyleRule> {
        let mut out: Vec<&StyleRule> = self.rule_order.iter().filter_map(|id| self.rules.get(id)).collect();
        let listed = order_contains(&self.rule_order);
        let mut rest: Vec<&StyleRule> =
            self.rules.values().filter(|r| !listed(&r.id)).collect();
        rest.sort_by(|a, b| a.order.total_cmp(&b.order));
        out.extend(rest);
        if self.name == tailwind::STYLESHEET {
            tailwind::order_transform_rules(&mut out);
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageSize {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    #[serde(default)]
    pub created_at: f64,
    #[serde(default)]
    pub updated_at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migrated_from: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migration_warnings: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PageSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_one_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_colors: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layer_states: BTreeMap<NodeId, LayerState>,
    /// Property maps keep authored declaration order. Absent on documents saved before order
    /// was kept; those load with the order the old cascade applied (shorthands, then longhands).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub declarations_ordered: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub model: String,
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub nodes: Nodes,
    pub roots: Vec<NodeId>,
    #[serde(default)]
    pub stylesheets: Shared<BTreeMap<String, StyleSheet>>,
    #[serde(default)]
    pub stylesheet_order: Vec<String>,
    #[serde(default)]
    pub components: Shared<std::collections::BTreeMap<String, Component>>,
    #[serde(default)]
    pub instances: Shared<std::collections::BTreeMap<String, Instance>>,
    #[serde(default)]
    pub metadata: Metadata,
}

#[derive(Debug)]
pub enum ParseError {
    Json(serde_json::Error),
    Component(String),
    NotWebModel { model: String },
    UnsupportedSchema { version: u32 },
    TooManyNodes { count: usize },
    TooDeep,
    BrokenTree { node: NodeId, detail: &'static str },
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::Json(e) => write!(f, "the design's document is not valid JSON ({e}); the stored row is unchanged"),
            ParseError::Component(reason) => write!(f, "the component bindings are inconsistent: {reason}"),
            ParseError::NotWebModel { model } => write!(f, "the design uses the `{model}` model, which this app cannot open; only `web` documents are supported"),
            ParseError::UnsupportedSchema { version } => write!(f, "the document is schema version {version}; this build reads version {SCHEMA_VERSION}. Update the app to open it"),
            ParseError::TooManyNodes { count } => write!(f, "the document has {count} nodes, over the {MAX_NODES} limit"),
            ParseError::TooDeep => write!(f, "the document exceeds {MAX_ELEMENT_DEPTH} nested elements. Inspect it with getWebDocument, then use node.move in one applyWebTransaction to move deep layers closer to the root"),
            ParseError::BrokenTree { node, detail } => write!(f, "node `{node}` {detail}; the document was not opened so nothing was changed"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Children of every parent, ordered, built once per document revision.
#[derive(Clone, Debug, Default)]
pub struct Index {
    /// Ordered parentless nodes, including component template roots. Flat
    /// pages can render directly from the authored roots without this copy.
    roots: std::sync::OnceLock<Vec<NodeId>>,
    children: HashMap<NodeId, Vec<NodeId>>,
    too_deep: std::sync::OnceLock<bool>,
}

impl Index {
    pub fn children(&self, id: &str) -> &[NodeId] {
        self.children.get(id).map(Vec::as_slice).unwrap_or(&[])
    }
}

impl Document {
    pub fn parse(json: impl AsRef<str>) -> Result<Document, ParseError> {
        let doc = Self::parse_for_inspection(json)?;
        doc.check_depth()?;
        Ok(doc)
    }

    pub fn parse_for_inspection(json: impl AsRef<str>) -> Result<Document, ParseError> {
        let mut doc: Document = match read::in_parts(json.as_ref()) {
            Some(doc) => doc,
            None => serde_json::from_str(json.as_ref()).map_err(ParseError::Json)?,
        };
        // Release an owned database row before validation builds the ordered
        // child index. Both can take hundreds of megabytes on a large design.
        drop(json);
        doc.adopt_legacy_declaration_order();
        doc.validate_structure()?;
        Ok(doc)
    }

    /// Saved documents wrote their declarations in key order and the cascade read them with
    /// shorthands before longhands. Re-sort those blocks that way once on load, so saved designs
    /// keep their rendering, and mark the document as keeping authored order from now on.
    pub fn adopt_legacy_declaration_order(&mut self) {
        if self.metadata.declarations_ordered {
            return;
        }
        self.metadata.declarations_ordered = true;
        let legacy = |props: &mut Props| {
            props.sort_by(|a, b| {
                let (a, b) = (standard_name(a.as_str()), standard_name(b.as_str()));
                (!is_shorthand(a), a).cmp(&(!is_shorthand(b), b))
            });
        };
        for (_, node) in self.nodes.iter_mut() {
            if let Node::Element(element) = node {
                element.attributes.sort_by(|a, b| a.as_str().cmp(b.as_str()));
                legacy(&mut element.styles);
            }
        }
        for sheet in self.stylesheets.values_mut() {
            for rule in sheet.rules.values_mut() {
                legacy(&mut rule.declarations);
            }
        }
    }

    pub fn to_json(&self) -> String {
        // A document is plain data; serialising it cannot fail.
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn empty(id: impl Into<String>, name: impl Into<String>, now_ms: f64) -> Document {
        Document {
            model: "web".into(),
            schema_version: SCHEMA_VERSION,
            id: id.into(),
            name: name.into(),
            nodes: Nodes::default(),
            roots: Vec::new(),
            stylesheets: Default::default(),
            stylesheet_order: Vec::new(),
            components: Default::default(),
            instances: Default::default(),
            metadata: Metadata { created_at: now_ms, updated_at: now_ms, declarations_ordered: true, ..Default::default() },
        }
    }

    /// Checks the shape a parsed or merged document must have.
    pub fn validate_tree(&self) -> Result<(), ParseError> {
        self.validate_structure()?;
        self.check_depth()
    }

    fn validate_structure(&self) -> Result<(), ParseError> {
        if self.model != "web" {
            return Err(ParseError::NotWebModel { model: self.model.clone() });
        }
        if self.schema_version != SCHEMA_VERSION {
            return Err(ParseError::UnsupportedSchema { version: self.schema_version });
        }
        if self.nodes.len() > MAX_NODES {
            return Err(ParseError::TooManyNodes { count: self.nodes.len() });
        }
        let nodes: Vec<&Node> = self.nodes.values().collect();
        cores::split(&nodes, cores::threads(nodes.len(), 4096), |run| run.iter().try_for_each(|node| {
            let Some(parent) = node.parent_id() else { return Ok(()) };
            let detail = match self.nodes.get(parent) {
                Some(Node::Element(_)) => return Ok(()),
                Some(Node::Text(_)) => "has a text node as its parent",
                None => "names a parent that does not exist",
            };
            Err(ParseError::BrokenTree { node: node.id().into(), detail })
        })).into_iter().collect::<Result<(), _>>()?;
        self.check_code_components().map_err(ParseError::Component)
    }

    fn check_depth(&self) -> Result<(), ParseError> {
        if self.too_deep() { Err(ParseError::TooDeep) } else { Ok(()) }
    }

    fn too_deep(&self) -> bool {
        if self.nodes.len() <= MAX_ELEMENT_DEPTH {
            return false;
        }
        let index = self.index();
        *index.too_deep.get_or_init(|| {
            if index.children.len() < MAX_ELEMENT_DEPTH {
                return false;
            }
            let mut stack = vec![(index.ordered_roots(&self.nodes).as_slice(), 1)];
            while let Some((siblings, depth)) = stack.pop() {
                for id in siblings {
                    if depth > MAX_ELEMENT_DEPTH && self.element(id).is_some() {
                        return true;
                    }
                    if let Some(children) = index.children.get(id) {
                        stack.push((children, depth + 1));
                    }
                }
            }
            false
        })
    }

    pub fn index(&self) -> std::sync::Arc<Index> {
        self.nodes.index()
    }

    /// Roots in document order (the `roots` list, which the TS engine keeps sorted).
    pub fn ordered_roots(&self) -> Vec<NodeId> {
        self.sorted_roots(|_| true)
    }

    /// Fetch each order once. Use the authored roots, not all parentless
    /// nodes (which include component templates). Ties keep authored order.
    fn sorted_roots(&self, include: impl Fn(&Node) -> bool) -> Vec<NodeId> {
        let mut roots: Vec<_> = self.roots.iter().filter_map(|id| {
            let node = self.nodes.get(id)?;
            include(node).then(|| (id, node.order()))
        }).collect();
        roots.sort_by(|a, b| a.1.total_cmp(&b.1));
        roots.into_iter().map(|(id, _)| id.clone()).collect()
    }

    pub fn ordered_stylesheets(&self) -> Vec<&StyleSheet> {
        let mut out: Vec<&StyleSheet> =
            self.stylesheet_order.iter().filter_map(|id| self.stylesheets.get(id)).collect();
        let listed = order_contains(&self.stylesheet_order);
        let mut rest: Vec<&StyleSheet> =
            self.stylesheets.values().filter(|s| !listed(&s.id)).collect();
        rest.sort_by(|a, b| a.order.total_cmp(&b.order));
        out.extend(rest);
        out
    }

    pub fn element(&self, id: &str) -> Option<&ElementNode> {
        self.nodes.get(id).and_then(Node::as_element)
    }

    /// Every descendant of `id`, depth first, `id` excluded.
    pub fn descendants(&self, index: &Index, id: &str) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<&str> = index.children(id).iter().rev().map(String::as_str).collect();
        while let Some(next) = stack.pop() {
            out.push(next.to_owned());
            stack.extend(index.children(next).iter().rev().map(String::as_str));
        }
        out
    }

    /// The layer name the editor shows: `data-name`, else the tag.
    pub fn layer_name(&self, id: &str) -> String {
        match self.nodes.get(id) {
            Some(Node::Element(e)) => e
                .attributes
                .get(NAME_ATTRIBUTE)
                .or_else(|| e.attributes.get(PAGE_ATTRIBUTE))
                .cloned()
                .unwrap_or_else(|| e.tag.clone()),
            Some(Node::Text(t)) => {
                let s: String = t.text.trim().chars().take(40).collect();
                if s.is_empty() { "Text".into() } else { s }
            }
            None => String::new(),
        }
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Copy only the requested layers for a scoped read or preview. Keep the
    /// document's styles and component definitions, and the original parent ids.
    /// This is a projection for export, never an editable replacement document.
    pub fn project(&self, roots: Vec<NodeId>, ids: impl IntoIterator<Item = NodeId>) -> Document {
        let nodes = self.nodes.subset(ids);
        let mut metadata = self.metadata.clone();
        metadata.layer_states.retain(|id, _| nodes.contains_key(id));
        Document {
            model: self.model.clone(), schema_version: self.schema_version,
            id: self.id.clone(), name: self.name.clone(), nodes, roots,
            stylesheets: self.stylesheets.clone(), stylesheet_order: self.stylesheet_order.clone(),
            components: self.components.clone(), instances: self.instances.clone(), metadata,
        }
    }
}

/// A fresh id with `prefix`, unique within this process and across restarts.
pub fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    #[cfg(not(target_arch = "wasm32"))]
    use std::time::{SystemTime, UNIX_EPOCH};
    #[cfg(target_arch = "wasm32")]
    use web_time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    #[cfg(test)]
    if let Some(n) = tests::seeded() {
        return format!("{prefix}_{n:016x}");
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mixed = (nanos as u64) ^ (u64::from(process_salt()) << 32) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    format!("{prefix}_{:016x}{:016x}", mixed, n.wrapping_add(nanos as u64).rotate_left(17))
}

/// Keeps ids apart when two processes make one at the same moment.
#[cfg(not(target_arch = "wasm32"))]
fn process_salt() -> u32 {
    std::process::id()
}

/// Two guests' pages can start in the same millisecond, and a page has no process id.
#[cfg(target_arch = "wasm32")]
fn process_salt() -> u32 {
    static SALT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *SALT.get_or_init(|| (js_sys::Math::random() * f64::from(u32::MAX)) as u32)
}

#[cfg(test)]
mod tests;
