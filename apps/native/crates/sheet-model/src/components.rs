//! Components and instances, as the TS engine has them (`web-components.ts`):
//!
//! - A component is a template subtree of ordinary nodes, parked outside every page (its root
//!   has no parent and is not a document root), plus an optional stylesheet.
//! - An instance is ordinary live nodes plus a record binding each live node to its template
//!   node, and an override journal keyed by live node. Overrides come in three shapes: text,
//!   attributes, and CSS custom properties (merged into styles).
//! - Editing a template node replays onto every bound live node in the same transaction; live
//!   nodes are recomputed from (template, override) so undo stays exact.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{Document, ElementNode, Node, NodeId};

pub const MAX_COMPONENTS: usize = 4_096;
pub const MAX_INSTANCES: usize = 20_000;
pub const MAX_NESTING: usize = 32;

pub const MAX_PROPS: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Component {
    pub id: String,
    pub name: String,
    /// Exactly one root today, as the TS validator requires.
    pub template_root_ids: Vec<NodeId>,
    #[serde(default)]
    pub stylesheet_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The component's interface, as a code component's props: what an instance sets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<PropDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<Box<crate::jsx::Program>>,
}

/// One prop of a component. Names are camelCase identifiers, as JSX props are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PropDef {
    pub name: String,
    #[serde(flatten)]
    pub kind: PropKind,
}

/// What a prop drives. Targets are template node ids.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PropKind {
    String { default: String },
    Number {
        default: serde_json::Number,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        options: Vec<serde_json::Number>,
    },
    /// The text of a template text node; the template's text is the default.
    Text { target: NodeId },
    /// One of `options`, set on the template root as `data-<name>`, so variant looks are
    /// ordinary rules such as `[data-size="lg"] { … }` in the component stylesheet.
    Variant { options: Vec<String>, default: String },
    /// `data-<name>="true|false"` on the root; with a target, `false` hides that node.
    Boolean {
        default: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<NodeId>,
    },
    /// An attribute of a template element (an image's `src`, a link's `href`); the
    /// template's value is the default.
    Attribute { target: NodeId, attribute: String },
    /// The target element's children belong to each instance: free layers, not bound.
    Slot { target: NodeId },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PropValue {
    Bool(bool),
    Number(serde_json::Number),
    Text(String),
}

impl PropValue {
    pub fn as_text(&self) -> Option<&str> {
        match self {
            PropValue::Text(s) => Some(s),
            PropValue::Bool(_) | PropValue::Number(_) => None,
        }
    }

    pub fn display(&self) -> String {
        match self {
            Self::Bool(b) => b.to_string(),
            Self::Number(n) => n.to_string(),
            Self::Text(s) => s.clone(),
        }
    }
}

/// What a prop does to one template node's live copies.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Effect {
    Text(String),
    Attr(String, String),
    RemoveAttr(String),
    Style(String, Option<String>),
    Hide,
}

/// `data-` plus the kebab-case prop name: `iconOnly` → `data-icon-only`.
pub fn data_attribute(name: &str) -> String {
    let mut out = String::from("data-");
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether `name` is a prop name: a JS identifier of ASCII letters and digits, not a
/// name React reserves.
pub fn valid_prop_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_alphanumeric())
        && name.len() <= 48
        && sheet_jsx::identifier(name)
        && !matches!(name, "children" | "key" | "ref" | "style" | "class" | "classname")
}

/// A fresh prop name from a layer label: camelCase letters and digits, numbered past
/// `taken` (`label`, `label2`, …).
pub fn prop_name_from(label: &str, taken: &[&str]) -> String {
    let mut base = String::new();
    let mut upper = false;
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            if base.is_empty() {
                if c.is_ascii_alphabetic() {
                    base.push(c.to_ascii_lowercase());
                }
            } else if upper {
                base.push(c.to_ascii_uppercase());
            } else {
                base.push(c);
            }
            upper = false;
        } else {
            upper = !base.is_empty();
        }
    }
    base.truncate(40);
    if !valid_prop_name(&base) {
        base = "prop".into();
    }
    if !taken.contains(&base.as_str()) {
        return base;
    }
    (2..).map(|n| format!("{base}{n}")).find(|n| !taken.contains(&n.as_str())).unwrap_or(base)
}

impl Component {
    pub fn prop(&self, name: &str) -> Option<&PropDef> {
        self.props.iter().find(|p| p.name == name)
    }

