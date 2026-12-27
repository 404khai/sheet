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

use crate::{NodeId, components::{MAX_INSTANCES, changes}};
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

/// Links in a merge. One changes nothing but whose copies layers are, so every version can have the
/// ones that any has.
impl Document {
    /// The instances of layers that `base` has as plain ones. The copies those have in the instances
    /// around them come with each, unlisted, unless such an instance was detached here.
    pub(crate) fn links_since(&self, base: &Document) -> Vec<Instance> {
        let [was, here] = [base, self].map(LayerIndex::new);
        let plain = |root: &NodeId| !was.bound.contains(root) || !was.roots.contains(root) && !here.nested.contains(root);
        let linked = |inst: &&Instance| {
            !base.instances.contains_key(&inst.id)
                && base.nodes.contains_key(&inst.root_id)
                && plain(&inst.root_id)
                && (inst.populated || inst.bindings.keys().any(|live| *live != inst.root_id && base.nodes.contains_key(live)))
        };
        self.instances.values().filter(linked).cloned().collect()
    }

    /// Whether the template layer `model` is there for `copy` to be a copy of.
    fn can_copy(&self, copy: &Node, model: &str) -> bool {
        self.nodes.get(model).is_some_and(|model| matches!(model, Node::Text(_)) == matches!(copy, Node::Text(_)))
    }

    /// Whether `copy` can't be one of the template layer `model` any more. `from` has that if its
    /// component was there at all: a link can be to one that only its own side has, or that each
    /// side added.
    fn lost_model(&self, copy: &Node, model: &str, from: &Document) -> bool {
        (from.nodes.contains_key(model) || self.nodes.contains_key(model)) && !self.can_copy(copy, model)
    }

    /// Whether the component of `link` is there to have the layers that the version `like` has.
    pub(crate) fn can_link(&self, link: &Instance, like: &Document) -> bool {
        self.components.contains_key(&link.component_id)
            && like.nodes.get(&link.root_id).zip(link.bindings.get(&link.root_id)).is_some_and(|(root, model)| self.can_copy(root, model))
    }

    /// Whether an override can give layer `id` of `base` the look it has here.
    pub(crate) fn looks_like(&self, id: &str, base: &Document) -> bool {
        base.nodes.get(id).zip(self.nodes.get(id)).is_some_and(|(was, node)| look_from(None, was, node).is_some())
    }

    /// The overrides that give the copies `link` makes the look their layers have here, where they
    /// are plain ones. `None` if the layers are no longer what they were in `base` but for that look,
    /// so no component has them.
    pub(crate) fn looks_linked(&self, link: &Instance, base: &Document) -> Option<BTreeMap<NodeId, Override>> {
        let index = self.index();
        let mut looks = BTreeMap::new();
        for id in link.bindings.keys() {
            let Some(was) = base.nodes.get(id) else { continue };
            let node = self.nodes.get(id)?;
            let model = &link.bindings[id];
            let gone = self.lost_model(node, model, base);
            let place = |node: &Node| (node.parent_id().map(str::to_owned), node.order());
            let theirs = |child: &String| link.bindings.contains_key(child) || base.nodes.get(child).is_some_and(|was| was.parent_id() == Some(id));
            if (*id != link.root_id && place(node) != place(was)) || (gone && (node != was || self.sets_copy_of(id, base))) || self.is_bound(id) || !index.children(id).iter().all(theirs) {
                return None;
            }
            // What linking set down to keep the look, and not what the link was given since.
            let kept = link.overrides.get(id).filter(|look| match (look, was) {
                (Override::Text { text }, Node::Text(was)) => *text == was.text,
                (Override::Attributes { attributes, properties }, Node::Element(was)) => says(attributes, &was.attributes) && says(properties, &was.styles),
                (Override::CustomProperties { properties }, Node::Element(was)) => says(properties, &was.styles),
                _ => false,
            });
            let look = look_from(kept, was, node)?;
            looks.extend(look.map(|look| (id.clone(), look)));
        }
        Some(looks)
    }

    /// The instances with a copy of `root`, a layer in a template, each with that copy.
    pub(crate) fn copies_around(&self, root: &str) -> Vec<(String, NodeId)> {
        let Some(owner) = self.template_owner(root) else { return Vec::new() };
        self.instances.values().filter(|outer| outer.component_id == owner)
            .filter_map(|outer| Some((outer.id.clone(), outer.bindings.iter().find(|(_, of)| *of == root)?.0.clone()))).collect()
    }

