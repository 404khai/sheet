use std::collections::{BTreeMap, BTreeSet};

use sheet_jsx::{Child, Element, Expr, Kind, Usage, Value};

use super::{Import, Part, Program, attr_value, check_attr, css_value};
use crate::component_sync::{ComponentLink, digest};
use crate::{Component, Document, ElementNode, Namespace, Node, NodeId, PropDef, PropKind, PropValue, StyleRule, StyleSheet, TextNode};

pub(crate) struct Call {
    pub component: String,
    pub parent: String,
    pub order: f64,
    pub props: BTreeMap<String, PropValue>,
    pub styles: BTreeMap<String, Option<String>>,
    pub(super) content: Option<SlotBody>,
}

pub(super) struct SlotBody {
    pub nodes: Vec<Node>,
    pub calls: BTreeMap<NodeId, Call>,
}

pub(crate) struct Blueprint {
    pub component: Component,
    pub nodes: Vec<Node>,
    pub calls: BTreeMap<NodeId, Call>,
    pub locations: BTreeMap<NodeId, Usage>,
    pub(super) ambiguous: BTreeSet<NodeId>,
    pub sheet: Option<StyleSheet>,
}

struct Compiler<'a> {
    doc: &'a Document,
    input: &'a Import,
    output: Blueprint,
    program: Program,
    slots: BTreeMap<String, String>,
    dependencies: BTreeMap<String, String>,
    ids: BTreeSet<String>,
}

fn prop_kind(prop: &sheet_jsx::Prop, input: &Import, slots: &BTreeMap<String, String>) -> Result<PropKind, String> {
    let name = &prop.name;
    let default = input.defaults.get(name).map(PropValue::as_jsx).or_else(|| prop.default.clone());
    let mismatch = || format!("`{name}` needs a default matching its declared prop type.");
    if let Some(target) = slots.get(name) {
        return Ok(PropKind::Slot { target: target.clone() });
    }
    let mut kind = prop.kind.clone();
    if let Some(options) = input.options.get(name) {
        if !matches!(kind, Kind::Text | Kind::Auto) {
            return Err(format!("Only string or unresolved types accept an `options` hint for `{name}`."));
        }
        kind = Kind::Options(options.iter().cloned().map(Value::Text).collect());
    }
    if kind == Kind::Auto {
        kind = match &default {
            Some(Value::Number(_)) => Kind::Number,
            Some(Value::Bool(_)) => Kind::Bool,
            _ => Kind::Text,
        };
    }
    match kind {
        Kind::Text => Ok(PropKind::String { default: match default {
            None | Some(Value::Null) => String::new(),
            Some(Value::Text(s)) => s,
            _ => return Err(mismatch()),
        }}),
        Kind::Bool => Ok(PropKind::Boolean { default: match default {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => b,
            _ => return Err(mismatch()),
        }, target: None }),
        Kind::Number => Ok(PropKind::Number { default: match default {
            None | Some(Value::Null) => 0.into(),
            Some(Value::Number(n)) => n,
            _ => return Err(mismatch()),
        }, options: Vec::new() }),
        Kind::Options(values) => {
            let selected = default.or_else(|| values.first().cloned()).ok_or_else(mismatch)?;
            if !values.contains(&selected) {
                return Err(mismatch());
            }
            match selected {
                Value::Text(default) => Ok(PropKind::Variant {
                    options: values.into_iter().map(|v| match v { Value::Text(s) => Ok(s), _ => Err(mismatch()) }).collect::<Result<_, _>>()?,
                    default,
                }),
                Value::Number(default) => Ok(PropKind::Number {
                    options: values.into_iter().map(|v| match v { Value::Number(n) => Ok(n), _ => Err(mismatch()) }).collect::<Result<_, _>>()?,
                    default,
                }),
                _ => Err(mismatch()),
            }
        }
        Kind::Slot => Err(format!("Render the `{name}` slot in the component before importing it.")),
        Kind::Auto => Err(mismatch()),
    }
}

