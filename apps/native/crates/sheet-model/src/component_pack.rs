//! Portable definitions for user-created local packs. These are copies, not source links.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{Component, Document, Instance, Node, Operation, Override, PropKind, StyleSheet, interactions, new_id};

mod animations;
mod inputs;
mod styles;

/// One component and the definitions it needs. Keep the serialized snapshot to preserve its
/// import identity; capturing again makes a new pack item, not an update to an existing one.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    key: String,
    // Dependencies precede their owners; the last definition is the requested component.
    definitions: Vec<Definition>,
    context: Vec<StyleSheet>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Definition {
    component: Component,
    template: Vec<Node>,
    instances: Vec<Instance>,
    stylesheet: Option<StyleSheet>,
}

impl Snapshot {
    /// Capture the named definition, not an instance on a page. Repository links and
    /// interactions targeting layers outside their template are omitted. Includes owned and
    /// explicitly scoped styles, and referenced `:root` / theme-mode variables. Arbitrary
    /// page CSS, dynamically assembled variable references, and asset files are not bundled;
    /// URLs are kept as references.
    pub fn capture(doc: &Document, id: &str) -> Result<Self, String> {
        let instances = doc.instances.values().map(|instance| (instance.root_id.as_str(), instance)).collect();
        let mut capture = Capture { doc, instances, visiting: HashSet::new(), seen: HashSet::new(), definitions: Vec::new() };
        capture.visit(id, 0)?;
        let key = new_id("pack");
        let context = styles::capture(doc, &key, &mut capture.definitions);
        Ok(Self { key, definitions: capture.definitions, context })
    }

