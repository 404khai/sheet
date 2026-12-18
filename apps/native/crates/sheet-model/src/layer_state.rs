use crate::{ApplyError, Document, Node, NodeId, Nodes, Operation};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LayerState {
    pub locked: bool,
    pub hidden: bool,
}

impl Document {
    pub fn layer_state(&self, id: &str) -> LayerState {
        self.metadata.layer_states.get(id).copied().unwrap_or_default()
    }

    fn state_owner(&self, nodes: &Nodes, id: &str, matches: impl Fn(LayerState) -> bool) -> Option<&str> {
        if self.metadata.layer_states.is_empty() { return None; }
        let mut at = Some(id);
        while let Some(id) = at {
            if let Some((key, state)) = self.metadata.layer_states.get_key_value(id) && matches(*state) {
                return Some(key);
            }
            at = nodes.get(id).and_then(Node::parent_id);
        }
        None
    }

    pub fn locked_by(&self, id: &str) -> Option<&str> {
        self.state_owner(&self.nodes, id, |s| s.locked)
    }

    pub fn hidden_by(&self, id: &str) -> Option<&str> {
        self.state_owner(&self.nodes, id, |s| s.hidden)
    }

    pub(crate) fn set_layer_state(&mut self, id: &NodeId, state: LayerState) -> Result<Operation, ApplyError> {
        if !self.nodes.contains_key(id) || self.is_page_node(id) {
            return Err(ApplyError::MissingNode { id: id.clone(), op: "layer.setState" });
        }
        let previous = if state == LayerState::default() {
            self.metadata.layer_states.remove(id)
        } else {
            self.metadata.layer_states.insert(id.clone(), state)
        };
        Ok(Operation::LayerSetState { id: id.clone(), state: previous.unwrap_or_default() })
    }

    pub(crate) fn check_locks(&self, next: &Document, changed: &HashSet<NodeId>) -> Result<(), ApplyError> {
        for id in changed {
            if self.nodes.get(id) != next.nodes.get(id)
                && let Some(owner) = self.locked_by(id).or_else(|| self.state_owner(&next.nodes, id, |s| s.locked))
            {
                return Err(ApplyError::Locked { id: owner.to_owned() });
            }
        }
        for (id, instance) in &self.instances {
            if next.instances.get(id) != Some(instance) && let Some(owner) = self.locked_by(&instance.root_id) {
                return Err(ApplyError::Locked { id: owner.to_owned() });
            }
        }
        Ok(())
    }

    pub fn check_merge_locks(&self, next: &Document) -> Result<(), ApplyError> {
        if !self.metadata.layer_states.values().any(|s| s.locked) { return Ok(()); }
        for (id, state) in &self.metadata.layer_states {
            if state.locked && !next.layer_state(id).locked { return Err(ApplyError::Locked { id: id.clone() }); }
        }
        let ids = self.nodes.keys().chain(next.nodes.keys()).filter(|id| self.nodes.get(id) != next.nodes.get(id)).cloned().collect();
        self.check_locks(next, &ids)
    }
}
