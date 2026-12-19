//! Local undo must never replay an old value over a newer edit from another client.

use sheet_model::{Document, Node, Operation, Transaction, ops::NodePatch};

/// Keep a marker so one press of Undo cannot silently skip to an earlier edit.
pub enum Step {
    Edit(Transaction),
    Superseded,
}

impl Step {
    pub fn rebase(&mut self, before: &Document, after: &Document) {
        if let Self::Edit(tx) = self
            && !can_rebase(tx, before, after)
        {
            *self = Self::Superseded;
        }
    }
}

/// Compare just the fields that would be replaced. This runs on external writes,
/// never on every pointer preview, and retains no copies of previous documents.
pub fn can_rebase(tx: &Transaction, before: &Document, after: &Document) -> bool {
    for op in &tx.operations {
        let unchanged = match op {
            Operation::NodePatch { id, patch: NodePatch::Text { .. } } => {
                matches!((before.nodes.get(id), after.nodes.get(id)), (Some(Node::Text(a)), Some(Node::Text(b))) if a.text == b.text)
            }
            Operation::NodePatch { id, patch: NodePatch::Element { tag, styles, attributes } } => {
                let (Some(a), Some(b)) = (before.element(id), after.element(id)) else { return false };
                (tag.is_none() || a.tag == b.tag)
                    && styles.keys().all(|k| a.styles.get(k.as_str()) == b.styles.get(k.as_str()))
                    && attributes.keys().all(|k| a.attributes.get(k.as_str()) == b.attributes.get(k.as_str()))
            }
            Operation::NodeMove { id, .. } => {
                let (Some(a), Some(b)) = (before.nodes.get(id), after.nodes.get(id)) else { return false };
                a.parent_id() == b.parent_id() && a.order() == b.order()
            }
            Operation::NodeInsert { node } => before.nodes.get(node.id()) == after.nodes.get(node.id()),
            Operation::NodeDelete { id } => {
                let children = before.descendants(&before.index(), id);
                before.nodes.get(id) == after.nodes.get(id)
                    && children == after.descendants(&after.index(), id)
                    && children.iter().all(|k| before.nodes.get(k) == after.nodes.get(k))
            }
            // For compound operations the model already knows exactly what a
            // write replaces. Compare the inverse payloads, ignoring their ids.
            _ => {
                return match (before.apply(tx), after.apply(tx)) {
                    (Ok(a), Ok(b)) => a.inverse.operations == b.inverse.operations,
                    _ => false,
                };
            }
        };
        if !unchanged {
            return false;
        }
    }
    true
}
