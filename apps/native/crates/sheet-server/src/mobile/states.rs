//! Compile finite visual states using Sheet's own action and cascade rules.
//! Native fields, switches and sliders keep their independent values on the
//! device, so adding a switch doesn't double the number of layouts we export.

use std::{collections::BTreeMap, sync::Arc};
use sheet_model::{Document, Node, NodeId, controls::{self, Change, Controls, Input}, interactions::{Action, Trigger, web_url}};

use super::{Builder, MAX_STATES, layer::Canvas, model::Handler};

#[derive(Default, Clone, PartialEq, Eq)]
pub(super) struct Changes {
    attributes: BTreeMap<(NodeId, String), Option<String>>,
    texts: BTreeMap<NodeId, String>,
}

impl Changes {
    pub fn apply(&self, source: &Arc<Document>) -> Document {
        let mut doc = (**source).clone();
        for ((id, key), value) in &self.attributes {
            let Some(Node::Element(node)) = doc.nodes.get_mut(id) else { continue };
            if let Some(value) = value {
                node.attributes.insert(key.into(), value.clone());
            } else {
                node.attributes.remove(key.as_str());
            }
        }
        for (id, value) in &self.texts {
            if let Some(Node::Text(node)) = doc.nodes.get_mut(id) { node.text.clone_from(value); }
        }
        doc
    }

    fn set(&mut self, original: &Document, id: &str, name: &str, value: Option<String>) {
        let key = (id.to_owned(), name.to_owned());
        if original.element(id).and_then(|e| e.attributes.get(name)) == value.as_ref() {
            self.attributes.remove(&key);
        } else {
            self.attributes.insert(key, value);
        }
    }
}

impl Canvas<'_> {
    pub(super) fn actions(&mut self, builder: &mut Builder<'_>, id: &str, handler: &mut Handler) -> Result<(), String> {
        let Some(node) = self.doc.element(id) else { return Ok(()) };
        let bindings = self.doc.interactions(id);
        let mut next = self.state.clone();
        let original = builder.source;
        let mut bound = false;
        let has_click = bindings.iter().any(|binding| matches!(binding.trigger, Trigger::Click));
        for binding in bindings {
            match binding.trigger {
                Trigger::Click => {}
                Trigger::AfterDelay { ms } if !has_click && !bound => handler.delay = ms.max(1),
                _ => {
                    builder.warnings.insert("Only tap and simple delay triggers are carried over. Check other triggers in Sheet.");
                    continue;
                }
            }
            bound = true;
            // Each native screen owns its visual states. Do not generate a
            // duplicate state for a mutation that cannot affect this screen.
            if let Action::SetAttribute { target, .. } | Action::ToggleClass { target, .. }
                | Action::SetVariant { instance: target, .. } = &binding.action
                && !std::iter::successors(Some(target.as_str()), |id| original.nodes.get(*id)?.parent_id())
                    .any(|id| id == self.frame)
            {
                builder.warnings.insert("Changes to layers on other screens are not carried over. Share the state in your native app.");
                continue;
            }
            match binding.action {
                Action::Navigate { frame, .. } if (builder.eligible)(&frame) => {
                    let index = builder.frames.iter().position(|f| f == &frame).unwrap_or_else(|| {
                        builder.frames.push(frame);
                        builder.frames.len() - 1
                    });
                    handler.route = Some(index);
                }
                Action::Navigate { .. } => {
                    builder.warnings.insert("A navigation target outside the mobile frames on this page was skipped.");
                }
                Action::Back => handler.back = true,
                Action::OpenUrl { url } if handler.delay == 0 && web_url(&url) => handler.link = url,
                Action::SetAttribute { target, name, value } => {
                    let name = name.to_ascii_lowercase();
                    if name == "checked" && let Some(input) = original.element(&target)
                        && Input::of(&input.tag, &input.attributes) == Some(Input::Radio)
                    {
                        handler.radio_changes.push((builder.layer_key(&target), value.is_some()));
                    }
                    next.set(original, &target, &name, value);
                }
                Action::SetVariant { instance, prop, value } => {
                    next.set(original, &instance, &sheet_model::components::data_attribute(&prop), Some(value));
                }
                Action::SetVariableMode { mode } => next.set(original, self.frame, "data-theme", Some(mode)),
                Action::ToggleClass { target, class } => {
                    let key = (target.clone(), "class".to_owned());
                    let value = next.attributes.get(&key).map(|v| v.as_deref())
                        .unwrap_or_else(|| original.element(&target)?.attributes.get("class").map(String::as_str));
                    let mut names: Vec<_> = value.unwrap_or_default().split_ascii_whitespace().collect();
                    if names.contains(&class.as_str()) { names.retain(|n| *n != class); }
                    else { names.push(&class); }
                    let value = if names.is_empty() && original.element(&target).is_some_and(|e| !e.attributes.contains_key("class")) {
                        None
                    } else { Some(names.join(" ")) };
                    next.set(original, &target, "class", value);
                }
                Action::PlayAnimation { .. } | Action::ScrollTo { .. } | Action::OpenUrl { .. } => {
                    builder.warnings.insert("An animation, scroll command or automatic link needs a native handler.");
                }
            }
        }
        if !bound && node.tag == "a"
            && let Some(href) = node.attributes.get("href").filter(|v| web_url(v))
        {
            handler.link.clone_from(href);
        }
        if !bound && controls::is_control(node) {
            if !node.attributes.contains_key("data-state") && !node.attributes.contains_key("aria-controls")
                && (node.attributes.contains_key("aria-pressed") || node.attributes.contains_key("aria-checked") || node.attributes.contains_key("aria-selected"))
            {
                if matches!(builder.toggles, super::Toggles::Static) {
                    builder.warnings.insert("Too many combinations of custom ARIA toggles. These toggles are static in Expo. Use native inputs or add handlers in your app.");
                    return Ok(());
                }
                builder.toggles = super::Toggles::Used;
            }
            for change in Controls::new(self.doc, self.frame).press(Some(id)) {
                match change {
                    Change::Attribute { id, name, value } => next.set(original, &id, &name, value),
                    Change::Text { id, text } => {
                        if matches!(original.nodes.get(&id), Some(Node::Text(t)) if t.text == text) {
                            next.texts.remove(&id);
                        } else {
                            next.texts.insert(id, text);
                        }
                    }
                    Change::Place { .. } => { builder.warnings.insert("Floating popovers use the positions authored in Sheet."); }
                }
            }
        }
        if next != *self.state {
            let index = match self.states.iter().position(|s| *s == next) {
                Some(index) => index,
                None if self.states.len() >= MAX_STATES => {
                    return Err(super::STATE_LIMIT.into());
                }
                None => {
                    self.states.push(next);
                    self.states.len() - 1
                }
            };
            handler.next = Some(index);
        }
        Ok(())
    }
}