    /// Links the layers `link` does in the version `from`, with `looks` as what sets them apart from
    /// the component.
    pub(crate) fn link_like(&mut self, link: &Instance, from: &Document, looks: BTreeMap<NodeId, Override>) {
        let named: HashMap<&String, &Instance> = from.instances.values().filter(|inst| inst.component_id == link.component_id).map(|inst| (&inst.root_id, inst)).collect();
        for (outer, root) in self.copies_around(&link.root_id) {
            let mut copy = Instance {
                id: named.get(&root).map_or_else(|| format!("{}-{root}", link.id), |inst| inst.id.clone()),
                component_id: link.component_id.clone(), root_id: root.clone(),
                bindings: BTreeMap::new(), overrides: BTreeMap::new(), props: BTreeMap::new(), source: None, populated: false,
            };
            let Some(outer) = self.instances.get_mut(&outer) else { continue };
            for (live, template) in std::mem::take(&mut outer.bindings) {
                let model = link.bindings.get(&template);
                if let Some(model) = model {
                    copy.overrides.extend(outer.overrides.remove_entry(&live));
                    copy.bindings.insert(live.clone(), model.clone());
                }
                if model.is_none() || live == root {
                    outer.bindings.insert(live, template);
                }
            }
            self.instances.insert(copy.id.clone(), copy);
        }
        let bindings = link.bindings.iter().filter(|(live, _)| self.nodes.contains_key(*live)).map(|(live, model)| (live.clone(), model.clone())).collect();
        self.instances.insert(link.id.clone(), Instance { bindings, overrides: looks, props: BTreeMap::new(), source: None, ..link.clone() });
    }

    /// Takes out the copies that `link` made of what its component had in `from` and no longer has
    /// here, or has as something else. What was put in them since `base` goes next to the instance.
    pub(crate) fn drop_copies_of(&mut self, link: &Instance, from: &Document, base: Option<&Document>) {
        let models: HashSet<&NodeId> = link.bindings.values().collect();
        let copies: HashSet<NodeId> = self.instances.values().filter(|inst| inst.component_id == link.component_id)
            .flat_map(|inst| &inst.bindings).filter(|(live, model)| models.contains(model) && self.nodes.get(*live).is_some_and(|node| self.lost_model(node, model, from)))
            .map(|(live, _)| live.clone()).collect();
        self.take_out(&copies, base);
    }

    /// Takes the copies in `gone` out. What was put in them since `base` goes next to the instance.
    fn take_out(&mut self, gone: &HashSet<NodeId>, base: Option<&Document>) {
        let guest = |node: &&Node| !gone.contains(node.id()) && node.parent_id().is_some_and(|at| gone.contains(at)) && base.is_none_or(|base| base.nodes.get(node.id()) != Some(node));
        self.lift(self.nodes.values().filter(guest).map(|node| node.id().to_owned()).collect(), &self.closed_layers().union(gone).cloned().collect());
        for live in gone {
            self.nodes.remove(live);
        }
        crate::components::prune_records(self, gone);
    }

    /// Takes out what `link` got from its component in the version `from` since `base`, here where a
    /// link of the other side has its layers. What someone set something on goes next to that.
    pub(crate) fn drop_link(&mut self, link: &Instance, from: &Document, base: &Document) -> Result<(), String> {
        let got = |record: &Instance| record.bindings.iter().filter(|(live, _)| !base.nodes.contains_key(live) && self.nodes.contains_key(live)).map(|(live, model)| (live.clone(), model.clone())).collect::<Vec<_>>();
        let edited = |record: &Instance, live: &NodeId| record.overrides.contains_key(live) || self.nested_at(live).0.iter().any(|inst| !inst.overrides.is_empty() || !inst.props.is_empty());
        let (own, dropped): (Vec<_>, Vec<_>) = got(link).into_iter().partition(|(live, _)| edited(link, live));
        // A layer that stays in the template has its copies.
        let models: HashSet<&NodeId> = dropped.iter().map(|(_, model)| model).collect();
        let mut gone: HashSet<NodeId> = dropped.iter().map(|(live, _)| live.clone()).collect();
        let mut freed = Vec::new();
        for (outer, root) in from.copies_around(&link.root_id) {
            let Some(copy) = from.instance_rooted_at(&root) else { continue };
            for (live, _) in got(copy).into_iter().filter(|(_, model)| models.contains(model)) {
                if edited(copy, &live) { freed.push((outer.clone(), live)); } else { gone.insert(live); }
            }
        }
        gone.extend(gone.iter().flat_map(|live| self.nested_at(live).1).collect::<Vec<_>>());
        let own: Vec<NodeId> = own.into_iter().map(|(live, _)| live).chain(freed.iter().map(|(_, live): &(String, NodeId)| live.clone())).collect();
        self.free_copies(freed)?;
        self.lift(own, &self.closed_layers().union(&gone).cloned().collect());
        self.take_out(&gone, None);
        Ok(())
    }

