//! Code out: a design (or one frame) as a React module. Components become function
//! components whose props are the component's props; instances become `<Name prop=…>`
//! elements with their slot content as children. Styles come out as inline style objects, or
//! as Tailwind classes.
//!
//! One-way, like every export: the stored model stays nodes and rules.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::components::{PropKind, PropValue};
use crate::export::Placement;
use crate::{Component, Document, Instance, Namespace, Node, NodeId, Override};

/// How styles come out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Styling {
    /// `style={{ … }}` objects.
    Inline,
    /// Tailwind classes; anything without a utility becomes an arbitrary property class.
    Tailwind,
}

/// The module's language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    /// TypeScript: typed props.
    Tsx,
    /// Plain JavaScript.
    Jsx,
}

/// The attribute on the element that holds several exported frames; importing unwraps it.
pub const CANVAS_ATTRIBUTE: &str = "data-sheet-canvas";

/// A JS identifier in PascalCase from a layer or component name.
pub fn pascal(name: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            if out.is_empty() && c.is_ascii_digit() {
                out.push('C');
            }
            out.push(if up { c.to_ascii_uppercase() } else { c });
            up = false;
        } else {
            up = true;
        }
    }
    if out.is_empty() { "Component".into() } else { out }
}

pub(crate) fn camel(css: &str) -> String {
    if css.starts_with("--") {
        return css.to_owned();
    }
    let mut out = String::new();
    let mut up = false;
    for (i, c) in css.trim_start_matches('-').chars().enumerate() {
        if c == '-' {
            up = i > 0;
        } else if up {
            out.push(c.to_ascii_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    // Vendor prefixes keep their capital: `-webkit-x` → `WebkitX`.
    if css.starts_with('-') {
        let mut chars = out.chars();
        if let Some(f) = chars.next() {
            return f.to_ascii_uppercase().to_string() + chars.as_str();
        }
    }
    out
}

pub(crate) fn js_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

pub(crate) fn jsx_value(value: &PropValue) -> String {
    match value {
        PropValue::Text(s) if !s.contains(['"', '&', '\\']) && !s.chars().any(char::is_control) => js_string(s),
        PropValue::Text(s) => format!("{{{}}}", js_string(s)),
        PropValue::Bool(b) => format!("{{{b}}}"),
        PropValue::Number(n) => format!("{{{n}}}"),
    }
}

/// JSX text: plain when safe, else a string expression.
fn jsx_text(s: &str) -> String {
    if s.chars().any(|c| c.is_control() || matches!(c, '{' | '}' | '<' | '>' | '&')) || s.starts_with(' ') || s.ends_with(' ') {
        format!("{{{}}}", js_string(s))
    } else {
        s.to_owned()
    }
}

/// The JSX name of an HTML or SVG attribute.
pub(crate) fn jsx_attr(name: &str, svg: bool) -> String {
    match name {
        "class" => "className".into(),
        "for" => "htmlFor".into(),
        "tabindex" => "tabIndex".into(),
        "readonly" => "readOnly".into(),
        "maxlength" => "maxLength".into(),
        "minlength" => "minLength".into(),
        "autofocus" => "autoFocus".into(),
        "autoplay" => "autoPlay".into(),
        "playsinline" => "playsInline".into(),
        "colspan" => "colSpan".into(),
        "rowspan" => "rowSpan".into(),
        "srcset" => "srcSet".into(),
        "crossorigin" => "crossOrigin".into(),
        "autocomplete" => "autoComplete".into(),
        "contenteditable" => "contentEditable".into(),
        "xlink:href" => "xlinkHref".into(),
        n if n.starts_with("data-") || n.starts_with("aria-") => n.to_owned(),
        n if svg && n.contains('-') => camel(n),
        n => n.to_owned(),
    }
}

pub(crate) fn style_object(styles: &crate::Props) -> String {
    let pairs: Vec<String> = styles
        .iter()
        .map(|(k, v)| {
            let key = camel(k.as_ref());
            let key = if key.chars().all(|c| c.is_ascii_alphanumeric()) { key } else { js_string(&key) };
            format!("{key}: {}", js_string(v))
        })
        .collect();
    format!("{{ {} }}", pairs.join(", "))
}

fn patch_object(values: &BTreeMap<String, Option<String>>, key: impl Fn(&str) -> String) -> String {
    let fields = values.iter().map(|(k, v)| {
        let value = v.as_deref().map(js_string).unwrap_or_else(|| "undefined".into());
        format!("{}: {value}", js_string(&key(k)))
    }).collect::<Vec<_>>();
    format!("{{ {} }}", fields.join(", "))
}

struct Writer<'d> {
    doc: &'d Document,
    styling: Styling,
    lang: Lang,
    /// Component id → its JSX name.
    names: HashMap<String, String>,
    /// Components to define, found while writing.
    used: BTreeSet<String>,
    index: std::sync::Arc<crate::Index>,
    layout: HashMap<NodeId, Placement>,
    play_ids: bool,
    patched: BTreeSet<NodeId>,
    standalone: bool,
    omit_hidden: bool,
}

impl<'d> Writer<'d> {
    fn new(doc: &'d Document, styling: Styling, lang: Lang) -> Self {
        let mut taken = BTreeSet::new();
        let mut names = HashMap::new();
        for c in doc.components.values() {
            let base = c.source().map_or_else(|| pascal(&c.name), |s| s.symbol.clone());
            let mut n = base.clone();
            let mut i = 2;
            while !taken.insert(n.clone()) {
                n = format!("{base}{i}");
                i += 1;
            }
            names.insert(c.id.clone(), n);
        }
        Self { doc, styling, lang, names, used: BTreeSet::new(), index: doc.index(), layout: HashMap::new(), play_ids: false, patched: BTreeSet::new(), standalone: false, omit_hidden: false }
    }

    fn style_expression(&self, body: &str) -> String {
        if self.lang == Lang::Tsx && body.contains("\"--") {
            format!("{body} as React.CSSProperties")
        } else {
            body.to_owned()
        }
    }

    fn attrs(&self, e: &crate::ElementNode, extra: &[(String, String)], style_prop: Option<&str>) -> String {
        let svg = e.namespace == Namespace::Svg;
        let mut parts: Vec<String> = Vec::new();
        let mut class = e.attributes.get("class").cloned().unwrap_or_default();
        if self.play_ids && !extra.iter().any(|(key, _)| key == crate::interactions::ID_ATTRIBUTE) {
            parts.push(format!("{}={}", crate::interactions::ID_ATTRIBUTE, js_string(&e.id)));
            if let Some(value) = e.attributes.get(crate::interactions::ATTRIBUTE) {
                parts.push(format!("{}={{{}}}", crate::interactions::ATTRIBUTE, js_string(value)));
            }
        }
        for (k, v) in &e.attributes {
            if k == "class" || k == crate::NAME_ATTRIBUTE || k == crate::PAGE_ATTRIBUTE || k.starts_with("data-sheet") || extra.iter().any(|(x, _)| *x == **k) {
                continue;
            }
            // Real Tailwind brings its own base styles.
            if k == crate::tailwind::MARK && self.styling == Styling::Tailwind {
                continue;
            }
            // A static checked attribute describes the initial state. Passing
            // checked to React would make the control read-only. Expressions
            // from the component program still use checked in the loop below.
            let key = if !svg && e.tag == "input" && k == "checked" {
                "defaultChecked".to_owned()
            } else {
                jsx_attr(k, svg)
            };
            if !svg && matches!(k.as_str(), "disabled" | "readonly" | "checked" | "required" | "hidden" | "multiple" | "selected"
                | "autofocus" | "autoplay" | "controls" | "loop" | "muted" | "playsinline" | "open" | "reversed") {
                parts.push(key);
            } else if !svg && matches!(k.as_str(), "tabindex" | "maxlength" | "minlength" | "colspan" | "rowspan" | "rows" | "cols" | "size" | "start")
                && let Ok(n) = v.parse::<i64>()
            {
                parts.push(format!("{key}={{{n}}}"));
            } else {
                parts.push(format!("{key}={}", jsx_value(&PropValue::Text(v.clone()))));
            }
        }
        for (k, expr) in extra {
            if k != "class" {
                parts.push(format!("{}={{{expr}}}", jsx_attr(k, svg)));
            }
        }
        let styling = if self.patched.contains(&e.id) || crate::tailwind::ambiguous(&e.styles) { Styling::Inline } else { self.styling };
        let style = match styling {
            Styling::Tailwind if !e.styles.is_empty() => {
                let tw = crate::tailwind::classes(&e.styles);
                class = if class.is_empty() { tw } else { format!("{class} {tw}") };
                style_prop.map(str::to_owned)
            }
            Styling::Inline if !e.styles.is_empty() => Some(match style_prop {
                Some(s) => format!("{{ ...{}, ...{s} }}", style_object(&e.styles)),
                None => style_object(&e.styles),
            }),
            _ => style_prop.map(str::to_owned),
        };
        if let Some(body) = style {
            parts.push(format!("style={{{}}}", self.style_expression(&body)));
        }
        if let Some((_, expr)) = extra.iter().find(|(k, _)| k == "class") {
            let value = if class.is_empty() { expr.clone() } else { format!("[{expr}, {}].filter(Boolean).join(\" \")", js_string(&class)) };
            parts.insert(0, format!("className={{{value}}}"));
        } else if !class.is_empty() {
            parts.insert(0, format!("className={}", jsx_value(&PropValue::Text(class))));
        }
        if parts.is_empty() { String::new() } else { format!(" {}", parts.join(" ")) }
    }

    fn name_of(&mut self, component: &str) -> String {
        self.used.insert(component.to_owned());
        self.names.get(component).cloned().unwrap_or_else(|| "Component".into())
    }

    /// An instance as `<Name prop=…>slot content</Name>`.
    fn instance(&mut self, inst: &Instance, depth: usize, out: &mut String) {
        let Some(component) = self.doc.components.get(&inst.component_id).cloned() else { return };
        let name = self.name_of(&component.id);
        let pad = "  ".repeat(depth);
        let mut attrs = Vec::new();
        let resolved = self.doc.resolved_instance(inst).ok();
        let inst = resolved.as_deref().unwrap_or(inst);
        let forward = self.doc.template_owner(&inst.root_id)
            .and_then(|owner| self.doc.components.get(&owner))
            .and_then(|c| c.program.as_ref()?.parts.get(&inst.root_id));
        for p in &component.props {
            if let Some(expr) = forward.and_then(|part| part.forward.get(&p.name)) {
                attrs.push(format!("{}={{{}}}", p.name, expr.optional_jsx()));
            } else if let Some(value) = inst.props.get(&p.name) {
                attrs.push(if matches!(value, PropValue::Bool(true)) { p.name.clone() } else { format!("{}={}", p.name, jsx_value(value)) });
            }
        }
        if self.play_ids {
            let map = inst.bindings.iter().filter_map(|(live, template)| {
                let node = self.doc.element(live)?;
                let interactions = node.attributes.get(crate::interactions::ATTRIBUTE);
                let mut metadata = serde_json::json!({ "id": node.id });
                if let Some(interactions) = interactions {
                    metadata["interactions"] = serde_json::Value::String(interactions.clone());
                }
                Some((template.as_str(), metadata))
            }).collect::<BTreeMap<_, _>>();
            attrs.push(format!("$sheetPrototype={{{}}}", serde_json::to_string(&map).unwrap_or_else(|_| "{}".into())));
        }
        let mut patches = Vec::new();
        for (live, template) in &inst.bindings {
            let mut fields = Vec::new();
            // Put viewport sizing on this usage, leaving the reusable definition alone.
            let mut value = inst.overrides.get(live).map(Cow::Borrowed);
            if let Some(placement) = self.layout.get(live) {
                let patch = value.get_or_insert_with(|| Cow::Owned(Override::CustomProperties { properties: BTreeMap::new() }));
                if let Override::CustomProperties { properties } | Override::Attributes { properties, .. } = patch.to_mut() {
                    placement.apply_override(properties);
                }
            }
            if let Some(value) = value.as_deref() {
                if let Override::Text { text } = value {
                    fields.push(format!("text: {}", js_string(text)));
                }
                if let Override::Attributes { attributes, .. } = value && !attributes.is_empty() {
                    let svg = self.doc.element(live).is_some_and(|e| e.namespace == Namespace::Svg);
                    fields.push(format!("attrs: {}", patch_object(attributes, |k| jsx_attr(k, svg))));
                }
                if let Override::CustomProperties { properties } | Override::Attributes { properties, .. } = value && !properties.is_empty() {
                    let style = self.style_expression(&patch_object(properties, camel));
                    if *live == inst.root_id {
                        attrs.push(format!("style={{{style}}}"));
                        if properties.values().any(Option::is_none) {
                            self.patched.insert(template.clone());
                        }
                    } else {
                        fields.push(format!("style: {style}"));
                    }
                }
            }
            if *live != inst.root_id
                && let Some(child) = self.doc.instance_rooted_at(live).cloned()
                && self.nested_edits(&child)
            {
                let mut body = String::new();
                self.instance(&child, depth + 1, &mut body);
                fields.push(format!("child: ({})", body.trim()));
            }
            if !fields.is_empty() {
                self.patched.insert(template.clone());
                patches.push(format!("{}: {{ {} }}", js_string(template), fields.join(", ")));
            }
        }
        if !patches.is_empty() {
            attrs.push(format!("$parts={{{{ {} }}}}", patches.join(", ")));
        }
        let mut children = String::new();
        let mut named = Vec::new();
        for p in &component.props {
            let PropKind::Slot { target } = &p.kind else { continue };
            if !inst.populated && self.doc.template_owner(&inst.root_id).is_some() {
                continue;
            }
            let Some(live) = inst.bindings.iter().find(|(_, t)| *t == target).map(|(l, _)| l.clone()) else { continue };
            let mut body = String::new();
            for kid in self.index.children(&live).to_vec() {
                self.node(&kid, depth + 1, &mut body);
            }
            if body.is_empty() {
                if !self.index.children(target).is_empty() {
                    named.push(format!("{}={{<></>}}", p.name));
                }
                continue;
            }
            if p.name == "children" {
                children = body;
            } else {
                named.push(format!("{}={{<>\n{body}{pad}</>}}", p.name));
            }
        }
        attrs.extend(named);
        let a = if attrs.is_empty() { String::new() } else { format!(" {}", attrs.join(" ")) };
        if children.is_empty() {
            out.push_str(&format!("{pad}<{name}{a} />\n"));
        } else {
            out.push_str(&format!("{pad}<{name}{a}>\n{children}{pad}</{name}>\n"));
        }
    }

    fn nested_edits(&self, instance: &Instance) -> bool {
        !instance.props.is_empty() || !instance.overrides.is_empty()
            || self.doc.has_local_slots(instance)
            || instance.bindings.keys().any(|id| *id != instance.root_id && self.doc.instance_rooted_at(id).is_some_and(|child| self.nested_edits(child)))
    }

    fn hides_bound(&self, instance: &Instance) -> bool {
        instance.bindings.keys().any(|id| {
            self.doc.layer_state(id).hidden
                || (*id != instance.root_id && self.doc.instance_rooted_at(id).is_some_and(|child| self.hides_bound(child)))
        })
    }

    /// A live node (and its subtree) as JSX.
    fn node(&mut self, id: &str, depth: usize, out: &mut String) {
        if self.omit_hidden && self.doc.layer_state(id).hidden { return; }
        if let Some(inst) = self.doc.instance_rooted_at(id).cloned()
            && (!self.omit_hidden || !self.hides_bound(&inst))
        {
            self.instance(&inst, depth, out);
            return;
        }
        let pad = "  ".repeat(depth);
        match self.doc.nodes.get(id) {
            Some(Node::Text(t)) => out.push_str(&format!("{pad}{}\n", jsx_text(&t.text))),
            Some(Node::Element(e)) => {
                let mut e = e.clone();
                if let Some(placement) = self.layout.get(id) {
                    placement.apply(&mut e.styles);
                }
                let a = self.attrs(&e, &[], None);
                let kids = self.index.children(id).to_vec();
                if kids.is_empty() {
                    out.push_str(&format!("{pad}<{}{a} />\n", e.tag));
                } else {
                    out.push_str(&format!("{pad}<{}{a}>\n", e.tag));
                    for k in kids {
                        self.node(&k, depth + 1, out);
                    }
                    out.push_str(&format!("{pad}</{}>\n", e.tag));
                }
            }
            None => {}
        }
    }

    /// A template node of `c` as JSX with its props in place.
    fn template(&mut self, c: &Component, id: &str, depth: usize, out: &mut String) {
        let part = c.program.as_ref().and_then(|p| p.parts.get(id));
        let overrides = self.patched.contains(id).then(|| format!("$parts?.[{}]", js_string(id)));
        if !c.template_root_ids.iter().any(|r| r == id)
            && let Some(inst) = self.doc.instance_rooted_at(id).cloned()
        {
            if let Some(lookup) = overrides {
                let pad = "  ".repeat(depth);
                out.push_str(&format!("{pad}{{{lookup}?.child ?? (\n"));
                self.instance(&inst, depth + 1, out);
                out.push_str(&format!("{pad})}}\n"));
            } else {
                self.instance(&inst, depth, out);
            }
            return;
        }
        let pad = "  ".repeat(depth);
        let is_root = c.template_root_ids.first().is_some_and(|r| r == id);
        let hidden_by = c.props.iter().find_map(|p| match &p.kind {
            PropKind::Boolean { target: Some(t), .. } if t == id => Some(sheet_jsx::prop_local(&p.name)),
            _ => None,
        }).or_else(|| part?.show.as_ref().map(sheet_jsx::Expr::jsx));
        let (open, close, inner_pad) = match &hidden_by {
            Some(flag) if is_root => (format!("{pad}{flag} ? (\n"), format!("{pad}) : null\n"), "  "),
            Some(flag) => (format!("{pad}{{{flag} && (\n"), format!("{pad})}}\n"), "  "),
            None => (String::new(), String::new(), ""),
        };
        out.push_str(&open);
        let pad = format!("{pad}{inner_pad}");
        match self.doc.nodes.get(id).cloned() {
            Some(Node::Text(t)) => {
                let text = c.props.iter().find_map(|p| match &p.kind {
                    PropKind::Text { target } if target == id => Some(sheet_jsx::prop_local(&p.name)),
                    _ => None,
                }).or_else(|| part?.text.as_ref().map(sheet_jsx::Expr::jsx));
                let value = match (overrides, text) {
                    (Some(lookup), v) => format!("{{{lookup}?.text ?? {}}}", v.unwrap_or_else(|| js_string(&t.text))),
                    (None, Some(v)) => format!("{{{v}}}"),
                    _ => jsx_text(&t.text),
                };
                out.push_str(&format!("{pad}{value}\n"));
            }
            Some(Node::Element(mut e)) => {
                let mut extra: Vec<(String, String)> = Vec::new();
                for p in &c.props {
                    match &p.kind {
                        PropKind::Variant { .. } if is_root => extra.push((crate::components::data_attribute(&p.name), sheet_jsx::prop_local(&p.name))),
                        PropKind::Boolean { .. } if is_root => extra.push((crate::components::data_attribute(&p.name), sheet_jsx::prop_local(&p.name))),
                        PropKind::Attribute { target, attribute } if target == id => extra.push((attribute.clone(), sheet_jsx::prop_local(&p.name))),
                        _ => {}
                    }
                }
                if self.play_ids {
                    let key = js_string(id);
                    extra.push((crate::interactions::ID_ATTRIBUTE.into(), format!("$sheetPrototype?.[{key}]?.id")));
                    extra.push((crate::interactions::ATTRIBUTE.into(), format!("$sheetPrototype?.[{key}]?.interactions")));
                }
                let mut styles = Vec::new();
                if let Some(part) = part {
                    extra.retain(|(name, _)| !part.attrs.contains_key(name));
                    extra.extend(part.attrs.iter().map(|(name, expr)| (name.clone(), expr.optional_jsx())));
                    styles.extend(part.styles.iter().map(|(k, v)| format!("{}: {}", js_string(&camel(k)), v.optional_jsx())));
                }
                if self.styling == Styling::Inline || overrides.is_some() {
                    styles.extend(e.styles.iter().filter(|(k, _)| part.is_none_or(|p| !p.styles.contains_key(k.as_str())))
                        .map(|(k, v)| format!("{}: {}", js_string(&camel(k)), js_string(v))));
                    e.styles.clear();
                }
                if is_root && !self.standalone {
                    styles.push("...style".into());
                }
                if let Some(lookup) = &overrides {
                    styles.push(format!("...{lookup}?.style"));
                }
                let style = match styles.as_slice() {
                    [] => None,
                    [only] if only == "...style" => Some("style".into()),
                    _ => Some(format!("{{ {} }}", styles.join(", "))),
                };
                let mut a = self.attrs(&e, &extra, style.as_deref());
                if let Some(lookup) = &overrides {
                    a.push_str(&format!(" {{...{lookup}?.attrs}}"));
                }
                let slot = c.props.iter().find_map(|p| match &p.kind {
                    PropKind::Slot { target } if target == id => Some(p.name.clone()),
                    _ => None,
                });
                let kids = self.index.children(id).to_vec();
                if kids.is_empty() && slot.is_none() {
                    out.push_str(&format!("{pad}<{}{a} />\n{close}", e.tag));
                    return;
                }
                out.push_str(&format!("{pad}<{}{a}>\n", e.tag));
                match slot {
                    Some(name) if kids.is_empty() => out.push_str(&format!("{pad}  {{{name}}}\n")),
                    Some(name) => {
                        let mut fallback = String::new();
                        for k in kids {
                            self.template(c, &k, depth + 3, &mut fallback);
                        }
                        out.push_str(&format!("{pad}  {{{name} ?? (\n{pad}    <>\n{fallback}{pad}    </>\n{pad}  )}}\n"));
                    }
                    None => {
                        for k in kids {
                            self.template(c, &k, depth + 1 + inner_pad.len() / 2, out);
                        }
                    }
                }
                out.push_str(&format!("{pad}</{}>\n", e.tag));
            }
            None => {}
        }
        out.push_str(&close);
    }

    /// `export function Name({ … }: NameProps) { return (…) }` for component `id`.
    fn definition(&mut self, id: &str) -> String {
        let Some(c) = self.doc.components.get(id).cloned() else { return String::new() };
        let name = self.names.get(id).cloned().unwrap_or_else(|| "Component".into());
        let mut fields = Vec::new();
        let mut params = Vec::new();
        for p in &c.props {
            let (ty, default) = match &p.kind {
                PropKind::Text { target } => ("string".to_owned(), match self.doc.nodes.get(target) {
                    Some(Node::Text(t)) => Some(js_string(&t.text)),
                    _ => None,
                }),
                PropKind::Attribute { target, attribute } => (
                    "string".to_owned(), self.doc.element(target).and_then(|e| e.attributes.get(attribute.as_str())).map(|s| js_string(s)),
                ),
                PropKind::String { default } => ("string".to_owned(), Some(js_string(default))),
                PropKind::Number { default, options } => (
                    if options.is_empty() { "number".to_owned() } else { options.iter().map(ToString::to_string).collect::<Vec<_>>().join(" | ") },
                    Some(default.to_string()),
                ),
                PropKind::Variant { options, default } => (options.iter().map(|o| js_string(o)).collect::<Vec<_>>().join(" | "), Some(js_string(default))),
                PropKind::Boolean { default, .. } => ("boolean".to_owned(), Some(default.to_string())),
                PropKind::Slot { .. } => (if self.standalone { "React.ReactNode" } else { "ReactNode" }.to_owned(), None),
            };
            let local = sheet_jsx::prop_local(&p.name);
            let (key, binding) = if local == p.name { (p.name.clone(), local) } else { (js_string(&p.name), format!("{}: {local}", js_string(&p.name))) };
            fields.push(format!("  {key}?: {ty};"));
            params.push(match default.filter(|_| !c.program.as_ref().is_some_and(|program| program.optional.contains(&p.name))) {
                Some(d) => format!("{binding} = {d}"),
                None => binding,
            });
        }
        if !self.standalone {
            fields.push("  style?: CSSProperties;".into());
            params.push("style".into());
        }
        if self.play_ids {
            fields.push("  $sheetPrototype?: Record<string, { id: string; interactions?: string }>;".into());
            params.push("$sheetPrototype".into());
        }
        let mut body = String::new();
        if let Some(root) = c.template_root_ids.first().cloned() {
            if self.standalone && self.doc.responsive_component(id) {
                let css = js_string(&self.doc.component_css(id));
                body.push_str(&format!("    <>\n      <style data-component-css=\"\">{{{css}}}</style>\n      {{(\n"));
                self.template(&c, &root, 4, &mut body);
                body.push_str("      )}\n    </>\n");
            } else {
                self.template(&c, &root, 2, &mut body);
            }
        }
        if self.patched.iter().any(|id| self.doc.template_owner(id).as_deref() == Some(&c.id)) {
            fields.push("  $parts?: Record<string, { text?: string; attrs?: Record<string, string | undefined>; style?: CSSProperties; child?: ReactNode }>;".into());
            params.push("$parts".into());
        }
        let desc = c.description.as_ref().map(|d| format!("/** {} */\n", d.replace("*/", "* /"))).unwrap_or_default();
        let params = params.join(", ");
        match self.lang {
            Lang::Tsx if self.standalone => format!("{desc}export function {name}({{ {params} }}: {{\n{}\n}}) {{\n  return (\n{body}  );\n}}\n", fields.join("\n")),
            Lang::Tsx => format!("export type {name}Props = {{\n{}\n}};\n\n{desc}export function {name}({{ {params} }}: {name}Props) {{\n  return (\n{body}  );\n}}\n", fields.join("\n")),
            Lang::Jsx => format!("{desc}export function {name}({{ {params} }}) {{\n  return (\n{body}  );\n}}\n"),
        }
    }
}

impl Document {
    pub fn component_jsx(&self, id: &str, lang: Lang) -> Result<String, String> {
        if !self.components.contains_key(id) {
            return Err(format!("No component `{id}`. Read listComponents for its ID."));
        }
        let mut writer = Writer::new(self, Styling::Inline, lang);
        writer.standalone = true;
        Ok(writer.definition(id))
    }

    pub(crate) fn slot_jsx(&self, parent: &str) -> Result<String, String> {
        let mut writer = Writer::new(self, Styling::Inline, Lang::Jsx);
        let mut out = String::new();
        for kid in self.index().children(parent) {
            writer.node(kid, 0, &mut out);
        }
        if !writer.patched.is_empty() {
            return Err("The slot has Sheet-only overrides. Expose them as component props before syncing this usage.".into());
        }
        for id in &writer.used {
            let component = self.components.get(id).ok_or("The slot references a missing component.")?;
            if component.source().is_none_or(|link| writer.names.get(id) != Some(&link.symbol)) {
                return Err(format!("Link `{}` to a unique source symbol before syncing it as slot content.", component.name));
            }
        }
        Ok(out)
    }

    /// The design, or the subtree at `root`, as a React module.
    pub fn to_react(&self, root: Option<&str>, styling: Styling, lang: Lang) -> Result<String, String> {
        if root.is_some_and(|id| self.hidden_by(id).is_some()) {
            return Err("The selection is hidden. Show it in Layers before exporting.".into());
        }
        let mut roots: Vec<NodeId> = match root {
            Some(r) if self.nodes.contains_key(r) => vec![r.to_owned()],
            Some(r) => return Err(format!("`{r}` is not in this design. Omit rootId to export Page 1, or pass a frame id. Nothing was exported.")),
            None => self.visible_roots(&None),
        };
        roots.retain(|id| !self.layer_state(id).hidden);
        let mut w = Writer::new(self, styling, lang);
        w.omit_hidden = true;
        let main = match root.and_then(|r| self.element(r)).map(|e| self.layer_name(&e.id)) {
            Some(n) => pascal(&n),
            None => pascal(&self.name),
        };
        let mut main = main;
        while w.names.values().any(|n| *n == main) {
            main.push_str("Page");
        }
        let index = self.index();
        let plays = roots.iter().any(|root| {
            std::iter::once(root.clone()).chain(self.descendants(&index, root)).any(|id| !self.interactions(&id).is_empty())
        });
        w.layout = self.web_layout(&roots);
        w.play_ids = plays;
        let mut page = String::new();
        let wrap = plays || roots.len() != 1;
        for r in &roots {
            w.node(r, if wrap { 3 } else { 2 }, &mut page);
        }
        // Definitions, including components that only other components use.
        let patches = w.patched.len();
        let mut defined = BTreeSet::new();
        let mut defs = Vec::new();
        while let Some(next) = w.used.iter().find(|c| !defined.contains(*c)).cloned() {
            defined.insert(next.clone());
            defs.push(w.definition(&next));
        }
        if w.patched.len() != patches {
            defs = defined.iter().map(|id| w.definition(id)).collect();
        }
        let mut css = self.browser_css(styling == Styling::Tailwind);
        // Cancel the browser's default page inset. A host's own body rule wins.
        if !w.layout.is_empty() {
            css.insert_str(0, ":where(body){margin:0}");
        }
        let mut out = format!("// {} — exported from Sheet.\n", self.name.replace(['\n', '\r', '\u{2028}', '\u{2029}'], " "));
        if lang == Lang::Tsx && !defs.is_empty() {
            let children = if defs.iter().any(|d| d.contains("ReactNode")) { ", ReactNode" } else { "" };
            out.push_str(&format!("import type {{ CSSProperties{children} }} from \"react\";\n"));
        }
        if plays {
            out.push_str("import { useEffect as useSheetEffect, useRef as useSheetRef } from \"react\";\n");
            out.push_str(crate::interactions::RUNTIME);
        }
        out.push('\n');
        if !css.trim().is_empty() {
            out.push_str(&format!("export const css = {};\n\n", serde_json::to_string(&css).unwrap_or_default()));
        }
        for d in defs {
            out.push_str(&d);
            out.push('\n');
        }
        let style_tag = if css.trim().is_empty() { String::new() } else { "      <style>{css}</style>\n".into() };
        out.push_str(&format!("export default function {main}() {{\n"));
        if plays {
            let target = if lang == Lang::Tsx { "<HTMLDivElement>" } else { "" };
            out.push_str(&format!("  const prototype = useSheetRef{target}(null);\n"));
            out.push_str("  useSheetEffect(() => {\n    const node = prototype.current;\n    if (node) return mountSheetPrototype(selector => node.querySelectorAll(selector), node);\n  }, []);\n");
        }
        out.push_str(&format!("  return (\n    <>\n{style_tag}"));
        if wrap {
            let props = if plays && roots.len() == 1 { "ref={prototype} style={{ display: \"contents\" }}" }
                else if plays { "ref={prototype} style={{ position: \"relative\" }}" }
                else { "style={{ position: \"relative\" }}" };
            out.push_str(&format!("      <div {CANVAS_ATTRIBUTE} {props}>\n"));
            out.push_str(&page);
            out.push_str("      </div>\n");
        } else {
            // One root: indent it under the fragment.
            for line in page.lines() {
                out.push_str("  ");
                out.push_str(line);
                out.push('\n');
            }
        }
        out.push_str("    </>\n  );\n}\n");
        Ok(out)
    }
}
