//! Components and instances, as the TS engine has them (`web-components.ts`):
//!
//! - A component is a template subtree of ordinary nodes, parked outside every page (its root
//!   has no parent and is not a document root), plus an optional stylesheet.
//! - An instance is ordinary live nodes plus a record binding each live node to its template
//!   node, and an override journal keyed by live node. Overrides come in three shapes: text,
//!   attributes, and CSS custom properties (merged into styles).
//! - Editing a template node replays onto every bound live node in the same transaction; live
//!   nodes are recomputed from (template, override) so undo stays exact.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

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
    /// Inline style edits, including those kept alongside attribute overrides.
    pub fn styles(&self) -> Option<&BTreeMap<String, Option<String>>> {
        match self {
            Self::Attributes { properties, .. } | Self::CustomProperties { properties } => Some(properties),
            Self::Text { .. } => None,
        }
    }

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

    /// Component → the template layers each instance binds a copy of. What a slot or a populated
    /// nested instance holds by default is copied once and never bound.
    fn bound_parts(&self) -> HashMap<&str, HashSet<NodeId>> {
        let index = self.index();
        let populated: HashSet<&str> = self.instances.values().filter(|i| i.populated).map(|i| i.root_id.as_str()).collect();
        let parts = |component: &Component| {
            let slots: HashSet<&str> = component.slot_targets().collect();
            let mut parts = HashSet::new();
            let mut stack = component.template_root_ids.clone();
            while let Some(id) = stack.pop() {
                if !slots.contains(id.as_str()) && !populated.contains(id.as_str()) {
                    stack.extend(index.children(&id).iter().cloned());
                }
                parts.insert(id);
            }
            parts
        };
        self.components.values().map(|component| (component.id.as_str(), parts(component))).collect()
    }

    /// Instances without a copy of some layer their template binds.
    pub(crate) fn short_instances(&self) -> BTreeSet<String> {
        if self.instances.is_empty() {
            return BTreeSet::new();
        }
        let parts = self.bound_parts();
        let templates = self.template_members();
        let short = |inst: &&Instance| {
            let bound: HashSet<&str> = inst.bindings.values().map(String::as_str).collect();
            (inst.populated || !templates.contains(&inst.root_id))
                && parts.get(inst.component_id.as_str()).is_some_and(|parts| parts.iter().any(|part| !bound.contains(part.as_str())))
        };
        self.instances.values().filter(short).map(|inst| inst.id.clone()).collect()
    }

    /// The override that gives a copy the look layer `live` of instance `id` has here, were it
    /// bound as in `bindings`. `like` is the one it had while it was. The outer `None` is a look no
    /// override can give; the inner one, the look every copy has.
    pub(crate) fn look_as_override(&self, id: &str, bindings: &BTreeMap<NodeId, NodeId>, live: &str, like: Option<&Override>) -> Option<Option<Override>> {
        // A nested instance's root follows its own component, and a detached one is no copy. The
        // template can have a plain layer there by now, which `drop_replaced` sees to.
        let (component, template) = (|root: &str| self.instance_rooted_at(root).map(|inst| inst.component_id.as_str()), bindings.get(live)?);
        match (component(live), component(template)) {
            _ if !self.alike(live, template) => return None,
            (Some(_), _) => return Some(None),
            (None, Some(_)) => return None,
            (None, None) => {}
        }
        let mut inst = self.instances.get(id)?.clone();
        inst.bindings = bindings.iter().filter(|(live, _)| self.nodes.contains_key(live)).map(|(live, template)| (live.clone(), template.clone())).collect();
        let mut render = |look: Option<&Override>| {
            inst.overrides.remove(live);
            inst.overrides.extend(look.map(|look| (live.to_owned(), look.clone())));
            self.render_live(&inst, live).ok().flatten()
        };
        let node = self.nodes.get(live)?;
        if like.is_some() && render(like).as_ref() == Some(node) {
            return Some(like.cloned());
        }
        match (render(None)?, node) {
            (plain, node) if plain == *node => Some(None),
            (Node::Text(_), Node::Text(text)) => Some(Some(Override::Text { text: text.text.clone() })),
            (Node::Element(plain), Node::Element(node)) if plain.tag == node.tag && plain.namespace == node.namespace => {
                let (attributes, properties) = (changes(&plain.attributes, &node.attributes), changes(&plain.styles, &node.styles));
                Some(Some(if attributes.is_empty() && !matches!(like, Some(Override::Attributes { .. })) {
                    Override::CustomProperties { properties }
                } else {
                    Override::Attributes { attributes, properties }
                }))
            }
            _ => None,
        }
    }

    /// Whether both are text, or neither is.
    fn alike(&self, a: &str, b: &str) -> bool {
        self.nodes.get(a).zip(self.nodes.get(b)).is_some_and(|(a, b)| a.as_element().is_some() == b.as_element().is_some())
    }

    /// Gives layers and instance records other ids, wherever this names them.
    pub(crate) fn rename_layers(&mut self, layers: &HashMap<NodeId, NodeId>, records: &HashMap<String, String>) {
        fn new(names: &HashMap<String, String>, id: String) -> String {
            names.get(&id).cloned().unwrap_or(id)
        }
        let target = |id: &str| layers.get(id).cloned();
        let mut renamed: Vec<Node> = layers.keys().filter_map(|id| self.nodes.remove(id)).collect();
        for node in &mut renamed {
            node.set_id(layers[node.id()].clone());
        }
        for node in renamed {
            self.nodes.insert(node.id().to_owned(), node);
        }
        let refers = |node: &Node| node.parent_id().is_some_and(|frame| layers.contains_key(frame))
            || node.as_element().is_some_and(|element| element.attributes.contains_key(crate::interactions::ATTRIBUTE));
        for id in self.nodes.iter().filter(|(_, node)| refers(node)).map(|(id, _)| id.clone()).collect::<Vec<_>>() {
            let Some(node) = self.nodes.get_mut(&id) else { continue };
            if let Some(frame) = node.parent_id().and_then(target) {
                node.set_place(Some(frame), node.order());
            }
            if let Node::Element(element) = node {
                crate::interactions::remap_element(element, target);
            }
        }
        for mut inst in std::mem::take(&mut *self.instances).into_values() {
            inst.id = new(records, inst.id);
            inst.root_id = new(layers, inst.root_id);
            inst.bindings = inst.bindings.into_iter().map(|(live, template)| (new(layers, live), new(layers, template))).collect();
            for look in inst.overrides.values_mut() {
                if let Override::Attributes { attributes, .. } = look
                    && let Some(Some(raw)) = attributes.get_mut(crate::interactions::ATTRIBUTE)
                    && let Some(json) = crate::interactions::remap(raw, target)
                {
                    *raw = json;
                }
            }
            inst.overrides = inst.overrides.into_iter().map(|(live, look)| (new(layers, live), look)).collect();
            self.instances.insert(inst.id.clone(), inst);
        }
        for prop in self.components.values_mut().flat_map(|component| &mut component.props) {
            let target = match &mut prop.kind {
                PropKind::Text { target } | PropKind::Attribute { target, .. } | PropKind::Slot { target } | PropKind::Boolean { target: Some(target), .. } => target,
                _ => continue,
            };
            *target = new(layers, std::mem::take(target));
        }
        let states = std::mem::take(&mut self.metadata.layer_states);
        self.metadata.layer_states = states.into_iter().map(|(id, state)| (new(layers, id), state)).collect();
    }

    /// Puts every instance back in step with its template, after a merge of `versions`, the base
    /// first, took parts of both from any. The copies in `slotted`, each with its instance, were in
    /// a slot on a side, and there in a place of their own. An instance that already lacked some
    /// layers on a side is in `as_they_were`, and stays so.
    pub(crate) fn follow_templates(&mut self, versions: [&Document; 3], slotted: &BTreeMap<NodeId, String>, as_they_were: &BTreeSet<String>) -> Result<(), String> {
        let nesting = self.nesting();
        let mut nested = nesting.iter().flat_map(|(outer, inner)| inner.iter().map(move |inner| (outer, inner)));
        if let Some((outer, inner)) = nested.find(|(outer, inner)| reaches(&nesting, inner, outer)) {
            let name = |id: &str| self.components.get(id).map_or(id.to_owned(), |c| c.name.clone());
            return Err(format!("“{}” and “{}” would end up inside each other. Take one of them out of the other on Main or on the branch, then compare again.", name(outer), name(inner)));
        }
        // One that a side took out of the instance altogether is not coming back.
        let copies = self.instances.iter().flat_map(|(id, inst)| inst.bindings.keys().map(move |live| (id, live)));
        let left = copies.filter(|(id, live)| self.nodes.contains_key(live) && !self.is_inside(id, live));
        self.free_copies(left.map(|(id, live)| (id.clone(), live.clone())).collect())?;
        // A layer lifted out of a slot in a template has copies again, and one that took the place of
        // a copy can turn out not to be what the template has.
        for _ in 0..2 {
            self.rebind_copies(versions, self.short_instances().difference(as_they_were));
            self.lift_guests([versions[1], versions[2]]);
            self.drop_replaced(versions)?;
            self.lift_guests([versions[1], versions[2]]);
        }
        self.fill_short_instances(as_they_were.clone())?;
        self.place_copies(slotted)
    }

    /// The layers instances have as copies.
    fn copies(&self) -> HashSet<&str> {
        self.instances.values().flat_map(|inst| inst.bindings.keys().filter(|live| **live != inst.root_id)).map(String::as_str).collect()
    }

    /// The layers that hold what a template says and nothing else.
    pub(crate) fn closed_layers(&self) -> HashSet<NodeId> {
        let (copies, mut closed) = (self.copies(), self.bound_index().into_keys().collect::<HashSet<_>>());
        for slot in self.live_slots() {
            closed.remove(&slot);
        }
        // What a nested instance holds is up to its own component, even if the one around has a slot
        // there. In a template it holds nothing.
        let templates = self.template_members();
        for inst in self.instances.values() {
            let empty = !inst.populated && templates.contains(&inst.root_id);
            let root = inst.bindings.get(&inst.root_id);
            let slot = self.components.get(&inst.component_id).is_some_and(|c| c.slot_targets().any(|slot| root.is_some_and(|root| root == slot)));
            if empty || !slot && copies.contains(inst.root_id.as_str()) {
                closed.insert(inst.root_id.clone());
            }
        }
        closed
    }

    /// Puts a layer of nobody's template that ended up inside an instance next to it: a side had
    /// detached the instance, or had put a plain layer in the place of one. What a slot held stays
    /// where it is when the slot goes, as in the engine.
    fn lift_guests(&mut self, sides: [&Document; 2]) {
        let (closed, copies) = (self.closed_layers(), self.copies());
        let sides = sides.map(|doc| (doc, doc.copies()));
        let guest = |id: &str, at: &str| {
            let own = |doc: &Document, copies: &HashSet<&str>| !copies.contains(id)
                && doc.nodes.get(id).is_some_and(|node| node.parent_id() == Some(at))
                && std::iter::successors(Some(at), |at| doc.nodes.get(at)?.parent_id()).any(|at| doc.is_bound(at));
            !copies.contains(id) && !sides.iter().any(|(doc, copies)| own(doc, copies) && doc.instance_rooted_at(at).is_some() == self.instance_rooted_at(at).is_some())
        };
        let inside = self.nodes.iter().filter_map(|(id, node)| Some((id, node.parent_id().filter(|at| closed.contains(*at))?)));
        let guests = inside.filter(|(id, at)| guest(id, at)).map(|(id, _)| id.clone()).collect();
        self.lift(guests, &closed);
    }

    /// Moves `guests` out of the layers in `closed`, to right after the outermost one they are in.
    pub(crate) fn lift(&mut self, guests: Vec<NodeId>, closed: &HashSet<NodeId>) {
        // By that layer, with the way in, so they keep their order.
        let mut lifted: BTreeMap<NodeId, Vec<(Vec<f64>, NodeId)>> = BTreeMap::new();
        for id in guests {
            let way: Vec<&Node> = std::iter::successors(self.nodes.get(&id), |node| self.nodes.get(node.parent_id().filter(|at| closed.contains(*at))?)).collect();
            if let [_, .., outer] = way[..] {
                lifted.entry(outer.id().to_owned()).or_default().push((way.iter().rev().map(|node| node.order()).collect(), id));
            }
        }
        for (outer, mut guests) in lifted {
            let Some(outer) = self.nodes.get(&outer) else { continue };
            let (frame, order) = (outer.parent_id().map(str::to_owned), outer.order());
            let next = self.nodes.values().filter(|node| node.parent_id() == frame.as_deref()).map(Node::order).filter(|next| *next > order).min_by(f64::total_cmp);
            let step = next.map_or(1.0, |next| (next - order) / (guests.len() + 1) as f64);
            guests.sort_by(|(a, x), (b, y)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal).then(x.cmp(y)));
            for (nth, (_, id)) in guests.into_iter().enumerate() {
                if let Some(node) = self.nodes.get_mut(&id) {
                    node.set_place(frame.clone(), order + step * (nth + 1) as f64);
                }
            }
        }
    }

    /// Makes copies an instance or a plain layer, whichever their template layer is, and takes out
    /// what they hold of the other: one side put one in the place of the other under the same id.
    fn drop_replaced(&mut self, versions: [&Document; 3]) -> Result<(), String> {
        fn rooted(doc: &Document) -> HashMap<&str, &Instance> {
            doc.instances.values().map(|inst| (inst.root_id.as_str(), inst)).collect()
        }
        let (parts, index, now, was) = (self.bound_parts(), self.index(), rooted(self), versions.map(rooted));
        let (mut records, mut gone, mut remade, mut freed) = (Vec::new(), HashSet::new(), Vec::new(), Vec::new());
        for inst in self.instances.values() {
            let Some(parts) = parts.get(inst.component_id.as_str()) else { continue };
            let copies = || inst.bindings.iter().filter(|(live, template)| **live != inst.root_id && parts.contains(*template));
            let component = |id: &str| now.get(id).map(|inst| inst.component_id.as_str());
            // The two sides can each have an instance there, of another component. One is the copy.
            let mut copy: HashMap<&str, &str> = HashMap::new();
            for (live, template) in copies() {
                let fits = |live: &str| component(live) == component(template);
                copy.entry(template).and_modify(|copy| if !fits(copy) && fits(live) { *copy = live }).or_insert(live);
            }
            for (live, template) in copies() {
                let [own, made] = [live, template].map(|id| now.get(id.as_str()).copied());
                let twin = copy[template.as_str()] != live;
                if !twin && own.is_some() && component(live) == component(template) {
                    continue;
                }
                if own.is_some_and(|own| !own.overrides.is_empty() || !own.props.is_empty()) {
                    // Someone chose to keep what was set in it, so it is a layer of its own.
                    freed.push((inst.id.clone(), live.clone()));
                    continue;
                }
                if twin || own.is_some() && made.is_some() || made.is_some_and(|made| made.populated) {
                    gone.insert(live.clone());
                    gone.extend(self.descendants(&index, live));
                    continue;
                }
                // What a side took apart is the instance's own, and so is what it had in a slot there.
                let apart = |part: &str| versions.iter().zip(&was).skip(1)
                    .any(|(doc, was)| doc.nodes.contains_key(part) && was.get(live.as_str()).is_none_or(|nested| !nested.bindings.contains_key(part)));
                records.extend(own.map(|own| own.id.clone()));
                remade.extend(made.map(|made| (live.clone(), made.clone())));
                for part in was.iter().filter_map(|was| was.get(live.as_str())).flat_map(|nested| nested.bindings.keys()) {
                    if part != live && !apart(part) && std::iter::successors(Some(part.as_str()), |at| self.nodes.get(at)?.parent_id()).any(|at| at == live) {
                        gone.insert(part.clone());
                        gone.extend(self.descendants(&index, part));
                    }
                }
            }
        }
        for (id, live) in &freed {
            if let Some(inst) = self.instances.get_mut(id) { inst.bindings.remove(live); }
        }
        // A layer both sides have is only in there because one moved it into a slot, so it stays.
        let copies = self.copies();
        let shared: HashSet<NodeId> = gone.iter().filter(|id| !copies.contains(id.as_str()) && versions[1..].iter().all(|side| side.nodes.contains_key(id))).cloned().collect();
        let inside = |id: &str| std::iter::successors(self.nodes.get(id), |node| self.nodes.get(node.parent_id()?)).skip(1).any(|at| shared.contains(at.id()));
        let mut kept: Vec<NodeId> = shared.iter().filter(|id| !inside(id)).cloned().collect();
        for id in &kept {
            gone.remove(id);
            for id in self.descendants(&index, id) {
                gone.remove(&id);
            }
        }
        kept.extend(freed.into_iter().map(|(_, live)| live));
        self.lift(kept, &self.closed_layers().union(&gone).cloned().collect());
        for id in records {
            self.instances.remove(&id);
        }
        for id in &gone {
            self.nodes.remove(id);
        }
        prune_records(self, &gone);
        for (live, made) in remade {
            if self.nodes.contains_key(&live) {
                expand_nested(self, &made, &live, &mut HashSet::new(), 1)?;
            }
        }
        // The root of a nested instance has its override in the nested record.
        let nested: HashMap<NodeId, String> = self.instances.values().map(|inst| (inst.root_id.clone(), inst.id.clone())).collect();
        let mut looks = Vec::new();
        for inst in self.instances.values_mut() {
            let outer = inst.overrides.keys().filter(|live| **live != inst.root_id && nested.contains_key(*live)).cloned().collect::<Vec<_>>();
            looks.extend(outer.into_iter().filter_map(|live| inst.overrides.remove_entry(&live)));
        }
        for (live, look) in looks {
            if let Some(inst) = self.instances.get_mut(&nested[&live]) {
                inst.overrides.entry(live).or_insert(look);
            }
        }
        Ok(())
    }

    /// Whether layer `live` is in instance `id`.
    pub(crate) fn is_inside(&self, id: &str, live: &str) -> bool {
        let root = self.instances.get(id).map(|inst| inst.root_id.as_str());
        std::iter::successors(Some(live), |at| self.nodes.get(at)?.parent_id()).any(|at| Some(at) == root)
    }

    /// Makes the layers the instances `short` of copies had as copies in any of `versions` copies
    /// again where their template binds one now. How such a layer looks by now is its override.
    fn rebind_copies<'a>(&mut self, versions: [&Document; 3], short: impl Iterator<Item = &'a String>) {
        let parts = self.bound_parts();
        let mut rebound = Vec::new();
        for id in short {
            let Some(inst) = self.instances.get(id) else { continue };
            let Some(parts) = parts.get(inst.component_id.as_str()) else { continue };
            let mut bindings = inst.bindings.clone();
            let mut bound: HashSet<&str> = inst.bindings.values().map(String::as_str).collect();
            // What a slot held by default was never bound, but `fill_instance` names it alike.
            let had = versions.iter().filter_map(|doc| doc.instances.get(id)).flat_map(|was| was.bindings.iter().map(|(live, template)| (live.clone(), template)));
            let named = parts.iter().map(|template| (format!("{}-{template}", inst.root_id), template));
            for (live, template) in had.chain(named).collect::<Vec<_>>() {
                if let Some(template) = parts.get(template)
                    && !bindings.contains_key(&live)
                    && self.is_inside(id, &live)
                    && bound.insert(template)
                {
                    bindings.insert(live, template.clone());
                }
            }
            for (live, template) in bindings.iter().filter(|(live, _)| !inst.bindings.contains_key(*live)) {
                // A nested instance a side took apart holds layers of the instance's own.
                let mut parts = versions.iter().filter_map(|doc| doc.instance_rooted_at(live)).flat_map(|was| was.bindings.keys()).filter(|part| *part != live);
                if self.instance_rooted_at(live).is_none() && parts.any(|part| self.nodes.contains_key(part)) {
                    continue;
                }
                let like = versions.iter().rev().find_map(|doc| doc.instances.get(id)?.overrides.get(live));
                if let Some(look) = self.look_as_override(id, &bindings, live, like) {
                    rebound.push((id.clone(), live.clone(), template.clone(), look));
                }
            }
        }
        for (id, live, template, look) in rebound {
            let Some(inst) = self.instances.get_mut(&id) else { continue };
            inst.overrides.extend(look.map(|look| (live.clone(), look)));
            inst.bindings.insert(live, template);
        }
    }

    /// Copies in the template layers an instance never had, but not for those in `done`.
    fn fill_short_instances(&mut self, mut done: BTreeSet<String>) -> Result<(), String> {
        loop {
            let mut short = self.short_instances();
            short.retain(|id| !done.contains(id));
            if short.is_empty() {
                return Ok(());
            }
            for id in short {
                let Some(mut inst) = self.instances.get(&id).cloned() else { continue };
                let component = self.components.get(&inst.component_id).cloned().ok_or("The component is missing. Reload the design.")?;
                fill_instance(self, &component, &inst.root_id, &mut inst.bindings, &mut HashSet::new(), 1)?;
                self.instances.insert(id.clone(), inst);
                done.insert(id);
            }
        }
    }

    /// Moves every copy to where its template layer is. One whose template layer is in a slot by
    /// now is the instance's own layer, and stays where a side put it, if that can still hold it.
    fn place_copies(&mut self, slotted: &BTreeMap<NodeId, String>) -> Result<(), String> {
        let parts = self.bound_parts();
        let (mut places, mut freed) = (Vec::new(), Vec::new());
        for inst in self.instances.values() {
            let copies: HashMap<&str, &NodeId> = inst.bindings.iter().map(|(live, template)| (template.as_str(), live)).collect();
            for (live, template) in inst.bindings.iter().filter(|(live, _)| **live != inst.root_id) {
                let (Some(node), Some(source)) = (self.nodes.get(live), self.nodes.get(template)) else { continue };
                let own = parts.get(inst.component_id.as_str()).is_some_and(|parts| !parts.contains(template));
                if own {
                    freed.push((inst.id.clone(), live.clone()));
                }
                // An instance has no copy of a frame that is new in its slot, and the one it has of
                // another can be a nested instance there by now.
                let mut frames = std::iter::successors(source.parent_id(), |at| self.nodes.get(at)?.parent_id()).filter_map(|at| copies.get(at)).map(|frame| (*frame).clone());
                let frames: Vec<NodeId> = if own { frames.collect() } else { frames.next().into_iter().collect() };
                if own || frames.first().is_some_and(|frame| node.parent_id() != Some(frame) || node.order() != source.order()) {
                    places.push((live.clone(), frames, source.order(), own));
                }
            }
        }
        self.free_copies(freed)?;
        let closed = self.closed_layers();
        let holds = |at: &str| !closed.contains(at);
        let mut put = Vec::new();
        for (live, frames, order, own) in places {
            let Some(node) = self.nodes.get_mut(&live) else { continue };
            let Some(frame) = frames.into_iter().find(|frame| !own || holds(frame)) else { continue };
            if let Some(at) = node.parent_id().filter(|at| own && slotted.contains_key(&live) && holds(at)) {
                put.push((live.clone(), at.to_owned(), node.order()));
            }
            node.set_place(Some(frame), order);
        }
        for (live, frame, order) in put {
            // The template can have moved the frame a side put one in into that one. Then the two swap.
            let way = |at: &&str| self.nodes.get(at).and_then(Node::parent_id);
            let under = std::iter::successors(Some(frame.as_str()), way).find(|at| way(at) == Some(live.as_str())).map(str::to_owned);
            let Some((outer, at)) = self.nodes.get(&live).map(|node| (node.parent_id().map(str::to_owned), node.order())) else { continue };
            if let Some(node) = under.and_then(|under| self.nodes.get_mut(&under)) {
                node.set_place(outer, at);
            }
            if let Some(node) = self.nodes.get_mut(&live) {
                node.set_place(Some(frame), order);
            }
        }
        Ok(())
    }

    /// Makes copies, by instance, layers of the instance's own. Each keeps the look and the
    /// settings it had as a copy.
    pub(crate) fn free_copies(&mut self, freed: Vec<(String, NodeId)>) -> Result<(), String> {
        let (mut looks, mut settings) = (Vec::new(), Vec::new());
        for (id, live) in &freed {
            let Some(inst) = self.instances.get(id) else { continue };
            match self.instance_rooted_at(live).cloned() {
                Some(mut nested) => {
                    // One that was a plain layer on a side has its override in the instance around it.
                    if let Some(look) = inst.overrides.get(live) {
                        nested.overrides.entry(live.clone()).or_insert_with(|| look.clone());
                    }
                    settings.push(self.resolved_instance(&nested)?.into_owned());
                }
                None => looks.extend(self.render_live(inst, live)?),
            }
        }
        for node in looks {
            self.nodes.insert(node.id().to_owned(), node);
        }
        for nested in settings {
            self.instances.insert(nested.id.clone(), nested);
        }
        for (id, live) in freed {
            unbind(self, &id, &HashSet::from([live]));
        }
        Ok(())
    }

    /// Records rooted inside `component`'s template: nested placeholders.
    fn nested_records_of(&self, component: &str) -> Vec<Instance> {
        self.instances.values().filter(|i| self.template_owner(&i.root_id).as_deref() == Some(component)).cloned().collect()
    }

    /// Component X → C when an instance of C sits inside X's template.
    fn nesting(&self) -> BTreeMap<String, Vec<String>> {
        let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for inst in self.instances.values() {
            if let Some(owner) = self.template_owner(&inst.root_id) {
                edges.entry(owner).or_default().push(inst.component_id.clone());
            }
        }
        edges
    }

    /// Whether putting an instance of `to` inside `from`'s template would make a cycle.
    pub fn creates_cycle(&self, from: &str, to: &str) -> bool {
        from == to || reaches(&self.nesting(), to, from)
    }
}