    /// Takes a link back. The layers keep the look they have.
    pub(crate) fn unlink(&mut self, link: &str) {
        let Some(link) = self.instances.remove(link) else { return };
        let templates: HashMap<&String, &NodeId> = link.bindings.iter().map(|(template, model)| (model, template)).collect();
        for (outer, root) in self.copies_around(&link.root_id) {
            let copy = self.instance_rooted_at(&root).filter(|inst| inst.component_id == link.component_id).map(|inst| inst.id.clone());
            let Some(copy) = copy.and_then(|id| self.instances.remove(&id)) else { continue };
            let Some(outer) = self.instances.get_mut(&outer) else { continue };
            outer.bindings.extend(copy.bindings.into_iter().filter_map(|(live, model)| Some((live, (*templates.get(&model)?).clone()))));
            outer.overrides.extend(copy.overrides);
        }
    }

    /// Makes the layers of `link`, plain ones here, copies again, as in the version `like`. What they
    /// look like here becomes overrides, and those that were taken out or moved go back. One that
    /// changed since `base`, and that its component no longer has, stays a plain layer.
    pub(crate) fn link_again(&mut self, link: &Instance, like: &Document, base: &Document) {
        if !self.nodes.contains_key(&link.root_id) || self.is_bound(&link.root_id) || !self.can_link(link, like) {
            return;
        }
        let mut link = link.clone();
        let changed = |id: &NodeId| link.overrides.contains_key(id) || base.nodes.get(id).is_some_and(|was| self.nodes.get(id) != Some(was)) || self.sets_copy_of(id, base);
        let own: HashSet<NodeId> = link.bindings.iter()
            .filter(|(id, model)| self.nodes.contains_key(*id) && like.nodes.get(*id).is_some_and(|theirs| self.lost_model(theirs, model, like)) && changed(id)).map(|(id, _)| id.clone()).collect();
        link.bindings.retain(|id, _| !own.contains(id));
        link.overrides.retain(|id, _| !own.contains(id));
        let mut looks = link.overrides.clone();
        for id in link.bindings.keys() {
            let (Some(node), Some(theirs)) = (self.nodes.get(id), like.nodes.get(id)) else { continue };
            if let Some(Some(look)) = look_from(link.overrides.get(id), theirs, node) {
                looks.insert(id.clone(), look);
            }
        }
        self.put_back(&link.bindings.keys().collect(), &link.root_id, like);
        let templates: HashMap<&String, &NodeId> = link.bindings.iter().map(|(template, model)| (model, template)).collect();
        for (outer, root) in self.copies_around(&link.root_id) {
            let Some(copy) = like.instance_rooted_at(&root).filter(|copy| copy.component_id == link.component_id) else { continue };
            let copies: HashMap<&NodeId, &NodeId> = copy.bindings.iter().filter_map(|(live, model)| Some((live, *templates.get(model)?))).collect();
            self.put_back(&copies.keys().copied().collect(), &root, like);
            if let Some(outer) = self.instances.get_mut(&outer) {
                outer.bindings.extend(copies.into_iter().map(|(live, template)| (live.clone(), template.clone())));
            }
        }
        self.lift(own.into_iter().collect(), &link.bindings.keys().cloned().collect());
        self.link_like(&link, like, looks);
        self.drop_copies_of(&link, like, None);
    }

