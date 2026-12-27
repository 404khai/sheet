use std::collections::{BTreeMap, HashSet};

use super::{Import, Plan, compile, compiler::{Blueprint, Call}};
use crate::{Component, Document, Instance, Node, Operation, Override, PropKind, Transaction, clipboard::Layers, ops::NodePatch};

fn delta<T: Clone + PartialEq>(before: &impl crate::key::PropertyMap<T>, after: &impl crate::key::PropertyMap<T>) -> BTreeMap<String, Option<T>> {
    let mut out = BTreeMap::new();
    for name in before.names().into_iter().chain(after.names()) {
        if out.contains_key(&name) {
            continue;
        }
        if before.get_prop(&name) != after.get_prop(&name) {
            out.insert(name.clone(), after.get_prop(&name).cloned());
        }
    }
    out
}

fn prop_delta(before: &crate::Props, after: &crate::Props) -> crate::PropsPatch {
    let mut out = crate::PropsPatch::new();
    for (key, value) in before.iter() {
        if after.get(key.as_str()) != Some(value) {
            out.insert(key.clone(), after.get(key.as_str()).cloned());
        }
    }
    for (key, value) in after.iter() {
        if !before.contains_key(key.as_str()) {
            out.insert(key.clone(), Some(value.clone()));
        }
    }
    out
}

fn patch_node(before: &Node, after: &Node) -> Result<Option<NodePatch>, String> {
    match (before, after) {
        (Node::Text(a), Node::Text(b)) => Ok((a.text != b.text).then(|| NodePatch::Text { text: b.text.clone() })),
        (Node::Element(a), Node::Element(b)) if a.namespace == b.namespace => {
            let tag = (a.tag != b.tag).then(|| b.tag.clone());
            let mut attributes = delta(&a.attributes, &b.attributes);
            attributes.retain(|k, _| !k.starts_with("data-sheet") && k != crate::NAME_ATTRIBUTE);
            let styles = prop_delta(&a.styles, &b.styles);
            Ok((tag.is_some() || !attributes.is_empty() || !styles.is_empty()).then_some(NodePatch::Element { tag, attributes, styles }))
        }
        _ => Err(format!("Part `{}` changed layer kind. Give the replacement a new key.", before.id())),
    }
}

impl Call {
    fn create(&self, id: &str, parent: Option<String>, ops: &mut Vec<Operation>) {
        let slots = self.content.as_ref().map(|body| [("children".into(), body.nodes.clone())].into()).unwrap_or_default();
        let instance_id = format!("use-{id}");
        ops.push(Operation::InstanceCreate {
            id: Some(instance_id.clone()), root_id: Some(id.into()), component_id: self.component.clone(),
            parent_id: parent, order: self.order, props: self.props.clone(), slots,
        });
        if !self.styles.is_empty() {
            ops.push(Operation::InstanceSetOverride {
                instance_id, id: id.into(), value: Override::CustomProperties { properties: self.styles.clone() },
            });
        }
        if let Some(body) = &self.content {
            for (child, call) in &body.calls {
                call.create(child, Some(call.parent.clone()), ops);
            }
        }
    }

    fn materialize(&self, doc: &Document, id: &str) -> Result<Document, String> {
        let mut operations = Vec::new();
        if let Some(old) = doc.instance_rooted_at(id) {
            if let Some(owner) = doc.template_owner(id) {
                operations.push(Operation::ComponentSetProgram { id: owner, program: None });
            }
            operations.push(Operation::InstanceDelete { id: old.id.clone() });
        }
        self.create(id, None, &mut operations);
        doc.apply(&Transaction::new("Check nested component", operations)).map(|r| r.document).map_err(|e| e.to_string())
    }

    fn refresh_children(&self, doc: &Document, old: &Instance, ops: &mut Vec<Operation>) -> Result<(), String> {
        if self.content.is_none() && !old.populated { return Ok(()) }
        let Some(PropKind::Slot { target }) = doc.components[&self.component].prop("children").map(|p| &p.kind) else { return Ok(()) };
        if !old.populated {
            return Err("Give the nested call a new key before adding its first children. This protects edits to the old slot.".into());
        }
        let desired = self.materialize(doc, &old.root_id)?;
        let next = desired.instance_rooted_at(&old.root_id).ok_or("The nested component could not be created.")?;
        let before = doc.slot_digests(old)?;
        if before.get("children") == desired.slot_digests(next)?.get("children") { return Ok(()) }
        let next_slot = desired.bound_clone(&next.id, target).ok_or("The nested call has no children slot.")?;
        let defaults = Layers::capture(&desired, desired.index().children(&next_slot));
        let index = doc.index();
        for user in std::iter::once(old.id.clone()).chain(doc.expanded_copies(old)) {
            let current = &doc.instances[&user];
            let slot = doc.bound_clone(&user, target).ok_or("A nested instance lost its children slot.")?;
            if doc.slot_digests(current)?.get("children") != before.get("children")
                || doc.descendants(&index, &slot).iter().any(|id| doc.instance_rooted_at(id).is_some_and(|i| i.source.is_some()))
            {
                continue;
            }
            for id in index.children(&slot) {
                ops.push(match doc.instance_rooted_at(id) {
                    Some(i) => Operation::InstanceDelete { id: i.id.clone() },
                    None => Operation::NodeDelete { id: id.clone() },
                });
            }
            if !defaults.is_empty() {
                let mut layers = defaults.fresh_copy()?;
                for node in &mut layers.nodes {
                    if node.parent_id() == Some(&next_slot) {
                        node.set_place(Some(slot.clone()), node.order());
                    }
                }
                ops.push(layers.into_operation());
            }
        }
        Ok(())
    }
}

