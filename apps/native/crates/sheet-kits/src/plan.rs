use std::collections::{BTreeMap, BTreeSet};

use sheet_model::component_sync::digest;
use sheet_model::jsx::Import;
use sheet_model::{Condition, Document, ElementNode, NAME_ATTRIBUTE, Namespace, Node, NodeId, Operation, Override, PropKind, StyleRule, StyleSheet, TextNode, Transaction, new_id};

use crate::{Atom, DEFAULT, Kit, Layer, State};

/// Where layers go. `at` places them freely; without it they join their parent's flow.
#[derive(Clone, Debug, Default)]
pub struct Place {
    pub parent: Option<NodeId>,
    pub order: f64,
    pub at: Option<(f64, f64)>,
}

#[derive(Debug, Default)]
pub struct Planned {
    pub operations: Vec<Operation>,
    pub roots: Vec<NodeId>,
}

impl Planned {
    /// Takes the position its roots were given on an axis, for a caller that finds a better one.
    pub fn unpin(&mut self, left: bool, top: bool) {
        for op in &mut self.operations {
            match op {
                Operation::NodeInsert { node: Node::Element(e) } if self.roots.contains(&e.id) => {
                    if left { e.styles.remove("left"); }
                    if top { e.styles.remove("top"); }
                }
                Operation::InstanceSetOverride { id, value: Override::CustomProperties { properties } | Override::Attributes { properties, .. }, .. } if self.roots.contains(id) => {
                    if left { properties.remove("left"); }
                    if top { properties.remove("top"); }
                }
                _ => {}
            }
        }
    }
}

/// Elements that load or run something, which no design holds.
const UNSAFE: [&str; 9] = ["script", "style", "iframe", "object", "embed", "link", "meta", "base", "template"];

struct Planner<'a> {
    kit: &'a Kit,
    doc: Document,
    out: Planned,
    /// `kit/Symbol` → component id.
    components: BTreeMap<String, String>,
    rules: Vec<(String, Vec<StyleRule>)>,
    /// Tells what this placing's controls open from what the same component placed before does.
    mark: String,
}

fn px(v: f64) -> String {
    format!("{}px", v.round())
}

/// The custom properties `text` reads.
fn variables(text: &str, out: &mut BTreeSet<String>) {
    for part in text.split("var(--").skip(1) {
        let end = part.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or(part.len());
        out.insert(part[..end].to_owned());
    }
}

pub(crate) fn walk<'a>(layers: &'a [Layer], f: &mut impl FnMut(&'a Layer)) {
    for layer in layers {
        f(layer);
        match layer {
            Layer::El { children, .. } | Layer::Use { children: Some(children), .. } => walk(children, f),
            _ => {}
        }
    }
}

/// The operations that put `layers` of `kit` in `doc`, all of which belong in one transaction.
pub fn plan(doc: &Document, kit: &Kit, layers: &[Layer], place: &Place) -> Result<Planned, String> {
    if layers.is_empty() {
        return Err("This component has nothing to place.".into());
    }
    let mut p = Planner { kit, doc: doc.clone(), out: Planned::default(), components: BTreeMap::new(), rules: Vec::new(), mark: new_id("ui") };
    let mut atoms: Vec<(String, &Atom)> = Vec::new();
    let mut read = BTreeSet::new();
    let mut missing = None;
    walk(layers, &mut |layer| match layer {
        Layer::Use { symbol, own, styles, .. } => {
            let key = kit.atom_key(symbol, *own);
            match kit.atoms.get(&key).or_else(|| crate::shadcn().atoms.get(&key)) {
                Some(atom) if !atoms.iter().any(|(k, _)| *k == key) => atoms.push((key, atom)),
                Some(_) => {}
                None => missing = Some(symbol.clone()),
            }
            styles.values().for_each(|v| variables(v, &mut read));
        }
        Layer::El { styles, states, attrs, .. } => {
            styles.values().chain(attrs.values()).chain(states.iter().flat_map(|s| s.decls.values())).for_each(|v| variables(v, &mut read));
        }
        Layer::Text { .. } => {}
    });
    if let Some(symbol) = missing {
        return Err(format!("{} has no component {symbol}. Update the kit, then try again.", kit.name));
    }
    for (_, atom) in &atoms {
        variables(&atom.css, &mut read);
        variables(&atom.code, &mut read);
    }
    p.tokens(read)?;
    for (key, atom) in atoms {
        p.component(key, atom)?;
    }
    let group = layers.len() > 1 && place.at.is_some();
    if group {
        let root = new_id("element");
        let mut styles = BTreeMap::from([("display".to_owned(), "flex".to_owned()), ("flex-direction".into(), "column".into()), ("align-items".into(), "flex-start".into()), ("gap".into(), "8px".into())]);
        put(&mut styles, place);
        p.insert(ElementNode {
            id: root.clone(), parent_id: place.parent.clone(), order: place.order, namespace: Namespace::Html, tag: "div".into(),
            attributes: [(NAME_ATTRIBUTE.to_owned(), kit.name.clone())].into_iter().map(|(k, v)| (k.into(), v)).collect(),
            styles: styles.into_iter().map(|(k, v)| (k.into(), v)).collect(),
        });
        p.layers(layers, Some(&root), None)?;
        p.out.roots.push(root);
    } else {
        let roots = p.layers(layers, place.parent.as_deref(), Some(place))?;
        p.out.roots = roots;
    }
    p.styles();
    Ok(p.out)
}