    /// Whether an instance sets something on its copy of `template` that it did not in `base`.
    fn sets_copy_of(&self, template: &str, base: &Document) -> bool {
        self.instances.values().any(|inst| {
            let was = base.instances.get(&inst.id);
            inst.overrides.iter().any(|(live, look)| inst.bindings.get(live).is_some_and(|of| of == template) && was.and_then(|was| was.overrides.get(live)) != Some(look))
        })
    }

    /// Puts `layers` in one another as they are in the version `like`, with `root`, the outermost
    /// there, where the outermost is here.
    fn put_back(&mut self, layers: &HashSet<&NodeId>, root: &str, like: &Document) {
        let own = |id: &str| layers.contains(&id.to_owned());
        let around = std::iter::successors(self.nodes.get(root), |node| self.nodes.get(node.parent_id()?));
        let Some(place) = around.filter(|node| own(node.id())).last().map(|node| (node.parent_id().map(str::to_owned), node.order())) else { return };
        for id in layers {
            let Some(theirs) = like.nodes.get(*id) else { continue };
            let frame = || std::iter::successors(theirs.parent_id(), |at| like.nodes.get(at)?.parent_id()).find(|at| own(at)).unwrap_or(root).to_owned();
            let (frame, order) = if *id == root { place.clone() } else { (Some(frame()), theirs.order()) };
            let mut node = self.nodes.get(id).filter(|node| look_from(None, theirs, node).is_some()).unwrap_or(theirs).clone();
            node.set_place(frame, order);
            self.nodes.insert((*id).clone(), node);
        }
    }

    /// What the layers this has in an instance copy once it is of the component `like` is of.
    pub(crate) fn relinked_bindings(&self, like: &Instance) -> BTreeMap<NodeId, NodeId> {
        let Some(own) = self.instances.get(&like.id) else { return BTreeMap::new() };
        // The component can have lost one of them since, which only the engine's own match says.
        let mut bindings = self.relinked(own, &like.component_id).map(|next| next.bindings).unwrap_or_default();
        bindings.extend(like.bindings.iter().filter(|(live, _)| own.bindings.contains_key(*live)).map(|(live, model)| (live.clone(), model.clone())));
        bindings
    }

    /// The instance rooted at `root` and the ones in it, with the layers they have of their
    /// components. What a slot has by default is bound to nothing, but `fill_instance` names it alike.
    fn nested_at(&self, root: &str) -> (Vec<&Instance>, HashSet<NodeId>) {
        let (mut found, mut parts): (Vec<&Instance>, _) = (self.instance_rooted_at(root).into_iter().collect(), HashSet::new());
        let index = self.index();
        let mut at = 0;
        while let Some(inst) = found.get(at).copied() {
            let slots = self.components.get(&inst.component_id).into_iter().flat_map(|component| component.slot_targets());
            let held = slots.flat_map(|slot| self.descendants(&index, slot)).map(|template| format!("{}-{template}", inst.root_id)).filter(|live| self.is_inside(&inst.id, live));
            for part in inst.bindings.keys().filter(|live| **live != inst.root_id).cloned().chain(held) {
                if parts.insert(part.clone()) {
                    found.extend(self.instance_rooted_at(&part));
                }
            }
            at += 1;
        }
        (found, parts)
    }