impl Blueprint {
    fn calls(&self, doc: &Document, ops: &mut Vec<Operation>) -> Result<(), String> {
        for (id, call) in &self.calls {
            if let Some(old) = doc.instance_rooted_at(id) {
                if old.component_id != call.component {
                    return Err(format!("Nested part `{id}` changed component. Use a new key so overrides cannot move to the wrong component."));
                }
                let props = delta(&old.props, &call.props);
                if !props.is_empty() {
                    ops.push(Operation::InstanceSetProps { instance_id: old.id.clone(), props });
                }
                let style = (!call.styles.is_empty()).then(|| Override::CustomProperties { properties: call.styles.clone() });
                if old.overrides.get(id) != style.as_ref() {
                    ops.push(match style {
                        Some(value) => Operation::InstanceSetOverride { instance_id: old.id.clone(), id: id.clone(), value },
                        None => Operation::InstanceClearOverride { instance_id: old.id.clone(), id: id.clone() },
                    });
                }
                call.refresh_children(doc, old, ops)?;
                let prev = &doc.nodes[id];
                if prev.parent_id() != Some(&call.parent) || prev.order() != call.order {
                    ops.push(Operation::NodeMove { id: id.clone(), parent_id: Some(call.parent.clone()), order: call.order });
                }
            } else if call.content.is_some() {
                let expanded = call.materialize(doc, id)?;
                let mut layers = Layers::capture(&expanded, std::slice::from_ref(id));
                layers.nodes[0].set_place(Some(call.parent.clone()), call.order);
                ops.push(layers.into_operation());
            } else {
                call.create(id, Some(call.parent.clone()), ops);
            }
        }
        Ok(())
    }

    fn refresh(&self, doc: &Document, old: &Component) -> Result<Vec<Operation>, String> {
        let id = &old.id;
        let previous = doc.component_parts(&old.template_root_ids[0]);
        let retained: HashSet<&str> = self.nodes.iter().map(Node::id).chain(self.calls.keys().map(String::as_str)).collect();
        let removed: HashSet<&str> = previous.iter().map(String::as_str).filter(|k| !retained.contains(k)).collect();
        let mut ops = Vec::new();
        for inst in doc.instances.values().filter(|i| i.component_id == *id) {
            for (name, value) in &inst.props {
                self.component.check_value(name, value).map_err(|e| format!("Can't refresh: instance `{}` would lose a value. {e}. Migrate it first.", inst.id))?;
            }
            for (live, template) in &inst.bindings {
                if (removed.contains(template.as_str()) || self.ambiguous.contains(template)) && (inst.overrides.contains_key(live)
                    || doc.instance_rooted_at(live).is_some_and(|i| {
                        !i.props.is_empty() || !i.overrides.is_empty() || i.source.is_some() || doc.has_local_slots(i)
                            || doc.descendants(&doc.index(), live).iter().any(|child| doc.instance_rooted_at(child)
                                .is_some_and(|c| c.source.is_some() || !c.props.is_empty() || !c.overrides.is_empty()))
                    }))
                {
                    return Err(format!("Part `{template}` has edits in instance `{}`. Keep a stable key on repeated parts or move the edits before refreshing.", inst.id));
                }
            }
            for p in &old.props {
                if let PropKind::Slot { target } = &p.kind
                    && !self.component.slot_targets().any(|s| s == target)
                    && let Some(slot) = doc.bound_clone(&inst.id, target)
                    && !doc.index().children(&slot).is_empty()
                {
                    return Err(format!("Slot `{}` still has layers in instance `{}`. Move the contents before removing it.", p.name, inst.id));
                }
            }
        }
        if let Some(sheet) = &self.sheet && doc.stylesheets.get(&sheet.id) != Some(sheet) {
            if doc.stylesheets.contains_key(&sheet.id) {
                ops.push(Operation::StylesheetDelete { id: sheet.id.clone() });
            }
            ops.push(Operation::StylesheetInsert { stylesheet: sheet.clone() });
        }
        for node in &self.nodes {
            let key = node.id();
            if let Some(before) = doc.nodes.get(key) {
                if doc.template_owner(key).as_ref() != Some(id) || doc.instance_rooted_at(key).is_some() {
                    return Err(format!("`{key}` already refers to another layer. Use a distinct key."));
                }
                if let Some(patch) = patch_node(before, node)? {
                    ops.push(Operation::NodePatch { id: key.into(), patch });
                }
                if before.parent_id() != node.parent_id() || before.order() != node.order() {
                    ops.push(Operation::NodeMove { id: key.into(), parent_id: node.parent_id().map(str::to_owned), order: node.order() });
                }
            } else {
                ops.push(Operation::NodeInsert { node: node.clone() });
            }
        }
        self.calls(doc, &mut ops)?;
        if self.component.props != old.props {
            ops.push(Operation::ComponentSetProps { id: id.clone(), props: self.component.props.clone() });
        }
        ops.push(Operation::ComponentSetProgram { id: id.clone(), program: self.component.program.clone() });
        for key in &previous {
            if !removed.contains(key.as_str()) || doc.nodes[key].parent_id().is_some_and(|p| removed.contains(p)) {
                continue;
            }
            ops.push(match doc.instance_rooted_at(key) {
                Some(nested) => Operation::InstanceDelete { id: nested.id.clone() },
                None => Operation::NodeDelete { id: key.clone() },
            });
        }
        Ok(ops)
    }
}

