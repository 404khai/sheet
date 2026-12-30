//! What a step can undo of someone else's work on components without naming it: restoring
//! layers writes back whole instance records and copies of a template, and deleting a template
//! layer deletes its copies.

use std::collections::{BTreeSet, HashSet};

use sheet_model::{Document, Instance, Node, NodeId, Operation, PropDef, PropKind, Transaction, jsx::Program};

/// Whether an edit reached a component or an instance. Read once for a whole history.
pub fn touched(before: &Document, after: &Document) -> bool {
    if before.components.is_empty() && after.components.is_empty() { return false; }
    if before.components != after.components || before.instances != after.instances { return true; }
    if before.nodes.shares_storage(&after.nodes) { return false; }
    let roots: HashSet<&str> = before.instances.values().map(|i| i.root_id.as_str())
        .chain(before.components.values().flat_map(|c| c.template_root_ids.iter().map(String::as_str))).collect();
    let inside = |doc: &Document, id: &str| {
        let mut at = Some(id);
        while let Some(id) = at {
            if roots.contains(id) { return true; }
            at = doc.nodes.get(id).and_then(Node::parent_id);
        }
        false
    };
    let differs = |a: &Document, b: &Document| a.nodes.iter().any(|(id, node)| {
        b.nodes.get(id).is_none_or(|other| !std::ptr::eq(other, node) && other != node) && inside(a, id)
    });
    differs(before, after) || differs(after, before)
}

/// Whether taking `tx` back leaves alone what an outside edit did to components.
pub fn kept(tx: &Transaction, before: &Document, after: &Document) -> bool {
    let same_record = |id: &str| before.instances.get(id) == after.instances.get(id);
    let same_users = |component: &str| users(before, component) == users(after, component);
    let same_slots = |component: &str| slots(before, component) == slots(after, component);
    let same_template = |component: &str| template(before, component) == template(after, component);
    // An instance that is still here keeps its layers. One that isn't comes back as it was
    // drawn, so its template must not have changed.
    let restorable = |i: &Instance| same_record(&i.id) && (before.instances.contains_key(&i.id) || same_template(&i.component_id));
    tx.operations.iter().all(|op| match op {
        Operation::SubtreeRestore { previous: Some(layers), .. } => {
            let owner = layers.nodes.first().and_then(Node::parent_id).and_then(|parent| before.template_owner(parent));
            owner.is_none_or(|c| same_users(&c) && same_slots(&c)) && layers.instances.iter().all(restorable)
        }
        Operation::InstanceRestore { instance } => restorable(instance),
        // A slot's layers belong to each instance, so making or unmaking one moves them over.
        Operation::ComponentSetProps { id, props } if before.components.contains_key(id) && slots(before, id) != slot_targets(props) => {
            same_users(id) && same_template(id) && before.instances.values().filter(|i| i.component_id == *id)
                .all(|i| own_layers(before, &i.root_id) == own_layers(after, &i.root_id))
        }
        Operation::NodeDelete { id } => {
            before.template_owner(id).is_none_or(|c| same_slots(&c)) && deleted_with(before, id) == deleted_with(after, id)
        }
        _ => true,
    })
}

/// Whether `id` is an instance on the canvas, not part of another component.
pub fn stands_alone(doc: &Document, id: &str) -> bool {
    doc.instances.get(id).is_some_and(|i| !doc.instances.values().any(|outer| outer.id != i.id && outer.bindings.contains_key(&i.root_id)) && doc.template_owner(&i.root_id).is_none())
}

pub fn same_instance(before: &Document, after: &Document, id: &str) -> bool {
    let (Some(old), Some(new)) = (before.instances.get(id), after.instances.get(id)) else { return false };
    old == new && whole(before, &old.root_id) == whole(after, &old.root_id)
}

/// Every layer and instance at and under `root`.
fn whole<'a>(doc: &'a Document, root: &NodeId) -> (Vec<&'a Node>, Vec<&'a Instance>) {
    let ids = subtree(doc, root);
    let nodes = ids.iter().filter_map(|id| doc.nodes.get(id)).collect();
    let ids: HashSet<&NodeId> = ids.iter().collect();
    (nodes, doc.instances.values().filter(|i| ids.contains(&i.root_id)).collect())
}

fn subtree(doc: &Document, root: &NodeId) -> Vec<NodeId> {
    std::iter::once(root.clone()).chain(doc.descendants(&doc.index(), root)).collect()
}

fn users<'a>(doc: &'a Document, component: &str) -> BTreeSet<&'a str> {
    doc.instances.values().filter(|i| i.component_id == component).map(|i| i.id.as_str()).collect()
}

fn slots<'a>(doc: &'a Document, component: &str) -> BTreeSet<&'a str> {
    doc.components.get(component).map(|c| slot_targets(&c.props)).unwrap_or_default()
}

fn slot_targets(props: &[PropDef]) -> BTreeSet<&str> {
    props.iter().filter_map(|p| match &p.kind { PropKind::Slot { target } => Some(target.as_str()), _ => None }).collect()
}

/// What a component's instances are drawn from.
fn template<'a>(doc: &'a Document, component: &str) -> Option<(&'a [PropDef], Option<&'a Program>, Vec<&'a Node>)> {
    let component = doc.components.get(component)?;
    let nodes = component.template_root_ids.iter().flat_map(|root| subtree(doc, root)).filter_map(|id| doc.nodes.get(&id)).collect();
    Some((&component.props, component.program.as_deref(), nodes))
}

fn bound(doc: &Document) -> HashSet<&NodeId> {
    doc.instances.values().flat_map(|i| i.bindings.keys()).collect()
}

/// The layers under `root` that no component draws.
fn own_layers<'a>(doc: &'a Document, root: &NodeId) -> Vec<&'a Node> {
    let bound = bound(doc);
    subtree(doc, root).iter().filter(|id| !bound.contains(id)).filter_map(|id| doc.nodes.get(id)).collect()
}

/// What goes with layer `id` besides copies of a template: overrides, props and own layers.
type Deleted<'a> = (Vec<&'a Node>, Vec<(&'a NodeId, &'a sheet_model::Override)>, Vec<&'a Instance>);

fn deleted_with<'a>(doc: &'a Document, id: &NodeId) -> Deleted<'a> {
    let mut ids: HashSet<NodeId> = subtree(doc, id).into_iter().collect();
    if let Some(owner) = doc.template_owner(id) {
        for i in doc.instances.values().filter(|i| i.component_id == owner) {
            for (copy, _) in i.bindings.iter().filter(|(_, template)| *template == id) { ids.extend(subtree(doc, copy)); }
        }
    }
    let bound = bound(doc);
    let mut nodes: Vec<_> = ids.iter().filter(|id| !bound.contains(id)).filter_map(|id| doc.nodes.get(id)).collect();
    nodes.sort_by_key(|node| node.id());
    let overrides = doc.instances.values().flat_map(|i| &i.overrides).filter(|(id, _)| ids.contains(*id)).collect();
    // A new instance's copy of an inner one says nothing until someone sets a prop on it.
    let instances = doc.instances.values().filter(|i| ids.contains(&i.root_id) && !i.props.is_empty()).collect();
    (nodes, overrides, instances)
}