    /// Plan definition ops against the current destination. Append an `InstanceCreate` for
    /// the returned component ID and apply together in one transaction for a single undo.
    /// Returns no definition ops if this snapshot is already imported, preserving local edits.
    /// Replan if the destination changes before applying. This does not synchronize updates
    /// from the source or deduplicate dependencies across different snapshots.
    pub fn plan(&self, destination: &Document) -> Result<(String, Vec<Operation>), String> {
        let last = self.definitions.len().checked_sub(1).ok_or("The component snapshot has no definition. Capture it again.")?;
        let base = &self.key;
        if !base.starts_with("pack_") || base.len() != 37 || !base[5..].bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("The component snapshot has an invalid identity. Capture it again.".into());
        }
        // Both ids survive editing the definition. Check the template root as well as the
        // component id so an unrelated definition occupying a candidate cannot be reused.
        if let Some(component) = destination.components.values().find(|c| {
            (c.id == *base || c.id.strip_prefix(base).and_then(|s| s.strip_prefix('-')).is_some_and(|s| s.parse::<usize>().is_ok()))
                && c.template_root_ids.as_slice() == [pack_root(&c.id)]
        }) {
            return Ok((component.id.clone(), Vec::new()));
        }
        let mut ids = Ids { doc: destination, reserved: HashSet::new() };
        for def in &self.definitions {
            ids.reserved.insert(def.component.id.clone());
            ids.reserved.extend(def.template.iter().map(|n| n.id().to_owned()));
            ids.reserved.extend(def.instances.iter().map(|i| i.id.clone()));
            if let Some(sheet) = &def.stylesheet {
                ids.reserved.insert(sheet.id.clone());
                ids.reserved.extend(sheet.rules.keys().cloned());
            }
        }
        for sheet in &self.context {
            ids.reserved.insert(sheet.id.clone());
            ids.reserved.extend(sheet.rules.keys().cloned());
        }
        let id = (0..).map(|n| if n == 0 { base.clone() } else { format!("{base}-{n}") })
            .find(|id| !ids.taken(id) && !ids.taken(&pack_root(id)))
            .ok_or("Could not find a free component ID.")?;
        ids.reserved.extend([id.clone(), pack_root(&id)]);
        let animations = animations::names(&self.definitions);
        let mut mapped_nodes = HashMap::new();
        let mut mapped_components = HashMap::new();
        let mut ops = self.context.iter().map(|s| Operation::StylesheetInsert { stylesheet: copy_stylesheet(s, &mut ids) }).collect::<Vec<_>>();
        for (index, def) in self.definitions.iter().enumerate() {
            let is_root = index == last;
            let component_id = if is_root { id.clone() } else { ids.fresh("component") };
            if mapped_components.insert(def.component.id.clone(), component_id.clone()).is_some() {
                return Err("The component snapshot repeats a definition. Capture it again.".into());
            }
            let mut local = HashMap::new();
            for node in &def.template {
                let next = if is_root && node.parent_id().is_none() { pack_root(&id) } else { ids.fresh("node") };
                if mapped_nodes.insert(node.id().to_owned(), next.clone()).is_some() {
                    return Err("The component snapshot repeats a layer. Capture it again.".into());
                }
                local.insert(node.id(), next);
            }
            let remap = |id: &str| local.get(id).cloned().ok_or_else(|| missing_layer(id));
            let mut component = def.component.clone();
            component.id = component_id;
            for id in &mut component.template_root_ids {
                *id = remap(id)?;
            }
            for prop in &mut component.props {
                match &mut prop.kind {
                    PropKind::Text { target } | PropKind::Attribute { target, .. } | PropKind::Slot { target }
                    | PropKind::Boolean { target: Some(target), .. } => *target = remap(target)?,
                    _ => {}
                }
            }
            if let Some(program) = &mut component.program {
                program.source = None;
                program.parts = std::mem::take(&mut program.parts).into_iter().map(|(id, part)| Ok((remap(&id)?, part))).collect::<Result<_, String>>()?;
                program.aliases.retain(|_, id| {
                    let Some(next) = local.get(id.as_str()) else { return false };
                    id.clone_from(next);
                    true
                });
            }
            let stylesheet = def.stylesheet.as_ref().map(|style| copy_stylesheet(style, &mut ids));
            component.stylesheet_id = stylesheet.as_ref().map(|s| s.id.clone());
            let template = def.template.iter().cloned().map(|mut n| {
                let parent = n.parent_id().map(&remap).transpose()?;
                n.set_id(remap(n.id())?);
                n.set_place(parent, n.order());
                if let Node::Element(e) = &mut n && let Some(raw) = e.attributes.get_mut(interactions::ATTRIBUTE) {
                    remap_interactions(raw, |id| local.get(id).cloned(), &animations);
                }
                Ok(n)
            }).collect::<Result<_, String>>()?;
            ops.push(Operation::ComponentDefine { component, template, stylesheet });
            // The owner's inverse ComponentDelete prunes these records before the inverse
            // deletes its dependencies. Restoring whole records keeps populated slot content.
            for mut instance in def.instances.iter().cloned() {
                if instance.component_id == def.component.id {
                    return Err("A packed component cannot contain itself.".into());
                }
                instance.component_id = mapped_components.get(&instance.component_id).cloned().ok_or("A nested component is missing from the snapshot.")?;
                instance.id = ids.fresh("instance");
                instance.root_id = remap(&instance.root_id)?;
                instance.source = None;
                instance.bindings = instance.bindings.into_iter().map(|(live, target)| {
                    Ok((remap(&live)?, mapped_nodes.get(&target).cloned().ok_or_else(|| missing_layer(&target))?))
                }).collect::<Result<_, String>>()?;
                instance.overrides = instance.overrides.into_iter().map(|(live, mut value)| {
                    if let Override::Attributes { attributes, .. } = &mut value
                        && let Some(Some(raw)) = attributes.get_mut(interactions::ATTRIBUTE)
                    {
                        remap_interactions(raw, |id| local.get(id).cloned(), &animations);
                    }
                    Ok((remap(&live)?, value))
                }).collect::<Result<_, String>>()?;
                ops.push(Operation::InstanceRestore { instance });
            }
        }
        animations::scope(&self.definitions, &mapped_components, &animations, &mut ops);
        styles::scope_owned(&self.definitions, &mut ops);
        Ok((id, ops))
    }
}

struct Capture<'a> {
    doc: &'a Document,
    instances: HashMap<&'a str, &'a Instance>,
    visiting: HashSet<String>,
    seen: HashSet<String>,
    definitions: Vec<Definition>,
}