    /// Template element ids whose children each instance owns.
    pub fn slot_targets(&self) -> impl Iterator<Item = &str> {
        self.props.iter().filter_map(|p| if let PropKind::Slot { target } = &p.kind { Some(target.as_str()) } else { None })
    }

    /// Template node → what `values` (falling back to defaults) do to its copies.
    pub(crate) fn effects(&self, values: &BTreeMap<String, PropValue>) -> Result<HashMap<NodeId, Vec<Effect>>, String> {
        let mut out: HashMap<NodeId, Vec<Effect>> = HashMap::new();
        let root = self.template_root_ids.first().cloned().unwrap_or_default();
        for p in &self.props {
            let v = values.get(&p.name);
            match &p.kind {
                PropKind::Text { target } => {
                    if let Some(text) = v.and_then(PropValue::as_text) {
                        out.entry(target.clone()).or_default().push(Effect::Text(text.to_owned()));
                    }
                }
                PropKind::Variant { options, default } => {
                    let chosen = v.and_then(PropValue::as_text).filter(|s| options.iter().any(|o| o == s)).unwrap_or(default);
                    out.entry(root.clone()).or_default().push(Effect::Attr(data_attribute(&p.name), chosen.to_owned()));
                }
                PropKind::Boolean { default, target } => {
                    let on = match v {
                        Some(PropValue::Bool(b)) => *b,
                        _ => *default,
                    };
                    out.entry(root.clone()).or_default().push(Effect::Attr(data_attribute(&p.name), on.to_string()));
                    if let (false, Some(t)) = (on, target) {
                        out.entry(t.clone()).or_default().push(Effect::Hide);
                    }
                }
                PropKind::Attribute { target, attribute } => {
                    if let Some(value) = v.and_then(PropValue::as_text) {
                        out.entry(target.clone()).or_default().push(Effect::Attr(attribute.clone(), value.to_owned()));
                    }
                }
                PropKind::Slot { .. } | PropKind::String { .. } | PropKind::Number { .. } => {}
            }
        }
        if let Some(program) = &self.program {
            program.effects(self, values, &mut out)?;
        }
        Ok(out)
    }

    /// Whether `value` is a value prop `name` accepts; the reason when it is not.
    pub fn check_value(&self, name: &str, value: &PropValue) -> Result<(), String> {
        let def = self.prop(name).ok_or_else(|| {
            let names: Vec<&str> = self.props.iter().map(|p| p.name.as_str()).collect();
            format!("component \"{}\" has no prop `{name}` (its props: {})", self.name, if names.is_empty() { "none".into() } else { names.join(", ") })
        })?;
        match (&def.kind, value) {
            (PropKind::Slot { .. }, _) => Err(format!("`{name}` is a slot: put layers inside the instance's slot element instead of setting a value")),
            (PropKind::Boolean { .. }, PropValue::Bool(_)) => Ok(()),
            (PropKind::Boolean { .. }, _) => Err(format!("`{name}` is a boolean prop: pass true or false")),
            (PropKind::Number { options, .. }, PropValue::Number(n)) if options.is_empty() || options.contains(n) => Ok(()),
            (PropKind::Number { options, .. }, _) => Err(if options.is_empty() {
                format!("`{name}` takes a number")
            } else {
                format!("`{name}` must be one of {options:?}")
            }),
            (_, PropValue::Bool(_) | PropValue::Number(_)) => Err(format!("`{name}` takes a string")),
            (PropKind::Variant { options, .. }, PropValue::Text(s)) if !options.contains(s) => Err(format!("`{name}` is one of {}, not \"{s}\"", options.join(", "))),
            (_, PropValue::Text(s)) if s.chars().count() > 10_000 => Err(format!("the value for `{name}` is over 10000 characters")),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Override {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "attributes")]
    Attributes {
        attributes: BTreeMap<String, Option<String>>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        properties: BTreeMap<String, Option<String>>,
    },
    #[serde(rename = "custom-properties")]
    CustomProperties { properties: BTreeMap<String, Option<String>> },
}

impl Override {
    pub(crate) fn same_kind(&self, other: &Override) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub id: String,
    pub component_id: String,
    pub root_id: NodeId,
    /// Live node → template node.
    #[serde(default)]
    pub bindings: BTreeMap<NodeId, NodeId>,
    /// Live node → its divergence from the template.
    #[serde(default)]
    pub overrides: BTreeMap<NodeId, Override>,
    /// Prop name → value; props it leaves out take the component's defaults.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, PropValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Box<crate::component_sync::UsageLink>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub populated: bool,
}

/// A bound live node: which instance holds it and which template node it mirrors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub instance: String,
    pub template: NodeId,
}

