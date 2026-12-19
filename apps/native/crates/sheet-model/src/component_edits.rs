use std::collections::{BTreeMap, HashMap, HashSet};

use crate::{Component, Document, Node, Operation, Override, PropKind, PropValue, interactions, new_id, ops::NodePatch};

mod review;
pub use review::{ResetChange, TextBinding};

impl Component {
    pub fn text_prop_for(&self, template: &str) -> Option<&str> {
        self.props.iter().find_map(|p| {
            matches!(&p.kind, PropKind::Text { target } if target == template).then_some(p.name.as_str())
        }).or_else(|| {
            let sheet_jsx::Expr::Prop(name) = self.program.as_ref()?.parts.get(template)?.text.as_ref()? else { return None };
            matches!(self.prop(name)?.kind, PropKind::String { .. }).then_some(name.as_str())
        })
    }
}

pub fn is_placement(key: &str) -> bool {
    matches!(key, "position" | "left" | "top" | "right" | "bottom" | "inset" | "translate" | "z-index") || key.starts_with("inset-")
}

impl Override {
    pub fn placement(&self, root: bool) -> Option<Self> {
        if !root { return None }
        let properties = match self {
            Self::Attributes { properties, .. } | Self::CustomProperties { properties } => properties,
            Self::Text { .. } => return None,
        };
        let keep: BTreeMap<_, _> = properties.iter().filter(|(k, _)| is_placement(k)).map(|(k,v)| (k.clone(), v.clone())).collect();
        if keep.is_empty() { return None }
        Some(match self {
            Self::Attributes { .. } => Self::Attributes { attributes: BTreeMap::new(), properties: keep },
            _ => Self::CustomProperties { properties: keep },
        })
    }
}

impl Document {
    pub fn plan_text_edit(&self, target: &str, text: String) -> Result<Vec<Operation>, String> {
        if !matches!(self.nodes.get(target), Some(Node::Text(_))) {
            return Err(format!("Select a text layer, not `{target}`."));
        }
        let Some(binding) = self.bound_index().remove(target) else {
            return Ok(vec![Operation::NodePatch { id: target.into(), patch: NodePatch::Text { text } }]);
        };
        let instance = &self.instances[&binding.instance];
        let component = self.components.get(&instance.component_id).ok_or("The instance has no component. Reload the design.")?;
        Ok(vec![match component.text_prop_for(&binding.template) {
            Some(name) => Operation::InstanceSetProps {
                instance_id: binding.instance,
                props: [(name.to_owned(), Some(PropValue::Text(text)))].into(),
            },
            None => Operation::InstanceSetOverride { instance_id: binding.instance, id: target.into(), value: Override::Text { text } },
        }])
    }

    pub fn reset_slot(&self, instance_id: &str, name: &str) -> Result<Vec<Operation>, String> {
        let inst = self.instances.get(instance_id).ok_or("Select an existing instance to reset a slot.")?;
        let component = self.components.get(&inst.component_id).ok_or("The component is missing. Reload the design.")?;
        let Some(PropKind::Slot { target }) = component.prop(name).map(|p| &p.kind) else {
            return Err(format!("{} has no slot `{name}`.", component.name));
        };
        let parent = self.bound_clone(instance_id, target).ok_or("The slot has no live layer. Reload the design.")?;
        let index = self.index();
        let mut ops = Vec::new();
        for id in index.children(&parent) {
            ops.push(match self.instance_rooted_at(id) {
                Some(i) => Operation::InstanceDelete { id: i.id.clone() },
                None => Operation::NodeDelete { id: id.clone() },
            });
        }
        let origin = self.enclosing_instance(inst).filter(|(_, nested)| nested.populated)
            .and_then(|(_, nested)| self.bound_clone(&nested.id, target))
            .unwrap_or_else(|| target.clone());
        let defaults = self.descendants(&index, &origin);
        let mut fresh: HashMap<_, _> = defaults.iter().map(|id| (id.clone(), new_id("slot"))).collect();
        fresh.insert(origin, parent);
        let mut covered = HashSet::new();
        for id in defaults {
            if covered.contains(&id) { continue }
            if self.instance_rooted_at(&id).is_some_and(|i| i.populated) {
                let layers = crate::clipboard::Layers::capture(self, std::slice::from_ref(&id));
                covered.extend(layers.nodes.iter().skip(1).map(|node| node.id().to_owned()));
                ops.push(layers.remap(&fresh)?.into_operation());
                continue;
            }
            let mut node = self.nodes[&id].clone();
            let parent_id = node.parent_id().and_then(|p| fresh.get(p)).cloned().ok_or("The slot template has a missing parent.")?;
            if let Some(nested) = self.instance_rooted_at(&id) {
                let nested_id = new_id("instance");
                ops.push(Operation::InstanceCreate {
                    id: Some(nested_id.clone()), root_id: Some(fresh[&id].clone()), component_id: nested.component_id.clone(),
                    parent_id: Some(parent_id), order: node.order(), props: nested.props.clone(), slots: BTreeMap::new(),
                });
                if let Some(value) = nested.overrides.get(&id) {
                    ops.push(Operation::InstanceSetOverride { instance_id: nested_id, id: fresh[&id].clone(), value: value.clone() });
                }
            } else {
                node.set_id(fresh[&id].clone());
                node.set_place(Some(parent_id), node.order());
                if let Node::Element(element) = &mut node {
                    interactions::remap_element(element, |to| fresh.get(to).cloned());
                }
                ops.push(Operation::NodeInsert { node });
            }
        }
        Ok(ops)
    }

    pub fn reset_instance(&self, instance_id: &str) -> Result<Vec<Operation>, String> {
        let inst = self.instances.get(instance_id).ok_or("Select an existing instance to reset.")?;
        let component = self.components.get(&inst.component_id).ok_or("The component is missing. Reload the design.")?;
        let mut ops = Vec::new();
        for (id, value) in &inst.overrides {
            if let Some(keep) = value.placement(*id == inst.root_id) {
                if keep != *value {
                    ops.push(Operation::InstanceSetOverride { instance_id: inst.id.clone(), id: id.clone(), value: keep });
                }
            } else {
                ops.push(Operation::InstanceClearOverride { instance_id: inst.id.clone(), id: id.clone() });
            }
        }
        if !inst.props.is_empty() {
            ops.push(Operation::InstanceSetProps { instance_id: inst.id.clone(), props: inst.props.keys().map(|k| (k.clone(), None)).collect() });
        }
        for p in &component.props {
            if matches!(p.kind, PropKind::Slot { .. }) {
                ops.extend(self.reset_slot(instance_id, &p.name)?);
            }
        }
        for id in inst.bindings.keys().filter(|id| **id != inst.root_id) {
            if let Some(child) = self.instance_rooted_at(id) {
                ops.extend(self.reset_instance(&child.id)?);
            }
        }
        Ok(ops)
    }
}
