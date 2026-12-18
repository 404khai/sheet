use crate::{Document, Instance, Node, Operation, Override, Transaction};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextBinding<'a> {
    pub node_id: &'a str,
    pub template_id: &'a str,
    pub layer: String,
    pub prop: &'a str,
    pub visible_text: &'a str,
    pub overridden: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResetChange {
    pub node_id: String,
    pub action: &'static str,
    pub layer: String,
    pub detail: String,
}

impl Document {
    pub fn text_bindings<'a>(&'a self, instance: &'a Instance) -> impl Iterator<Item = TextBinding<'a>> {
        let component = self.components.get(&instance.component_id);
        instance.bindings.iter().filter_map(move |(id, template)| {
            let prop = component?.text_prop_for(template)?;
            let Node::Text(text) = self.nodes.get(id)? else { return None };
            let parent = text.parent_id.as_deref().and_then(|p| self.element(p));
            let layer = parent.and_then(|e| e.attributes.get(crate::NAME_ATTRIBUTE).or(Some(&e.tag)))
                .cloned().unwrap_or_else(|| "Text".into());
            Some(TextBinding {
                node_id: id, template_id: template, layer, prop, visible_text: &text.text,
                overridden: matches!(instance.overrides.get(id), Some(Override::Text { .. })),
            })
        })
    }

    pub fn plan_reset(&self, instance: &str, slot: Option<&str>) -> Result<Transaction, String> {
        match slot {
            Some(name) => Ok(Transaction::new(format!("Reset {name} slot"), self.reset_slot(instance, name)?)),
            None => Ok(Transaction::new("Reset instance", self.reset_instance(instance)?)),
        }
    }

    pub fn review_reset(&self, tx: &Transaction) -> Result<Vec<ResetChange>, String> {
        let after = self.apply(tx).map_err(|e| e.to_string())?.document;
        let mut changes = Vec::new();
        for op in &tx.operations {
            match op {
                Operation::InstanceSetProps { instance_id, props } => {
                    let Some(inst) = self.instances.get(instance_id) else { continue };
                    let Some(next) = after.instances.get(instance_id) else { continue };
                    let defaults = after.effective_props(next)?;
                    for name in props.keys() {
                        let Some(value) = inst.props.get(name) else { continue };
                        let to = defaults.get(name).map(|v| v.display()).unwrap_or_else(|| "Default".into());
                        changes.push(ResetChange {
                            node_id: inst.root_id.clone(), action: "Reset prop", layer: self.layer_name(&inst.root_id),
                            detail: format!("{name}: {} → {to}", value.display()),
                        });
                    }
                }
                Operation::InstanceClearOverride { instance_id, id } | Operation::InstanceSetOverride { instance_id, id, .. } => {
                    let Some(value) = self.instances.get(instance_id).and_then(|i| i.overrides.get(id)) else { continue };
                    let detail = match value {
                        Override::Text { text } => match after.nodes.get(id) {
                            Some(Node::Text(t)) => format!("“{text}” → “{}”", t.text),
                            _ => format!("“{text}”"),
                        },
                        Override::Attributes { properties, .. } | Override::CustomProperties { properties } => {
                            let attributes = match value { Override::Attributes { attributes, .. } => Some(attributes.keys()), _ => None };
                            let keeps_position = matches!(op, Operation::InstanceSetOverride { .. });
                            attributes.into_iter().flatten().chain(properties.keys().filter(|k| !keeps_position || !super::is_placement(k)))
                                .cloned().collect::<Vec<_>>().join(", ")
                        }
                    };
                    changes.push(ResetChange { node_id: id.clone(), action: "Clear override", layer: self.layer_name(id), detail });
                }
                _ => {}
            }
        }
        for (doc, other, action) in [(self, &after, "Remove"), (&after, self, "Restore")] {
            let index = doc.index();
            let mut pending = doc.roots.clone();
            pending.reverse();
            while let Some(id) = pending.pop() {
                pending.extend(index.children(&id).iter().rev().cloned());
                if other.nodes.contains_key(&id) { continue; }
                let parent = doc.nodes[&id].parent_id();
                let detail = doc.instance_rooted_at(&id).and_then(|i| doc.components.get(&i.component_id))
                    .map(|c| format!("{} instance", c.name))
                    .or_else(|| parent.map(|p| format!("In {}", doc.layer_name(p)))).unwrap_or_default();
                changes.push(ResetChange { action, layer: doc.layer_name(&id), node_id: id, detail });
            }
        }
        Ok(changes)
    }
}
