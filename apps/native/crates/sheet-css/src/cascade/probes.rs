//! Resolve several interaction states against one selector tree. A motion
//! inspector can ask about every button in a list without styling the whole
//! list once per button.

use super::{Capture, ContainerSizes, Document, Env, LiveInput, NodeId, Shape, Sheets, StyleRows, StyledTree};
use crate::selector::Pseudo;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

pub(super) type Observe<'a> = dyn FnMut(&str, InputSet, &str) + 'a;

/// Simultaneous input requirements of one selector compound. Two separate
/// selectors on the same element keep separate sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InputSet(u8);

impl From<LiveInput> for InputSet {
    fn from(input: LiveInput) -> Self { Self(1 << input as u8) }
}

impl InputSet {
    pub(super) fn of(pseudos: &[Pseudo]) -> Option<Self> {
        let mut bits = 0;
        for pseudo in pseudos {
            let input = match pseudo {
                Pseudo::Hover => LiveInput::Hover,
                Pseudo::Active => LiveInput::Active,
                Pseudo::Focus => LiveInput::Focus,
                Pseudo::FocusVisible => LiveInput::FocusVisible,
                Pseudo::FocusWithin => LiveInput::FocusWithin,
                _ => continue,
            };
            bits |= Self::from(input).0;
        }
        (bits != 0).then_some(Self(bits))
    }

    pub fn contains(self, input: LiveInput) -> bool { self.0 & Self::from(input).0 != 0 }

    pub fn is_subset(self, other: Self) -> bool { self.0 & other.0 == self.0 }

    pub fn iter(self) -> impl Iterator<Item = LiveInput> {
        use LiveInput::*;
        [Hover, Active, Focus, FocusVisible, FocusWithin].into_iter().filter(move |&input| self.contains(input))
    }
}

pub struct StyleProbes<'a> {
    doc: &'a Document,
    env: Env,
    sizes: &'a ContainerSizes,
    sheets: Arc<Sheets>,
    shape: Shape<'a>,
    tree: StyledTree,
    pub declarations: HashMap<NodeId, BTreeMap<String, String>>,
    pub inputs: HashMap<NodeId, HashMap<InputSet, HashSet<NodeId>>>,
}

impl<'a> StyleProbes<'a> {
    pub fn new(doc: &'a Document, roots: &[NodeId], env: Env, sizes: &'a ContainerSizes, ids: &HashSet<NodeId>) -> Self {
        let sheets = Sheets::compile_cached(doc, env.viewport);
        let mut declarations = HashMap::new();
        let mut inputs = HashMap::<NodeId, HashMap<InputSet, HashSet<NodeId>>>::new();
        let mut observe = |source: &str, group: InputSet, subject: &str| {
            inputs.entry(source.to_owned()).or_default().entry(group).or_default().insert(subject.to_owned());
        };
        let (tree, mut shape) = StyledTree::cascade(doc, roots, None, env, &sheets, sizes, Default::default(),
            Some(Capture::new(ids, &mut declarations)), Some(&mut observe));
        shape.observed = None;
        Self { doc, env, sizes, sheets, shape, tree, declarations, inputs }
    }

    pub fn position(&self, id: &str) -> Option<usize> {
        self.tree.by_id.get(id).copied()
    }

    /// Activate just this source. Inheritance and container queries need the
    /// targets' ancestor paths. Sibling combinators and positional selectors
    /// still see the complete shape and the real input path through it.
    pub fn probe(&mut self, source: &str, inputs: InputSet, ids: &HashSet<NodeId>) -> HashMap<NodeId, BTreeMap<String, String>> {
        let mut values = HashMap::new();
        let Some(source) = self.position(source) else { return values };
        let mut positions = Vec::new();
        for id in ids {
            let mut at = self.position(id);
            while let Some(i) = at {
                positions.push(i);
                at = self.shape.parent[i];
            }
        }
        positions.sort_unstable();
        positions.dedup();
        let order = positions.iter().map(|&i| {
            let node = self.tree.nodes[i].node_id().and_then(|id| self.doc.nodes.get(id));
            let parent = self.shape.parent[i].and_then(|p| positions.binary_search(&p).ok());
            (node, parent)
        }).collect();
        let rows = StyleRows { order, children: Vec::new(), positions, sibling_selectors: self.tree.sibling_selectors };
        self.set_inputs(source, inputs, true);
        StyledTree::resolve(self.doc, self.env, &self.sheets, self.sizes, &self.shape, rows,
            Some(Capture::new(ids, &mut values)), None);
        self.set_inputs(source, inputs, false);
        values
    }

    fn set_inputs(&mut self, source: usize, inputs: InputSet, on: bool) {
        let focus = inputs.contains(LiveInput::Focus) || inputs.contains(LiveInput::FocusVisible) || inputs.contains(LiveInput::FocusWithin);
        self.shape.focus = (on && focus).then_some(source);
        self.shape.focus_visible = on && inputs.contains(LiveInput::FocusVisible);
        let mut at = Some(source);
        while let Some(i) = at {
            self.shape.hovered[i] = on && inputs.contains(LiveInput::Hover);
            self.shape.active[i] = on && inputs.contains(LiveInput::Active);
            self.shape.focus_path[i] = on && focus;
            at = self.shape.parent[i];
        }
    }
}
