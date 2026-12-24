//! What a shared link sends a guest: the part of a document that draws, and what changed in it.
//! Hidden layers, component templates, interactions, export settings and code stay with the owner.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Document, Instance, Metadata, Node, NodeId};

const PRIVATE: [&str; 5] = [crate::interactions::ATTRIBUTE, crate::interactions::ID_ATTRIBUTE, crate::export_presets::ATTRIBUTE, "title", "alt"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Guest {
    pub name: String,
    pub color: usize,
}

/// Layers following the owner's pointer, and how far from where the document has them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub layers: Vec<NodeId>,
    pub by: [f32; 2],
}

/// Where the design stands in Git. All empty outside a repository.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Git {
    /// `None` when Git has no branch checked out.
    pub branch: Option<String>,
    pub uncommitted: bool,
    /// Commits that touched the design, newest first.
    pub commits: Vec<Commit>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Commit {
    pub id: String,
    pub subject: String,
    pub author: String,
    pub at_ms: i64,
}

/// One message to a guest. Only what changed since the last one is present.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Update {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<Box<Document>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<Change>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<Held>,
    /// The page to open first, sent with the document. Page 1 is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Moves when a stored image changes, so one that was missing is asked for again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<Git>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guests: Option<Vec<Guest>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub you: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// For a guest who edits: moves with every state sent, so they know which of their edits
    /// this one has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    /// For a guest who edits: the comments, grids and assets, as the library writes them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beside: Option<serde_json::Value>,
}

/// The difference between two documents.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<Node>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<NodeId>,
    /// Everything but the nodes, when any of it changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rest: Option<Box<Document>>,
}

impl Change {
    pub fn between(old: &Document, new: &Document) -> Option<Change> {
        let mut change = Change::default();
        if !old.nodes.shares_storage(&new.nodes) {
            change.nodes = new.nodes.iter().filter(|(id, node)| {
                old.nodes.get(id).is_none_or(|before| !std::ptr::eq(before, *node) && before != *node)
            }).map(|(_, node)| node.clone()).collect();
            change.gone = old.nodes.keys().filter(|id| !new.nodes.contains_key(id)).cloned().collect();
        }
        if old.name != new.name || old.roots != new.roots || old.metadata != new.metadata || old.instances != new.instances
            || old.components != new.components
            || old.stylesheet_order != new.stylesheet_order || old.stylesheets != new.stylesheets
        {
            // A projection keeps no state for the layers it leaves out, and this one leaves out all.
            change.rest = Some(Box::new(Document { metadata: new.metadata.clone(), ..new.project(new.roots.clone(), []) }));
        }
        (change != Change::default()).then_some(change)
    }

    pub fn apply(self, doc: &mut Document) {
        if let Some(rest) = self.rest {
            let nodes = std::mem::take(&mut doc.nodes);
            *doc = Document { nodes, ..*rest };
        }
        for id in &self.gone {
            doc.nodes.remove(id);
        }
        for node in self.nodes {
            // Keeping the child index lets an edit inside one frame redraw that frame alone.
            let stays = doc.nodes.get(node.id()).is_some_and(|b| b.parent_id() == node.parent_id() && b.order() == node.order());
            if stays && let Some(slot) = doc.nodes.content_mut(node.id()) {
                *slot = node;
            } else {
                doc.nodes.insert(node.id().to_owned(), node);
            }
        }
    }
}

impl Document {
    pub fn for_guests(&self) -> Document {
        let index = self.index();
        let mut keep = Vec::with_capacity(self.nodes.len());
        let hidden = |id: &str| self.layer_state(id).hidden;
        let roots: Vec<NodeId> = self.roots.iter().filter(|id| self.nodes.contains_key(id) && !hidden(id)).cloned().collect();
        let mut stack: Vec<&str> = roots.iter().map(String::as_str).collect();
        while let Some(id) = stack.pop() {
            keep.push(id.to_owned());
            stack.extend(index.children(id).iter().map(String::as_str).filter(|id| !hidden(id)));
        }
        let mut nodes = self.nodes.subset(keep);
        let private = |name: &str| PRIVATE.contains(&name) || name.starts_with("on");
        let marked: Vec<NodeId> = nodes.iter()
            .filter(|(_, n)| n.as_element().is_some_and(|e| e.attributes.keys().any(|k| private(k))))
            .map(|(id, _)| id.clone()).collect();
        for id in &marked {
            if let Some(Node::Element(e)) = nodes.content_mut(id) {
                e.attributes.retain(|k, _| !private(k));
            }
        }
        // The layer list marks instances; nothing else about them is drawn.
        let instances = self.instances.iter().filter(|(_, i)| nodes.contains_key(&i.root_id)).map(|(id, i)| (id.clone(), Instance {
            id: i.id.clone(), component_id: String::new(), root_id: i.root_id.clone(), bindings: BTreeMap::new(),
            overrides: BTreeMap::new(), props: BTreeMap::new(), source: None, populated: false,
        })).collect();
        Document {
            model: self.model.clone(), schema_version: self.schema_version, id: String::new(), name: self.name.clone(),
            nodes, roots, stylesheets: self.stylesheets.clone(), stylesheet_order: self.stylesheet_order.clone(),
            components: BTreeMap::new(), instances,
            metadata: Metadata {
                page: self.metadata.page, page_one_name: self.metadata.page_one_name.clone(),
                stage_colors: self.metadata.stage_colors.clone(), ..Metadata::default()
            },
        }
    }
}
