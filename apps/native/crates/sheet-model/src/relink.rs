//! Match local definitions without replacing live nodes or their external references.
use crate::{Document, Instance, Node, Operation, Override};
use std::collections::HashMap;

impl Document {
    /// Restrict candidates to a library selected by the caller. Never break ties by order.
    pub fn plan_relink(&self, id: &str, library: &[String]) -> Result<Operation, String> {
        let old = self.instances.get(id).ok_or("missing instance")?;
        if self.locked_by(&old.root_id).is_some() {
            return Err("unlock the affected layers before linking".into());
        }
        let source = self
            .components
            .get(&old.component_id)
            .ok_or("missing definition")?;
        let mut candidates = library.iter().filter(|key| {
            self.components
                .get(*key)
                .is_some_and(|c| c.name == source.name)
        });
        let target = candidates.next().ok_or("no matching name")?;
        if candidates.next().is_some() {
            return Err("ambiguous library name".into());
        }
        let after = self.relinked(old, target)?;
        Ok(Operation::InstanceRelink {
            before: Box::new(old.clone()),
            after: Box::new(after),
        })
    }

    pub(crate) fn relinked(&self, old: &Instance, target: &str) -> Result<Instance, String> {
        let a = self
            .components
            .get(&old.component_id)
            .ok_or("missing source")?;
        let b = self.components.get(target).ok_or("missing target")?;
        if a.id == b.id {
            return Err("already linked".into());
        }
        if a.name.trim().is_empty()
            || a.name != b.name
            || a.stylesheet_id != b.stylesheet_id
            || a.program.is_some()
            || b.program.is_some()
            || old.source.is_some()
            || old.populated
            || a.slot_targets().next().is_some()
            || b.slot_targets().next().is_some()
        {
            return Err("incompatible interface, slot or code usage".into());
        }
        if self.template_owner(&old.root_id).is_some() || self.parent_instance(old).is_some() {
            return Err("nested usage".into());
        }
        let ([left], [right]) = (&a.template_root_ids[..], &b.template_root_ids[..]) else {
            return Err("unsupported roots".into());
        };
        let live: HashMap<_, _> = old.bindings.iter().map(|(k, v)| (v, k)).collect();
        if live.len() != old.bindings.len()
            || live.get(left) != Some(&&old.root_id)
            || old.overrides.keys().any(|k| !old.bindings.contains_key(k))
        {
            return Err("unsupported bindings".into());
        }
        let mut next = old.clone();
        next.component_id = b.id.clone();
        let index = self.index();
        let mut stack = vec![(left, right)];
        let mut correspondence = HashMap::new();
        let mut count = 0;
        while let Some((x, y)) = stack.pop() {
            count += 1;
            let id = *live.get(x).ok_or("partial bindings")?;
            if count > live.len()
                || self.is_bound(x)
                || self.is_bound(y)
                || (id != &old.root_id && self.instance_rooted_at(id).is_some())
            {
                return Err("nested template or instance".into());
            }
            let mut source = self.nodes.get(x).ok_or("missing template")?.clone();
            let dest = self.nodes.get(y).ok_or("missing template")?;
            source.set_id(y.clone());
            source.set_place(dest.parent_id().map(str::to_owned), dest.order());
            // Allow only paint color and root flex participation to differ. Journal the
            // old values (including absence), retaining explicit instance overrides.
            if let (Node::Element(s), Node::Element(t)) = (&mut source, dest) {
                for key in ["color", "flex-shrink"] {
                    if key == "flex-shrink" && x != left {
                        continue;
                    }
                    if s.styles.get(key) != t.styles.get(key) {
                        let Override::Attributes { properties, .. } = next
                            .overrides
                            .entry(id.clone())
                            .or_insert_with(|| Override::Attributes {
                                attributes: Default::default(),
                                properties: Default::default(),
                            })
                        else {
                            return Err("unsupported style override".into());
                        };
                        properties
                            .entry(key.into())
                            .or_insert_with(|| s.styles.get(key).cloned());
                        s.styles.remove(key);
                        if let Some(value) = t.styles.get(key) {
                            s.styles.insert(key.into(), value.clone());
                        }
                    }
                }
            }
            if source != *dest || index.children(x).len() != index.children(y).len() {
                return Err("different template content or geometry".into());
            }
            stack.extend(index.children(x).iter().zip(index.children(y)));
            correspondence.insert(x, y);
            next.bindings.insert(id.clone(), y.clone());
        }
        if count != live.len() {
            return Err("extra bindings".into());
        }
        // Prop targets are local template IDs. Compare the interface only after
        // the ordered tree walk establishes which nodes correspond.
        let mut props = a.props.clone();
        for prop in &mut props {
            use crate::components::PropKind;
            let target = match &mut prop.kind {
                PropKind::Text { target } | PropKind::Attribute { target, .. } => Some(target),
                PropKind::Boolean { target, .. } => target.as_mut(),
                _ => None,
            };
            if let Some(target) = target {
                *target = (*correspondence.get(target).ok_or("unmapped prop target")?).clone();
            }
        }
        if props != b.props {
            return Err("incompatible prop interface".into());
        }
        for id in next.bindings.keys() {
            let node = self.nodes.get(id).ok_or("missing live node")?;
            for inst in [old, &next] {
                if self.render_live(inst, id)?.as_ref() != Some(node) {
                    return Err("live appearance would change".into());
                }
            }
        }
        Ok(next)
    }
}