impl Document {
    pub fn import_component(&self, input: &Import) -> Result<Plan, String> {
        let mut linked = self.components.values().filter(|c| c.source().is_some_and(|s| {
            input.path.as_ref() == Some(&s.path) && input.repository == s.repository && s.symbol == input.symbol
        }));
        let found = linked.next();
        if linked.next().is_some() {
            return Err("Multiple components claim this source. Resolve the duplicate links before importing.".into());
        }
        let existing = if let Some(id) = &input.component_id {
            let component = self.components.get(id).ok_or_else(|| format!("No component `{id}`. Omit componentId to create a new one."))?;
            if found.is_some_and(|c| c.id != *id) || (component.source().is_some() && found.is_none()) {
                return Err("The supplied component ID and source link don't match. Check the repository, path and symbol.".into());
            }
            if component.source().is_none() && (component.program.is_none() || input.path.is_some()) && (input.path.is_none()
                || input.reviewed_baseline.as_deref() != Some(&self.component_fingerprint(component)?))
            {
                return Err("For an existing canvas component, review getComponent, then pass its baseline as reviewedBaseline with the matching source path.".into());
            }
            Some(component)
        } else {
            found
        };
        let id = existing.map_or_else(|| crate::new_id("component"), |c| c.id.clone());
        let mut request = input.clone();
        if let Some(link) = existing.and_then(Component::source) {
            if request.dependencies.is_empty() { request.dependencies.clone_from(&link.dependencies) }
            if request.defaults.is_empty() { request.defaults.clone_from(&link.defaults) }
            if request.options.is_empty() { request.options.clone_from(&link.options) }
        }
        let next = compile(self, &request, &id)?;
        let source_revision = next.component.source().map(|s| s.revision.clone());
        if let Some(old) = existing && let Some(link) = old.source() {
            if source_revision.as_ref() != Some(&link.revision) && input.base_revision.as_ref() != Some(&link.revision) {
                return Err(format!("Source changed. Compare the file with the last synced revision `{}` and supply that baseRevision to refresh.", link.revision));
            }
            let actual = self.component_fingerprint(old)?;
            if actual != link.baseline && input.reviewed_baseline.as_ref() != Some(&actual) {
                return Err("The main component has local edits. Review its code with getComponent before refreshing; preserve these edits in the source first.".into());
            }
        }
        let mut operations = if let Some(old) = existing {
            next.refresh(self, old)?
        } else {
            let mut ops = vec![Operation::ComponentDefine { component: next.component.clone(), template: next.nodes.clone(), stylesheet: next.sheet.clone() }];
            next.calls(self, &mut ops)?;
            ops
        };
        let preview = self.apply(&Transaction::new("Check component", operations.clone())).map_err(|e| e.to_string())?.document;
        let component = &preview.components[&id];
        let baseline = preview.component_fingerprint(component)?;
        if let Some(old) = existing
            && self.component_fingerprint(old)? == baseline
            && old.source().map(|s| &s.revision) == source_revision.as_ref()
        {
            operations.clear();
        }
        for op in &mut operations {
            let program = match op {
                Operation::ComponentDefine { component, .. } => &mut component.program,
                Operation::ComponentSetProgram { program, .. } => program,
                _ => continue,
            };
            if let Some(source) = program.as_mut().and_then(|p| p.source.as_mut()) {
                source.baseline = baseline.clone();
            }
        }
        Ok(Plan { component_id: id, operations, source_revision })
    }
}