fn merge_record(target: &mut crate::Props, patch: &BTreeMap<String, Option<String>>) {
    for (k, v) in patch {
        match v {
            Some(v) => {
                target.insert(k.into(), v.clone());
            }
            None => {
                target.remove(k.as_str());
            }
        }
    }
}

impl Document {
    /// Every node reachable from the components' template roots.
    pub fn template_members(&self) -> HashSet<NodeId> {
        if self.components.is_empty() {
            return HashSet::new();
        }
        let roots: HashSet<&str> = self.components.values().flat_map(|c| c.template_root_ids.iter().map(String::as_str)).collect();
        let mut out = HashSet::new();
        for id in self.nodes.keys() {
            if self.top_of(id).is_some_and(|top| roots.contains(top)) {
                out.insert(id.clone());
            }
        }
        out
    }

    /// The null-parent ancestor of `id` (itself when it has no parent).
    pub fn top_of<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        let mut at = id;
        let mut steps = 0;
        while let Some(parent) = self.nodes.get(at)?.parent_id() {
            at = parent;
            steps += 1;
            if steps > crate::MAX_NODES {
                return None;
            }
        }
        Some(at)
    }

    /// The component whose template holds `id`, or `None` for live nodes.
    pub fn template_owner(&self, id: &str) -> Option<String> {
        if self.components.is_empty() {
            return None;
        }
        let top = self.top_of(id)?;
        self.components.values().find(|c| c.template_root_ids.iter().any(|r| r == top)).map(|c| c.id.clone())
    }

    /// Check one layer without copying every binding in the design.
    pub fn is_bound(&self, id: &str) -> bool {
        self.instances.values().any(|inst| inst.bindings.contains_key(id))
    }

    /// Live node → its binding, across every instance.
    pub fn bound_index(&self) -> HashMap<NodeId, Binding> {
        let mut out = HashMap::new();
        for inst in self.instances.values() {
            for (live, template) in &inst.bindings {
                if inst.root_id == *live || !out.contains_key(live) {
                    out.insert(live.clone(), Binding { instance: inst.id.clone(), template: template.clone() });
                }
            }
        }
        out
    }

    /// The instance whose root is `id`.
    pub fn instance_rooted_at(&self, id: &str) -> Option<&Instance> {
        self.instances.values().find(|i| i.root_id == id)
    }

    /// Live slot elements: bound nodes whose template node is a slot target, so their
    /// children belong to the instance.
    pub fn live_slots(&self) -> HashSet<NodeId> {
        let mut out = HashSet::new();
        for inst in self.instances.values() {
            let Some(c) = self.components.get(&inst.component_id) else { continue };
            let targets: HashSet<&str> = c.slot_targets().collect();
            if targets.is_empty() {
                continue;
            }
            out.extend(inst.bindings.iter().filter(|(_, t)| targets.contains(t.as_str())).map(|(l, _)| l.clone()));
        }
        out
    }

    /// Whether layers may be inserted into or moved under `id`: anything but a bound
    /// instance node, except an instance's slot element.
    pub fn accepts_children(&self, id: &str) -> bool {
        !self.is_bound(id) || self.live_slots().contains(id)
    }

    pub(crate) fn populated_slot(&self, id: &str) -> bool {
        self.instances.values().any(|i| i.populated && i.bindings.get(id).is_some_and(|target| {
            self.components.get(&i.component_id).is_some_and(|c| c.slot_targets().any(|t| t == target))
        }))
    }

    /// The slot prop of `component` that `id` (a template node) sits under, as default
    /// content: such nodes are copied into instances once and never bound.
    pub fn in_slot_defaults(&self, id: &str) -> bool {
        let Some(owner) = self.template_owner(id).and_then(|c| self.components.get(&c)) else { return false };
        let targets: HashSet<&str> = owner.slot_targets().collect();
        let mut at = self.nodes.get(id).and_then(Node::parent_id);
        while let Some(p) = at {
            if targets.contains(p) || self.populated_slot(p) {
                return true;
            }
            at = self.nodes.get(p).and_then(Node::parent_id);
        }
        false
    }

    /// The reason `props` cannot be `component`'s props, if any.
    pub fn check_props(&self, component: &Component, props: &[PropDef]) -> Result<(), String> {
        if props.len() > MAX_PROPS {
            return Err(format!("a component has at most {MAX_PROPS} props"));
        }
        let mut names = HashSet::new();
        let mut locals = HashSet::new();
        let mut slots: Vec<&str> = Vec::new();
        for p in props {
            // `children` is React's own slot; only a slot may take that name.
            let children_slot = p.name == "children" && matches!(p.kind, PropKind::Slot { .. });
            let attribute = sheet_jsx::attribute_prop(&p.name)
                && !matches!(p.kind, PropKind::Slot { .. } | PropKind::Variant { .. });
            if !valid_prop_name(&p.name) && !children_slot && !attribute {
                return Err(format!("\"{}\" is not a prop name: use a camelCase identifier of letters and digits, such as label or iconOnly, or an aria-* or data-* name for a value prop, and not key, ref or style (children only for a slot)", p.name));
            }
            if !names.insert(p.name.as_str()) {
                return Err(format!("the prop `{}` is declared twice", p.name));
            }
            if !locals.insert(sheet_jsx::prop_local(&p.name)) {
                return Err(format!("`{}` would share the local name `{}` with another prop; rename one", p.name, sheet_jsx::prop_local(&p.name)));
            }
            let in_template = |t: &str| self.template_owner(t).as_deref() == Some(component.id.as_str());
            let target = match &p.kind {
                PropKind::String { .. } => None,
                PropKind::Number { default, options } => {
                    if options.len() > 32 || (!options.is_empty() && !options.contains(default)) {
                        return Err(format!("`{}` needs at most 32 numeric options including the default", p.name));
                    }
                    None
                }
                PropKind::Text { target, .. } => {
                    if !matches!(self.nodes.get(target), Some(Node::Text(_))) {
                        return Err(format!("the text prop `{}` must target a text node, and `{target}` is not one", p.name));
                    }
                    Some(target)
                }
                PropKind::Variant { options, default } => {
                    if options.is_empty() || options.len() > 32 {
                        return Err(format!("the variant prop `{}` needs 1 to 32 options", p.name));
                    }
                    if options.iter().any(|o| o.is_empty() || o.len() > 64 || o.contains('"')) {
                        return Err(format!("each option of `{}` needs 1 to 64 characters without quotes", p.name));
                    }
                    if !options.contains(default) {
                        return Err(format!("the default of `{}` (\"{default}\") must be one of its options", p.name));
                    }
                    None
                }
                PropKind::Boolean { target, .. } => target.as_ref(),
                PropKind::Attribute { target, attribute, .. } => {
                    let ok = !attribute.is_empty() && attribute.len() <= 64 && attribute.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ':' || c == '_');
                    if !ok || attribute.starts_with("data-sheet") || attribute == "style" {
                        return Err(format!("`{attribute}` cannot be the attribute of prop `{}`", p.name));
                    }
                    Some(target)
                }
                PropKind::Slot { target } => {
                    slots.push(target);
                    Some(target)
                }
            };
            if let Some(t) = target {
                if !in_template(t) {
                    return Err(format!("prop `{}` targets `{t}`, which is not in the template of \"{}\"", p.name, component.name));
                }
                if !matches!(p.kind, PropKind::Text { .. }) && !matches!(self.nodes.get(t), Some(Node::Element(_))) {
                    return Err(format!("prop `{}` must target an element, and `{t}` is not one", p.name));
                }
            }
        }
        // Targets inside a slot's default content are never bound, so props cannot reach them.
        let under_slot = |id: &str| {
            let mut at = self.nodes.get(id).and_then(Node::parent_id);
            while let Some(p) = at {
                if slots.contains(&p) {
                    return true;
                }
                at = self.nodes.get(p).and_then(Node::parent_id);
            }
            false
        };
        for p in props {
            let t = match &p.kind {
                PropKind::Text { target, .. } | PropKind::Attribute { target, .. } | PropKind::Slot { target } => Some(target),
                PropKind::Boolean { target, .. } => target.as_ref(),
                PropKind::Variant { .. } | PropKind::String { .. } | PropKind::Number { .. } => None,
            };
            if let Some(t) = t
                && under_slot(t)
            {
                return Err(format!("prop `{}` targets `{t}`, inside a slot's default content; slot content belongs to each instance", p.name));
            }
        }
        Ok(())
    }

    pub(crate) fn enclosing_instance(&self, inst: &Instance) -> Option<(&Instance, &Instance)> {
        self.instances.values().find_map(|parent| {
            if parent.id == inst.id {
                return None;
            }
            let template = parent.bindings.get(&inst.root_id)?;
            let nested = self.instance_rooted_at(template)?;
            (nested.component_id == inst.component_id).then_some((parent, nested))
        })
    }

    pub fn parent_instance(&self, inst: &Instance) -> Option<&Instance> {
        self.enclosing_instance(inst).map(|(parent, _)| parent)
    }

    pub fn effective_props(&self, inst: &Instance) -> Result<BTreeMap<String, PropValue>, String> {
        self.resolve_props(inst, 0)
    }

    fn resolve_props(&self, inst: &Instance, depth: usize) -> Result<BTreeMap<String, PropValue>, String> {
        if depth >= MAX_NESTING {
            return Err("Components are nested too deeply. Check the component references.".into());
        }
        let Some((parent, template)) = self.enclosing_instance(inst) else { return Ok(inst.props.clone()) };
        let mut values = template.props.clone();
        if let Some(owner) = self.components.get(&parent.component_id)
            && let Some(program) = &owner.program
            && let Some(part) = program.parts.get(&template.root_id)
            && !part.forward.is_empty()
        {
            let inputs = program.inputs(owner, &self.resolve_props(parent, depth + 1)?);
            let child = self.components.get(&inst.component_id).ok_or("The nested component is missing.")?;
            for (name, expression) in &part.forward {
                if let Some(value) = PropValue::from_jsx(expression.eval(&inputs)) {
                    child.check_value(name, &value)?;
                    values.insert(name.clone(), value);
                } else {
                    values.remove(name);
                }
            }
        }
        values.extend(inst.props.clone());
        Ok(values)
    }

    pub(crate) fn resolved_instance<'a>(&self, inst: &'a Instance) -> Result<std::borrow::Cow<'a, Instance>, String> {
        let Some((_, template)) = self.enclosing_instance(inst) else {
            return Ok(std::borrow::Cow::Borrowed(inst));
        };
        let mut resolved = inst.clone();
        resolved.props = self.effective_props(inst)?;
        resolved.inherit_overrides(template);
        Ok(std::borrow::Cow::Owned(resolved))
    }

    pub(crate) fn render_live(&self, inst: &Instance, live: &str) -> Result<Option<Node>, String> {
        let inst = self.resolved_instance(inst)?;
        let c = self.components.get(&inst.component_id).ok_or("The component is missing. Reload the design.")?;
        self.render_part(&inst, live, &c.effects(&inst.props)?)
    }

    pub(crate) fn render_part(&self, inst: &Instance, live: &str, effects: &HashMap<NodeId, Vec<Effect>>) -> Result<Option<Node>, String> {
        let Some(template_id) = inst.bindings.get(live) else { return Ok(None) };
        let (Some(t), Some(l)) = (self.nodes.get(template_id), self.nodes.get(live)) else { return Ok(None) };
        let fx = effects.get(template_id).map(Vec::as_slice).unwrap_or(&[]);
        let mut node = live_from_template(t, l, fx, inst.overrides.get(live))?;
        if let Node::Element(e) = &mut node {
            crate::interactions::remap_element(e, |target| {
                inst.bindings.iter().find(|(_, template)| template.as_str() == target).map(|(live, _)| live.clone())
                    .or_else(|| {
                        let copy = format!("{}-{target}", inst.root_id);
                        let parent = self.nodes.get(target)?.parent_id()?;
                        let expected_parent = if inst.bindings.get(&inst.root_id).is_some_and(|root| root == parent) {
                            inst.root_id.clone()
                        } else {
                            format!("{}-{parent}", inst.root_id)
                        };
                        (self.nodes.get(&copy)?.parent_id() == Some(&expected_parent)).then_some(copy)
                    })
            });
        }
        Ok(Some(node))
    }

    /// Recomputes every bound node of instance `id`.
    pub(crate) fn rerender_instance(&mut self, id: &str, changed: &mut HashSet<NodeId>) -> Result<(), String> {
        let roots: HashMap<_, _> = self.instances.values().map(|i| (i.root_id.as_str(), i.id.as_str())).collect();
        let mut stack = vec![id];
        let mut seen = HashSet::new();
        while let Some(current) = stack.pop() {
            if !seen.insert(current) {
                return Err("A cycle in the nested components prevents updating this instance.".into());
            }
            let Some(inst) = self.instances.get(current) else { continue };
            let inst = self.resolved_instance(inst)?;
            let component = self.components.get(&inst.component_id).ok_or("The component is missing. Reload the design.")?;
            let effects = component.effects(&inst.props)?;
            for live in inst.bindings.keys() {
                if live != &inst.root_id && let Some(child) = roots.get(live.as_str()) {
                    stack.push(child);
                    continue;
                }
                if let Some(node) = self.render_part(&inst, live, &effects)?
                    && self.nodes.get(live) != Some(&node)
                {
                    changed.insert(live.clone());
                    self.nodes.insert(live.clone(), node);
                }
            }
        }
        Ok(())
    }

    /// The expanded copies of nested record `nested` (rooted in a template) in every
    /// instance of the template's component.
    pub(crate) fn expanded_copies(&self, nested: &Instance) -> Vec<String> {
        let Some(owner) = self.template_owner(&nested.root_id) else { return Vec::new() };
        self.instances_of(&owner)
            .into_iter()
            .filter_map(|outer| self.bound_clone(&outer, &nested.root_id))
            .filter_map(|copy_root| self.instance_rooted_at(&copy_root).map(|i| i.id.clone()))
            .collect()
    }

    pub(crate) fn instances_of(&self, component: &str) -> Vec<String> {
        self.instances.values().filter(|i| i.component_id == component).map(|i| i.id.clone()).collect()
    }

    pub(crate) fn materialized_instances(&self, component: &str) -> Vec<String> {
        self.instances.values().filter(|i| i.component_id == component && (i.populated || self.template_owner(&i.root_id).is_none())).map(|i| i.id.clone()).collect()
    }

    /// The live clone of `template` within instance `inst`.
    pub(crate) fn bound_clone(&self, inst: &str, template: &str) -> Option<NodeId> {
        let i = self.instances.get(inst)?;
        i.bindings.iter().find(|(live, t)| t.as_str() == template && self.nodes.contains_key(*live)).map(|(l, _)| l.clone())
    }

    pub(crate) fn component_parts(&self, root: &str) -> Vec<NodeId> {
        let index = self.index();
        let nested: HashSet<_> = self.instances.values().filter(|i| i.populated).map(|i| i.root_id.as_str()).collect();
        let mut parts = Vec::new();
        let mut stack = vec![root.to_owned()];
        while let Some(id) = stack.pop() {
            if !nested.contains(id.as_str()) {
                stack.extend(index.children(&id).iter().rev().cloned());
            }
            parts.push(id);
        }
        parts
    }

    /// Records rooted inside `component`'s template: nested placeholders.
    fn nested_records_of(&self, component: &str) -> Vec<Instance> {
        self.instances.values().filter(|i| self.template_owner(&i.root_id).as_deref() == Some(component)).cloned().collect()
    }

    /// Whether putting an instance of `to` inside `from`'s template would make a cycle.
    pub fn creates_cycle(&self, from: &str, to: &str) -> bool {
        if from == to {
            return true;
        }
        // Edges: component X → C when an instance of C sits inside X's template.
        let mut edges: HashMap<String, Vec<String>> = HashMap::new();
        for inst in self.instances.values() {
            if let Some(owner) = self.template_owner(&inst.root_id) {
                edges.entry(owner).or_default().push(inst.component_id.clone());
            }
        }
        // Would `to` reach `from`?
        let mut stack = vec![to.to_owned()];
        let mut seen = HashSet::new();
        while let Some(c) = stack.pop() {
            if c == from {
                return true;
            }
            if seen.insert(c.clone()) {
                stack.extend(edges.get(&c).cloned().unwrap_or_default());
            }
        }
        false
    }
}