impl Capture<'_> {
    fn visit(&mut self, id: &str, depth: usize) -> Result<(), String> {
        if self.seen.contains(id) { return Ok(()); }
        if depth > crate::components::MAX_NESTING || !self.visiting.insert(id.into()) {
            return Err("The component dependencies cycle or nest too deeply.".into());
        }
        let mut component = self.doc.components.get(id).cloned().ok_or_else(|| format!("No component `{id}` in this design."))?;
        let [root] = component.template_root_ids.as_slice() else { return Err("A packed component needs one template root.".into()) };
        if !self.doc.element(root).is_some_and(|e| e.parent_id.is_none()) || self.doc.roots.contains(root) {
            return Err("The component needs a template root outside the page.".into());
        }
        if let Some(program) = &mut component.program {
            program.source = None;
        }
        let index = self.doc.index();
        let mut template = std::iter::once(root.clone()).chain(self.doc.descendants(&index, root))
            .map(|id| self.doc.nodes.get(&id).cloned().ok_or_else(|| missing_layer(&id)))
            .collect::<Result<Vec<_>, _>>()?;
        let mut instances: Vec<_> = template.iter().filter_map(|n| self.instances.get(n.id()).copied()).cloned().map(|mut i| {
            i.source = None;
            i
        }).collect();
        let template_ids: HashSet<_> = template.iter().map(|n| n.id().to_owned()).collect();
        let local = |id: &str| template_ids.get(id).cloned();
        let keep_names = animations::Names::new();
        for node in &mut template {
            if let Node::Element(e) = node && let Some(raw) = e.attributes.get_mut(interactions::ATTRIBUTE) {
                remap_interactions(raw, local, &keep_names);
            }
        }
        for instance in &mut instances {
            for value in instance.overrides.values_mut() {
                if let Override::Attributes { attributes, .. } = value
                    && let Some(Some(raw)) = attributes.get_mut(interactions::ATTRIBUTE)
                {
                    remap_interactions(raw, local, &keep_names);
                }
            }
            self.visit(&instance.component_id, depth + 1)?;
        }
        let stylesheet = component.stylesheet_id.as_ref().map(|id| {
            self.doc.stylesheets.get(id).cloned().ok_or_else(|| format!("Component stylesheet `{id}` is missing."))
        }).transpose()?;
        self.definitions.push(Definition { component, template, instances, stylesheet });
        self.visiting.remove(id);
        self.seen.insert(id.into());
        Ok(())
    }
}

fn pack_root(id: &str) -> String {
    format!("{id}-root")
}

fn missing_layer(id: &str) -> String {
    format!("Layer `{id}` is missing from the component snapshot. Capture it again.")
}

fn remap_interactions(raw: &mut String, mut map: impl FnMut(&str) -> Option<String>, animations: &animations::Names) {
    if let Some(mut actions) = interactions::decode(raw) {
        actions.retain_mut(|interaction| {
            if let Some(target) = interaction.action.target_mut() {
                let Some(next) = map(target) else { return false };
                *target = next;
            }
            if let interactions::Action::PlayAnimation { name, .. } = &mut interaction.action && let Some(new) = animations.get(name) {
                name.clone_from(new);
            }
            true
        });
        if let Ok(json) = serde_json::to_string(&actions) {
            *raw = json;
        }
    } else {
        *raw = "[]".into();
    }
}

struct Ids<'a> {
    doc: &'a Document,
    reserved: HashSet<String>,
}

impl Ids<'_> {
    fn taken(&self, id: &str) -> bool {
        self.reserved.contains(id) || self.doc.nodes.contains_key(id) || self.doc.components.contains_key(id)
            || self.doc.stylesheets.contains_key(id) || self.doc.instances.contains_key(id)
    }

    fn fresh(&mut self, prefix: &str) -> String {
        loop {
            let id = new_id(prefix);
            if !self.taken(&id) {
                self.reserved.insert(id.clone());
                return id;
            }
        }
    }
}

fn copy_stylesheet(style: &StyleSheet, ids: &mut Ids<'_>) -> StyleSheet {
    let mut copy = StyleSheet { id: ids.fresh("stylesheet"), name: style.name.clone(), order: style.order, rules: Default::default(), rule_order: Vec::new() };
    for rule in style.ordered_rules() {
        let id = ids.fresh("rule");
        copy.rule_order.push(id.clone());
        copy.rules.insert(id.clone(), crate::StyleRule { id, ..rule.clone() });
    }
    copy
}
