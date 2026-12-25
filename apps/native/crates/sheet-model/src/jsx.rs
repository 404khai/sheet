use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use sheet_jsx::{Expr, Value};

use crate::component_sync::ComponentLink;
use crate::components::Effect;
use crate::{Component, Document, Node, NodeId, Operation, PropKind, PropValue};

mod compiler;
mod refresh;

pub(crate) use compiler::compile;
pub use sheet_jsx::single_component_name;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Program {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ComponentLink>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parts: BTreeMap<NodeId, Part>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub optional: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<NodeId, NodeId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Expr>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attrs: BTreeMap<String, Expr>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub styles: BTreeMap<String, Expr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<Expr>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub forward: BTreeMap<String, Expr>,
}

#[derive(Default, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Import {
    pub symbol: String,
    pub code: String,
    pub repository: Option<String>,
    pub path: Option<String>,
    pub component_id: Option<String>,
    pub base_revision: Option<String>,
    pub reviewed_baseline: Option<String>,
    pub css: Option<String>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, String>,
    #[serde(default)]
    pub defaults: BTreeMap<String, PropValue>,
    #[serde(default)]
    pub options: BTreeMap<String, Vec<String>>,
}

#[derive(Debug)]
pub struct Plan {
    pub component_id: String,
    pub operations: Vec<Operation>,
    pub source_revision: Option<String>,
}

impl PropValue {
    pub(crate) fn from_jsx(value: Value) -> Option<Self> {
        match value {
            Value::Text(t) => Some(Self::Text(t)),
            Value::Bool(b) => Some(Self::Bool(b)),
            Value::Number(n) => Some(Self::Number(n)),
            Value::Null => None,
        }
    }

    pub(crate) fn as_jsx(&self) -> Value {
        match self {
            Self::Text(t) => Value::Text(t.clone()),
            Self::Bool(b) => Value::Bool(*b),
            Self::Number(n) => Value::Number(n.clone()),
        }
    }
}

pub(crate) fn css_value(name: &str, value: Value) -> Option<String> {
    match value {
        Value::Text(t) => Some(t),
        Value::Number(n) if n.as_f64() == Some(0.) || name.starts_with("--")
            || matches!(name, "opacity" | "font-weight" | "line-height" | "z-index" | "order" | "flex" |
                "flex-grow" | "flex-shrink" | "scale" | "aspect-ratio" | "grid-row" | "grid-column" |
                "grid-row-start" | "grid-row-end" | "grid-column-start" | "grid-column-end" |
                "stroke-width" | "fill-opacity" | "stroke-opacity" | "animation-iteration-count" |
                "column-count" | "tab-size" | "zoom") => Some(n.to_string()),
        Value::Number(n) => Some(format!("{n}px")),
        _ => None,
    }
}

pub(crate) fn check_attr(key: &str) -> Result<(), String> {
    let lower = key.to_ascii_lowercase();
    if lower.starts_with("on") || lower.starts_with("data-sheet") || matches!(lower.as_str(), "dangerouslysetinnerhtml" | "srcdoc" | "ref" | "style")
        || key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_:".contains(&c))
    {
        return Err(format!("`{key}` isn't a supported component attribute. Keep scripts and refs in the source project."));
    }
    Ok(())
}

pub(crate) fn attr_value(name: &str, value: Value) -> Result<Option<String>, String> {
    match value {
        Value::Null => Ok(None),
        Value::Bool(false) if !name.starts_with("data-") && !name.starts_with("aria-") => Ok(None),
        Value::Text(s) => {
            if matches!(name, "href" | "src" | "xlink:href" | "action" | "formaction") {
                let url: String = s.chars().filter(|c| !c.is_ascii_whitespace()).collect::<String>().to_ascii_lowercase();
                if url.starts_with("javascript:") || url.starts_with("vbscript:") || url.starts_with("data:text/html") {
                    return Err(format!("Unsafe URL in `{name}`. Use an asset or a web URL instead."));
                }
            }
            Ok(Some(s))
        }
        Value::Bool(b) => Ok(Some(b.to_string())),
        Value::Number(n) => Ok(Some(n.to_string())),
    }
}

impl Program {
    pub fn attribute_bindings(&self) -> Vec<(&str, &str, &str)> {
        let mut bindings = Vec::new();
        for (target, part) in &self.parts {
            for (attribute, expr) in &part.attrs {
                let mut values = vec![expr];
                while let Some(value) = values.pop() {
                    match value {
                        Expr::Prop(name) => bindings.push((target.as_str(), attribute.as_str(), name.as_str())),
                        Expr::If(_, yes, no) | Expr::Coalesce(yes, no) => values.extend([yes.as_ref(), no.as_ref()]),
                        Expr::Concat(parts) if parts.len() == 1 => values.extend(parts),
                        _ => {}
                    }
                }
            }
        }
        bindings
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Some(link) = &self.source {
            link.validate()?;
        }
        for part in self.parts.values() {
            for name in part.attrs.keys() {
                check_attr(name)?;
            }
        }
        Ok(())
    }