/// What to set, and to clear, to get from `from` to `to`.
pub(crate) fn changes(from: &crate::Props, to: &crate::Props) -> BTreeMap<String, Option<String>> {
    from.keys().chain(to.keys()).filter(|key| from.get(key.as_str()) != to.get(key.as_str()))
        .map(|key| (key.to_string(), to.get(key.as_str()).cloned())).collect()
}

/// Whether `from`'s template holds `to`, itself or through the components it holds.
fn reaches(nesting: &BTreeMap<String, Vec<String>>, from: &str, to: &str) -> bool {
    let mut stack = vec![from];
    let mut seen = HashSet::new();
    while let Some(c) = stack.pop() {
        if c == to {
            return true;
        }
        if seen.insert(c) {
            stack.extend(nesting.get(c).into_iter().flatten().map(String::as_str));
        }
    }
    false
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
                // Responsive display rules can outrank normal inline CSS.
                // Also expose conditional visibility to their :not([hidden]) guard.
                if e.namespace == crate::Namespace::Html {
                    e.attributes.insert("hidden".into(), String::new());
                }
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
pub(crate) fn free(id: String, taken: impl Fn(&str) -> bool) -> String {
    if !taken(&id) { return id; }
    let mut n = 2;
    loop {
        let next = format!("{id}-{n}");
        if !taken(&next) { return next; }
        n += 1;
    }
}

/// Fills live root `live_root` with `component`'s template content, cloning the template's
/// descendants beneath it and expanding nested placeholders. Extends `bindings`, and copies only
/// what they do not have yet.
pub(crate) fn fill_instance(doc: &mut Document, component: &Component, live_root: &str, bindings: &mut BTreeMap<NodeId, NodeId>, changed: &mut HashSet<NodeId>, depth: usize) -> Result<(), String> {
    if depth > MAX_NESTING {
        return Err("components nest deeper than 32 levels".into());
    }
    let template_root = component.template_root_ids.first().and_then(|id| doc.nodes.get(id)).cloned();
    let (Some(Node::Element(t)), Some(Node::Element(l))) = (template_root, doc.nodes.get(live_root).cloned()) else {
        return Err(format!("an instance of component {} cannot be built: its template root is missing", component.id));
    };
    doc.nodes.insert(live_root.to_owned(), Node::Element(ElementNode { tag: t.tag.clone(), attributes: t.attributes.clone(), styles: t.styles.clone(), ..l }));
    let mut fresh: HashSet<NodeId> = bindings.is_empty().then(|| live_root.to_owned()).into_iter().collect();
    bindings.insert(live_root.to_owned(), t.id.clone());
    changed.insert(live_root.to_owned());
    let slots: HashSet<String> = component.slot_targets().map(str::to_owned).collect();
    let nested = doc.nested_records_of(&component.id);
    let populated: HashSet<_> = nested.iter().filter(|i| i.populated).map(|i| i.root_id.as_str()).collect();
    let index = doc.index();
    let mut clone_map: HashMap<NodeId, NodeId> = bindings.iter().map(|(live, template)| (template.clone(), live.clone())).collect();
    // (template parent, live parent, whether the copies are a slot's default content).
    let mut stack = vec![(t.id.clone(), live_root.to_owned(), false)];
    while let Some((tp, lp, in_slot)) = stack.pop() {
        let unbound = in_slot || slots.contains(&tp) || populated.contains(tp.as_str());
        // A slot that was there already holds the instance's own layers.
        if unbound && !fresh.contains(&lp) {
            continue;
        }
        for child_id in index.children(&tp) {
            let child = doc.nodes[child_id].clone();
            if let Some(live) = clone_map.get(child_id) {
                stack.push((child_id.clone(), live.clone(), false));
                continue;
            }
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
            fresh.insert(new_id.clone());
            changed.insert(new_id.clone());
            if matches!(child, Node::Element(_)) {
                stack.push((child.id().to_owned(), new_id, unbound));
            }
        }
    }
    for live in &fresh {
        if let Some(Node::Element(element)) = doc.nodes.get_mut(live) {
            crate::interactions::remap_element(element, |target| clone_map.get(target).cloned());
        }
    }
    for nested in nested {
        if let Some(placeholder) = clone_map.get(&nested.root_id).filter(|live| fresh.contains(*live)).cloned() {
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