use crate::{NodeId, components::MAX_INSTANCES};
use std::collections::{BTreeMap, HashSet};

/// An editable import fallback can already be part of a component template.
/// Keep the placeholder bound to its owner, moving its descendants to the
/// nested instance in every materialized copy, as in clipboard insertion.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LayerLink {
    pub instance: Instance,
    pub parent: Option<String>,
    pub moved: BTreeMap<NodeId, NodeId>,
}

/// Index shared by a review or a consecutive sequence of binding operations.
/// Moving a descendant to a new nested instance does not unbind that node.
#[derive(Default)]
pub struct LayerIndex {
    bound: HashSet<NodeId>,
    roots: HashSet<NodeId>,
    nested: HashSet<NodeId>,
    uses: HashMap<String, Vec<String>>,
}

impl LayerIndex {
    pub fn new(doc: &Document) -> Self {
        let mut index = Self::default();
        for inst in doc.instances.values() {
            index.add(inst);
        }
        index
    }

    fn add(&mut self, inst: &Instance) {
        self.roots.insert(inst.root_id.clone());
        self.uses
            .entry(inst.component_id.clone())
            .or_default()
            .push(inst.id.clone());
        for live in inst.bindings.keys() {
            self.bound.insert(live.clone());
            if live != &inst.root_id {
                self.nested.insert(live.clone());
            }
        }
    }

    pub fn plan(&self, doc: &Document, root: &str, target: &str) -> Result<Operation, String> {
        let records = doc.layer_links(root, target, self)?;
        Ok(Operation::InstanceBindLayers {
            records,
            detach: false,
        })
    }
}

