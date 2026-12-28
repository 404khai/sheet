use std::collections::{BTreeMap, HashMap, HashSet};

use crate::components::{MAX_INSTANCES, MAX_NESTING};
use crate::{ApplyError, Document, Instance, Node, NodeId, Operation, Override, interactions};

mod placement;
#[cfg(test)]
mod tests;
pub use placement::{CopyInsets, CopyPlan, layer_style_operation};

#[derive(Clone, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Layers {
    pub nodes: Vec<Node>,
    pub instances: Vec<Instance>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", rename = "layerStates")]
    pub layer_states: BTreeMap<NodeId, crate::LayerState>,
}

impl Layers {
    pub(crate) fn restore(&self, doc: &mut Document, root: &str, changed: &mut HashSet<NodeId>) -> Result<(), ApplyError> {
        if self.nodes.first().is_none_or(|n| n.id() != root) {
            return Err(invalid("The saved layer group is missing its root"));
        }
        let mut restored = HashSet::new();
        for node in &self.nodes {
            if doc.nodes.contains_key(node.id()) {
                return Err(ApplyError::NodeExists { id: node.id().to_owned() });
            }
            if node.id() != root && node.parent_id().is_none_or(|p| !restored.contains(p))
                || node.parent_id().is_some_and(|p| doc.element(p).is_none())
            {
                return Err(invalid("Restore the original parent before restoring its children"));
            }
            restored.insert(node.id());
            changed.insert(node.id().to_owned());
            doc.nodes.insert(node.id().to_owned(), node.clone());
        }
        for instance in &self.instances {
            if !restored.contains(instance.root_id.as_str()) && !doc.instances.contains_key(&instance.id) {
                return Err(invalid("The instance that owned these layers no longer exists"));
            }
            doc.instances.insert(instance.id.clone(), instance.clone());
        }
        Ok(())
    }

    pub fn capture(doc: &Document, roots: &[NodeId]) -> Self {
        let index = doc.index();
        let nodes: Vec<_> = roots.iter().flat_map(|root| {
            std::iter::once(root.clone()).chain(doc.descendants(&index, root))
        }).filter_map(|id| doc.nodes.get(&id).cloned()).collect();
        let ids: HashSet<_> = nodes.iter().map(Node::id).collect();
        let instances = doc.instances.values().filter(|i| ids.contains(i.root_id.as_str())).cloned().collect();
        let layer_states = doc.metadata.layer_states.iter().filter(|(id, _)| ids.contains(id.as_str()))
            .map(|(id, state)| (id.clone(), *state)).collect();
        Self { nodes, instances, layer_states }
    }

