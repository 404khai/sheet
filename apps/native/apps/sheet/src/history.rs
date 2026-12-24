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

    /// Rebases a step that sits below newer local steps on the stack, deferring move-cycle
    /// checks until replay because undoing a newer step can break a temporary cycle.
    pub fn rebase_stacked(&mut self, before: &Document, after: &Document) {
        if let Self::Edit(tx) = self
            && !can_rebase_inner(tx, before, after, false)
        {
            *self = Self::Superseded;
        }
    }
}

/// Whether `doc` lets `id` go inside `parent` (`None` is the page's top level).
fn can_hold(doc: &Document, parent: Option<&str>, id: &str, check_cycle: bool) -> bool {
    let Some(parent) = parent else { return true };
    if doc.element(parent).is_none() || !doc.accepts_children(parent) {
        return false;
    }
    if !check_cycle {
        return true;
    }
    let mut above = Some(parent);
    while let Some(at) = above {
        if at == id {
            return false;
        }
        above = doc.nodes.get(at).and_then(Node::parent_id);
    }
    true
}

/// Whether the outside edits left `id` its destination. One that was already unavailable is
/// not their doing: an earlier operation, or a newer step on the stack, restores it first.
fn keeps_destination(before: &Document, after: &Document, parent: Option<&str>, id: &str, check_cycle: bool) -> bool {
    can_hold(after, parent, id, check_cycle) || !can_hold(before, parent, id, check_cycle)
}

/// Compare just the fields that would be replaced, and where layers would go. This runs on
/// external writes, never on every pointer preview, and retains no copies of previous documents.
pub fn can_rebase(tx: &Transaction, before: &Document, after: &Document) -> bool {
    can_rebase_inner(tx, before, after, true)
}