/// A live node recomputed from its template, the prop effects on it, and its override.
pub(crate) fn live_from_template(template: &Node, live: &Node, effects: &[Effect], ov: Option<&Override>) -> Result<Node, String> {
    match (template, live) {
        (Node::Text(t), Node::Text(l)) => {
            let mut text = t.text.clone();
            for fx in effects {
                if let Effect::Text(s) = fx {
                    text.clone_from(s);
                }
            }
            if let Some(Override::Text { text: o }) = ov {
                text.clone_from(o);
            }
            Ok(Node::Text(crate::TextNode { text, ..l.clone() }))
        }
        (Node::Element(t), Node::Element(l)) => {
            let mut e = ElementNode { tag: t.tag.clone(), attributes: t.attributes.clone(), styles: t.styles.clone(), ..l.clone() };
            for fx in effects {
                match fx {
                    Effect::Attr(k, v) => {
                        e.attributes.insert(k.into(), v.clone());
                    }
                    Effect::RemoveAttr(k) => {
                        e.attributes.remove(k.as_str());
                    }
                    Effect::Style(k, Some(v)) => {
                        e.styles.insert(k.into(), v.clone());
                    }
                    Effect::Style(k, None) => {
                        e.styles.remove(k.as_str());
                    }
                    Effect::Text(_) | Effect::Hide => {}
                }
            }
            match ov {
                None => {}
                Some(Override::Text { .. }) => return Err(format!("a text override cannot apply to element {}", l.id)),
                Some(Override::Attributes { attributes, properties }) => {
                    merge_record(&mut e.attributes, attributes);
                    merge_record(&mut e.styles, properties);
                }
                Some(Override::CustomProperties { properties }) => merge_record(&mut e.styles, properties),
            }
            if effects.iter().any(|fx| matches!(fx, Effect::Hide)) {
                e.styles.insert("display".into(), "none".into());
            }
            Ok(Node::Element(e))
        }
        _ => Err(format!("instance binding kind does not match for {}", live.id())),
    }
}