    /// Makes instance `id` one of `component` with `bindings`, with the layers `base` has where this
    /// has none. What was set or put here on layers it can't have any more goes next to it, as
    /// layers of their own. A component that this deleted has the layers it had in `base`: a pick
    /// brings it back, or the instance would not be one of it.
    pub(crate) fn relink_like(
        &mut self,
        id: &str,
        component: &str,
        bindings: &BTreeMap<NodeId, NodeId>,
        base: &Document,
        mut on_ambiguous: impl FnMut(&str, &str, Option<&str>) -> bool,
    ) -> Result<(), String> {
        let (Some(own), Some(was)) = (self.instances.get(id), base.instances.get(id)) else { return Ok(()) };
        let models = if self.components.contains_key(component) { &*self } else { base };
        // The root is what makes it an instance, so that copies the template's, whichever that is by now.
        let root = models.components.get(component).and_then(|component| component.template_root_ids.first()).or(bindings.get(&own.root_id));
        let bindings: BTreeMap<NodeId, NodeId> = bindings.iter()
            .filter(|(live, model)| self.nodes.get(*live).or(base.nodes.get(*live)).is_some_and(|node| !models.lost_model(node, model, base)))
            .chain(root.map(|model| (&own.root_id, model)))
            .map(|(live, model)| (live.clone(), model.clone())).collect();
        // A nested instance it can't have goes with all that is in it, or is one of its own if
        // something was set there.
        let set = |inst: &&Instance| {
            let was = base.instances.get(&inst.id);
            !inst.overrides.is_empty() && was.map(|was| &was.overrides) != Some(&inst.overrides) || !inst.props.is_empty() && was.map(|was| &was.props) != Some(&inst.props)
        };
        let freed: Vec<NodeId> = own.bindings.keys().filter(|live| **live != own.root_id && !bindings.contains_key(*live) && self.nested_at(live).0.iter().any(set)).cloned().collect();
        self.free_copies(freed.iter().map(|live| (id.to_owned(), live.clone())).collect())?;
        let Some(own) = self.instances.get(id).cloned() else { return Ok(()) };
        let left: HashSet<NodeId> = own.bindings.keys().filter(|live| **live != own.root_id && !bindings.contains_key(*live)).cloned().collect();
        let gone: HashSet<NodeId> = left.iter().flat_map(|live| self.nested_at(live).1).chain(left.clone()).collect();
        let index = self.index();
        // A slot made some layers the instance's own, and in the other component they are copies.
        let lost = |live: &str| match own.bindings.contains_key(live) {
            true => !bindings.contains_key(live) && own.overrides.get(live).is_some_and(|look| was.overrides.get(live) != Some(look)),
            false => bindings.contains_key(live) && self.nodes.get(live).is_some_and(|node| base.nodes.get(live) != Some(node)),
        };
        let mut kept: Vec<(NodeId, Node)> = Vec::new();
        let mut renamed: HashMap<NodeId, NodeId> = HashMap::new();
        for top in self.descendants(&index, &own.root_id).into_iter().filter(|live| lost(live)) {
            let layers = std::iter::once(top.clone()).chain(self.descendants(&index, &top));
            for node in layers.filter(|live| self.is_bound(live) || bindings.contains_key(live)).filter_map(|live| self.nodes.get(&live)) {
                let old = node.id().to_owned();
                let new = format!("{old}-{id}");
                if renamed.insert(old.clone(), new).is_none() {
                    kept.push((old, node.clone()));
                }
            }
        }
        let kept: Vec<Node> = kept.into_iter().map(|(old, mut node)| {
            let frame = node.parent_id().map(|at| renamed.get(at).cloned().unwrap_or_else(|| at.to_owned()));
            node.set_place(frame, node.order());
            node.set_id(renamed[&old].clone());
            if let Node::Element(element) = &mut node {
                crate::interactions::remap_element(element, |target| renamed.get(target).cloned());
            }
            node
        }).collect();
        for (old, new) in &renamed {
            if let Some(state) = self.metadata.layer_states.get(old).copied() {
                self.metadata.layer_states.insert(new.clone(), state);
            }
        }
        let layers: HashSet<NodeId> = own.bindings.keys().chain(bindings.keys()).chain(&gone).cloned().collect();
        let guest = |node: &&Node| node.parent_id().is_some_and(|at| gone.contains(at)) && !layers.contains(node.id()) && !freed.iter().any(|live| live == node.id());
        let mut guests: Vec<NodeId> = self.nodes.values().filter(guest).map(|node| node.id().to_owned()).chain(freed.clone()).collect();
        guests.extend(kept.iter().filter(|node| node.parent_id().is_some_and(|at| layers.contains(at))).map(|node| node.id().to_owned()));
        for node in kept {
            self.nodes.insert(node.id().to_owned(), node);
        }
        self.lift(guests, &layers);
        for live in &gone {
            self.nodes.remove(live);
        }
        self.instances.retain(|_, inst| !gone.contains(&inst.root_id));
        for live in bindings.keys().filter(|live| !own.bindings.contains_key(*live)) {
            if let Some(node) = base.nodes.get(live) {
                self.nodes.insert(live.clone(), node.clone());
            }
        }
        let back_again = was.component_id == component;
        let looks: BTreeMap<NodeId, Override> = own.overrides.iter().filter(|(live, _)| bindings.contains_key(*live)).filter_map(|(live, look)| {
            let look = if back_again && let Some(node) = base.nodes.get(live) {
                let model = own.bindings.get(live);
                let base_target = model.and_then(|model| base.nodes.get(model));
                let cur_target = model.and_then(|model| self.nodes.get(model));
                unlinked(
                    look,
                    was.overrides.get(live),
                    node,
                    base_target,
                    cur_target,
                    *live == own.root_id,
                    |key, value| on_ambiguous(live, key, value),
                )?
            } else {
                look.clone()
            };
            Some((live.clone(), look))
        }).collect();
        let back = was.overrides.iter().filter(|(live, _)| bindings.contains_key(*live) && !own.bindings.contains_key(*live));
        let overrides = back.map(|(live, look)| (live.clone(), look.clone())).chain(looks).collect();
        self.instances.insert(id.to_owned(), Instance { component_id: component.to_owned(), bindings, overrides, ..own });
        Ok(())
    }
}

