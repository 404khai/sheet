//! The wire format is still a plain id → node object. Immutable revisions can
//! share node payloads and their ordered child index. Only a changed node needs
//! a private copy of its attributes, styles, text and image URLs.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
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

impl From<HashMap<NodeId, Arc<Node>>> for Nodes {
    fn from(entries: HashMap<NodeId, Arc<Node>>) -> Self {
        Self { entries: Arc::new(entries), index: OnceLock::new() }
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
                let nodes: Vec<&Node> = self.values().collect();
                let threads = crate::cores::threads(nodes.len(), 4096);
                // Deal children out by parent, so each thread groups and sorts whole families.
                let hasher = RandomState::new();
                let dealt = crate::cores::split(&nodes, threads, |run| {
                    let mut hands: Vec<Vec<&Node>> = vec![Vec::with_capacity(run.len() / threads + 1); threads];
                    let mut roots = Vec::new();
                    for &node in run {
                        match node.parent_id() {
                            Some(_) if threads == 1 => hands[0].push(node),
                            Some(parent) => hands[hasher.hash_one(parent) as usize % threads].push(node),
                            None => roots.push(node),
                        }
                    }
                    (hands, roots)
                });
                // Sort references while grouping. Only the final index needs
                // owned IDs, and a temporary pointer is much smaller than a
                // copy of the order and String for every layer.
                let ordered = |mut list: Vec<&Node>| -> Vec<NodeId> {
                    list.sort_unstable_by(|a, b| a.order().total_cmp(&b.order()).then_with(|| a.id().cmp(b.id())));
                    list.into_iter().map(|node| node.id().to_owned()).collect()
                };
                let hands: Vec<usize> = (0..threads).collect();
                let families = crate::cores::split(&hands, threads, |mine| {
                    let mut raw_children: HashMap<&str, Vec<&Node>> = HashMap::new();
                    for &node in mine.iter().flat_map(|&hand| dealt.iter().flat_map(move |(hands, _)| &hands[hand])) {
                        if let Some(parent) = node.parent_id() {
                            raw_children.entry(parent).or_default().push(node);
                        }
                    }
                    raw_children.into_iter().map(|(parent, list)| (parent.to_owned(), ordered(list))).collect::<Vec<_>>()
                });
                let roots = ordered(dealt.iter().flat_map(|(_, roots)| roots.iter().copied()).collect());
                let mut children = HashMap::with_capacity(families.iter().map(Vec::len).sum());
                children.extend(families.into_iter().flatten());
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