    pub(crate) fn inputs(&self, component: &Component, values: &BTreeMap<String, PropValue>) -> BTreeMap<String, Value> {
        let mut inputs = BTreeMap::new();
        for p in &component.props {
            let v = if let Some(value) = values.get(&p.name) {
                value.as_jsx()
            } else if self.optional.contains(&p.name) {
                Value::Null
            } else {
                match &p.kind {
                    PropKind::String { default } | PropKind::Variant { default, .. } => Value::Text(default.clone()),
                    PropKind::Number { default, .. } => Value::Number(default.clone()),
                    PropKind::Boolean { default, .. } => Value::Bool(*default),
                    _ => continue,
                }
            };
            inputs.insert(p.name.clone(), v);
        }
        inputs
    }

    pub(crate) fn effects(&self, component: &Component, values: &BTreeMap<String, PropValue>, out: &mut HashMap<NodeId, Vec<Effect>>) -> Result<(), String> {
        let inputs = self.inputs(component, values);
        for (id, part) in &self.parts {
            let effects = out.entry(id.clone()).or_default();
            if let Some(text) = &part.text {
                effects.push(Effect::Text(match text.eval(&inputs) {
                    Value::Number(n) => n.to_string(),
                    Value::Text(s) => s,
                    _ => String::new(),
                }));
            }
            for (key, expr) in &part.attrs {
                effects.push(match attr_value(key, expr.eval(&inputs))? {
                    Some(value) => Effect::Attr(key.clone(), value),
                    None => Effect::RemoveAttr(key.clone()),
                });
            }
            for (key, expr) in &part.styles {
                effects.push(Effect::Style(key.clone(), css_value(key, expr.eval(&inputs))));
            }
            if part.show.as_ref().is_some_and(|test| !test.eval(&inputs).truthy()) {
                effects.push(Effect::Hide);
            }
        }
        Ok(())
    }
}

impl Document {
    pub(crate) fn check_code_components(&self) -> Result<(), String> {
        let mut definitions = BTreeSet::new();
        let mut usages = BTreeSet::new();
        for instance in self.instances.values() {
            if let Some(link) = &instance.source {
                link.validate()?;
                if !usages.insert((&link.repository, &link.path, &link.owner, &link.tag, &link.key)) {
                    return Err("Two instances link to the same usage. Unlink the duplicate before combining edits.".into());
                }
            }
        }
        for component in self.components.values() {
            let Some(program) = &component.program else { continue };
            program.validate()?;
            if let Some(link) = component.source()
                && !definitions.insert((&link.repository, &link.path, &link.symbol)) {
                return Err(format!("Two components link to {} in {}. Keep a single definition.", link.symbol, link.path));
            }
            self.check_props(component, &component.props)?;
            for (id, part) in &program.parts {
                if self.template_owner(id).as_ref() != Some(&component.id)
                    || (part.text.is_some() != matches!(self.nodes.get(id), Some(Node::Text(_))))
                    || self.in_slot_defaults(id)
                {
                    return Err(format!("A binding in {} would lose its layer. Update its JSX before moving or removing that part.", component.name));
                }
                if !part.forward.is_empty() {
                    let child = self.instance_rooted_at(id).and_then(|i| self.components.get(&i.component_id))
                        .ok_or_else(|| format!("Restore the nested component in {} or update its JSX.", component.name))?;
                    for name in part.forward.keys() {
                        if child.prop(name).is_none_or(|p| matches!(p.kind, PropKind::Slot { .. })) {
                            return Err(format!("{} passes `{name}` to {}. Update the parent before changing that prop.", component.name, child.name));
                        }
                    }
                }
                let mut expressions: Vec<_> = part.text.iter().chain(part.show.iter()).chain(part.attrs.values())
                    .chain(part.styles.values()).chain(part.forward.values()).collect();
                while let Some(expr) = expressions.pop() {
                    match expr {
                        Expr::Literal(_) => {}
                        Expr::Prop(name) => {
                            if component.prop(name).is_none_or(|p| matches!(p.kind, PropKind::Slot { .. })) {
                                return Err(format!("{} uses `{name}` as a value. Update the JSX expression before removing it or making it a slot.", component.name));
                            }
                        }
                        Expr::Not(a) => expressions.push(a),
                        Expr::Equal(a, b) | Expr::Coalesce(a, b) => expressions.extend([a.as_ref(), b.as_ref()]),
                        Expr::If(a, b, c) => expressions.extend([a.as_ref(), b.as_ref(), c.as_ref()]),
                        Expr::Concat(items) => expressions.extend(items),
                    }
                }
            }
        }
        Ok(())
    }
}
