//! Undo must never replay an old value over a newer edit it didn't make.

mod components;

use sheet_model::{Document, Node, Operation, Transaction, ops::NodePatch};

/// Keep a marker so one press of Undo cannot silently skip to an earlier edit.
pub enum Step {
    Edit(Transaction, Option<crate::guides::PageChange>),
    /// An agent's edit. The steps below it are only safe once it is taken back.
    Agent(Transaction),
    Superseded,
}

impl Step {
    fn transaction(&self) -> Option<&Transaction> {
        match self {
            Self::Edit(tx, _) | Self::Agent(tx) => Some(tx),
            Self::Superseded => None,
        }
    }
}

/// Marks the steps that outside edits, from `before` to `after`, made unsafe to replay. Steps
/// below the top leave move-cycle checks until replay, because undoing a newer step can break
/// a temporary cycle.
pub fn rebase(stack: &mut [Step], before: &Document, after: &Document) {
    let top = stack.len().saturating_sub(1);
    let components = components::touched(before, after);
    let mut stale: Vec<bool> = stack.iter().enumerate()
        .map(|(i, step)| step.transaction().is_some_and(|tx| !can_rebase_inner(tx, before, after, i == top, components)))
        .collect();
    recheck(stack, &mut stale, before, after, components);
    for (step, stale) in stack.iter_mut().zip(stale) {
        if stale { *step = Step::Superseded; }
    }
}

/// Looks again at stale steps in the design they would replay on, with the newer steps taken
/// back. One that only needed those is kept.
///
/// An agent's edit that can't be taken back stays in the design, whole. An older step that
/// writes any of the same content would replace it, so that step is stale too.
fn recheck(stack: &[Step], stale: &mut [bool], before: &Document, after: &Document, components: bool) {
    let mut replaced = vec![false; stack.len()];
    let mut taken = TakenBack { from: [before, after], steps: Vec::new(), docs: [before.clone(), after.clone()] };
    for i in (0..stack.len()).rev() {
        if !stale[..=i].contains(&true) { return; }
        let Some(tx) = stack[i].transaction() else { continue };
        if stale[i] && !replaced[i] {
            let [before, after] = &taken.docs;
            stale[i] = !can_rebase_inner(tx, before, after, true, components);
        }
        if !stale[i] {
            taken.step(tx);
            continue;
        }
        if !matches!(stack[i], Step::Agent(_)) { continue; }
        let before = &taken.docs[0];
        let undone = before.apply(tx).map(|result| result.document);
        let components = undone.as_ref().is_ok_and(|undone| components::touched(before, undone));
        for (k, older) in stack[..i].iter().enumerate() {
            replaced[k] |= older.transaction().is_some_and(|tx| {
                undone.as_ref().map_or(true, |undone| !can_rebase_inner(tx, before, undone, false, components))
            });
            stale[k] |= replaced[k];
        }
    }
}

/// The design before and after an outside edit, with steps taken back in both. Each step
/// applies in place, so a long history copies a large design once.
struct TakenBack<'a> {
    from: [&'a Document; 2],
    steps: Vec<&'a Transaction>,
    docs: [Document; 2],
}

impl<'a> TakenBack<'a> {
    fn step(&mut self, tx: &'a Transaction) {
        let docs = std::mem::replace(&mut self.docs, [Document::empty("", "", 0.), Document::empty("", "", 0.)]);
        let applied = docs.map(|doc| doc.apply_owned(tx).ok().map(|result| result.document));
        if let [Some(before), Some(after)] = applied {
            self.steps.push(tx);
            self.docs = [before, after];
        } else {
            // A failed step loses its document, so take the others back again.
            self.docs = self.from.map(|from| self.steps.iter().fold(from.clone(), |doc, tx| {
                doc.apply(tx).map(|result| result.document).unwrap_or(doc)
            }));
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
    can_rebase_inner(tx, before, after, true, components::touched(before, after))
}

fn can_rebase_inner(tx: &Transaction, before: &Document, after: &Document, check_cycle: bool, components: bool) -> bool {
    if components && !components::kept(tx, before, after) { return false; }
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
            Operation::InstanceDelete { id } if components::stands_alone(before, id) => components::same_instance(before, after, id),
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
mod pairs;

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
        let mut stack = [Step::Edit(undo_card, None), Step::Edit(undo_box, None)];
        rebase(&mut stack, &before, &after);
        let [Step::Edit(undo_card, _), Step::Edit(undo_box, _)] = stack else {
            panic!("neither move should be superseded while the newer undo breaks the cycle");
        };
        let (after_box_undo, _) = edit(&after, undo_box.operations);
        let (after_card_undo, _) = edit(&after_box_undo, undo_card.operations);
        assert_eq!(after_card_undo.nodes["card"].parent_id(), Some("home"));
    }
}