/// The id of template node `child`'s copy in the instance at `live_root`. Two copies of a design
/// that apply the same transaction give it the same one.
pub(crate) fn copy_id(doc: &Document, live_root: &str, child: &Node) -> NodeId {
    let stable = format!("{live_root}-{}", child.id());
    free(stable, |id| doc.nodes.contains_key(id))
}

/// The id of the record for an instance a component contains, whose live root is `root`.
fn record_id(doc: &Document, root: &str) -> String {
    let stable = format!("{root}-instance");
    free(stable, |id| doc.instances.contains_key(id))
}

/// `id`, or the first of `id-2`, `id-3`, … that isn't taken.
fn free(id: String, taken: impl Fn(&str) -> bool) -> String {
    if !taken(&id) { return id; }
    let mut n = 2;
    loop {
        let next = format!("{id}-{n}");
        if !taken(&next) { return next; }
        n += 1;
    }
}

/// Fills live root `live_root` with `component`'s template content, cloning the template's
/// descendants beneath it and expanding nested placeholders. Extends `bindings`.
pub(crate) fn fill_instance(doc: &mut Document, component: &Component, live_root: &str, bindings: &mut BTreeMap<NodeId, NodeId>, changed: &mut HashSet<NodeId>, depth: usize) -> Result<(), String> {
    if depth > MAX_NESTING {
        return Err("components nest deeper than 32 levels".into());
    }
    let template_root = component.template_root_ids.first().and_then(|id| doc.nodes.get(id)).cloned();
    let (Some(Node::Element(t)), Some(Node::Element(l))) = (template_root, doc.nodes.get(live_root).cloned()) else {
        return Err(format!("an instance of component {} cannot be built: its template root is missing", component.id));
    };
    doc.nodes.insert(live_root.to_owned(), Node::Element(ElementNode { tag: t.tag.clone(), attributes: t.attributes.clone(), styles: t.styles.clone(), ..l }));
    bindings.insert(live_root.to_owned(), t.id.clone());
    changed.insert(live_root.to_owned());
    let slots: HashSet<String> = component.slot_targets().map(str::to_owned).collect();
    let nested = doc.nested_records_of(&component.id);
    let populated: HashSet<_> = nested.iter().filter(|i| i.populated).map(|i| i.root_id.as_str()).collect();
    let index = doc.index();
    let mut clone_map: HashMap<NodeId, NodeId> = HashMap::from([(t.id.clone(), live_root.to_owned())]);
    // (template parent, live parent, whether the copies are a slot's default content).
    let mut stack = vec![(t.id.clone(), live_root.to_owned(), false)];
    while let Some((tp, lp, in_slot)) = stack.pop() {
        let unbound = in_slot || slots.contains(&tp) || populated.contains(tp.as_str());
        for child_id in index.children(&tp) {
            let child = doc.nodes[child_id].clone();
            if doc.nodes.len() >= crate::MAX_NODES {
                return Err(format!("The component expansion would exceed {} layers", crate::MAX_NODES));
            }
            let mut clone = child.clone();
            // Copies are named after the instance root and the template node, so a caller
            // that chose the root id can address a copy (a slot) in the same transaction.
            let new_id = copy_id(doc, live_root, &child);
            clone.set_id(new_id.clone());
            clone.set_place(Some(lp.clone()), child.order());
            doc.nodes.insert(new_id.clone(), clone);
            if !unbound {
                bindings.insert(new_id.clone(), child.id().to_owned());
            }
            clone_map.insert(child.id().to_owned(), new_id.clone());
            changed.insert(new_id.clone());
            if matches!(child, Node::Element(_)) {
                stack.push((child.id().to_owned(), new_id, unbound));
            }
        }
    }
    for live in clone_map.values() {
        if let Some(Node::Element(element)) = doc.nodes.get_mut(live) {
            crate::interactions::remap_element(element, |target| clone_map.get(target).cloned());
        }
    }
    for nested in nested {
        if let Some(placeholder) = clone_map.get(&nested.root_id).cloned() {
            if nested.populated {
                if doc.instances.len() >= MAX_INSTANCES {
                    return Err("the document has too many instances".into());
                }
                let mut record = crate::clipboard::copy_instance(&nested, &clone_map)?;
                if bindings.contains_key(&record.root_id) {
                    record.props.clear();
                    record.overrides.clear();
                }
                record.id = record_id(doc, &record.root_id);
                doc.instances.insert(record.id.clone(), record);
            } else {
                expand_nested(doc, &nested, &placeholder, changed, depth + 1)?;
            }
        }
    }
    Ok(())
}