impl Document {
    fn layer_links(
        &self,
        root: &str,
        target: &str,
        links: &LayerIndex,
    ) -> Result<Vec<LayerLink>, String> {
        let component = self
            .components
            .get(target)
            .ok_or("missing library component")?;
        let [base] = &component.template_root_ids[..] else {
            return Err("unsupported roots".into());
        };
        if !component.props.is_empty()
            || component.program.is_some()
            || component.stylesheet_id.is_some()
        {
            return Err("unsupported library interface".into());
        }
        let owner = self.template_owner(root);
        if let Some(key) = &owner {
            let parent = &self.components[key];
            if key == target
                || parent.template_root_ids.iter().any(|r| r == root)
                || parent.program.is_some()
                || parent.slot_targets().next().is_some()
            {
                return Err("recursive or slotted template".into());
            }
        }
        let index = self.index();
        let mut pairs = vec![(root, base.as_str())];
        let mut instance = Instance {
            id: crate::new_id("instance"),
            root_id: root.into(),
            component_id: target.into(),
            bindings: BTreeMap::new(),
            overrides: BTreeMap::new(),
            props: BTreeMap::new(),
            source: None,
            populated: owner.is_some(),
        };
        let mut has_path = false;
        let mut scaled = false;
        while let Some((id, model)) = pairs.pop() {
            if links.bound.contains(id)
                || links.bound.contains(model)
                || instance
                    .bindings
                    .insert(id.to_owned(), model.to_owned())
                    .is_some()
            {
                return Err("already bound or nested library definition".into());
            }
            let live = self.nodes.get(id).ok_or("missing layer")?;
            let template = self.nodes.get(model).ok_or("missing template layer")?;
            let (Node::Element(a), Node::Element(b)) = (live, template) else {
                return Err("text requires a prop mapping".into());
            };
            if a.namespace != b.namespace
                || a.tag != b.tag
                || index.children(id).len() != index.children(model).len()
            {
                return Err("different layer structure".into());
            }
            has_path |= a.tag == "path" && a.attributes.get("d").is_some_and(|d| !d.is_empty());
            let mut attributes = BTreeMap::new();
            let mut properties = BTreeMap::new();
            for key in a.attributes.keys().chain(b.attributes.keys()) {
                if a.attributes.get(key) != b.attributes.get(key) {
                    if id != root || key.as_str() != crate::NAME_ATTRIBUTE {
                        return Err("different attributes or vector path".into());
                    }
                    attributes.insert(key.to_string(), a.attributes.get(key).cloned());
                }
            }
            for key in a.styles.keys().chain(b.styles.keys()) {
                if a.styles.get(key) != b.styles.get(key) {
                    // Figma converts fixed geometry to percentages of the instance size.
                    // Preserve that conversion only for identical vector artwork.
                    if id != root
                        && matches!(key.as_str(), "width" | "height" | "left" | "top")
                        && [a, b]
                            .iter()
                            .all(|e| e.styles.get(key).is_some_and(|v| v.ends_with('%')))
                    {
                        scaled = true;
                    } else if key.as_str() != "color"
                        && !(id == root
                            && matches!(
                                key.as_str(),
                                "position"
                                    | "left"
                                    | "top"
                                    | "right"
                                    | "bottom"
                                    | "flex-shrink"
                                    | "display"
                                    | "width"
                                    | "height"
                            ))
                    {
                        return Err("different geometry or styling".into());
                    }
                    properties.insert(key.to_string(), a.styles.get(key).cloned());
                }
            }
            if !attributes.is_empty() || !properties.is_empty() {
                instance.overrides.insert(
                    id.into(),
                    Override::Attributes {
                        attributes,
                        properties,
                    },
                );
            }
            pairs.extend(
                index
                    .children(id)
                    .iter()
                    .zip(index.children(model))
                    .map(|(a, b)| (a.as_str(), b.as_str())),
            );
        }
        if let Some(owner) = &owner {
            use crate::components::PropKind;
            for prop in &self.components[owner].props {
                let target = match &prop.kind {
                    PropKind::Text { target } | PropKind::Attribute { target, .. }
                    | PropKind::Boolean { target: Some(target), .. } => target,
                    _ => continue,
                };
                if instance.bindings.contains_key(target) {
                    return Err("owner property controls this subtree".into());
                }
            }
        }
        if scaled && !has_path {
            return Err("different layout geometry".into());
        }
        for id in instance.bindings.keys() {
            if self.render_part(&instance, id, &HashMap::new())?.as_ref() != self.nodes.get(id) {
                return Err("appearance would change".into());
            }
        }
        let mut copies = vec![];
        if let Some(owner) = owner {
            for outer_id in links.uses.get(&owner).into_iter().flatten() {
                let outer = self.instances.get(outer_id).ok_or("missing owner")?;
                if outer.populated
                    || outer.source.is_some()
                    || links.nested.contains(&outer.root_id)
                {
                    return Err("unsupported nested owner".into());
                }
                let by_template: HashMap<_, _> =
                    outer.bindings.iter().map(|(a, b)| (b, a)).collect();
                let live_root = by_template
                    .get(&root.to_string())
                    .ok_or("missing nested copy")?;
                let mut child = Instance {
                    id: crate::new_id("instance"),
                    root_id: (*live_root).clone(),
                    populated: false,
                    bindings: Default::default(),
                    overrides: Default::default(),
                    ..instance.clone()
                };
                let mut moved = BTreeMap::new();
                for (placeholder, model) in &instance.bindings {
                    let live = *by_template
                        .get(placeholder)
                        .ok_or("incomplete nested copy")?;
                    if outer.overrides.contains_key(live) || links.roots.contains(live) {
                        return Err("nested copy has independent overrides".into());
                    }
                    if placeholder != root {
                        moved.insert(live.clone(), placeholder.clone());
                    }
                    child.bindings.insert(live.clone(), model.clone());
                }
                let mut resolved = child.clone();
                resolved.inherit_overrides(&instance);
                for id in child.bindings.keys() {
                    if self.render_part(&resolved, id, &HashMap::new())?.as_ref()
                        != self.nodes.get(id)
                    {
                        return Err("nested appearance would change".into());
                    }
                }
                copies.push(LayerLink {
                    instance: child,
                    parent: Some(outer.id.clone()),
                    moved,
                });
            }
        }
        copies.insert(
            0,
            LayerLink {
                instance,
                parent: None,
                moved: Default::default(),
            },
        );
        if copies.iter().any(|record| record.instance.bindings.keys().any(|id| self.locked_by(id).is_some())) {
            return Err("unlock the affected layers before linking".into());
        }
        if self.instances.len() + copies.len() > MAX_INSTANCES {
            return Err("instance limit".into());
        }
        Ok(copies)
    }

    pub(crate) fn bind_layers(
        &mut self,
        records: &[LayerLink],
        detach: bool,
        changed: &mut HashSet<String>,
        index: &mut Option<LayerIndex>,
    ) -> Result<(), String> {
        let first = records.first().ok_or("empty layer link")?;
        if !detach {
            let mut plan = self.layer_links(
                &first.instance.root_id,
                &first.instance.component_id,
                index.get_or_insert_with(|| LayerIndex::new(self)),
            )?;
            for (expected, provided) in plan.iter_mut().zip(records) {
                expected.instance.id.clone_from(&provided.instance.id);
            }
            if plan != records {
                return Err("Layers changed. Review links again.".into());
            }
        }
        for record in records {
            let inst = &record.instance;
            if detach {
                if self.instances.remove(&inst.id).as_ref() != Some(inst) {
                    return Err("The linked instance changed.".into());
                }
            } else if self
                .instances
                .insert(inst.id.clone(), inst.clone())
                .is_some()
            {
                return Err("Duplicate instance ID.".into());
            }
            if let Some(parent) = &record.parent {
                let outer = self
                    .instances
                    .get_mut(parent)
                    .ok_or("missing parent instance")?;
                for (live, template) in &record.moved {
                    if detach {
                        outer.bindings.insert(live.clone(), template.clone());
                    } else {
                        outer.bindings.remove(live);
                    }
                }
            }
            if let Some(index) = index.as_mut() {
                index.add(inst);
            }
            changed.extend(inst.bindings.keys().cloned());
        }
        Ok(())
    }
}
