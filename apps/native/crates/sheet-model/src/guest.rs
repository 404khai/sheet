//! What a page of the web version is sent: a design, then what changed in it.

use serde::{Deserialize, Serialize};

use crate::{Document, Node, NodeId};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Guest {
    pub name: String,
    pub color: usize,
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

/// One message to a page. Only what changed since the last one is present.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Update {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<Box<Document>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<Change>,
    /// Moves when a stored image changes, so one that was missing is asked for again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<Git>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guests: Option<Vec<Guest>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub you: Option<String>,
    /// Moves with every state sent, so the page knows which of its edits
    /// this one has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    /// The comments, grids and assets, as the library writes them.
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
