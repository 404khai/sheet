//! The wire format is still a plain id → node object. Immutable revisions can
//! share node payloads and their ordered child index. Only a changed node needs
//! a private copy of its attributes, styles, text and image URLs.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};

use crate::{Index, Node, NodeId};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Nodes {
    entries: Arc<HashMap<NodeId, Arc<Node>>>,
    #[serde(skip)]
    index: OnceLock<Arc<Index>>,
}

impl PartialEq for Nodes {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl Nodes {
    pub fn shares_storage(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.entries, &other.entries)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn contains_key(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }
    pub fn get(&self, id: &str) -> Option<&Node> {
        self.entries.get(id).map(Arc::as_ref)
    }
    pub fn keys(&self) -> impl Iterator<Item = &NodeId> {
        self.entries.keys()
    }
    pub fn values(&self) -> impl Iterator<Item = &Node> {
        self.entries.values().map(Arc::as_ref)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&NodeId, &Node)> {
        self.entries.iter().map(|(id, node)| (id, node.as_ref()))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&NodeId, &mut Node)> {
        self.index.take();
        Arc::make_mut(&mut self.entries)
            .iter_mut()
            .map(|(id, node)| (id, Arc::make_mut(node)))
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Node> {
        self.index.take();
        self.content_mut(id)
    }

    /// Only for operations that cannot change id, parent or order.
    pub(super) fn content_mut(&mut self, id: &str) -> Option<&mut Node> {
        Arc::make_mut(&mut self.entries)
            .get_mut(id)
            .map(Arc::make_mut)
    }

    pub fn insert(&mut self, id: NodeId, node: Node) -> Option<Node> {
        self.index.take();
        Arc::make_mut(&mut self.entries)
            .insert(id, Arc::new(node))
            .map(Arc::unwrap_or_clone)
    }

    pub fn remove(&mut self, id: &str) -> Option<Node> {
        self.index.take();
        Arc::make_mut(&mut self.entries)
            .remove(id)
            .map(Arc::unwrap_or_clone)
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&NodeId, &Node) -> bool) {
        self.index.take();
        Arc::make_mut(&mut self.entries).retain(|id, node| keep(id, node));
    }

    pub(super) fn subset(&self, ids: impl IntoIterator<Item = NodeId>) -> Self {
        let entries = ids
            .into_iter()
            .filter_map(|id| self.entries.get(&id).map(|node| (id, node.clone())))
            .collect();
        Self {
            entries: Arc::new(entries),
            index: OnceLock::new(),
        }
    }

    pub(super) fn indexed_roots(&self) -> Option<&Vec<NodeId>> {
        self.index.get().map(|index| &index.roots)
    }

    pub(super) fn index(&self) -> Arc<Index> {
        self.index
            .get_or_init(|| {
                let mut raw_children: HashMap<NodeId, Vec<(f64, NodeId)>> = HashMap::new();
                let mut roots = Vec::new();
                for node in self.values() {
                    if let Some(parent) = node.parent_id() {
                        if let Some(list) = raw_children.get_mut(parent) {
                            list.push((node.order(), node.id().to_owned()));
                        } else {
                            raw_children.insert(parent.to_owned(), vec![(node.order(), node.id().to_owned())]);
                        }
                    } else {
                        roots.push((node.order(), node.id().to_owned()));
                    }
                }
                roots.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
                let roots = roots.into_iter().map(|(_, id)| id).collect();
                let mut children = HashMap::with_capacity(raw_children.len());
                for (parent, mut list) in raw_children {
                    if list.len() > 1 {
                        list.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
                    }
                    children.insert(parent, list.into_iter().map(|(_, id)| id).collect());
                }
                Arc::new(Index { roots, children, too_deep: OnceLock::new() })
            })
            .clone()
    }
}

impl<K: AsRef<str> + ?Sized> std::ops::Index<&K> for Nodes {
    type Output = Node;
    fn index(&self, id: &K) -> &Node {
        &self.entries[id.as_ref()]
    }
}