/// The override that gives a layer that looks like `was`, with `kept` on it, the look of `node`.
/// `None` if none can.
fn look_from(kept: Option<&Override>, was: &Node, node: &Node) -> Option<Option<Override>> {
    match (was, node) {
        (Node::Text(was), Node::Text(node)) if was.text == node.text => Some(kept.cloned()),
        (Node::Text(_), Node::Text(node)) => Some(Some(Override::Text { text: node.text.clone() })),
        (Node::Element(was), Node::Element(node)) if was.tag == node.tag && was.namespace == node.namespace => {
            let (new_attributes, new_properties) = (changes(&was.attributes, &node.attributes), changes(&was.styles, &node.styles));
            if new_attributes.is_empty() && new_properties.is_empty() {
                return Some(kept.cloned());
            }
            let (mut attributes, mut properties) = match kept {
                Some(Override::Attributes { attributes, properties }) => (attributes.clone(), properties.clone()),
                Some(Override::CustomProperties { properties }) => (BTreeMap::new(), properties.clone()),
                _ => Default::default(),
            };
            attributes.extend(new_attributes);
            properties.extend(new_properties);
            Some(Some(Override::Attributes { attributes, properties }))
        }
        _ => None,
    }
}

/// What was set on a copy that looked like `was`, with `kept` on it, but for what linking the instance
/// to another component set down to keep that look. When `base_target` matched `was` but `cur_target`
/// differs, an override on `color` (or root `flex-shrink`) cannot be distinguished between an automatic
/// relink journal and an explicit edit, so `keep_ambiguous` resolves it via an explicit merge conflict.
fn unlinked(
    look: &Override,
    kept: Option<&Override>,
    was: &Node,
    base_target: Option<&Node>,
    cur_target: Option<&Node>,
    root: bool,
    mut keep_ambiguous: impl FnMut(&str, Option<&str>) -> bool,
) -> Option<Override> {
    let (Override::Attributes { attributes, properties }, Node::Element(was)) = (look, was) else { return Some(look.clone()) };
    let own = |key: &String| match kept {
        Some(Override::Attributes { properties, .. } | Override::CustomProperties { properties }) => properties.contains_key(key),
        _ => false,
    };
    fn styles(node: Option<&Node>) -> Option<&crate::Props> {
        match node {
            Some(Node::Element(el)) => Some(&el.styles),
            _ => None,
        }
    }
    let (base_styles, cur_styles) = (styles(base_target), styles(cur_target));
    let mut kept_props = BTreeMap::new();
    for (key, value) in properties {
        let keep = if own(key) || !(key == "color" || (root && key == "flex-shrink")) || was.styles.get(key.as_str()) != value.as_ref() {
            true
        } else if base_styles.is_some_and(|s| s.get(key.as_str()) != value.as_ref()) {
            false
        } else if cur_styles.is_some_and(|s| s.get(key.as_str()) != value.as_ref()) {
            keep_ambiguous(key, value.as_deref())
        } else {
            true
        };
        if keep {
            kept_props.insert(key.clone(), value.clone());
        }
    }
    (kept.is_some() || !attributes.is_empty() || !kept_props.is_empty())
        .then(|| Override::Attributes { attributes: attributes.clone(), properties: kept_props })
}

/// Whether setting `set` leaves `props` as they are.
fn says(set: &BTreeMap<String, Option<String>>, props: &crate::Props) -> bool {
    set.iter().all(|(key, value)| props.get(key.as_str()) == value.as_ref())
}