/// `layers` alone in a document of their own, for a picture of them.
pub fn stage(kit: &Kit, layers: &[Layer], dark: bool) -> Result<Document, String> {
    let mut doc = Document::empty("kit", &kit.name, 0.0);
    let mut place = Place { at: Some((0.0, 0.0)), ..Default::default() };
    if dark {
        let node = ElementNode {
            id: "stage".into(), parent_id: None, order: 0.0, namespace: Namespace::Html, tag: "div".into(),
            attributes: [("data-theme".into(), "dark".to_owned())].into_iter().collect(),
            styles: [("position".into(), "absolute".to_owned()), ("left".into(), "0px".into()), ("top".into(), "0px".into())].into_iter().collect(),
        };
        doc = doc.apply_owned(&Transaction::new("Stage", vec![Operation::NodeInsert { node: Node::Element(node) }])).map_err(|e| e.to_string())?.document;
        place = Place { parent: Some("stage".into()), ..Default::default() };
    }
    let planned = plan(&doc, kit, layers, &place)?;
    doc.apply_owned(&Transaction::new("Stage", planned.operations)).map(|a| a.document).map_err(|e| e.to_string())
}

/// The attributes a linked component may be given: how it works, never what it loads.
fn wire(name: &str) -> bool {
    name == "role" || name.starts_with("aria-") || matches!(name, "data-state" | "data-placeholder" | "data-type" | "data-side" | "data-align")
}

fn put(styles: &mut BTreeMap<String, String>, place: &Place) {
    if let Some((x, y)) = place.at {
        styles.insert("position".into(), "absolute".into());
        styles.insert("left".into(), px(x));
        styles.insert("top".into(), px(y));
    }
}

