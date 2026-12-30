//! Typed transactions: the one way a document changes, for the editor, the server and agents.
//!
//! Same vocabulary and JSON as `WebOperation` in the TS engine. Applying returns the inverse
//! transaction, which is what undo replays.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::components::{self, Component, Instance, Override, PropDef, PropValue};
use crate::interactions::{self, Interaction};
use crate::{Document, Node, NodeId, PageSize, STAGE_MAIN_KEY, StyleRule, StyleSheet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum NodePatch {
    Element {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tag: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        attributes: BTreeMap<String, Option<String>>,
        #[serde(default, skip_serializing_if = "crate::PropsPatch::is_empty")]
        styles: crate::PropsPatch,
    },
    Text {
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct StylesheetPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct RulePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declarations: Option<crate::PropsPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions: Option<Vec<crate::Condition>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Operation {
    #[serde(rename = "page.resize")]
    PageResize { width: f64, height: f64 },
    #[serde(rename = "page.reset")]
    PageReset,
    #[serde(rename = "page.setName")]
    PageSetName { name: Option<String> },
    #[serde(rename = "page.setStage", rename_all = "camelCase")]
    PageSetStage { page_id: Option<NodeId>, color: Option<String> },
    #[serde(rename = "layer.setState")]
    LayerSetState { id: NodeId, state: crate::LayerState },
    #[serde(rename = "node.insert")]
    NodeInsert { node: Node },
    #[serde(rename = "subtree.insert")]
    SubtreeInsert { nodes: Vec<Node>, instances: Vec<Instance> },
    #[serde(rename = "subtree.restore")]
    SubtreeRestore { id: NodeId, previous: Option<crate::clipboard::Layers> },
    #[serde(rename = "node.patch")]
    NodePatch { id: NodeId, patch: NodePatch },
    /// Undo only. A scene saved before validation cannot go through node.patch.
    #[serde(rename = "node.restoreThree")]
    NodeRestoreThree { id: NodeId, previous: String },
    #[serde(rename = "interaction.set")]
    InteractionSet { id: NodeId, interactions: Vec<Interaction> },
    #[serde(rename = "interaction.add")]
    InteractionAdd { id: NodeId, interaction: Interaction },
    #[serde(rename = "interaction.update")]
    InteractionUpdate { id: NodeId, interaction: Interaction },
    #[serde(rename = "interaction.remove", rename_all = "camelCase")]
    InteractionRemove { id: NodeId, interaction_id: String },
    #[serde(rename = "node.move", rename_all = "camelCase")]
    NodeMove { id: NodeId, parent_id: Option<NodeId>, order: f64 },
    #[serde(rename = "node.delete")]
    NodeDelete { id: NodeId },
    #[serde(rename = "stylesheet.insert")]
    StylesheetInsert { stylesheet: StyleSheet },
    #[serde(rename = "stylesheet.patch")]
    StylesheetPatch { id: String, patch: StylesheetPatch },
    #[serde(rename = "stylesheet.delete")]
    StylesheetDelete { id: String },
    #[serde(rename = "rule.insert", rename_all = "camelCase")]
    RuleInsert { stylesheet_id: String, rule: StyleRule },
    #[serde(rename = "rule.patch", rename_all = "camelCase")]
    RulePatch { stylesheet_id: String, id: String, patch: RulePatch },
    #[serde(rename = "rule.move", rename_all = "camelCase")]
    RuleMove { stylesheet_id: String, id: String, order: f64 },
    #[serde(rename = "rule.delete", rename_all = "camelCase")]
    RuleDelete { stylesheet_id: String, id: String },
    #[serde(rename = "component.define")]
    ComponentDefine {
        component: Component,
        template: Vec<Node>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stylesheet: Option<StyleSheet>,
    },
    #[serde(rename = "component.delete")]
    ComponentDelete { id: String },
    #[serde(rename = "component.rename")]
    ComponentRename { id: String, name: String },
    /// Replaces a component's props; every instance re-renders.
    #[serde(rename = "component.setProps")]
    ComponentSetProps { id: String, props: Vec<PropDef> },
    #[serde(rename = "component.setProgram")]
    ComponentSetProgram { id: String, program: Option<Box<crate::jsx::Program>> },
    #[serde(rename = "instance.setSource", rename_all = "camelCase")]
    InstanceSetSource { instance_id: String, source: Option<Box<crate::component_sync::UsageLink>> },
    #[serde(rename = "instance.create", rename_all = "camelCase")]
    InstanceCreate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Lets a later operation in the same transaction address the new root.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root_id: Option<NodeId>,
        component_id: String,
        parent_id: Option<NodeId>,
        order: f64,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        props: BTreeMap<String, PropValue>,
        /// Slot prop name → the layers to put in that slot instead of its default content.
        /// Nodes with no `parentId` go straight into the slot; the rest name a parent among
        /// these nodes.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        slots: BTreeMap<String, Vec<Node>>,
    },
    /// Sets (or, with `null`, resets to the default) props of one instance.
    #[serde(rename = "instance.setProps", rename_all = "camelCase")]
    InstanceSetProps { instance_id: String, props: BTreeMap<String, Option<PropValue>> },
    #[serde(rename = "instance.delete")]
    InstanceDelete { id: String },
    #[serde(rename = "instance.setOverride", rename_all = "camelCase")]
    InstanceSetOverride { instance_id: String, id: NodeId, #[serde(rename = "override")] value: Override },
    #[serde(rename = "instance.clearOverride", rename_all = "camelCase")]
    InstanceClearOverride { instance_id: String, id: NodeId },
    #[serde(rename = "instance.bindLayers")]
    InstanceBindLayers { records: Vec<crate::relink::LayerLink>, detach: bool },
    #[serde(rename = "instance.relink")]
    InstanceRelink { before: Box<Instance>, after: Box<Instance> },
    #[serde(rename = "instance.restore")]
    InstanceRestore { instance: Instance },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FigmaMaster {
    /// File-local symbol ID. Only published keys can be compared across imports.
    pub guid: String,
    pub name: String,
    pub key: Option<String>,
    pub history: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FigmaSources {
    pub name: Option<String>,
    pub masters: BTreeMap<String, FigmaMaster>,
    /// Sheet definition ID → file-local symbol ID.
    pub definitions: BTreeMap<String, String>,
    /// Sheet layer or template layer ID → file-local symbol ID, including editable fallbacks.
    pub references: BTreeMap<NodeId, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transaction {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figma: Option<Box<FigmaSources>>,
    pub id: String,
    pub label: String,
    pub operations: Vec<Operation>,
}

impl Transaction {
    pub fn new(label: impl Into<String>, operations: Vec<Operation>) -> Transaction {
        Transaction { figma: None, id: crate::new_id("tx"), label: label.into(), operations }
    }
}

#[derive(Clone, Debug)]
pub struct TransactionResult {
    pub document: Document,
    pub inverse: Transaction,
    pub changed: HashSet<NodeId>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ApplyError {
    MissingNode { id: NodeId, op: &'static str },
    NodeExists { id: NodeId },
    PatchKindMismatch { id: NodeId },
    BadParent { id: NodeId, parent: NodeId, reason: &'static str },
    MissingStylesheet { id: String },
    StylesheetExists { id: String },
    MissingRule { stylesheet: String, id: String },
    RuleExists { stylesheet: String, id: String },
    MissingPage { id: NodeId },
    Locked { id: NodeId },
    BoundToComponent { id: NodeId },
    TooManyNodes,
    TooDeep,
    Interaction { reason: String },
    /// A component or instance operation that does not hold (the reason says which).
    Component { reason: String },
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use ApplyError::*;
        let kept = "the document was left as it was";
        match self {
            MissingNode { id, op } => write!(f, "{op}: node `{id}` does not exist; {kept}. Read the tree again for current ids"),
            NodeExists { id } => write!(f, "node.insert: `{id}` already exists; {kept}. Use a fresh id"),
            PatchKindMismatch { id } => write!(f, "node.patch: the patch kind does not match node `{id}`; {kept}"),
            BadParent { id, parent, reason } => write!(f, "cannot place `{id}` under `{parent}`: {reason}; {kept}"),
            MissingStylesheet { id } => write!(f, "stylesheet `{id}` does not exist; {kept}"),
            StylesheetExists { id } => write!(f, "stylesheet `{id}` already exists; {kept}"),
            MissingRule { stylesheet, id } => write!(f, "rule `{id}` is not in stylesheet `{stylesheet}`; {kept}"),
            RuleExists { stylesheet, id } => write!(f, "rule `{id}` already exists in `{stylesheet}`; {kept}"),
            MissingPage { id } => write!(f, "page `{id}` does not exist; {kept}"),
            Locked { id } => write!(f, "layer `{id}` is locked; {kept}. Ask the designer to unlock it in Layers before editing it or its contents"),
            BoundToComponent { id } => write!(f, "node `{id}` belongs to a component instance; use instance.setOverride, or edit the component's template. {kept}"),
            Interaction { reason } | Component { reason } => write!(f, "{reason}; {kept}"),
            TooManyNodes => write!(f, "the document would pass {} nodes; {kept}", crate::MAX_NODES),
            TooDeep => write!(f, "this edit would exceed {} nested elements; {kept}. Flatten the layers or choose a parent closer to the root", crate::MAX_ELEMENT_DEPTH),
        }
    }
}

impl std::error::Error for ApplyError {}

/// Applies a declaration patch in the order it lists; setting a name moves it to the end, so
/// the last write wins. Returns a patch that restores the previous values and their order.
fn merge_props(target: &mut crate::Props, patch: &crate::PropsPatch) -> crate::PropsPatch {
    let before = target.clone();
    for (key, value) in patch.iter() {
        match value {
            Some(v) => {
                target.remove(key.as_str());
                target.insert(key.clone(), v.clone());
            }
            None => {
                target.remove(key.as_str());
            }
        }
    }
    let mut previous = crate::PropsPatch::new();
    if *target == before {
        return previous;
    }
    for key in target.keys() {
        if !before.contains_key(key.as_str()) {
            previous.insert(key.clone(), None);
        }
    }
    for (key, value) in before.iter() {
        previous.insert(key.clone(), Some(value.clone()));
    }
    previous
}

fn merge(target: &mut crate::Props, patch: &BTreeMap<String, Option<String>>) -> BTreeMap<String, Option<String>> {
    let mut previous = BTreeMap::new();
    for (key, value) in patch {
        previous.insert(key.clone(), target.get(key.as_str()).cloned());
        match value {
            Some(v) => {
                target.insert(key.into(), v.clone());
            }
            None => {
                target.remove(key.as_str());
            }
        }
    }
    previous
}

fn comp(reason: impl Into<String>) -> ApplyError {
    ApplyError::Component { reason: reason.into() }
}

/// Layers keep the same rules at every door: `html.rs` and `jsx.rs` refuse event handlers,
/// inline `style`, embedded documents and renderer ids, and the ops path must not let them in.
fn check_attribute(key: &str, value: &str) -> Result<(), ApplyError> {
    let lower = key.to_ascii_lowercase();
    if lower == "style" {
        return Err(comp(format!("`{key}` is not an attribute: put CSS in `styles`")));
    }
    if lower.starts_with("on") {
        return Err(comp(format!("The `{key}` handler was refused: designs hold no scripts")));
    }
    if matches!(lower.as_str(), "srcdoc" | "dangerouslysetinnerhtml") {
        return Err(comp(format!("`{key}` was refused: designs hold no embedded documents")));
    }
    if lower == "data-sheet-node" {
        return Err(comp(format!("`{key}` is the node id, not an attribute")));
    }
    if lower == crate::three::ATTRIBUTE && crate::three::Scene::parse(value).is_err() {
        // Parser errors can include the supplied scene data.
        return Err(comp("Invalid `data-sheet-three` value. Supply a valid Three.js scene or remove the attribute."));
    }
    Ok(())
}

/// The id of something operation `index` makes without naming it. Applying the same transaction
/// again gives the same one, so a dry run, another copy of the design and a replay all agree.
fn stable_id(prefix: &str, tx: &Transaction, index: usize) -> String {
    use sha2::{Digest, Sha256};
    let hash = format!("{:x}", Sha256::digest(format!("{prefix}:{index}:{}", tx.id)));
    format!("{prefix}_{}", &hash[..32])
}

/// A key being set is refused; a `None` removal is how an older design is cleaned up.
fn check_attribute_patch<K: AsRef<str>>(attributes: &BTreeMap<K, Option<String>>) -> Result<(), ApplyError> {
    for (raw, value) in attributes {
        if let Some(value) = value {
            check_attribute(raw.as_ref(), value)?;
        }
    }
    Ok(())
}

fn check_layer_attributes(attributes: &crate::Props) -> Result<(), ApplyError> {
    for (raw, value) in attributes {
        check_attribute(raw.as_ref(), value)?;
    }
    Ok(())
}

fn check_layer_tag(tag: &str) -> Result<(), ApplyError> {
    let low = tag.to_ascii_lowercase();
    if low == "style" {
        return Err(comp("a <style> element is not a layer: put CSS in a stylesheet"));
    }
    if crate::html::DROPPED.contains(&low.as_str()) {
        return Err(comp(format!("<{low}> was refused: Sheet designs hold no scripts or embedded documents")));
    }
    Ok(())
}

fn check_layer(node: &Node) -> Result<(), ApplyError> {
    if let Node::Element(e) = node {
        check_layer_tag(&e.tag)?;
        check_layer_attributes(&e.attributes)?;
    }
    Ok(())
}

fn remove_subtree(doc: &mut Document, root: &str, inverse: &mut Vec<Operation>, changed: &mut HashSet<NodeId>) {
    let ids = components::subtree(doc, root);
    let removed: HashSet<NodeId> = ids.iter().cloned().collect();
    let linked = doc.template_owner(root).is_some() || doc.nodes.get(root).and_then(Node::parent_id).is_some_and(|p| doc.is_bound(p));
    let snaps = components::prune_records(doc, &removed);
    let mut restore = Vec::new();
    for id in &ids {
        if let Some(node) = doc.nodes.remove(id) {
            restore.push(node);
            changed.insert(id.clone());
        }
    }
    let uninsertable = restore.iter().any(|node| check_layer(node).is_err());
    if linked || !snaps.is_empty() || uninsertable {
        let previous = crate::clipboard::Layers { nodes: restore, instances: snaps, ..Default::default() };
        inverse.push(Operation::SubtreeRestore { id: root.to_owned(), previous: Some(previous) });
    } else {
        inverse.extend(restore.into_iter().rev().map(|node| Operation::NodeInsert { node }));
    }
}

impl Document {
    /// Applies `tx` to a copy of this document. Either every operation lands or none does.
    pub fn apply(&self, tx: &Transaction) -> Result<TransactionResult, ApplyError> {
        self.clone().apply_owned(tx)
    }

    /// Consume a private working copy. An error drops the partial result as usual.
    pub fn apply_owned(self, tx: &Transaction) -> Result<TransactionResult, ApplyError> {
        self.apply_indexed(tx).map_err(|(_, error)| error)
    }

    pub fn apply_indexed(self, tx: &Transaction) -> Result<TransactionResult, (Option<usize>, ApplyError)> {
        self.apply_indexed_with_progress(tx, &mut |_, _| {})
    }

    /// Reports completed operations on the caller's thread. Progress is not a commit:
    /// validation can still reject the entire working copy after the last operation.
    pub fn apply_indexed_with_progress(self, tx: &Transaction, progress: &mut dyn FnMut(usize, usize)) -> Result<TransactionResult, (Option<usize>, ApplyError)> {
        let mut operation = None;
        self.apply_inner(tx, &mut operation, progress).map_err(|error| (operation, error))
    }

    fn apply_inner(self, tx: &Transaction, operation: &mut Option<usize>, progress: &mut dyn FnMut(usize, usize)) -> Result<TransactionResult, ApplyError> {
        let has_locks = self.metadata.layer_states.values().any(|s| s.locked);
        // Fast path for single-node patches (live resize, restyle, text edits): check the
        // target's ancestor lock chain directly instead of cloning the whole Document and
        // bumping the node map Arc refcount.
        let mut locked = if !has_locks {
            None
        } else if let [Operation::NodePatch { id, .. }] = tx.operations.as_slice()
            && self.template_owner(id).is_none()
            && self.locked_by(id).is_none()
        {
            None
        } else {
            Some(self.clone())
        };
        let mut doc = self;
        let mut inverse: Vec<Operation> = Vec::new();
        let mut changed = HashSet::new();
        // Undo rebuilds deleted instance subtrees with inserts under bound parents; only the
        // node ids an `instance.restore` in this same transaction names may go there.
        let restoring: HashSet<NodeId> = tx
            .operations
            .iter()
            .filter_map(|op| if let Operation::InstanceRestore { instance } = op { Some(instance.bindings.keys().cloned()) } else { None })
            .flatten()
            .collect();
        let mut link_index = None;
        progress(0, tx.operations.len());
        for (index, op) in tx.operations.iter().enumerate() {
            *operation = Some(index);
            let start = inverse.len();
            if !matches!(op, Operation::InstanceBindLayers { detach: false, .. }) {
                link_index = None;
            }
            match op {
                Operation::LayerSetState { id, state } => {
                    inverse.push(doc.set_layer_state(id, *state)?);
                    if !state.locked && let Some(before) = &mut locked {
                        before.metadata.layer_states.remove(id);
                    }
                    changed.insert(id.clone());
                }
                Operation::PageResize { width, height } => {
                    let prev = doc.metadata.page.replace(PageSize { width: *width, height: *height });
                    inverse.push(prev.map_or(Operation::PageReset, |p| Operation::PageResize { width: p.width, height: p.height }));
                }
                Operation::PageReset => {
                    let prev = doc.metadata.page.take();
                    inverse.push(prev.map_or(Operation::PageReset, |p| Operation::PageResize { width: p.width, height: p.height }));
                }
                Operation::PageSetName { name } => {
                    let prev = std::mem::replace(&mut doc.metadata.page_one_name, name.clone());
                    inverse.push(Operation::PageSetName { name: prev });
                }
                Operation::PageSetStage { page_id, color } => {
                    if let Some(id) = page_id
                        && !doc.nodes.contains_key(id)
                    {
                        return Err(ApplyError::MissingPage { id: id.clone() });
                    }
                    let key = page_id.clone().unwrap_or_else(|| STAGE_MAIN_KEY.into());
                    let mut colors = doc.metadata.stage_colors.take().unwrap_or_default();
                    let prev = match color {
                        Some(c) => colors.insert(key, c.clone()),
                        None => colors.remove(&key),
                    };
                    doc.metadata.stage_colors = if colors.is_empty() { None } else { Some(colors) };
                    inverse.push(Operation::PageSetStage { page_id: page_id.clone(), color: prev });
                }
                Operation::SubtreeInsert { nodes, instances } => {
                    for node in nodes {
                        check_layer(node)?;
                    }
                    crate::clipboard::insert(&mut doc, nodes, instances, &mut inverse, &mut changed)?;
                }
                Operation::SubtreeRestore { id, previous: Some(layers) } => {
                    layers.restore(&mut doc, id, &mut changed)?;
                    inverse.push(Operation::SubtreeRestore { id: id.clone(), previous: None });
                }
                Operation::SubtreeRestore { id, previous: None } => {
                    if !doc.nodes.contains_key(id) {
                        return Err(ApplyError::MissingNode { id: id.clone(), op: "subtree.restore" });
                    }
                    remove_subtree(&mut doc, id, &mut inverse, &mut changed);
                }
                Operation::NodeInsert { node } => {
                    // The same rule the clipboard's subtree insert keeps: a node the document
                    // cannot address by id, or order beyond the floats, is not a layer.
                    if node.id().trim().is_empty() || !node.order().is_finite() {
                        return Err(comp("Every inserted layer needs a non-blank id and a finite order"));
                    }
                    if doc.nodes.contains_key(node.id()) {
                        return Err(ApplyError::NodeExists { id: node.id().into() });
                    }
                    check_layer(node)?;
                    if let Some(parent) = node.parent_id() {
                        if !doc.accepts_children(parent) && !restoring.contains(node.id()) {
                            return Err(ApplyError::BoundToComponent { id: parent.into() });
                        }
                        match doc.nodes.get(parent) {
                            Some(Node::Element(_)) => {}
                            Some(Node::Text(_)) => return Err(ApplyError::BadParent { id: node.id().into(), parent: parent.into(), reason: "text nodes hold no children" }),
                            None => return Err(ApplyError::MissingNode { id: parent.into(), op: "node.insert" }),
                        }
                    }
                    if doc.nodes.len() >= crate::MAX_NODES {
                        return Err(ApplyError::TooManyNodes);
                    }
                    doc.nodes.insert(node.id().into(), node.clone());
                    changed.insert(node.id().to_owned());
                    // A template insert clones under every bound parent; deleting the template
                    // node on undo cascades the clones out.
                    if let Some(parent) = node.parent_id()
                        && let Some(owner) = doc.template_owner(parent)
                        && !slot_content_parent(&doc, parent)
                    {
                        let instances = doc.materialized_instances(&owner);
                        if instances.len() > crate::MAX_NODES - doc.nodes.len() {
                            return Err(ApplyError::TooManyNodes);
                        }
                        for outer in instances {
                            let live_parent = doc.bound_clone(&outer, parent).ok_or_else(|| comp(format!("instance {outer} is missing its template content")))?;
                            let mut clone = node.clone();
                            let nid = doc.instances.get(&outer).map(|o| components::copy_id(&doc, &o.root_id, node)).ok_or_else(|| comp(format!("instance {outer} is missing")))?;
                            clone.set_id(nid.clone());
                            clone.set_place(Some(live_parent), node.order());
                            doc.nodes.insert(nid.clone(), clone);
                            if let Some(rec) = doc.instances.get_mut(&outer) {
                                rec.bindings.insert(nid.clone(), node.id().to_owned());
                            }
                            changed.insert(nid);
                        }
                    }
                    inverse.push(Operation::NodeDelete { id: node.id().into() });
                }
                Operation::NodePatch { id, .. } | Operation::NodeRestoreThree { id, .. } => {
                    if doc.is_bound(id) {
                        return Err(ApplyError::BoundToComponent { id: id.clone() });
                    }
                    let current = doc.nodes.content_mut(id).ok_or_else(|| ApplyError::MissingNode { id: id.clone(), op: "node.patch" })?;
                    match (current, op) {
                        (Node::Element(e), Operation::NodeRestoreThree { previous, .. }) => {
                            let key = crate::three::ATTRIBUTE;
                            let replaced = e.attributes.insert(key.into(), previous.clone());
                            inverse.push(Operation::NodePatch {
                                id: id.clone(),
                                patch: NodePatch::Element {
                                    tag: None, attributes: [(key.into(), replaced)].into(), styles: Default::default(),
                                },
                            });
                        }
                        (Node::Text(t), Operation::NodePatch { patch: NodePatch::Text { text }, .. }) => {
                            let prev = std::mem::replace(&mut t.text, text.clone());
                            inverse.push(Operation::NodePatch { id: id.clone(), patch: NodePatch::Text { text: prev } });
                        }
                        (Node::Element(e), Operation::NodePatch { patch: NodePatch::Element { tag, attributes, styles }, .. }) => {
                            if let Some(tag) = tag {
                                check_layer_tag(tag)?;
                            }
                            check_attribute_patch(attributes)?;
                            let prev_tag = tag.as_ref().map(|t| std::mem::replace(&mut e.tag, t.clone()));
                            let mut prev_attrs = merge(&mut e.attributes, attributes);
                            let prev_styles = merge_props(&mut e.styles, styles);
                            // Keep valid edits on the ordinary inverse path. Only an old
                            // malformed scene needs the restore operation reserved for undo.
                            if let Some(Some(old)) = prev_attrs.get(crate::three::ATTRIBUTE)
                                && crate::three::Scene::parse(old).is_err()
                            {
                                inverse.push(Operation::NodeRestoreThree { id: id.clone(), previous: old.clone() });
                                prev_attrs.remove(crate::three::ATTRIBUTE);
                            }
                            if inverse.len() == start || prev_tag.is_some() || !prev_attrs.is_empty() || !prev_styles.is_empty() {
                                inverse.push(Operation::NodePatch {
                                    id: id.clone(),
                                    patch: NodePatch::Element { tag: prev_tag, attributes: prev_attrs, styles: prev_styles },
                                });
                            }
                        }
                        _ => return Err(ApplyError::PatchKindMismatch { id: id.clone() }),
                    }
                    changed.insert(id.clone());
                    if doc.template_owner(id).is_some() {
                        components::propagate_patch(&mut doc, id, &mut changed).map_err(comp)?;
                    }
                }
                Operation::InteractionSet { id, .. }
                | Operation::InteractionAdd { id, .. }
                | Operation::InteractionUpdate { id, .. }
                | Operation::InteractionRemove { id, .. } => {
                    if doc.is_bound(id) {
                        return Err(ApplyError::BoundToComponent { id: id.clone() });
                    }
                    let failure = |reason| ApplyError::Interaction { reason };
                    let mut next = doc.interactions(id);
                    match op {
                        Operation::InteractionSet { interactions, .. } => next.clone_from(interactions),
                        Operation::InteractionAdd { interaction, .. } => next.push(interaction.clone()),
                        Operation::InteractionUpdate { interaction, .. } => {
                            let item = next.iter_mut().find(|item| item.id == interaction.id)
                                .ok_or_else(|| failure(format!("Interaction `{}` was removed. Read the node again.", interaction.id)))?;
                            *item = interaction.clone();
                        }
                        Operation::InteractionRemove { interaction_id, .. } => {
                            let at = next.iter().position(|item| &item.id == interaction_id)
                                .ok_or_else(|| failure(format!("Interaction `{interaction_id}` was removed. Read the node again.")))?;
                            next.remove(at);
                        }
                        _ => unreachable!("interaction operation"),
                    }
                    interactions::validate(&next).map_err(failure)?;
                    for item in &next {
                        if let interactions::Action::SetVariant { instance, prop, value } = &item.action {
                            let found = doc.instance_rooted_at(instance)
                                .and_then(|record| doc.components.get(&record.component_id))
                                .and_then(|component| component.props.iter().find(|item| &item.name == prop));
                            if !found.is_some_and(|prop| matches!(&prop.kind, components::PropKind::Variant { options, .. } if options.contains(value))) {
                                return Err(failure(format!("Interaction `{}` needs a component instance root and an existing variant option.", item.id)));
                            }
                        }
                        let mut action = item.action.clone();
                        let navigation = matches!(action, interactions::Action::Navigate { .. });
                        if let Some(target) = action.target_mut() {
                            let target = doc.element(target).ok_or_else(|| failure(format!("Interaction `{}` needs an element target that exists.", item.id)))?;
                            if navigation && (doc.is_page_node(&target.id)
                                || target.parent_id.as_ref().is_some_and(|parent| !doc.is_page_node(parent)))
                            {
                                return Err(failure(format!("Interaction `{}` needs a top-level frame to navigate to.", item.id)));
                            }
                        }
                    }
                    let node = doc.nodes.content_mut(id).ok_or_else(|| ApplyError::MissingNode { id: id.clone(), op: "interaction" })?;
                    let Node::Element(element) = node else {
                        return Err(ApplyError::PatchKindMismatch { id: id.clone() });
                    };
                    let old = element.attributes.remove(interactions::ATTRIBUTE);
                    if !next.is_empty() {
                        let raw = serde_json::to_string(&next).map_err(|e| failure(e.to_string()))?;
                        if raw.len() > interactions::MAX_ENCODED_BYTES {
                            return Err(failure("This layer has too much interaction data. Shorten the actions and try again.".into()));
                        }
                        element.attributes.insert(interactions::ATTRIBUTE.into(), raw);
                    }
                    inverse.push(Operation::NodePatch {
                        id: id.clone(),
                        patch: NodePatch::Element {
                            tag: None,
                            attributes: BTreeMap::from([(interactions::ATTRIBUTE.into(), old)]),
                            styles: Default::default(),
                        },
                    });
                    changed.insert(id.clone());
                    if doc.template_owner(id).is_some() {
                        components::propagate_patch(&mut doc, id, &mut changed).map_err(comp)?;
                    }
                }
                Operation::NodeMove { id, parent_id, order } => {
                    let bound = doc.bound_index();
                    let current = doc.nodes.get(id).ok_or_else(|| ApplyError::MissingNode { id: id.clone(), op: "node.move" })?;
                    let (prev_parent, prev_order) = (current.parent_id().map(str::to_owned), current.order());
                    if bound.contains_key(id)
                        && (doc.instance_rooted_at(id).is_none() || prev_parent.as_ref().is_some_and(|p| !doc.accepts_children(p)))
                    {
                        return Err(ApplyError::BoundToComponent { id: id.clone() });
                    }
                    if let Some(parent) = parent_id {
                        if bound.contains_key(parent) && !doc.live_slots().contains(parent) {
                            return Err(ApplyError::BoundToComponent { id: parent.clone() });
                        }
                        if !matches!(doc.nodes.get(parent), Some(Node::Element(_))) {
                            return Err(ApplyError::BadParent { id: id.clone(), parent: parent.clone(), reason: "the parent must be an element" });
                        }
                        // Refuse a move into its own subtree.
                        let mut cursor = Some(parent.as_str());
                        while let Some(c) = cursor {
                            if c == id {
                                return Err(ApplyError::BadParent { id: id.clone(), parent: parent.clone(), reason: "a node cannot move inside itself" });
                            }
                            cursor = doc.nodes.get(c).and_then(Node::parent_id);
                        }
                    }
                    let owner = doc.template_owner(id);
                    let parent_owner = parent_id.as_deref().and_then(|p| doc.template_owner(p));
                    match (&owner, parent_id) {
                        (Some(o), Some(_)) if parent_owner.as_ref() != Some(o) => return Err(comp("a template node cannot move outside its component template")),
                        (Some(_), None) if prev_parent.is_some() => return Err(comp("a template node cannot move outside its component template")),
                        (None, Some(_)) if parent_owner.is_some() => return Err(comp("a live node cannot move into a component template")),
                        _ => {}
                    }
                    // Slot default content is copied once, never bound: it moves on its own.
                    let was_slot_content = owner.is_some() && doc.in_slot_defaults(id);
                    let to_slot_content = owner.is_some() && parent_id.as_deref().is_some_and(|p| slot_content_parent(&doc, p));
                    if was_slot_content != to_slot_content {
                        return Err(comp("a template layer cannot move into or out of a slot's default content; delete it and add it again there"));
                    }
                    if let Some(node) = doc.nodes.get_mut(id) {
                        node.set_place(parent_id.clone(), *order);
                    }
                    changed.insert(id.clone());
                    if let Some(o) = owner.filter(|_| !was_slot_content) {
                        for outer in doc.materialized_instances(&o) {
                            let clone = doc.bound_clone(&outer, id).ok_or_else(|| comp(format!("instance {outer} is missing its template content")))?;
                            let live_parent = match parent_id {
                                Some(p) => Some(doc.bound_clone(&outer, p).ok_or_else(|| comp(format!("instance {outer} is missing its template content")))?),
                                None => doc.nodes.get(&clone).and_then(|n| n.parent_id().map(str::to_owned)),
                            };
                            if let Some(n) = doc.nodes.get_mut(&clone) {
                                n.set_place(live_parent, *order);
                            }
                            changed.insert(clone);
                        }
                    }
                    inverse.push(Operation::NodeMove { id: id.clone(), parent_id: prev_parent, order: prev_order });
                }
                Operation::NodeDelete { id } => {
                    if doc.is_bound(id) {
                        return Err(ApplyError::BoundToComponent { id: id.clone() });
                    }
                    if !doc.nodes.contains_key(id) {
                        return Err(ApplyError::MissingNode { id: id.clone(), op: "node.delete" });
                    }
                    let mut removals = vec![id.clone()];
                    if let Some(owner) = doc.template_owner(id).filter(|_| !doc.in_slot_defaults(id)) {
                        for outer in doc.materialized_instances(&owner) {
                            removals.push(doc.bound_clone(&outer, id).ok_or_else(|| comp(format!("instance {outer} is missing its template content")))?);
                        }
                    }
                    for root in removals {
                        remove_subtree(&mut doc, &root, &mut inverse, &mut changed);
                    }
                }
                Operation::StylesheetInsert { stylesheet } => {
                    if doc.stylesheets.contains_key(&stylesheet.id) {
                        return Err(ApplyError::StylesheetExists { id: stylesheet.id.clone() });
                    }
                    doc.stylesheets.insert(stylesheet.id.clone(), stylesheet.clone());
                    sync_stylesheet_order(&mut doc);
                    inverse.push(Operation::StylesheetDelete { id: stylesheet.id.clone() });
                }
                Operation::StylesheetPatch { id, patch } => {
                    let sheet = doc.stylesheets.get_mut(id).ok_or_else(|| ApplyError::MissingStylesheet { id: id.clone() })?;
                    let prev = StylesheetPatch {
                        name: patch.name.as_ref().map(|n| std::mem::replace(&mut sheet.name, n.clone())),
                        order: patch.order.map(|o| std::mem::replace(&mut sheet.order, o)),
                    };
                    sync_stylesheet_order(&mut doc);
                    inverse.push(Operation::StylesheetPatch { id: id.clone(), patch: prev });
                }
                Operation::StylesheetDelete { id } => {
                    let sheet = doc.stylesheets.remove(id).ok_or_else(|| ApplyError::MissingStylesheet { id: id.clone() })?;
                    sync_stylesheet_order(&mut doc);
                    inverse.push(Operation::StylesheetInsert { stylesheet: sheet });
                }
                Operation::RuleInsert { stylesheet_id, rule } => {
                    let sheet = doc.stylesheets.get_mut(stylesheet_id).ok_or_else(|| ApplyError::MissingStylesheet { id: stylesheet_id.clone() })?;
                    if sheet.rules.contains_key(&rule.id) {
                        return Err(ApplyError::RuleExists { stylesheet: stylesheet_id.clone(), id: rule.id.clone() });
                    }
                    sheet.rules.insert(rule.id.clone(), rule.clone());
                    sync_rule_order(sheet);
                    inverse.push(Operation::RuleDelete { stylesheet_id: stylesheet_id.clone(), id: rule.id.clone() });
                }
                Operation::RulePatch { stylesheet_id, id, patch } => {
                    let sheet = doc.stylesheets.get_mut(stylesheet_id).ok_or_else(|| ApplyError::MissingStylesheet { id: stylesheet_id.clone() })?;
                    let rule = sheet.rules.get_mut(id).ok_or_else(|| ApplyError::MissingRule { stylesheet: stylesheet_id.clone(), id: id.clone() })?;
                    let prev = RulePatch {
                        selector: patch.selector.as_ref().map(|s| std::mem::replace(&mut rule.selector, s.clone())),
                        declarations: patch.declarations.as_ref().map(|d| merge_props(&mut rule.declarations, d)),
                        conditions: patch.conditions.as_ref().map(|c| std::mem::replace(&mut rule.conditions, c.clone())),
                    };
                    inverse.push(Operation::RulePatch { stylesheet_id: stylesheet_id.clone(), id: id.clone(), patch: prev });
                }
                Operation::RuleMove { stylesheet_id, id, order } => {
                    let sheet = doc.stylesheets.get_mut(stylesheet_id).ok_or_else(|| ApplyError::MissingStylesheet { id: stylesheet_id.clone() })?;
                    let rule = sheet.rules.get_mut(id).ok_or_else(|| ApplyError::MissingRule { stylesheet: stylesheet_id.clone(), id: id.clone() })?;
                    let prev = std::mem::replace(&mut rule.order, *order);
                    sync_rule_order(sheet);
                    inverse.push(Operation::RuleMove { stylesheet_id: stylesheet_id.clone(), id: id.clone(), order: prev });
                }
                Operation::RuleDelete { stylesheet_id, id } => {
                    let sheet = doc.stylesheets.get_mut(stylesheet_id).ok_or_else(|| ApplyError::MissingStylesheet { id: stylesheet_id.clone() })?;
                    let rule = sheet.rules.remove(id).ok_or_else(|| ApplyError::MissingRule { stylesheet: stylesheet_id.clone(), id: id.clone() })?;
                    sync_rule_order(sheet);
                    inverse.push(Operation::RuleInsert { stylesheet_id: stylesheet_id.clone(), rule });
                }
                Operation::ComponentDefine { component, template, stylesheet } => {
                    if doc.components.contains_key(&component.id) {
                        return Err(comp(format!("component {} already exists", component.id)));
                    }
                    if doc.components.len() >= components::MAX_COMPONENTS {
                        return Err(comp("the document has too many components"));
                    }
                    if doc.nodes.len() + template.len() > crate::MAX_NODES {
                        return Err(ApplyError::TooManyNodes);
                    }
                    let ids: HashSet<&str> = template.iter().map(Node::id).collect();
                    if ids.len() != template.len() {
                        return Err(comp("the component template repeats a node id"));
                    }
                    for n in template {
                        if doc.nodes.contains_key(n.id()) {
                            return Err(ApplyError::NodeExists { id: n.id().into() });
                        }
                        check_layer(n)?;
                        if n.parent_id().is_some_and(|p| !ids.contains(p)) {
                            return Err(comp(format!("template node {} has a parent outside the template", n.id())));
                        }
                    }
                    let roots: Vec<&str> = template.iter().filter(|n| n.parent_id().is_none()).map(Node::id).collect();
                    if component.template_root_ids.len() != 1 || roots.len() != 1 || roots[0] != component.template_root_ids[0] {
                        return Err(comp("a component needs exactly one template root, named in templateRootIds"));
                    }
                    if !matches!(template.iter().find(|n| n.id() == roots[0]), Some(Node::Element(_))) {
                        return Err(comp("a component's template root must be an element"));
                    }
                    if let Some(sheet) = stylesheet
                        && doc.stylesheets.contains_key(&sheet.id)
                    {
                        return Err(ApplyError::StylesheetExists { id: sheet.id.clone() });
                    }
                    for n in template {
                        doc.nodes.insert(n.id().into(), n.clone());
                        changed.insert(n.id().into());
                    }
                    doc.components.insert(component.id.clone(), component.clone());
                    doc.check_props(component, &component.props).map_err(comp)?;
                    if let Some(program) = &component.program {
                        program.validate().map_err(comp)?;
                    }
                    if let Some(sheet) = stylesheet {
                        doc.stylesheets.insert(sheet.id.clone(), sheet.clone());
                        sync_stylesheet_order(&mut doc);
                    }
                    inverse.push(Operation::ComponentDelete { id: component.id.clone() });
                }
                Operation::ComponentRename { id, name } => {
                    let name = name.trim();
                    if name.is_empty() || name.chars().count() > 200 {
                        return Err(comp("a component name needs 1 to 200 characters"));
                    }
                    let component = doc.components.get_mut(id).ok_or_else(|| comp(format!("component {id} does not exist")))?;
                    let prev = std::mem::replace(&mut component.name, name.to_owned());
                    inverse.push(Operation::ComponentRename { id: id.clone(), name: prev });
                }
                Operation::ComponentDelete { id } => {
                    let component = doc.components.get(id).cloned().ok_or_else(|| comp(format!("component {id} does not exist")))?;
                    let users = doc.instances_of(id);
                    if !users.is_empty() {
                        return Err(comp(format!("component \"{}\" still has {} instance(s); delete them first", component.name, users.len())));
                    }
                    let root = component.template_root_ids.first().cloned().unwrap_or_default();
                    let ids = components::subtree(&doc, &root);
                    let removed_set: HashSet<NodeId> = ids.iter().cloned().collect();
                    let snaps = components::prune_records(&mut doc, &removed_set);
                    let removed: Vec<Node> = ids.iter().filter_map(|n| doc.nodes.remove(n)).collect();
                    for n in &removed {
                        changed.insert(n.id().to_owned());
                    }
                    let sheet = component.stylesheet_id.as_ref().and_then(|s| doc.stylesheets.remove(s));
                    if sheet.is_some() {
                        sync_stylesheet_order(&mut doc);
                    }
                    doc.components.remove(id);
                    for snap in snaps {
                        inverse.push(Operation::InstanceRestore { instance: snap });
                    }
                    inverse.push(Operation::ComponentDefine { component, template: removed, stylesheet: sheet });
                }
                Operation::ComponentSetProgram { id, program } => {
                    if let Some(next) = program {
                        next.validate().map_err(comp)?;
                    }
                    let component = doc.components.get_mut(id).ok_or_else(|| comp(format!("component {id} does not exist")))?;
                    let old = std::mem::replace(&mut component.program, program.clone());
                    inverse.push(Operation::ComponentSetProgram { id: id.clone(), program: old });
                    for user in doc.instances_of(id) {
                        doc.rerender_instance(&user, &mut changed).map_err(comp)?;
                    }
                }
                Operation::InstanceSetSource { instance_id, source } => {
                    if let Some(link) = source {
                        link.validate().map_err(comp)?;
                        if doc.instances.values().any(|other| other.id != *instance_id && other.source.as_ref().is_some_and(|s| s.same_usage(link))) {
                            return Err(comp("that source usage is already linked to a different instance"));
                        }
                    }
                    let instance = doc.instances.get_mut(instance_id).ok_or_else(|| comp(format!("instance {instance_id} does not exist")))?;
                    let previous = std::mem::replace(&mut instance.source, source.clone());
                    changed.insert(instance.root_id.clone());
                    inverse.push(Operation::InstanceSetSource { instance_id: instance_id.clone(), source: previous });
                }
                Operation::ComponentSetProps { id, props } => {
                    let component = doc.components.get(id).cloned().ok_or_else(|| comp(format!("component {id} does not exist")))?;
                    doc.check_props(&component, props).map_err(comp)?;
                    let old_slots: HashSet<String> = component.slot_targets().map(str::to_owned).collect();
                    let next = Component { props: props.clone(), ..component.clone() };
                    let new_slots: Vec<String> = next.slot_targets().filter(|t| !old_slots.contains(*t)).map(str::to_owned).collect();
                    doc.components.insert(id.clone(), next);
                    // Records keep stale values of removed props (undo restores the props), but
                    // a new slot's live content leaves the bindings: it is the instance's now.
                    let users = doc.instances_of(id);
                    let mut snaps = Vec::new();
                    for inst_id in &users {
                        if !new_slots.is_empty() {
                            let mut freed = HashSet::new();
                            let index = doc.index();
                            for target in &new_slots {
                                if let Some(live) = doc.bound_clone(inst_id, target) {
                                    freed.extend(doc.descendants(&index, &live));
                                }
                            }
                            if !freed.is_empty()
                                && let Some(rec) = doc.instances.get(inst_id).cloned()
                            {
                                snaps.push(rec);
                                components::unbind(&mut doc, inst_id, &freed);
                            }
                        }
                        doc.rerender_instance(inst_id, &mut changed).map_err(comp)?;
                    }
                    for snap in snaps {
                        inverse.push(Operation::InstanceRestore { instance: snap });
                    }
                    inverse.push(Operation::ComponentSetProps { id: id.clone(), props: component.props });
                }
                Operation::InstanceSetProps { instance_id, props } => {
                    let inst = doc.instances.get(instance_id).cloned().ok_or_else(|| comp(format!("instance {instance_id} does not exist")))?;
                    let component = doc.components.get(&inst.component_id).cloned().ok_or_else(|| comp(format!("component {} does not exist", inst.component_id)))?;
                    let mut previous = BTreeMap::new();
                    let mut values = inst.props.clone();
                    for (name, value) in props {
                        if let Some(v) = value {
                            component.check_value(name, v).map_err(comp)?;
                        } else if component.prop(name).is_none() && !values.contains_key(name) {
                            return Err(comp(format!("component \"{}\" has no prop `{name}`", component.name)));
                        }
                        previous.insert(name.clone(), values.get(name).cloned());
                        match value {
                            Some(v) => values.insert(name.clone(), v.clone()),
                            None => values.remove(name),
                        };
                    }
                    if let Some(rec) = doc.instances.get_mut(instance_id) {
                        rec.props = values;
                        for (live, target) in &inst.bindings {
                            if component.text_prop_for(target).is_some_and(|name| props.contains_key(name))
                                && let Some(value) = rec.overrides.remove(live)
                            {
                                inverse.push(Operation::InstanceSetOverride { instance_id: instance_id.clone(), id: live.clone(), value });
                            }
                        }
                    }
                    doc.rerender_instance(instance_id, &mut changed).map_err(comp)?;
                    for copy in doc.expanded_copies(&inst) {
                        doc.rerender_instance(&copy, &mut changed).map_err(comp)?;
                    }
                    inverse.push(Operation::InstanceSetProps { instance_id: instance_id.clone(), props: previous });
                }
                Operation::InstanceCreate { id, root_id, component_id, parent_id, order, props, slots } => {
                    if let Some(component) = doc.components.get(component_id) {
                        for (name, v) in props {
                            component.check_value(name, v).map_err(comp)?;
                        }
                        for name in slots.keys() {
                            if !matches!(component.prop(name).map(|p| &p.kind), Some(components::PropKind::Slot { .. })) {
                                return Err(comp(format!("component \"{}\" has no slot `{name}`", component.name)));
                            }
                        }
                    }
                    let component = doc.components.get(component_id).cloned().ok_or_else(|| comp(format!("component {component_id} does not exist")))?;
                    if doc.instances.len() >= components::MAX_INSTANCES {
                        return Err(comp("the document has too many instances"));
                    }
                    let record_id = id.clone().unwrap_or_else(|| stable_id("instance", tx, index));
                    if doc.instances.contains_key(&record_id) {
                        return Err(comp(format!("instance {record_id} already exists")));
                    }
                    let root_id = root_id.clone().unwrap_or_else(|| stable_id("element", tx, index));
                    if doc.nodes.contains_key(&root_id) {
                        return Err(ApplyError::NodeExists { id: root_id });
                    }
                    if let Some(p) = parent_id {
                        if !matches!(doc.nodes.get(p), Some(Node::Element(_))) {
                            return Err(ApplyError::BadParent { id: record_id.clone(), parent: p.clone(), reason: "the parent must be an element" });
                        }
                        if !doc.accepts_children(p) {
                            return Err(comp("an instance cannot go inside another instance's content outside its slots; edit that component's template instead"));
                        }
                    }
                    let template_root = component.template_root_ids.first().and_then(|r| doc.nodes.get(r)).and_then(Node::as_element).cloned().ok_or_else(|| comp(format!("component {} has no element template root", component.id)))?;
                    let owner = parent_id.as_deref().and_then(|p| doc.template_owner(p));
                    if let (Some(owner), Some(parent)) = (owner, parent_id) {
                        if doc.creates_cycle(&owner, &component.id) {
                            return Err(comp(format!("nesting \"{}\" there would make components contain each other", component.name)));
                        }
                        // A placeholder in the template, expanded in every instance of its owner.
                        let placeholder = Node::Element(crate::ElementNode {
                            id: root_id,
                            parent_id: Some(parent.clone()),
                            order: *order,
                            namespace: crate::Namespace::Html,
                            tag: template_root.tag.clone(),
                            attributes: Default::default(),
                            styles: Default::default(),
                        });
                        let pid = placeholder.id().to_owned();
                        doc.nodes.insert(pid.clone(), placeholder.clone());
                        changed.insert(pid.clone());
                        if !slots.is_empty() {
                            return Err(comp("an instance inside a component template takes no slot content; edit the slot's default content instead"));
                        }
                        let nested = Instance { id: record_id.clone(), component_id: component.id.clone(), root_id: pid.clone(), bindings: [(pid.clone(), template_root.id.clone())].into(), overrides: Default::default(), props: props.clone(), source: None, populated: false };
                        doc.instances.insert(record_id.clone(), nested.clone());
                        doc.rerender_instance(&record_id, &mut changed).map_err(comp)?;
                        let owners = if doc.in_slot_defaults(&pid) { Vec::new() } else { doc.materialized_instances(&owner) };
                        for outer in owners {
                            let live_parent = doc.bound_clone(&outer, parent).ok_or_else(|| comp(format!("instance {outer} is missing its template content")))?;
                            let mut clone = placeholder.clone();
                            let cid = doc.instances.get(&outer).map(|o| components::copy_id(&doc, &o.root_id, &placeholder)).ok_or_else(|| comp(format!("instance {outer} is missing")))?;
                            clone.set_id(cid.clone());
                            clone.set_place(Some(live_parent), *order);
                            doc.nodes.insert(cid.clone(), clone);
                            changed.insert(cid.clone());
                            if let Some(rec) = doc.instances.get_mut(&outer) {
                                rec.bindings.insert(cid.clone(), pid.clone());
                            }
                            components::expand_nested(&mut doc, &nested, &cid, &mut changed, 2).map_err(comp)?;
                        }
                    } else {
                        doc.nodes.insert(
                            root_id.clone(),
                            Node::Element(crate::ElementNode { id: root_id.clone(), parent_id: parent_id.clone(), order: *order, ..template_root.clone() }),
                        );
                        // Recorded first, so an instance inside it can't take its id.
                        doc.instances.insert(record_id.clone(), Instance { id: record_id.clone(), component_id: component.id.clone(), root_id: root_id.clone(), bindings: Default::default(), overrides: Default::default(), props: props.clone(), source: None, populated: false });
                        let mut bindings = std::collections::BTreeMap::new();
                        components::fill_instance(&mut doc, &component, &root_id, &mut bindings, &mut changed, 1).map_err(comp)?;
                        if let Some(record) = doc.instances.get_mut(&record_id) { record.bindings = bindings; }
                        doc.rerender_instance(&record_id, &mut changed).map_err(comp)?;
                        for (name, content) in slots {
                            fill_slot(&mut doc, &component, &record_id, name, content, &mut changed)?;
                        }
                    }
                    inverse.push(Operation::InstanceDelete { id: record_id });
                }
                Operation::InstanceDelete { id } => {
                    let record = doc.instances.get(id).ok_or_else(|| comp(format!("instance {id} does not exist")))?;
                    if doc.enclosing_instance(record).is_some() {
                        return Err(comp("a nested instance belongs to the enclosing component; edit its definition or detach the parent first"));
                    }
                    let root = record.root_id.clone();
                    for copy in doc.expanded_copies(record) {
                        if let Some(copy_root) = doc.instances.get(&copy).map(|i| i.root_id.clone()) {
                            remove_subtree(&mut doc, &copy_root, &mut inverse, &mut changed);
                        }
                    }
                    remove_subtree(&mut doc, &root, &mut inverse, &mut changed);
                }
                Operation::InstanceBindLayers { records, detach } => {
                    doc.bind_layers(records, *detach, &mut changed, &mut link_index).map_err(comp)?;
                    inverse.push(Operation::InstanceBindLayers { records: records.clone(), detach: !detach });
                }
                Operation::InstanceRelink { before, after } => {
                    if doc.instances.get(&before.id) != Some(before.as_ref()) {
                        return Err(comp("The instance changed. Review the matches again."));
                    }
                    // The inverse removes any style overrides synthesized during the forward swap.
                    if doc.relinked(before, &after.component_id).as_ref().ok() != Some(after.as_ref())
                        && doc.relinked(after, &before.component_id).as_ref().ok() != Some(before.as_ref())
                    {
                        return Err(comp("The templates or overrides changed. Review the matches again."));
                    }
                    changed.extend(before.bindings.keys().cloned());
                    doc.instances.insert(before.id.clone(), *after.clone());
                    inverse.push(Operation::InstanceRelink { before: after.clone(), after: before.clone() });
                }
                Operation::InstanceRestore { instance } => {
                    // An upsert: it repairs pruned records alongside the inserts that rebuild them.
                    doc.instances.insert(instance.id.clone(), instance.clone());
                }
                Operation::InstanceSetOverride { instance_id, id, value } => {
                    let inst = doc.instances.get(instance_id).cloned().ok_or_else(|| comp(format!("instance {instance_id} does not exist")))?;
                    if *id != inst.root_id && let Some(child) = doc.instance_rooted_at(id) {
                        return Err(comp(format!("set this override on nested instance `{}` instead of its parent", child.id)));
                    }
                    let template = inst.bindings.get(id).ok_or_else(|| comp(format!("node {id} is not bound in instance {instance_id}")))?;
                    let (Some(t), Some(live)) = (doc.nodes.get(template).cloned(), doc.nodes.get(id).cloned()) else {
                        return Err(ApplyError::MissingNode { id: id.clone(), op: "instance.setOverride" });
                    };
                    let previous = inst.overrides.get(id).cloned();
                    if previous.as_ref().is_some_and(|p| !p.same_kind(value)) {
                        return Err(comp(format!("node {id} already has a different kind of override; clear it first")));
                    }
                    let fits = matches!(
                        (&t, &live, value),
                        (Node::Text(_), Node::Text(_), Override::Text { .. }) | (Node::Element(_), Node::Element(_), Override::Attributes { .. } | Override::CustomProperties { .. })
                    );
                    if !fits {
                        return Err(comp(format!("a {} override does not fit node {id}", if matches!(value, Override::Text { .. }) { "text" } else { "style or attribute" })));
                    }
                    if let Override::Attributes { attributes, .. } = value {
                        check_attribute_patch(attributes)?;
                    }
                    if let Some(rec) = doc.instances.get_mut(instance_id) {
                        rec.overrides.insert(id.clone(), value.clone());
                    }
                    let rec = doc.instances.get(instance_id).cloned().ok_or_else(|| comp(format!("instance {instance_id} does not exist")))?;
                    if let Some(next) = doc.render_live(&rec, id).map_err(comp)? {
                        doc.nodes.insert(id.clone(), next);
                    }
                    changed.insert(id.clone());
                    for copy in doc.expanded_copies(&inst) {
                        doc.rerender_instance(&copy, &mut changed).map_err(comp)?;
                    }
                    inverse.push(match previous {
                        None => Operation::InstanceClearOverride { instance_id: instance_id.clone(), id: id.clone() },
                        Some(p) => Operation::InstanceSetOverride { instance_id: instance_id.clone(), id: id.clone(), value: p },
                    });
                }
                Operation::InstanceClearOverride { instance_id, id } => {
                    let inst = doc.instances.get(instance_id).cloned().ok_or_else(|| comp(format!("instance {instance_id} does not exist")))?;
                    let template = inst.bindings.get(id).ok_or_else(|| comp(format!("node {id} is not bound in instance {instance_id}")))?;
                    let previous = inst.overrides.get(id).cloned().ok_or_else(|| comp(format!("node {id} has no override to clear")))?;
                    if !(doc.nodes.contains_key(template) && doc.nodes.contains_key(id)) {
                        return Err(ApplyError::MissingNode { id: id.clone(), op: "instance.clearOverride" });
                    }
                    if let Some(rec) = doc.instances.get_mut(instance_id) {
                        rec.overrides.remove(id);
                    }
                    let rec = doc.instances.get(instance_id).cloned().ok_or_else(|| comp(format!("instance {instance_id} does not exist")))?;
                    if let Some(next) = doc.render_live(&rec, id).map_err(comp)? {
                        doc.nodes.insert(id.clone(), next);
                    }
                    changed.insert(id.clone());
                    for copy in doc.expanded_copies(&inst) {
                        doc.rerender_instance(&copy, &mut changed).map_err(comp)?;
                    }
                    inverse.push(Operation::InstanceSetOverride { instance_id: instance_id.clone(), id: id.clone(), value: previous });
                }
            }
            // Undo replays the inverse backwards, so states of layers this operation
            // removed are restored right after their nodes, before earlier operations.
            if !doc.metadata.layer_states.is_empty() {
                let mut removed = Vec::new();
                doc.metadata.layer_states.retain(|id, state| {
                    if doc.nodes.contains_key(id) { return true; }
                    removed.push(Operation::LayerSetState { id: id.clone(), state: *state });
                    false
                });
                inverse.splice(start..start, removed);
            }
            progress(index + 1, tx.operations.len());
        }

        *operation = None;
        if doc.nodes.len() > crate::MAX_NODES {
            return Err(ApplyError::TooManyNodes);
        }
        if doc.too_deep() {
            return Err(ApplyError::TooDeep);
        }
        if tx.operations.iter().any(|op| matches!(op, Operation::ComponentDefine { .. } | Operation::ComponentSetProgram { .. }
            | Operation::ComponentSetProps { .. } | Operation::NodeDelete { .. } | Operation::InstanceRestore { .. }
            | Operation::SubtreeRestore { .. } | Operation::InstanceDelete { .. }))
        {
            doc.check_code_components().map_err(comp)?;
        }
        if let Some(before) = locked { before.check_locks(&doc, &changed)?; }
        sync_roots(&mut doc);
        inverse.reverse();
        Ok(TransactionResult {
            document: doc,
            inverse: Transaction { figma: None, id: crate::new_id("tx"), label: format!("Undo {}", tx.label), operations: inverse },
            changed,
        })
    }
}

/// Whether a node placed under template element `parent` is a slot's default content
/// (copied into each new instance once, never bound).
pub(crate) fn slot_content_parent(doc: &Document, parent: &str) -> bool {
    let is_target = doc.template_owner(parent).and_then(|c| doc.components.get(&c)).is_some_and(|c| c.slot_targets().any(|t| t == parent));
    is_target || doc.populated_slot(parent) || doc.in_slot_defaults(parent)
}

/// Replaces slot `name`'s default content in instance `inst` with `content`.
fn fill_slot(doc: &mut Document, component: &Component, inst: &str, name: &str, content: &[Node], changed: &mut HashSet<NodeId>) -> Result<(), ApplyError> {
    let Some(components::PropKind::Slot { target }) = component.prop(name).map(|p| &p.kind) else {
        return Err(comp(format!("component \"{}\" has no slot `{name}`", component.name)));
    };
    let live = doc.bound_clone(inst, target).ok_or_else(|| comp(format!("instance {inst} is missing slot `{name}`")))?;
    let index = doc.index();
    let mut removed = HashSet::new();
    for old in index.children(&live).to_vec() {
        for id in components::subtree(doc, &old) {
            doc.nodes.remove(&id);
            changed.insert(id.clone());
            removed.insert(id);
        }
    }
    // Instances nested in the default content were made by this same create; undo deletes it.
    components::prune_records(doc, &removed);
    let ids: HashSet<&str> = content.iter().map(Node::id).collect();
    for (i, n) in content.iter().enumerate() {
        if doc.nodes.contains_key(n.id()) {
            return Err(ApplyError::NodeExists { id: n.id().into() });
        }
        check_layer(n)?;
        let mut n = n.clone();
        match n.parent_id().map(str::to_owned) {
            None => n.set_place(Some(live.clone()), if n.order() == 0.0 { i as f64 + 1.0 } else { n.order() }),
            Some(p) if ids.contains(p.as_str()) => {}
            Some(p) => return Err(comp(format!("slot content node {} names parent {p}, which is not in the slot content", n.id()))),
        }
        if doc.nodes.len() >= crate::MAX_NODES {
            return Err(ApplyError::TooManyNodes);
        }
        changed.insert(n.id().to_owned());
        doc.nodes.insert(n.id().to_owned(), n);
    }
    for n in content {
        if let Some(p) = n.parent_id()
            && matches!(doc.nodes.get(p), Some(Node::Text(_)))
        {
            return Err(ApplyError::BadParent { id: n.id().into(), parent: p.into(), reason: "text nodes hold no children" });
        }
    }
    Ok(())
}

/// Roots are the parentless nodes outside every component template.
fn sync_roots(doc: &mut Document) {
    // Only parentless nodes can be roots, so there is no need to walk the
    // ancestors of every layer to identify members of a component template.
    let templates: HashSet<&str> = doc.components.values().flat_map(|c| c.template_root_ids.iter().map(String::as_str)).collect();
    // Patches preserve identity, parents and order. If the UI or another
    // reader already indexed the tree, reuse its parentless nodes too.
    if let Some(roots) = doc.nodes.indexed_roots() {
        if templates.is_empty() {
            doc.roots.clone_from(roots);
        } else {
            doc.roots = roots.iter().filter(|id| !templates.contains(id.as_str())).cloned().collect();
        }
        return;
    }
    let mut roots: Vec<(f64, NodeId)> = doc
        .nodes
        .values()
        .filter(|n| n.parent_id().is_none() && !templates.contains(n.id()))
        .map(|n| (n.order(), n.id().to_owned()))
        .collect();
    roots.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    doc.roots = roots.into_iter().map(|(_, id)| id).collect();
}

fn sync_stylesheet_order(doc: &mut Document) {
    let mut sheets: Vec<(f64, String)> = doc.stylesheets.values().map(|s| (s.order, s.id.clone())).collect();
    sheets.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    doc.stylesheet_order = sheets.into_iter().map(|(_, id)| id).collect();
}

fn sync_rule_order(sheet: &mut StyleSheet) {
    let mut rules: Vec<(f64, String)> = sheet.rules.values().map(|r| (r.order, r.id.clone())).collect();
    rules.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    sheet.rule_order = rules.into_iter().map(|(_, id)| id).collect();
}

impl Document {
    /// Re-derives `roots`, `stylesheetOrder` and each `ruleOrder` from `order` fields.
    pub fn sync_orders(&mut self) {
        sync_roots(self);
        sync_stylesheet_order(self);
        for sheet in self.stylesheets.values_mut() {
            sync_rule_order(sheet);
        }
    }
}