fn html_name(name: &str, svg: bool) -> String {
    match name {
        "className" => "class".into(),
        "htmlFor" => "for".into(),
        "xlinkHref" => "xlink:href".into(),
        n if svg && (n.starts_with("stroke") || n.starts_with("fill") || n.starts_with("clip")) =>
            n.chars().flat_map(|c| if c.is_ascii_uppercase() { vec!['-', c.to_ascii_lowercase()] } else { vec![c] }).collect(),
        n if svg => n.into(),
        n => n.to_ascii_lowercase(),
    }
}

fn identity(child: &Child) -> Result<(String, bool), String> {
    Ok(match child {
        Child::Element(e) => {
            for key in ["data-sheet-key", "key", "id"] {
                match e.attrs.get(key) {
                    Some(Expr::Literal(value)) => return Ok((format!("{key}:{}", serde_json::to_string(value).map_err(|e| e.to_string())?), true)),
                    Some(_) if key != "id" => return Err("A component part key must be a literal so edits survive a refresh.".into()),
                    _ => {}
                }
            }
            (e.tag.clone(), false)
        }
        Child::If { .. } => ("if".into(), false),
        Child::Text(Expr::Prop(name)) => (format!("prop:{name}"), false),
        Child::Text(_) => ("text".into(), false),
        Child::Slot { name, .. } => (format!("slot:{name}"), true),
    })
}

fn part_key(parent: &str, key: &str, count: usize) -> String {
    format!("part-{}", &digest(&format!("{parent}/{key}/{count}"))[..24])
}

fn box_node(id: &str, parent: Option<&str>, order: f64, tag: &str, svg: bool) -> ElementNode {
    ElementNode {
        id: id.into(), parent_id: parent.map(str::to_owned), order,
        tag: tag.into(), namespace: if svg { Namespace::Svg } else { Namespace::Html },
        attributes: Default::default(), styles: Default::default(),
    }
}

fn branches<'a>(children: &'a [Child], guard: Option<&Expr>, out: &mut Vec<(&'a Child, Option<Expr>)>) {
    for child in children {
        if let Child::If { condition, yes, no } = child {
            let when = |test: Expr| match guard {
                Some(parent) => Expr::If(Box::new(parent.clone()), Box::new(test), Box::new(Expr::Literal(Value::Bool(false)))),
                None => test,
            };
            branches(yes, Some(&when(condition.clone())), out);
            branches(no, Some(&when(Expr::Not(Box::new(condition.clone())))), out);
        } else {
            out.push((child, guard.cloned()));
        }
    }
}