/// Materializes a template placeholder's live clone and records it as its own instance.
pub(crate) fn expand_nested(doc: &mut Document, nested: &Instance, live_placeholder: &str, changed: &mut HashSet<NodeId>, depth: usize) -> Result<(), String> {
    if doc.instances.len() >= MAX_INSTANCES {
        return Err("the document has too many instances".into());
    }
    let component = doc.components.get(&nested.component_id).cloned().ok_or_else(|| format!("component {} does not exist", nested.component_id))?;
    let mut bindings = BTreeMap::new();
    fill_instance(doc, &component, live_placeholder, &mut bindings, changed, depth)?;
    let id = record_id(doc, live_placeholder);
    let props = if doc.in_slot_defaults(&nested.root_id) { nested.props.clone() } else { BTreeMap::new() };
    doc.instances.insert(id.clone(), Instance { id: id.clone(), component_id: component.id.clone(), root_id: live_placeholder.to_owned(), bindings, overrides: BTreeMap::new(), props, source: None, populated: false });
    doc.rerender_instance(&id, changed)
}

/// Removes `nodes` (live copies) from instance `id`'s bindings and overrides, for nodes that
/// became a slot's content.
pub(crate) fn unbind(doc: &mut Document, id: &str, nodes: &HashSet<NodeId>) {
    if let Some(rec) = doc.instances.get_mut(id) {
        rec.bindings.retain(|l, _| !nodes.contains(l));
        rec.overrides.retain(|l, _| !nodes.contains(l));
    }
}