impl Planner<'_> {
    fn apply(&mut self, label: &str, ops: Vec<Operation>) -> Result<(), String> {
        if ops.is_empty() {
            return Ok(());
        }
        let doc = std::mem::replace(&mut self.doc, Document::empty("", "", 0.0));
        self.doc = doc.apply_owned(&Transaction::new(label, ops.clone())).map_err(|e| e.to_string())?.document;
        self.out.operations.extend(ops);
        Ok(())
    }

    /// Adds the variables the layers read. A design's own values stand, so a kit takes on the
    /// theme it lands in.
    fn tokens(&mut self, mut read: BTreeSet<String>) -> Result<(), String> {
        let have = self.doc.variables();
        let mut light = BTreeMap::new();
        let mut dark = BTreeMap::new();
        while let Some(name) = read.pop_first() {
            if have.contains_key(&name) || light.contains_key(&name) {
                continue;
            }
            let Some(token) = self.kit.tokens.get(&name).or_else(|| crate::shadcn().tokens.get(&name)) else { continue };
            for value in std::iter::once(&token.light).chain(&token.dark) {
                variables(value, &mut read);
            }
            if let Some(value) = &token.dark {
                dark.insert(name.clone(), Some(value.clone()));
            }
            light.insert(name, Some(token.light.clone()));
        }
        let ops = self.doc.variable_ops(&light).map_err(|e| e.to_string())?;
        self.apply("Add kit variables", ops)?;
        if !dark.is_empty() {
            let ops = self.doc.mode_variable_ops("dark", &dark).map_err(|e| e.to_string())?;
            self.apply("Add kit variables", ops)?;
        }
        Ok(())
    }

    fn component(&mut self, key: String, atom: &Atom) -> Result<(), String> {
        let path = format!("components/ui/{}.tsx", atom.item);
        let existing = self.doc.components.values().find(|c| c.source().is_some_and(|s| {
            s.repository.as_deref() == Some(&atom.kit) && s.path == path && s.symbol == atom.symbol
        }));
        let id = if let Some(c) = existing {
            c.id.clone()
        } else {
            // Keyframes belong to the whole design, so they go with the kit's rules.
            let (css, frames) = atom.css.find("@keyframes ").map_or((atom.css.as_str(), ""), |at| atom.css.split_at(at));
            for block in frames.split("@keyframes ").skip(1) {
                let Some((name, body)) = block.split_once('{') else { continue };
                for step in body.split('}') {
                    let Some((offset, decls)) = step.split_once('{') else { continue };
                    let decls = decls.split(';').filter_map(|d| d.split_once(':')).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).collect();
                    self.keyframe(name.trim(), offset.trim(), &decls);
                }
            }
            let plan = self.doc.import_component(&Import {
                symbol: atom.symbol.clone(), code: atom.code.clone(), css: Some(css.to_owned()),
                repository: Some(atom.kit.clone()), path: Some(path), ..Default::default()
            }).map_err(|e| format!("{} could not be added: {e}", atom.symbol))?;
            self.apply("Add kit component", plan.operations)?;
            plan.component_id
        };
        self.components.insert(key, id);
        Ok(())
    }

    fn insert(&mut self, node: ElementNode) {
        self.out.operations.push(Operation::NodeInsert { node: Node::Element(node) });
    }

    /// Inserts `layers` under `parent`, after whatever `place` says is there already.
    fn layers(&mut self, layers: &[Layer], parent: Option<&str>, place: Option<&Place>) -> Result<Vec<NodeId>, String> {
        let mut roots = Vec::new();
        for (i, layer) in layers.iter().enumerate() {
            let order = place.map_or(0.0, |p| p.order) + i as f64 + f64::from(place.is_none());
            match layer {
                Layer::Text { text } => {
                    let id = new_id("text");
                    self.out.operations.push(Operation::NodeInsert { node: Node::Text(TextNode { id: id.clone(), parent_id: parent.map(str::to_owned), order, text: text.clone() }) });
                    roots.push(id);
                }
                // The kit reader leaves these out; a saved kit is only a file.
                Layer::El { tag, .. } if UNSAFE.iter().any(|u| tag.eq_ignore_ascii_case(u)) => {}
                Layer::El { tag, svg, name, attrs, styles, states, keep, children } => {
                    let id = new_id("element");
                    let mut attributes = self.wires(attrs);
                    // A design is only layers, so nothing a kit drew may run in it.
                    attributes.retain(|k, _| !k.get(..2).is_some_and(|on| on.eq_ignore_ascii_case("on")));
                    if let Some(name) = name {
                        attributes.insert(NAME_ATTRIBUTE.into(), name.clone());
                    }
                    let mut classes = keep.clone();
                    let (frames, states): (Vec<_>, Vec<_>) = states.iter().partition(|s| s.selector.starts_with("@keyframes "));
                    for frame in frames {
                        let mut parts = frame.selector.splitn(3, ' ').skip(1);
                        if let (Some(name), Some(offset)) = (parts.next(), parts.next()) { self.keyframe(name, offset, &frame.decls); }
                    }
                    if !states.is_empty() {
                        classes.push(self.class(name.as_deref().unwrap_or(tag), &states));
                    }
                    if !classes.is_empty() {
                        attributes.insert("class".into(), classes.join(" "));
                    }
                    let mut styles = styles.clone();
                    if let Some(place) = place {
                        put(&mut styles, place);
                    }
                    self.insert(ElementNode {
                        id: id.clone(), parent_id: parent.map(str::to_owned), order,
                        namespace: if *svg { Namespace::Svg } else { Namespace::Html }, tag: tag.clone(),
                        attributes: attributes.into_iter().map(|(k, v)| (k.into(), v)).collect(),
                        styles: styles.into_iter().map(|(k, v)| (k.into(), v)).collect(),
                    });
                    self.layers(children, Some(&id), None)?;
                    roots.push(id);
                }
                Layer::Use { symbol, own, attrs, props, styles, children, .. } => {
                    let key = self.kit.atom_key(symbol, *own);
                    let component = self.components.get(&key).and_then(|id| self.doc.components.get(id)).ok_or_else(|| format!("{symbol} is missing from the design."))?;
                    let slot = component.props.iter().find_map(|p| match &p.kind {
                        PropKind::Slot { target } if p.name == "children" => Some(target.clone()),
                        _ => None,
                    });
                    let (id, instance) = (new_id("element"), new_id("instance"));
                    let fill = children.as_ref().zip(slot);
                    let inside = fill.as_ref().map(|(_, target)| if component.template_root_ids.first() == Some(target) { id.clone() } else { format!("{id}-{target}") });
                    // A designer may have taken an option out of the component since.
                    let props = props.iter().filter(|(k, v)| component.check_value(k, v).is_ok()).map(|(k, v)| (k.clone(), v.clone())).collect();
                    self.out.operations.push(Operation::InstanceCreate {
                        id: Some(instance.clone()), root_id: Some(id.clone()), component_id: component.id.clone(), parent_id: parent.map(str::to_owned), order,
                        props, slots: if fill.is_some() { [("children".to_owned(), Vec::new())].into() } else { BTreeMap::new() },
                    });
                    let mut styles = styles.clone();
                    if let Some(place) = place {
                        put(&mut styles, place);
                        let fluid = self.kit.atoms.get(&key).or_else(|| crate::shadcn().atoms.get(&key)).is_some_and(|a| a.fluid);
                        if place.at.is_some() && fluid {
                            styles.entry("width".into()).or_insert_with(|| "320px".into());
                        }
                    }
                    let attributes: BTreeMap<_, _> = self.wires(attrs).into_iter().filter(|(k, _)| wire(k)).map(|(k, v)| (k, Some(v))).collect();
                    if !styles.is_empty() || !attributes.is_empty() {
                        let properties = styles.into_iter().map(|(k, v)| (k, Some(v))).collect();
                        self.out.operations.push(Operation::InstanceSetOverride {
                            instance_id: instance, id: id.clone(),
                            value: if attributes.is_empty() { Override::CustomProperties { properties } } else { Override::Attributes { attributes, properties } },
                        });
                    }
                    if let (Some((children, _)), Some(inside)) = (fill, inside) {
                        self.layers(children, Some(&inside), None)?;
                    }
                    roots.push(id);
                }
            }
        }
        Ok(roots)
    }

    /// `attrs` with the ids a control and what it opens share made this placing's own.
    fn wires(&self, attrs: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        attrs.iter().map(|(k, v)| (k.clone(), match v.strip_prefix("ui-") {
            Some(name) if matches!(k.as_str(), "id" | "aria-controls") => format!("{}-{name}", self.mark),
            _ => v.clone(),
        })).collect()
    }

    /// The class carrying `states`. Named by content, so placing a component twice shares it.
    fn class(&mut self, name: &str, states: &[&State]) -> String {
        let name: String = name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let content = states.iter().map(|s| format!("{}{:?}", s.selector, s.decls)).collect::<String>();
        let class = format!("{}-{name}-{}", self.kit.id, &digest(&content)[..6]);
        if !self.rules.iter().any(|(c, _)| *c == class) {
            let rules = states.iter().enumerate().map(|(i, s)| StyleRule {
                id: format!("{class}-{i}"),
                selector: s.selector.replace('&', &format!(".{class}")),
                // The layer's own look is inline, where the inspector edits it.
                declarations: s.decls.iter().map(|(k, v)| (k.as_str().into(), if v.ends_with("!important") { v.clone() } else { format!("{v} !important") })).collect(),
                conditions: Vec::new(),
                order: i as f64,
            }).collect();
            self.rules.push((class.clone(), rules));
        }
        class
    }

    /// Adds a step of `@keyframes name`. The kit reader names them by content, so one name is
    /// always the same motion.
    fn keyframe(&mut self, name: &str, offset: &str, decls: &BTreeMap<String, String>) {
        let id = format!("keyframes-{name}-{}", offset.replace(|c: char| !c.is_ascii_alphanumeric() && c != '.', "-"));
        if self.rules.iter().any(|(c, _)| *c == id) { return; }
        self.rules.push((id.clone(), vec![StyleRule {
            id, selector: offset.to_owned(),
            declarations: decls.iter().map(|(k, v)| (k.as_str().into(), v.clone())).collect(),
            conditions: vec![Condition::Keyframes { name: name.to_owned(), definition: Some(format!("keyframes-{name}")) }],
            order: 0.0,
        }]));
    }

    fn styles(&mut self) {
        let id = format!("kit-{}", self.kit.id);
        let sheet = self.doc.stylesheets.get(&id);
        let from = sheet.map_or(0.0, |s| s.rules.values().map(|r| r.order).fold(0.0, f64::max) + 1.0);
        let fresh: Vec<StyleRule> = std::mem::take(&mut self.rules).into_iter().flat_map(|(_, rules)| rules)
            .filter(|r| sheet.is_none_or(|s| !s.rules.contains_key(&r.id)))
            .enumerate().map(|(i, r)| StyleRule { order: from + i as f64, ..r }).collect();
        if fresh.is_empty() {
            return;
        }
        // Rules come before the layers that wear them.
        let ops: Vec<Operation> = if sheet.is_some() {
            fresh.into_iter().map(|rule| Operation::RuleInsert { stylesheet_id: id.clone(), rule }).collect()
        } else {
            vec![Operation::StylesheetInsert { stylesheet: StyleSheet {
                id, name: if self.kit.id == DEFAULT { "shadcn/ui".into() } else { self.kit.name.clone() }, order: 1024.0,
                rule_order: fresh.iter().map(|r| r.id.clone()).collect(),
                rules: fresh.into_iter().map(|r| (r.id.clone(), r)).collect(),
            } }]
        };
        self.out.operations.splice(0..0, ops);
    }
}