fn can_rebase_inner(tx: &Transaction, before: &Document, after: &Document, check_cycle: bool) -> bool {
    for op in &tx.operations {
        let unchanged = match op {
            Operation::NodePatch { id, patch: NodePatch::Text { .. } } => {
                match (before.nodes.get(id), after.nodes.get(id)) {
                    (None, None) => true,
                    (Some(Node::Text(a)), Some(Node::Text(b))) => a.text == b.text,
                    _ => false,
                }
            }
            Operation::NodePatch { id, patch: NodePatch::Element { tag, styles, attributes } } => {
                match (before.nodes.get(id), after.nodes.get(id)) {
                    (None, None) => true,
                    (Some(Node::Element(a)), Some(Node::Element(b))) => {
                        (tag.is_none() || a.tag == b.tag)
                            && styles.keys().all(|k| a.styles.get(k.as_str()) == b.styles.get(k.as_str()))
                            && attributes.keys().all(|k| a.attributes.get(k.as_str()) == b.attributes.get(k.as_str()))
                    }
                    _ => false,
                }
            }
            Operation::NodeMove { id, parent_id, .. } => {
                match (before.nodes.get(id), after.nodes.get(id)) {
                    (None, None) => keeps_destination(before, after, parent_id.as_deref(), id, check_cycle),
                    (Some(a), Some(b)) => {
                        a.parent_id() == b.parent_id()
                            && a.order() == b.order()
                            && keeps_destination(before, after, parent_id.as_deref(), id, check_cycle)
                    }
                    _ => false,
                }
            }
            Operation::NodeInsert { node } => {
                before.nodes.get(node.id()) == after.nodes.get(node.id())
                    && keeps_destination(before, after, node.parent_id(), node.id(), check_cycle)
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::{ElementNode, Instance, Namespace, TextNode};

    fn element(id: &str, parent: Option<&str>) -> Operation {
        Operation::NodeInsert { node: Node::Element(ElementNode {
            id: id.into(), parent_id: parent.map(str::to_owned), order: 1.0, namespace: Namespace::Html,
            tag: "div".into(), attributes: Default::default(), styles: Default::default(),
        }) }
    }

    fn put(id: &str, parent: &str) -> Operation {
        Operation::NodeMove { id: id.into(), parent_id: Some(parent.into()), order: 1.0 }
    }

    fn delete(id: &str) -> Operation {
        Operation::NodeDelete { id: id.into() }
    }

    /// The document after `operations`, and the step that undoes them.
    fn edit(doc: &Document, operations: Vec<Operation>) -> (Document, Transaction) {
        let result = doc.apply(&Transaction::new("Edit", operations)).expect("edit");
        (result.document, result.inverse)
    }

    /// Two frames, with a card in the first.
    fn board() -> Document {
        edit(&Document::empty("design", "Board", 0.0), vec![element("home", None), element("away", None), element("card", Some("home"))]).0
    }

    #[test]
    fn undo_is_superseded_when_another_client_deletes_the_parent_it_returns_a_layer_to() {
        for (local, label) in [(delete("card"), "node.insert"), (put("card", "away"), "node.move")] {
            let (before, undo) = edit(&board(), vec![local]);
            let (after, _) = edit(&before, vec![delete("home")]);
            assert!(after.apply(&undo).is_err(), "{label} has nowhere to go");
            assert!(!can_rebase(&undo, &before, &after), "{label} into a deleted parent");
        }
    }

    #[test]
    fn undo_is_superseded_when_the_parent_can_no_longer_hold_the_layer() {
        let text = Operation::NodeInsert { node: Node::Text(TextNode { id: "home".into(), parent_id: None, order: 1.0, text: "Home".into() }) };
        for local in [delete("card"), put("card", "away")] {
            let (before, undo) = edit(&board(), vec![local]);
            let (after, _) = edit(&before, vec![delete("home"), text.clone()]);
            assert!(!can_rebase(&undo, &before, &after), "text holds no layers");
            // The other client made the destination part of a component instance.
            let mut after = before.clone();
            after.instances.insert("usage".into(), Instance {
                id: "usage".into(), component_id: "panel".into(), root_id: "home".into(),
                bindings: [("home".into(), "template".into())].into(), overrides: Default::default(),
                props: Default::default(), source: None, populated: false,
            });
            assert!(matches!(after.apply(&undo), Err(sheet_model::ApplyError::BoundToComponent { .. })));
            assert!(!can_rebase(&undo, &before, &after), "an instance's own layers hold no others");
        }
        // The other client put the destination inside the layer that would move into it.
        let (before, undo) = edit(&board(), vec![put("card", "away")]);
        let (after, _) = edit(&before, vec![put("home", "card")]);
        assert!(after.apply(&undo).is_err());
        assert!(!can_rebase(&undo, &before, &after), "a layer cannot move inside itself");
    }

    #[test]
    fn unrelated_edits_keep_undo_steps_whose_parent_local_history_restores() {
        let unrelated = || vec![Operation::PageSetName { name: Some("Agent".into()) }];
        // One step restores the frame, then the card inside it.
        let (before, undo) = edit(&board(), vec![delete("home")]);
        let (after, _) = edit(&before, unrelated());
        assert!(can_rebase(&undo, &before, &after));
        // The newest step restores the frame that the older step's card needs.
        let (without_card, older) = edit(&board(), vec![delete("card")]);
        let (before, newest) = edit(&without_card, vec![delete("home")]);
        let (after, _) = edit(&before, unrelated());
        assert!(can_rebase(&newest, &before, &after) && can_rebase(&older, &before, &after));
        let (restored, _) = edit(&after, newest.operations);
        assert!(edit(&restored, older.operations).0.nodes.contains_key("card"));
    }

    #[test]
    fn older_edits_to_locally_deleted_layers_survive_unrelated_external_edits() {
        let doc = edit(&board(), vec![Operation::NodeInsert {
            node: Node::Text(TextNode { id: "title".into(), parent_id: Some("card".into()), order: 1.0, text: "Old".into() }),
        }]).0;
        let (edited, undo_text) = edit(&doc, vec![Operation::NodePatch {
            id: "title".into(),
            patch: NodePatch::Text { text: "New".into() },
        }]);
        let (before, undo_delete) = edit(&edited, vec![delete("home")]);
        let (after, _) = edit(&before, vec![Operation::PageSetName { name: Some("Agent".into()) }]);
        assert!(can_rebase(&undo_delete, &before, &after));
        assert!(can_rebase(&undo_text, &before, &after));
        let (restored, _) = edit(&after, undo_delete.operations);
        let (reverted, _) = edit(&restored, undo_text.operations);
        assert!(matches!(reverted.nodes.get("title"), Some(Node::Text(t)) if t.text == "Old"));
    }

    #[test]
    fn stacked_move_survives_temporary_cycle_broken_by_newer_undo_step() {
        let doc = edit(&board(), vec![element("box", None)]).0;
        // 1) Move card out of home to away.
        let (after_card, undo_card) = edit(&doc, vec![put("card", "away")]);
        // 2) Move box inside card.
        let (before, undo_box) = edit(&after_card, vec![put("box", "card")]);
        // External client moves home inside box, creating a temporary cycle for undo_card
        // (home -> box -> card) that disappears once undo_box moves box back to root.
        let (after, _) = edit(&before, vec![put("home", "box")]);
        let mut stack = [Step::Edit(undo_card), Step::Edit(undo_box)];
        stack[0].rebase_stacked(&before, &after);
        stack[1].rebase(&before, &after);
        let [Step::Edit(undo_card), Step::Edit(undo_box)] = stack else {
            panic!("neither move should be superseded while the newer undo breaks the cycle");
        };
        let (after_box_undo, _) = edit(&after, undo_box.operations);
        let (after_card_undo, _) = edit(&after_box_undo, undo_card.operations);
        assert_eq!(after_card_undo.nodes["card"].parent_id(), Some("home"));
    }
}