/// Drops instance records (or their bindings) that name removed nodes; returns snapshots of
/// every record it touched, for `instance.restore` on undo.
pub(crate) fn prune_records(doc: &mut Document, removed: &HashSet<NodeId>) -> Vec<Instance> {
    let mut snaps = Vec::new();
    let ids: Vec<String> = doc.instances.keys().cloned().collect();
    for id in ids {
        let Some(inst) = doc.instances.get(&id).cloned() else { continue };
        if removed.contains(&inst.root_id) {
            snaps.push(inst);
            doc.instances.remove(&id);
            continue;
        }
        let touched = inst.bindings.iter().any(|(l, t)| removed.contains(l) || removed.contains(t));
        if !touched {
            continue;
        }
        snaps.push(inst.clone());
        if let Some(rec) = doc.instances.get_mut(&id) {
            rec.bindings.retain(|l, t| !removed.contains(l) && !removed.contains(t));
            rec.overrides.retain(|l, _| !removed.contains(l));
        }
    }
    snaps
}

/// Recomputes every live node bound to template node `template` (after a template patch).
pub(crate) fn propagate_patch(doc: &mut Document, template: &str, changed: &mut HashSet<NodeId>) -> Result<(), String> {
    let targets: Vec<(String, NodeId)> = doc
        .instances
        .values()
        .flat_map(|i| i.bindings.iter().filter(|(_, tid)| tid.as_str() == template).map(|(l, _)| (i.id.clone(), l.clone())))
        .collect();
    let nested_roots: HashSet<NodeId> = doc.instances.values().map(|i| i.root_id.clone()).collect();
    for (inst_id, live_id) in targets {
        let Some(inst) = doc.instances.get(&inst_id) else { continue };
        // A nested instance's root follows its own component, not the outer placeholder.
        if nested_roots.contains(&live_id) && inst.root_id != live_id {
            continue;
        }
        if let Some(node) = doc.render_live(inst, &live_id)? {
            doc.nodes.insert(live_id.clone(), node);
            changed.insert(live_id);
        }
    }
    Ok(())
}

/// Every node in `id`'s subtree, parents first.
pub(crate) fn subtree(doc: &Document, id: &str) -> Vec<NodeId> {
    let index = doc.index();
    let mut out = vec![id.to_owned()];
    out.extend(doc.descendants(&index, id));
    out
}