    pub fn standalone(doc: &Document, roots: &[NodeId], detach: Option<&str>) -> Result<Self, String> {
        let mut layers = Self::capture(doc, roots);
        layers.instances.retain(|inst| Some(inst.id.as_str()) != detach);
        let included: HashSet<_> = layers.instances.iter().map(|i| i.id.clone()).collect();
        for child in &mut layers.instances {
            if let Some((parent, template)) = doc.enclosing_instance(child)
                && !included.contains(&parent.id)
            {
                child.props = doc.effective_props(child)?;
                child.inherit_overrides(template);
            }
        }
        Ok(layers)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn into_operation(self) -> Operation {
        Operation::SubtreeInsert { nodes: self.nodes, instances: self.instances }
    }

    pub fn fresh_copy(&self) -> Result<Self, String> {
        self.remap(&self.fresh_ids())
    }

    fn fresh_ids(&self) -> HashMap<NodeId, NodeId> {
        self.nodes.iter().map(|node| {
            (node.id().to_owned(), crate::new_id(if matches!(node, Node::Text(_)) { "text" } else { "element" }))
        }).collect()
    }

    pub(crate) fn remap(&self, ids: &HashMap<NodeId, NodeId>) -> Result<Self, String> {
        let mut instances = self.instances.iter().map(|inst| copy_instance(inst, ids)).collect::<Result<Vec<_>, _>>()?;
        let mut owners = HashMap::new();
        for (index, inst) in self.instances.iter().enumerate() {
            for id in inst.bindings.keys() {
                if id == &inst.root_id {
                    owners.insert(id.as_str(), index);
                } else {
                    owners.entry(id.as_str()).or_insert(index);
                }
            }
        }
        let nodes = self.nodes.iter().cloned().map(|mut node| {
            let owner = owners.get(node.id()).copied();
            node.set_id(ids[node.id()].clone());
            let parent = node.parent_id().map(|p| ids.get(p).cloned().unwrap_or_else(|| p.to_owned()));
            node.set_place(parent, node.order());
            if let Node::Element(e) = &mut node {
                let mut external = None;
                interactions::remap_element(e, |target| {
                    let copy = ids.get(target)?;
                    if let Some(index) = owner && !self.instances[index].bindings.contains_key(target) {
                        external = Some(index);
                    }
                    Some(copy.clone())
                });
                if let Some(index) = external && let Some(raw) = e.attributes.get(interactions::ATTRIBUTE) {
                    let overrides = &mut instances[index].overrides;
                    let value = Override::Attributes {
                        attributes: [(interactions::ATTRIBUTE.to_owned(), Some(raw.clone()))].into(),
                        properties: BTreeMap::new(),
                    };
                    let value = match overrides.remove(&e.id) {
                        Some(previous) => merge_overrides(previous, value),
                        None => value,
                    };
                    overrides.insert(e.id.clone(), value);
                }
            }
            node
        }).collect();
        let layer_states = self.layer_states.iter().filter_map(|(id, state)| Some((ids.get(id)?.clone(), *state))).collect();
        Ok(Self { nodes, instances, layer_states })
    }
}

impl Instance {
    pub(crate) fn inherit_overrides(&mut self, template: &Instance) {
        let live: HashMap<_, _> = self.bindings.iter().map(|(key, value)| (value, key)).collect();
        for (key, value) in &template.overrides {
            let Some(&id) = template.bindings.get(key).and_then(|target| live.get(target)) else { continue };
            let value = match self.overrides.remove(id) {
                Some(local) => merge_overrides(value.clone(), local),
                None => value.clone(),
            };
            self.overrides.insert(id.clone(), value);
        }
    }
}

fn merge_overrides(base: Override, local: Override) -> Override {
    let (mut attributes, mut properties) = match base {
        Override::Attributes { attributes, properties } => (attributes, properties),
        Override::CustomProperties { properties } => (BTreeMap::new(), properties),
        Override::Text { .. } => return local,
    };
    match local {
        Override::Attributes { attributes: attrs, properties: styles } => {
            attributes.extend(attrs);
            properties.extend(styles);
        }
        Override::CustomProperties { properties: styles } => properties.extend(styles),
        Override::Text { .. } => return local,
    }
    if attributes.is_empty() {
        Override::CustomProperties { properties }
    } else {
        Override::Attributes { attributes, properties }
    }
}

pub(crate) fn copy_instance(source: &Instance, ids: &HashMap<NodeId, NodeId>) -> Result<Instance, String> {
    let remap = |id: &str| ids.get(id).cloned().ok_or_else(|| "The copy is missing part of a linked instance. Copy the whole instance again.".to_owned());
    let mut bindings = BTreeMap::new();
    for (live, template) in &source.bindings {
        bindings.insert(remap(live)?, template.clone());
    }
    let mut overrides = BTreeMap::new();
    for (live, value) in &source.overrides {
        let mut value = value.clone();
        if let Override::Attributes { attributes, .. } = &mut value
            && let Some(Some(raw)) = attributes.get_mut(interactions::ATTRIBUTE)
            && let Some(mut items) = interactions::decode(raw)
        {
            let mut remapped = false;
            for item in &mut items {
                if let Some(target) = item.action.target_mut()
                    && let Some(copy) = ids.get(target)
                {
                    target.clone_from(copy);
                    remapped = true;
                }
            }
            if remapped {
                *raw = serde_json::to_string(&items).map_err(|e| e.to_string())?;
            }
        }
        overrides.insert(remap(live)?, value);
    }
    Ok(Instance {
        id: crate::new_id("instance"),
        root_id: remap(&source.root_id)?,
        component_id: source.component_id.clone(),
        bindings,
        overrides,
        props: source.props.clone(),
        source: None,
        populated: false,
    })
}

fn invalid(reason: impl Into<String>) -> ApplyError {
    ApplyError::Component { reason: reason.into() }
}

pub(crate) fn insert(
    doc: &mut Document, nodes: &[Node], instances: &[Instance], inverse: &mut Vec<Operation>, changed: &mut HashSet<NodeId>,
) -> Result<(), ApplyError> {
    if nodes.is_empty() {
        return Err(invalid("The subtree has no layers to insert"));
    }
    if doc.nodes.len() + nodes.len() > crate::MAX_NODES {
        return Err(ApplyError::TooManyNodes);
    }
    if doc.instances.len() + instances.len() > MAX_INSTANCES {
        return Err(invalid("The design has too many instances"));
    }
    let mut records = HashMap::new();
    let mut record_ids = HashSet::new();
    for inst in instances {
        if inst.id.is_empty() || doc.instances.contains_key(&inst.id) || !record_ids.insert(&inst.id)
            || records.insert(inst.root_id.as_str(), inst).is_some()
        {
            return Err(invalid("Each inserted instance needs a new id and its own root"));
        }
    }
    let mut inserted = HashSet::new();
    let mut depth = HashMap::new();
    let mut owners = HashSet::new();
    let mut additions = Vec::new();
    for node in nodes {
        let id = node.id();
        if id.is_empty() || !node.order().is_finite() {
            return Err(invalid("Every inserted layer needs an id and a finite order"));
        }
        if doc.nodes.contains_key(id) {
            return Err(ApplyError::NodeExists { id: id.to_owned() });
        }
        let parent = node.parent_id();
        if let Some(p) = parent && doc.element(p).is_none() {
            return Err(ApplyError::BadParent { id: id.to_owned(), parent: p.to_owned(), reason: "insert an element parent before its children" });
        }
        if parent.is_none_or(|p| !inserted.contains(p)) {
            if let Some(p) = parent {
                if !doc.accepts_children(p) {
                    return Err(ApplyError::BoundToComponent { id: p.to_owned() });
                }
                if let Some(owner) = doc.template_owner(p) {
                    if !crate::ops::slot_content_parent(doc, p) {
                        if !records.contains_key(id) {
                            return Err(invalid("Insert into a live slot, not a component template"));
                        }
                        additions.push((owner.clone(), p, id));
                    }
                    owners.insert(owner);
                }
            }
            inverse.push(match records.get(id) {
                Some(inst) => Operation::InstanceDelete { id: inst.id.clone() },
                None => Operation::NodeDelete { id: id.to_owned() },
            });
        }
        let level = parent.and_then(|p| depth.get(p)).copied().unwrap_or(0) + usize::from(records.contains_key(id));
        if level > MAX_NESTING {
            return Err(invalid("The inserted components nest too deeply"));
        }
        depth.insert(id, level);
        inserted.insert(id);
        changed.insert(id.to_owned());
        doc.nodes.insert(id.to_owned(), node.clone());
    }
    for inst in instances {
        if !inserted.contains(inst.root_id.as_str()) || !inst.bindings.keys().all(|id| inserted.contains(id.as_str())) {
            return Err(invalid("An instance may only bind layers in the inserted subtree"));
        }
        if owners.iter().any(|owner| doc.creates_cycle(owner, &inst.component_id)) {
            return Err(invalid("The inserted components would contain each other"));
        }
        let mut record = inst.clone();
        record.populated = doc.template_owner(&record.root_id).is_some();
        doc.instances.insert(record.id.clone(), record);
    }
    for inst in instances {
        check_instance(doc, &doc.instances[&inst.id], &records)?;
    }
    for (owner, parent, root) in additions {
        let users = doc.materialized_instances(&owner);
        if users.is_empty() { continue }
        let layers = Layers::capture(doc, &[root.into()]);
        // Check the space per copy. The total can overflow usize in the web editor.
        if layers.nodes.len() > crate::MAX_NODES.saturating_sub(doc.nodes.len()) / users.len() {
            return Err(ApplyError::TooManyNodes);
        }
        if layers.instances.len() > MAX_INSTANCES.saturating_sub(doc.instances.len()) / users.len() {
            return Err(invalid("The design has too many instances"));
        }
        for user in users {
            let parent = doc.bound_clone(&user, parent).ok_or_else(|| invalid("The parent of a linked instance is missing"))?;
            let mut copy = layers.fresh_copy().map_err(invalid)?;
            let node = &mut copy.nodes[0];
            node.set_place(Some(parent), node.order());
            let live = node.id().to_owned();
            let outer = doc.instances.get_mut(&user).ok_or_else(|| invalid("The parent instance is missing"))?;
            outer.bindings.insert(live.clone(), root.to_owned());
            let populated = outer.populated;
            for node in copy.nodes {
                changed.insert(node.id().to_owned());
                doc.nodes.insert(node.id().to_owned(), node);
            }
            for mut rec in copy.instances {
                if rec.root_id == live {
                    rec.props.clear();
                    rec.overrides.clear();
                }
                rec.populated = populated;
                doc.instances.insert(rec.id.clone(), rec);
            }
            doc.rerender_instance(&user, changed).map_err(invalid)?;
        }
    }
    Ok(())
}

/// A live layer and its rendered template match when their names and values match; property
/// maps may be ordered differently once placement overrides are applied.
fn same_rendered(a: &Node, b: &Node) -> bool {
    match (a, b) {
        (Node::Element(x), Node::Element(y)) => {
            x.id == y.id && x.parent_id == y.parent_id && x.order == y.order && x.namespace == y.namespace && x.tag == y.tag
                && x.attributes.len() == y.attributes.len()
                && x.attributes.iter().all(|(k, v)| y.attributes.get(k.as_str()) == Some(v))
                && x.styles.len() == y.styles.len()
                && x.styles.iter().all(|(k, v)| y.styles.get(k.as_str()) == Some(v))
        }
        (Node::Text(x), Node::Text(y)) => x == y,
        _ => false,
    }
}

fn check_instance(doc: &Document, inst: &Instance, records: &HashMap<&str, &Instance>) -> Result<(), ApplyError> {
    let Some(component) = doc.components.get(&inst.component_id) else {
        return Err(invalid("The destination is missing a linked component. Paste in the original design or detach the instance first"));
    };
    let mismatch = || invalid(format!("The layers no longer match component “{}”. Copy its instance again", component.name));
    let [root] = component.template_root_ids.as_slice() else { return Err(mismatch()) };
    if inst.overrides.keys().any(|live| !inst.bindings.contains_key(live)) || doc.element(&inst.root_id).is_none() {
        return Err(mismatch());
    }
    for (name, value) in &inst.props {
        component.check_value(name, value).map_err(invalid)?;
    }
    let rendered_instance = doc.resolved_instance(inst).map_err(invalid)?;
    let effects = component.effects(&rendered_instance.props).map_err(invalid)?;
    let index = doc.index();
    let mut stack = vec![(&inst.root_id, root)];
    let mut seen = HashSet::new();
    while let Some((live, template)) = stack.pop() {
        if !seen.insert(template) || inst.bindings.get(live) != Some(template) {
            return Err(mismatch());
        }
        if live != &inst.root_id && let Some(placeholder) = doc.instance_rooted_at(template) {
            if records.get(live.as_str()).is_none_or(|i| i.component_id != placeholder.component_id) || inst.overrides.contains_key(live) {
                return Err(mismatch());
            }
            continue;
        }
        if live != &inst.root_id && records.contains_key(live.as_str()) {
            return Err(mismatch());
        }
        if let Some(value) = inst.overrides.get(live)
            && matches!(value, Override::Text { .. }) != matches!(doc.nodes.get(live), Some(Node::Text(_)))
        {
            return Err(mismatch());
        }
        let rendered = doc.render_part(&rendered_instance, live, &effects).map_err(invalid)?.ok_or_else(mismatch)?;
        if !doc.nodes.get(live).is_some_and(|node| same_rendered(node, &rendered)) {
            return Err(mismatch());
        }
        if component.slot_targets().any(|slot| slot == template) {
            continue;
        }
        let children = index.children(live);
        if children.len() != index.children(template).len() {
            return Err(mismatch());
        }
        for child in children {
            let target = inst.bindings.get(child).ok_or_else(mismatch)?;
            if doc.nodes.get(target).and_then(Node::parent_id) != Some(template)
                || doc.nodes[child].order() != doc.nodes[target].order()
            {
                return Err(mismatch());
            }
            stack.push((child, target));
        }
    }
    if seen.len() != inst.bindings.len() {
        return Err(mismatch());
    }
    Ok(())
}