impl Compiler<'_> {
    fn children(&mut self, children: &[Child], parent: &str, svg: bool) -> Result<(), String> {
        let mut flat = Vec::new();
        branches(children, None, &mut flat);
        let mut ordinals = BTreeMap::new();
        let mut implicit = BTreeSet::new();
        let previous = self.doc.components.get(&self.output.component.id);
        let adopting = previous.is_some_and(|c| c.program.is_none());
        let index = self.doc.index();
        let siblings = index.children(parent);
        if adopting && siblings.len() != flat.len() {
            return Err("The JSX and canvas have different layer structures. Link the unchanged getComponent definition first.".into());
        }
        for (i, (child, show)) in flat.into_iter().enumerate() {
            let (key, explicit) = identity(child)?;
            let count = ordinals.entry(key.clone()).or_insert(0);
            *count += 1;
            if explicit && *count > 1 {
                return Err(format!("Duplicate component part {key}. Use distinct literal keys."));
            }
            if !explicit { implicit.insert(key.clone()); }
            let key = part_key(parent, &key, *count);
            let id = if adopting {
                let id = &siblings[i];
                match (child, self.doc.nodes.get(id)) {
                    (Child::Text(_), Some(Node::Text(_))) => {}
                    (Child::Element(e), Some(Node::Element(el))) if el.tag == e.tag || self.doc.instance_rooted_at(id).is_some() => {}
                    _ => return Err(format!("The JSX part for `{id}` doesn't match the canvas. Link before rearranging layers.")),
                }
                id.clone()
            } else {
                previous.and_then(|c| c.program.as_ref()?.aliases.get(&key)).cloned().unwrap_or_else(|| key.clone())
            };
            if id != key {
                self.program.aliases.insert(key, id.clone());
            }
            let order = (i + 1) as f64;
            if let Some(condition) = show {
                if matches!(child, Child::Element(e) if e.tag.starts_with(|c: char| c.is_ascii_uppercase())) || matches!(child, Child::Text(_)) {
                    let mut wrapper = box_node(&id, Some(parent), order, if svg { "g" } else { "span" }, svg);
                    wrapper.styles.insert("display".into(), "contents".into());
                    self.output.nodes.push(Node::Element(wrapper));
                    self.child(child, &format!("{id}-content"), Some(&id), 1., svg)?;
                } else {
                    self.child(child, &id, Some(parent), order, svg)?;
                }
                self.program.parts.entry(id).or_default().show = Some(condition);
            } else {
                self.child(child, &id, Some(parent), order, svg)?;
            }
        }
        if let Some(program) = previous.and_then(|c| c.program.as_ref()) {
            let existing: BTreeSet<_> = siblings.iter().collect();
            for kind in implicit {
                let prior: Vec<_> = (1..=siblings.len()).map(|i| {
                    let key = part_key(parent, &kind, i);
                    program.aliases.get(&key).cloned().unwrap_or(key)
                }).take_while(|id| existing.contains(id)).collect();
                if !prior.is_empty() && prior.len() != ordinals[&kind] {
                    for root in prior {
                        self.output.ambiguous.extend(self.doc.descendants(&index, &root));
                        self.output.ambiguous.insert(root);
                    }
                }
            }
        }
        Ok(())
    }

    fn slot(&mut self, id: &str, name: &str, fallback: &[Child], svg: bool) -> Result<(), String> {
        if self.slots.insert(name.into(), id.into()).is_some() {
            return Err(format!("The `{name}` slot needs one insertion point, not multiple copies."));
        }
        let before = self.program.parts.len();
        self.children(fallback, id, svg)?;
        if before != self.program.parts.len() {
            return Err(format!("Use static fallback layers for the `{name}` slot. Its contents are owned by each instance."));
        }
        Ok(())
    }

    fn child(&mut self, child: &Child, id: &str, parent: Option<&str>, order: f64, svg: bool) -> Result<(), String> {
        if !self.ids.insert(id.into()) || self.ids.len() > 4000 {
            return Err("Split the component into smaller parts with distinct keys (maximum 4,000 layers).".into());
        }
        let mut part = Part::default();
        match child {
            Child::Element(e) => {
                self.output.locations.insert(id.into(), e.location.clone());
                if e.tag.starts_with(|c: char| c.is_ascii_uppercase()) {
                    self.nested(e, id, parent, order, &mut part)?;
                } else {
                    let svg = svg || e.tag == "svg";
                    if matches!(e.tag.to_ascii_lowercase().as_str(), "script" | "iframe" | "object" | "embed" | "base" | "style" | "link" | "meta") {
                        return Err(format!("Unsupported <{}> element. Supply CSS separately and keep scripts outside the component.", e.tag));
                    }
                    let mut node = box_node(id, parent, order, &e.tag, svg);
                    for (key, expr) in &e.attrs {
                        if matches!(key.as_str(), "key" | "data-sheet-key") {
                            continue;
                        }
                        let name = if !svg && e.tag == "input" && key == "defaultChecked" && matches!(expr, Expr::Literal(_)) {
                            "checked".into()
                        } else { html_name(key, svg) };
                        check_attr(&name)?;
                        if let Expr::Literal(value) = expr {
                            if let Some(v) = attr_value(&name, value.clone())? {
                                node.attributes.insert(name.into(), v);
                            }
                        } else {
                            part.attrs.insert(name, expr.clone());
                        }
                    }
                    for (name, expr) in &e.styles {
                        if let Expr::Literal(value) = expr {
                            if let Some(v) = css_value(name, value.clone()) {
                                node.styles.insert(name.into(), v);
                            }
                        } else {
                            part.styles.insert(name.clone(), expr.clone());
                        }
                    }
                    self.output.nodes.push(Node::Element(node));
                    if let [Child::Slot { name, fallback }] = e.children.as_slice() {
                        self.slot(id, name, fallback, svg)?;
                    } else {
                        self.children(&e.children, id, svg)?;
                    }
                }
            }
            Child::Text(expr) => {
                let text = match expr {
                    Expr::Literal(Value::Text(t)) => t.clone(),
                    Expr::Literal(Value::Number(n)) => n.to_string(),
                    _ => {
                        part.text = Some(expr.clone());
                        String::new()
                    }
                };
                self.output.nodes.push(Node::Text(TextNode { id: id.into(), parent_id: parent.map(str::to_owned), order, text }));
            }
            Child::Slot { name, fallback } => {
                let mut node = box_node(id, parent, order, "span", svg);
                node.styles.insert("display".into(), "contents".into());
                node.attributes.insert(crate::NAME_ATTRIBUTE.into(), name.clone());
                self.output.nodes.push(Node::Element(node));
                self.slot(id, name, fallback, svg)?;
            }
            Child::If { .. } => return Err("Expand the conditional before placing its content.".into()),
        }
        if part != Part::default() {
            self.program.parts.insert(id.into(), part);
        }
        Ok(())
    }

    fn nested(&mut self, e: &Element, id: &str, parent: Option<&str>, order: f64, part: &mut Part) -> Result<(), String> {
        let parent = parent.ok_or("Wrap the nested component in an element.")?;
        let tag = &e.tag;
        let component = match self.input.dependencies.get(tag) {
            Some(target) => self.doc.components.get(target),
            None => {
                let mut matches = self.doc.components.values().filter(|c| {
                    c.program.as_ref().and_then(|p| p.source.as_ref()).map_or_else(|| crate::code::pascal(&c.name) == *tag, |source| {
                        source.symbol == *tag && source.repository == self.input.repository
                    })
                });
                let candidate = matches.next();
                if matches.next().is_some() {
                    return Err(format!("Several components match <{tag}>. Pass `dependencies` mapping `{tag}` to one component ID."));
                }
                candidate
            }
        }.ok_or_else(|| format!("Import <{tag}> first or map it to an existing component ID in `dependencies`."))?;
        let mut styles = BTreeMap::new();
        for (name, expr) in &e.styles {
            let Expr::Literal(value) = expr else {
                return Err(format!("Pass changing styles to <{tag}> through a value prop, or use a styled parent element."));
            };
            if let Some(css) = css_value(name, value.clone()) {
                styles.insert(name.clone(), Some(css));
            }
        }
        let mut props = BTreeMap::new();
        for (name, expr) in &e.attrs {
            if matches!(name.as_str(), "key" | "data-sheet-key") { continue }
            if component.prop(name).is_none() {
                return Err(format!("<{tag}> has no prop `{name}`. Refresh its definition first."));
            }
            if let Expr::Literal(value) = expr {
                if let Some(value) = PropValue::from_jsx(value.clone()) {
                    component.check_value(name, &value)?;
                    props.insert(name.clone(), value);
                }
            } else {
                part.forward.insert(name.clone(), expr.clone());
            }
        }
        self.dependencies.insert(tag.clone(), component.id.clone());
        let content = if e.children.is_empty() {
            None
        } else {
            let Some(PropKind::Slot { target }) = component.prop("children").map(|p| &p.kind) else {
                return Err(format!("Declare a children slot on <{tag}> before nesting layers in it."));
            };
            let slot = if component.template_root_ids.first() == Some(target) { id.to_owned() } else { format!("{id}-{target}") };
            let start = self.output.nodes.len();
            let outer = std::mem::take(&mut self.output.calls);
            let parts = self.program.parts.len();
            let slots = self.slots.len();
            self.children(&e.children, &slot, false)?;
            if self.program.parts.len() != parts || self.slots.len() != slots {
                return Err(format!("The children of <{tag}> must be static layers or components with literal props. Forward changing values as props on <{tag}>."));
            }
            let calls = std::mem::replace(&mut self.output.calls, outer);
            let mut nodes = self.output.nodes.split_off(start);
            for node in &mut nodes {
                if node.parent_id() == Some(&slot) {
                    node.set_place(None, node.order());
                }
            }
            Some(SlotBody { nodes, calls })
        };
        self.output.calls.insert(id.into(), Call { component: component.id.clone(), parent: parent.into(), order, props, styles, content });
        Ok(())
    }
}

pub(crate) fn compile(doc: &Document, input: &Import, id: &str) -> Result<Blueprint, String> {
    if !input.symbol.starts_with(|c: char| c.is_ascii_uppercase()) || input.symbol.contains('$') {
        return Err("Use a capitalized JSX component name such as AppWindow.".into());
    }
    let def = sheet_jsx::parse(&input.code, &input.symbol)?;
    let existing = doc.components.get(id);
    let root = existing.and_then(|c| c.template_root_ids.first()).cloned().unwrap_or_else(|| format!("{id}-root"));
    let sheet_id = existing.and_then(|c| c.stylesheet_id.clone()).unwrap_or_else(|| format!("{id}-css"));
    let mut sheet = existing.and_then(|_| doc.stylesheets.get(&sheet_id)).cloned().unwrap_or_else(|| StyleSheet {
        id: sheet_id.clone(), name: format!("component:{}", input.symbol), order: 1024., rules: Default::default(), rule_order: Vec::new(),
    });
    if let Some(css) = input.css.as_ref().or(def.css.as_ref()) && (existing.is_none() || *css != doc.component_css(id)) {
        if css.len() > 512_000 { return Err("Supply only this component's CSS (at most 512 KB).".into()) }
        let mut warnings = Vec::new();
        let rules = crate::html::parse_css(css, &mut warnings);
        if !warnings.is_empty() { return Err(warnings.join(" ")) }
        sheet.rules.clear();
        sheet.rule_order.clear();
        for (i, (selector, declarations, conditions)) in rules.into_iter().enumerate() {
            let key = format!("{id}-rule-{i}");
            sheet.rule_order.push(key.clone());
            sheet.rules.insert(key.clone(), StyleRule { id: key, selector, declarations, conditions, order: i as f64 + 1. });
        }
    }
    let mut compiler = Compiler {
        doc, input,
        output: Blueprint {
            component: Component {
                id: id.into(), name: existing.map_or_else(|| input.symbol.clone(), |c| c.name.clone()),
                description: existing.and_then(|c| c.description.clone()), stylesheet_id: Some(sheet_id),
                template_root_ids: vec![root.clone()], props: Vec::new(), program: None,
            },
            nodes: Vec::new(), calls: BTreeMap::new(), locations: BTreeMap::new(), ambiguous: BTreeSet::new(), sheet: Some(sheet),
        },
        program: Program::default(), slots: BTreeMap::new(), dependencies: BTreeMap::new(), ids: BTreeSet::new(),
    };
    if let [child @ Child::Element(e)] = def.body.as_slice() && !e.tag.starts_with(|c: char| c.is_ascii_uppercase()) {
        compiler.child(child, &root, None, 1., false)?;
    } else {
        let mut wrapper = box_node(&root, None, 1., "div", false);
        wrapper.styles.insert("display".into(), "contents".into());
        compiler.output.nodes.push(Node::Element(wrapper));
        compiler.children(&def.body, &root, false)?;
    }
    for name in input.defaults.keys().chain(input.options.keys()) {
        if !def.props.iter().any(|p| p.name == *name) {
            return Err(format!("{} has no prop `{name}`. Check the component signature.", input.symbol));
        }
    }
    for prop in &def.props {
        let kind = prop_kind(prop, input, &compiler.slots)?;
        if prop.default.is_none() && !input.defaults.contains_key(&prop.name)
            && (matches!(kind, PropKind::String { .. }) || matches!(&kind, PropKind::Number { options, .. } if options.is_empty()))
        {
            compiler.program.optional.insert(prop.name.clone());
        }
        compiler.output.component.props.push(PropDef { name: prop.name.clone(), kind });
    }
    if let Some(path) = &input.path {
        let source = ComponentLink {
            repository: input.repository.clone(), path: path.clone(), symbol: input.symbol.clone(),
            revision: digest(&input.code), baseline: digest(""),
            defaults: input.defaults.clone(), options: input.options.clone(), dependencies: compiler.dependencies,
        };
        compiler.program.source = Some(source);
    }
    compiler.output.component.program = Some(Box::new(compiler.program));
    Ok(compiler.output)
}
