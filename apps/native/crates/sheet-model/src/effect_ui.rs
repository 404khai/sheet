//! Code out: a design (or one frame) as an Effect UI (`effect/ui` + `effect/ui/html`) module.
//! Reusable Sheet components become pure view functions `<M>(h: Html.H<M>, props) => ...`;
//! the exported page or frame becomes an `Html.component(...)` with `HtmlHead.style(css)`.
//!
//! One-way, like every export: the stored model stays nodes and rules.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::code::{CANVAS_ATTRIBUTE, Styling, camel, js_string, pascal, style_object};
use crate::components::{PropKind, PropValue};
use crate::export::Placement;
use crate::{Component, Document, Instance, Namespace, Node, NodeId, Override};

/// HTML tags in `effect/ui/html`'s `Html.containerTags`.
const CONTAINER_TAGS: &[&str] = &[
    "a", "abbr", "address", "article", "aside", "audio", "b", "bdi", "bdo", "blockquote",
    "button", "canvas", "caption", "cite", "code", "colgroup", "data", "datalist", "dd", "del",
    "details", "dfn", "dialog", "div", "dl", "dt", "em", "fieldset", "figcaption", "figure",
    "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hgroup", "i", "iframe",
    "ins", "kbd", "label", "legend", "li", "main", "mark", "menu", "meter", "nav", "ol",
    "optgroup", "option", "output", "p", "picture", "pre", "progress", "q", "rp", "rt", "ruby",
    "s", "samp", "search", "section", "select", "slot", "small", "span", "strong", "sub",
    "summary", "sup", "table", "tbody", "td", "tfoot", "th", "thead", "time", "tr", "u", "ul",
    "var", "video",
];

/// HTML tags in `effect/ui/html`'s `Html.voidTags` (builders without `.children()`).
const VOID_TAGS: &[&str] = &[
    "br", "col", "hr", "img", "input", "source", "textarea", "track", "wbr",
];

/// SVG tags in `effect/ui/html`'s `Html.svgTags` (note: `"text"` maps to `h.svgText`).
const SVG_TAGS: &[&str] = &[
    "svg", "g", "path", "circle", "ellipse", "line", "polyline", "polygon", "rect", "text",
    "tspan", "textPath", "defs", "use", "symbol", "clipPath", "mask", "pattern", "marker",
    "linearGradient", "radialGradient", "stop", "filter", "image", "foreignObject",
];

/// Boolean HTML attributes serialized as `""` via `.attr(name, "")` for SSR & browser parity.
const BOOLEAN_ATTRS: &[&str] = &[
    "disabled", "readonly", "checked", "required", "hidden", "multiple", "selected",
    "autofocus", "autoplay", "controls", "loop", "muted", "playsinline", "open", "reversed",
];

struct TagBuilder {
    expr: String,
    is_void: bool,
    is_custom: bool,
}

fn tag_builder(helper: &str, tag: &str, namespace: Namespace) -> TagBuilder {
    if namespace == Namespace::Svg || SVG_TAGS.contains(&tag) {
        if tag == "text" {
            return TagBuilder { expr: format!("{helper}.svgText"), is_void: false, is_custom: false };
        }
        if SVG_TAGS.contains(&tag) {
            return TagBuilder { expr: format!("{helper}.{tag}"), is_void: false, is_custom: false };
        }
        return TagBuilder { expr: format!("{helper}.el({})", js_string(tag)), is_void: false, is_custom: true };
    }
    if CONTAINER_TAGS.contains(&tag) {
        TagBuilder { expr: format!("{helper}.{tag}"), is_void: false, is_custom: false }
    } else if VOID_TAGS.contains(&tag) {
        TagBuilder { expr: format!("{helper}.{tag}"), is_void: true, is_custom: false }
    } else {
        TagBuilder { expr: format!("{helper}.el({})", js_string(tag)), is_void: false, is_custom: true }
    }
}

fn css_declarations_string(styles: &crate::Props) -> String {
    let mut out = String::new();
    for (i, (k, v)) in styles.iter().enumerate() {
        if i > 0 {
            out.push(';');
        }
        out.push_str(k.as_ref());
        out.push(':');
        out.push_str(v);
    }
    out
}

pub(crate) fn ts_value(value: &PropValue) -> String {
    match value {
        PropValue::Text(s) => js_string(s),
        PropValue::Bool(b) => b.to_string(),
        PropValue::Number(n) => n.to_string(),
    }
}

pub(crate) fn obj_key(key: &str) -> String {
    if !key.is_empty()
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
        && !key.as_bytes()[0].is_ascii_digit()
    {
        key.to_owned()
    } else {
        js_string(key)
    }
}

fn patch_object(values: &BTreeMap<String, Option<String>>, key: impl Fn(&str) -> String) -> String {
    let fields = values
        .iter()
        .map(|(k, v)| {
            let value = v.as_deref().map(js_string).unwrap_or_else(|| "undefined".into());
            format!("{}: {value}", obj_key(&key(k)))
        })
        .collect::<Vec<_>>();
    format!("{{ {} }}", fields.join(", "))
}

fn unique_name(taken: &mut BTreeSet<String>, base: String) -> String {
    let mut name = base.clone();
    let mut i = 2;
    while !taken.insert(name.clone()) {
        name = format!("{base}{i}");
        i += 1;
    }
    name
}

struct Writer<'d> {
    doc: &'d Document,
    helper: &'d str,
    styling: Styling,
    /// Component id -> exported TS identifier.
    names: HashMap<String, String>,
    /// Components to define, discovered while writing.
    used: BTreeSet<String>,
    index: std::sync::Arc<crate::Index>,
    layout: HashMap<NodeId, Placement>,
    play_ids: bool,
    patched: BTreeSet<NodeId>,
    standalone: bool,
    omit_hidden: bool,
}

impl<'d> Writer<'d> {
    fn new(doc: &'d Document, styling: Styling, taken: &mut BTreeSet<String>) -> Self {
        let mut names = HashMap::new();
        for c in doc.components.values() {
            let base = c.source().map_or_else(|| pascal(&c.name), |s| s.symbol.clone());
            names.insert(c.id.clone(), unique_name(taken, base));
        }
        Self {
            doc,
            helper: "h",
            styling,
            names,
            used: BTreeSet::new(),
            index: doc.index(),
            layout: HashMap::new(),
            play_ids: false,
            patched: BTreeSet::new(),
            standalone: false,
            omit_hidden: false,
        }
    }

    fn name_of(&mut self, component: &str) -> String {
        self.used.insert(component.to_owned());
        self.names.get(component).cloned().unwrap_or_else(|| "Component".into())
    }

    /// Build the fluent method chain for an element's id, class, attrs, and style.
    /// When `is_custom` is true (`h.el(...)`), only `.attr` / `.attrs` are available on `View.ElementBuilder`.
    fn chain(
        &self,
        e: &crate::ElementNode,
        extra: &[(String, String)],
        style_prop: Option<&str>,
        override_attrs: Option<&str>,
        is_custom: bool,
    ) -> String {
        let svg = e.namespace == Namespace::Svg;
        let mut out = String::new();
        let mut class = e.attributes.get("class").cloned().unwrap_or_default();
        let mut id_value: Option<String> = None;
        let mut attrs: Vec<(String, String)> = Vec::new();

        if self.play_ids && !extra.iter().any(|(key, _)| key == crate::interactions::ID_ATTRIBUTE) {
            attrs.push((crate::interactions::ID_ATTRIBUTE.into(), js_string(&e.id)));
            if let Some(value) = e.attributes.get(crate::interactions::ATTRIBUTE) {
                attrs.push((crate::interactions::ATTRIBUTE.into(), js_string(value)));
            }
        }
        for (k, v) in &e.attributes {
            if k == "class"
                || k == crate::NAME_ATTRIBUTE
                || k == crate::PAGE_ATTRIBUTE
                || k.starts_with("data-sheet")
                || extra.iter().any(|(x, _)| *x == **k)
            {
                continue;
            }
            if k == crate::tailwind::MARK && self.styling == Styling::Tailwind {
                continue;
            }
            if k == "id" {
                if is_custom {
                    attrs.push(("id".into(), js_string(v)));
                } else {
                    id_value = Some(js_string(v));
                }
                continue;
            }
            if !svg && BOOLEAN_ATTRS.contains(&k.as_str()) {
                attrs.push((k.to_string(), js_string("")));
            } else {
                attrs.push((k.to_string(), js_string(v)));
            }
        }
        for (k, expr) in extra {
            if k == "class" {
                continue;
            }
            attrs.push((k.clone(), expr.clone()));
        }

        let styling = if self.patched.contains(&e.id) || crate::tailwind::ambiguous(&e.styles) { Styling::Inline } else { self.styling };
        let style = if is_custom {
            let mut declarations = Vec::new();
            if !e.styles.is_empty() {
                if styling == Styling::Tailwind {
                    let tw = crate::tailwind::classes(&e.styles);
                    class = if class.is_empty() { tw } else { format!("{class} {tw}") };
                } else {
                    declarations.push(js_string(&css_declarations_string(&e.styles)));
                }
            }
            if let Some(dynamic) = style_prop {
                declarations.push(dynamic.to_owned());
            }
            if !declarations.is_empty() {
                attrs.push(("style".into(), declarations.join(" + \";\" + ")));
            }
            None
        } else {
            match styling {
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
            }
        };

        if is_custom {
            if let Some((_, expr)) = extra.iter().find(|(k, _)| k == "class") {
                if class.is_empty() {
                    attrs.insert(0, ("class".into(), expr.clone()));
                } else {
                    attrs.insert(0, ("class".into(), format!("Html.classNames({expr}, {})", js_string(&class))));
                }
            } else if !class.is_empty() {
                attrs.insert(0, ("class".into(), js_string(&class)));
            }
        } else {
            if let Some(id) = id_value {
                out.push_str(&format!(".id({id})"));
            }
            if let Some((_, expr)) = extra.iter().find(|(k, _)| k == "class") {
                if class.is_empty() {
                    out.push_str(&format!(".class({expr})"));
                } else {
                    out.push_str(&format!(".class({expr}, {})", js_string(&class)));
                }
            } else if !class.is_empty() {
                out.push_str(&format!(".class({})", js_string(&class)));
            }
        }
        match attrs.as_slice() {
            [] => {}
            [(k, v)] => out.push_str(&format!(".attr({}, {v})", js_string(k))),
            many => {
                let pairs: Vec<String> = many.iter().map(|(k, v)| format!("{}: {v}", obj_key(k))).collect();
                out.push_str(&format!(".attrs({{ {} }})", pairs.join(", ")));
            }
        }
        if let Some(lookup) = override_attrs {
            out.push_str(&format!(".attrs({lookup}?.attrs ?? {{}})"));
        }
        if let Some(body) = style {
            out.push_str(&format!(".style({body})"));
        }
        out
    }

    fn nested_edits(&self, instance: &Instance) -> bool {
        !instance.props.is_empty()
            || !instance.overrides.is_empty()
            || self.doc.has_local_slots(instance)
            || instance.bindings.keys().any(|id| {
                *id != instance.root_id
                    && self.doc.instance_rooted_at(id).is_some_and(|child| self.nested_edits(child))
            })
    }

    fn hides_bound(&self, instance: &Instance) -> bool {
        instance.bindings.keys().any(|id| {
            self.doc.layer_state(id).hidden
                || (*id != instance.root_id
                    && self.doc.instance_rooted_at(id).is_some_and(|child| self.hides_bound(child)))
        })
    }

    /// An instance as `Name(h, { ... })` or `Name(h)`.
    fn instance(&mut self, inst: &Instance, depth: usize) -> String {
        let Some(component) = self.doc.components.get(&inst.component_id).cloned() else {
            return "null".into();
        };
        let name = self.name_of(&component.id);
        let resolved = self.doc.resolved_instance(inst).ok();
        let inst = resolved.as_deref().unwrap_or(inst);
        let forward = self
            .doc
            .template_owner(&inst.root_id)
            .and_then(|owner| self.doc.components.get(&owner))
            .and_then(|c| c.program.as_ref()?.parts.get(&inst.root_id));

        let mut fields = Vec::new();
        for p in &component.props {
            if let Some(expr) = forward.and_then(|part| part.forward.get(&p.name)) {
                fields.push(format!("{}: {}", obj_key(&p.name), expr.optional_jsx()));
            } else if let Some(value) = inst.props.get(&p.name) {
                fields.push(format!("{}: {}", obj_key(&p.name), ts_value(value)));
            }
        }
        if self.play_ids {
            let map = inst
                .bindings
                .iter()
                .filter_map(|(live, template)| {
                    let node = self.doc.element(live)?;
                    let interactions = node.attributes.get(crate::interactions::ATTRIBUTE);
                    let mut metadata = serde_json::json!({ "id": node.id });
                    if let Some(interactions) = interactions {
                        metadata["interactions"] = serde_json::Value::String(interactions.clone());
                    }
                    Some((template.as_str(), metadata))
                })
                .collect::<BTreeMap<_, _>>();
            fields.push(format!(
                "$sheetPrototype: {}",
                serde_json::to_string(&map).unwrap_or_else(|_| "{}".into())
            ));
        }

        let mut patches = Vec::new();
        for (live, template) in &inst.bindings {
            let mut patch_fields = Vec::new();
            let mut value = inst.overrides.get(live).map(Cow::Borrowed);
            if let Some(placement) = self.layout.get(live) {
                let patch = value.get_or_insert_with(|| Cow::Owned(Override::CustomProperties { properties: BTreeMap::new() }));
                if let Override::CustomProperties { properties } | Override::Attributes { properties, .. } = patch.to_mut() {
                    placement.apply_override(properties);
                }
            }
            if let Some(value) = value.as_deref() {
                if let Override::Text { text } = value {
                    patch_fields.push(format!("text: {}", js_string(text)));
                }
                if let Override::Attributes { attributes, .. } = value && !attributes.is_empty() {
                    patch_fields.push(format!("attrs: {}", patch_object(attributes, str::to_owned)));
                }
                if let Override::CustomProperties { properties } | Override::Attributes { properties, .. } = value
                    && !properties.is_empty()
                {
                    let style = patch_object(properties, camel);
                    if *live == inst.root_id {
                        fields.push(format!("style: {style}"));
                        if properties.values().any(Option::is_none) {
                            self.patched.insert(template.clone());
                        }
                    } else {
                        patch_fields.push(format!("style: {style}"));
                    }
                }
            }
            if *live != inst.root_id
                && let Some(child) = self.doc.instance_rooted_at(live).cloned()
                && self.nested_edits(&child)
            {
                let child_expr = self.instance(&child, depth + 1);
                patch_fields.push(format!("child: {child_expr}"));
            }
            if !patch_fields.is_empty() {
                self.patched.insert(template.clone());
                patches.push(format!("{}: {{ {} }}", js_string(template), patch_fields.join(", ")));
            }
        }
        if !patches.is_empty() {
            fields.push(format!("$parts: {{ {} }}", patches.join(", ")));
        }

        for p in &component.props {
            let PropKind::Slot { target } = &p.kind else { continue };
            if !inst.populated && self.doc.template_owner(&inst.root_id).is_some() {
                continue;
            }
            let Some(live) = inst.bindings.iter().find(|(_, t)| *t == target).map(|(l, _)| l.clone()) else {
                continue;
            };
            let mut kids = Vec::new();
            for kid in self.index.children(&live).to_vec() {
                if let Some(expr) = self.node(&kid, depth + 1) {
                    kids.push(expr);
                }
            }
            if kids.is_empty() {
                if !self.index.children(target).is_empty() {
                    fields.push(format!("{}: []", obj_key(&p.name)));
                }
                continue;
            }
            let value = match kids.as_slice() {
                [only] => only.clone(),
                many => {
                    let pad = "  ".repeat(depth + 1);
                    let close_pad = "  ".repeat(depth);
                    let joined = many.iter().map(|k| format!("{pad}{k}")).collect::<Vec<_>>().join(",\n");
                    format!("[\n{joined},\n{close_pad}]")
                }
            };
            fields.push(format!("{}: {value}", obj_key(&p.name)));
        }

        let helper = self.helper;
        if fields.is_empty() {
            format!("{name}({helper})")
        } else {
            format!("{name}({helper}, {{ {} }})", fields.join(", "))
        }
    }

    /// A live node (and its subtree) as an Effect UI expression.
    fn node(&mut self, id: &str, depth: usize) -> Option<String> {
        if self.omit_hidden && self.doc.layer_state(id).hidden {
            return None;
        }
        if let Some(inst) = self.doc.instance_rooted_at(id).cloned()
            && (!self.omit_hidden || !self.hides_bound(&inst))
        {
            return Some(self.instance(&inst, depth));
        }
        match self.doc.nodes.get(id) {
            Some(Node::Text(t)) => Some(js_string(&t.text)),
            Some(Node::Element(e)) => {
                let mut e = e.clone();
                if let Some(placement) = self.layout.get(id) {
                    placement.apply(&mut e.styles);
                }
                let builder = tag_builder(self.helper, &e.tag, e.namespace);
                let mut expr = format!("{}{}", builder.expr, self.chain(&e, &[], None, None, builder.is_custom));
                let kids = self.index.children(id).to_vec();
                if builder.is_void {
                    if e.tag == "textarea" {
                        let text: String = kids
                            .iter()
                            .filter_map(|k| match self.doc.nodes.get(k) {
                                Some(Node::Text(t)) => Some(t.text.as_str()),
                                _ => None,
                            })
                            .collect();
                        if !text.is_empty() {
                            expr.push_str(&format!(".value({})", js_string(&text)));
                        }
                    }
                    return Some(expr);
                }
                let rendered: Vec<String> = kids.iter().filter_map(|k| self.node(k, depth + 1)).collect();
                append_children(&mut expr, &rendered, depth);
                Some(expr)
            }
            None => None,
        }
    }

    /// A template node of `c` as an Effect UI expression with its props in place.
    fn template(&mut self, c: &Component, id: &str, depth: usize) -> Option<String> {
        let part = c.program.as_ref().and_then(|p| p.parts.get(id));
        let overrides = self.patched.contains(id).then(|| format!("$parts?.[{}]", js_string(id)));
        if !c.template_root_ids.iter().any(|r| r == id)
            && let Some(inst) = self.doc.instance_rooted_at(id).cloned()
        {
            let call = self.instance(&inst, depth);
            return Some(match overrides {
                Some(lookup) => format!("({lookup}?.child ?? {call})"),
                None => call,
            });
        }
        let is_root = c.template_root_ids.first().is_some_and(|r| r == id);
        let hidden_by = c
            .props
            .iter()
            .find_map(|p| match &p.kind {
                PropKind::Boolean { target: Some(t), .. } if t == id => Some(sheet_jsx::prop_local(&p.name)),
                _ => None,
            })
            .or_else(|| part?.show.as_ref().map(sheet_jsx::Expr::jsx));

        let inner = match self.doc.nodes.get(id).cloned() {
            Some(Node::Text(t)) => {
                let text = c
                    .props
                    .iter()
                    .find_map(|p| match &p.kind {
                        PropKind::Text { target } if target == id => Some(sheet_jsx::prop_local(&p.name)),
                        _ => None,
                    })
                    .or_else(|| part?.text.as_ref().map(sheet_jsx::Expr::jsx));
                match (overrides, text) {
                    (Some(lookup), v) => format!("{lookup}?.text ?? {}", v.unwrap_or_else(|| js_string(&t.text))),
                    (None, Some(v)) => v,
                    _ => js_string(&t.text),
                }
            }
            Some(Node::Element(mut e)) => {
                let mut extra: Vec<(String, String)> = Vec::new();
                for p in &c.props {
                    match &p.kind {
                        PropKind::Variant { .. } if is_root => {
                            extra.push((crate::components::data_attribute(&p.name), sheet_jsx::prop_local(&p.name)));
                        }
                        PropKind::Boolean { .. } if is_root => {
                            extra.push((
                                crate::components::data_attribute(&p.name),
                                format!("String({})", sheet_jsx::prop_local(&p.name)),
                            ));
                        }
                        PropKind::Attribute { target, attribute } if target == id => {
                            extra.push((attribute.clone(), sheet_jsx::prop_local(&p.name)));
                        }
                        _ => {}
                    }
                }
                if self.play_ids {
                    let key = js_string(id);
                    extra.push((
                        crate::interactions::ID_ATTRIBUTE.into(),
                        format!("$sheetPrototype?.[{key}]?.id"),
                    ));
                    extra.push((
                        crate::interactions::ATTRIBUTE.into(),
                        format!("$sheetPrototype?.[{key}]?.interactions"),
                    ));
                }
                let builder = tag_builder(self.helper, &e.tag, e.namespace);
                let mut styles = Vec::new();
                if let Some(part) = part {
                    extra.retain(|(name, _)| !part.attrs.contains_key(name));
                    extra.extend(part.attrs.iter().map(|(name, expr)| (name.clone(), expr.optional_jsx())));
                    if builder.is_custom {
                        e.styles.retain(|name, _| !part.styles.contains_key(name.as_str()));
                        for (name, value) in &part.styles {
                            let property = js_string(&format!("{name}:"));
                            let expr = value.optional_jsx();
                            styles.push(format!("{property} + ({expr} ?? \"\")"));
                        }
                    } else {
                        styles.extend(
                            part.styles
                                .iter()
                                .map(|(k, v)| format!("{}: {}", obj_key(&camel(k)), v.optional_jsx())),
                        );
                    }
                }
                if !builder.is_custom && (self.styling == Styling::Inline || overrides.is_some()) {
                    styles.extend(
                        e.styles
                            .iter()
                            .filter(|(k, _)| part.is_none_or(|p| !p.styles.contains_key(k.as_str())))
                            .map(|(k, v)| format!("{}: {}", obj_key(&camel(k)), js_string(v))),
                    );
                    e.styles.clear();
                }
                if !builder.is_custom && is_root && !self.standalone {
                    styles.push("...style".into());
                }
                if !builder.is_custom && let Some(lookup) = &overrides {
                    styles.push(format!("...{lookup}?.style"));
                }
                let style = match styles.as_slice() {
                    [] => None,
                    _ if builder.is_custom => Some(styles.join(" + \";\" + ")),
                    [only] if only == "...style" => Some("style ?? {}".into()),
                    _ => Some(format!("{{ {} }}", styles.join(", "))),
                };
                let mut expr = format!(
                    "{}{}",
                    builder.expr,
                    self.chain(&e, &extra, style.as_deref(), overrides.as_deref(), builder.is_custom)
                );
                let slot = c.props.iter().find_map(|p| match &p.kind {
                    PropKind::Slot { target } if target == id => Some(sheet_jsx::prop_local(&p.name)),
                    _ => None,
                });
                let kids = self.index.children(id).to_vec();
                if builder.is_void {
                    if e.tag == "textarea" {
                        let values: Vec<_> = kids
                            .iter()
                            .filter(|k| matches!(self.doc.nodes.get(*k), Some(Node::Text(_))))
                            .filter_map(|k| self.template(c, k, depth + 1))
                            .collect();
                        match values.as_slice() {
                            [] => {}
                            [only] => expr.push_str(&format!(".value({only})")),
                            _ => expr.push_str(&format!(".value([{}].join(\"\"))", values.join(", "))),
                        }
                    }
                } else {
                    match slot {
                        Some(name) if kids.is_empty() => {
                            expr.push_str(&format!(".children({name})"));
                        }
                        Some(name) => {
                            let fallback: Vec<String> = kids.iter().filter_map(|k| self.template(c, k, depth + 1)).collect();
                            let fb = match fallback.as_slice() {
                                [] => "null".into(),
                                [only] => only.clone(),
                                many => {
                                    let pad = "  ".repeat(depth + 1);
                                    let close = "  ".repeat(depth);
                                    format!(
                                        "[\n{},\n{close}]",
                                        many.iter().map(|f| format!("{pad}{f}")).collect::<Vec<_>>().join(",\n")
                                    )
                                }
                            };
                            expr.push_str(&format!(".children({name} ?? {fb})"));
                        }
                        None => {
                            let rendered: Vec<String> = kids.iter().filter_map(|k| self.template(c, k, depth + 1)).collect();
                            append_children(&mut expr, &rendered, depth);
                        }
                    }
                }
                expr
            }
            None => return None,
        };

        Some(match hidden_by {
            Some(flag) => format!("({flag} ? {inner} : null)"),
            None => inner,
        })
    }

    /// `export type NameProps = ...; export const Name = <M>(h: Html.H<M>, { ... }: NameProps = {}) => ...;`
    fn definition(&mut self, id: &str) -> String {
        let Some(c) = self.doc.components.get(id).cloned() else {
            return String::new();
        };
        let name = self.names.get(id).cloned().unwrap_or_else(|| "Component".into());
        let mut fields = Vec::new();
        let mut params = Vec::new();
        let mut uses_view_input = false;
        for p in &c.props {
            let (ty, default) = match &p.kind {
                PropKind::Text { target } => (
                    "string".to_owned(),
                    match self.doc.nodes.get(target) {
                        Some(Node::Text(t)) => Some(js_string(&t.text)),
                        _ => None,
                    },
                ),
                PropKind::Attribute { target, attribute } => (
                    "string".to_owned(),
                    self.doc
                        .element(target)
                        .and_then(|e| e.attributes.get(attribute.as_str()))
                        .map(|s| js_string(s)),
                ),
                PropKind::String { default } => ("string".to_owned(), Some(js_string(default))),
                PropKind::Number { default, options } => (
                    if options.is_empty() {
                        "number".to_owned()
                    } else {
                        options.iter().map(ToString::to_string).collect::<Vec<_>>().join(" | ")
                    },
                    Some(default.to_string()),
                ),
                PropKind::Variant { options, default } => (
                    options.iter().map(|o| js_string(o)).collect::<Vec<_>>().join(" | "),
                    Some(js_string(default)),
                ),
                PropKind::Boolean { default, .. } => ("boolean".to_owned(), Some(default.to_string())),
                PropKind::Slot { .. } => {
                    uses_view_input = true;
                    ("View.Input<M>".to_owned(), None)
                }
            };
            let local = sheet_jsx::prop_local(&p.name);
            let (key, binding) = if local == p.name {
                (p.name.clone(), local)
            } else {
                (js_string(&p.name), format!("{}: {local}", js_string(&p.name)))
            };
            fields.push(format!("  readonly {key}?: {ty} | undefined;"));
            params.push(
                match default
                    .filter(|_| !c.program.as_ref().is_some_and(|program| program.optional.contains(&p.name)))
                {
                    Some(d) => format!("{binding} = {d}"),
                    None => binding,
                },
            );
        }
        if !self.standalone {
            fields.push("  readonly style?: Html.Style | undefined;".into());
            params.push("style".into());
        }
        if self.play_ids {
            fields.push(
                "  readonly $sheetPrototype?: Readonly<Record<string, { readonly id: string; readonly interactions?: string }>> | undefined;".into(),
            );
            params.push("$sheetPrototype".into());
        }
        let body = c
            .template_root_ids
            .first()
            .cloned()
            .and_then(|root| self.template(&c, &root, 1))
            .unwrap_or_else(|| "null".into());
        let body = if self.standalone && self.doc.responsive_component(id) {
            let css = js_string(&self.doc.component_css(id));
            format!("[h.el(\"style\").attr(\"data-component-css\", \"\").children({css}), {body}]")
        } else { body };
        if self.patched.iter().any(|pid| self.doc.template_owner(pid).as_deref() == Some(&c.id)) {
            uses_view_input = true;
            fields.push(
                "  readonly $parts?: Readonly<Record<string, { readonly text?: string; readonly attrs?: Readonly<Record<string, string | undefined>>; readonly style?: Html.Style; readonly child?: View.Input<M> }>> | undefined;".into(),
            );
            params.push("$parts".into());
        }
        let desc = c
            .description
            .as_ref()
            .map(|d| format!("/** {} */\n", d.replace("*/", "* /")))
            .unwrap_or_default();
        let props_generic = if uses_view_input { "<M>" } else { "" };
        if fields.is_empty() {
            format!("{desc}export const {name} = <M>(h: Html.H<M>) =>\n  {body};\n")
        } else {
            let params_str = params.join(", ");
            format!(
                "export type {name}Props{props_generic} = {{\n{}\n}};\n\n{desc}export const {name} = <M>(h: Html.H<M>, {{ {params_str} }}: {name}Props{props_generic} = {{}}) =>\n  {body};\n",
                fields.join("\n")
            )
        }
    }
}

fn append_children(expr: &mut String, kids: &[String], depth: usize) {
    match kids {
        [] => {}
        [only] if !only.contains('\n') => {
            expr.push_str(&format!(".children({only})"));
        }
        many => {
            let pad = "  ".repeat(depth + 1);
            let close = "  ".repeat(depth);
            expr.push_str(".children(\n");
            for (i, kid) in many.iter().enumerate() {
                expr.push_str(&pad);
                expr.push_str(kid);
                if i + 1 < many.len() {
                    expr.push(',');
                }
                expr.push('\n');
            }
            expr.push_str(&close);
            expr.push(')');
        }
    }
}

impl Document {
    /// One component definition as a standalone Effect UI pure view function.
    pub fn component_effect_ui(&self, id: &str) -> Result<String, String> {
        if !self.components.contains_key(id) {
            return Err(format!("No component `{id}`. Read listComponents for its ID."));
        }
        let mut writer = Writer::new(self, Styling::Inline, &mut BTreeSet::new());
        writer.standalone = true;
        Ok(writer.definition(id))
    }

    pub(crate) fn slot_effect_ui(&self, parent: &str, helper: &str) -> Result<String, String> {
        let mut writer = Writer::new(self, Styling::Inline, &mut BTreeSet::new());
        writer.helper = helper;
        let mut kids = Vec::new();
        for kid in self.index().children(parent) {
            if let Some(expr) = writer.node(kid, 0) {
                kids.push(expr);
            }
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
        Ok(match kids.as_slice() {
            [] => "[]".into(),
            [only] => only.clone(),
            many => format!("[{}]", many.join(", ")),
        })
    }

    /// The design, or the subtree at `root`, as an Effect UI (`effect/ui` + `effect/ui/html`) module.
    pub fn to_effect_ui(&self, root: Option<&str>, styling: Styling) -> Result<String, String> {
        if root.is_some_and(|id| self.hidden_by(id).is_some()) {
            return Err("The selection is hidden. Show it in Layers before exporting.".into());
        }
        let mut roots: Vec<NodeId> = match root {
            Some(r) if self.nodes.contains_key(r) => vec![r.to_owned()],
            Some(r) => {
                return Err(format!(
                    "`{r}` is not in this design. Omit rootId to export Page 1, or pass a frame id. Nothing was exported."
                ));
            }
            None => self.visible_roots(&None),
        };
        roots.retain(|id| !self.layer_state(id).hidden);
        let index = self.index();
        let plays = roots.iter().any(|root| {
            std::iter::once(root.clone())
                .chain(self.descendants(&index, root))
                .any(|id| !self.interactions(&id).is_empty())
        });
        let layout = self.web_layout(&roots);
        let mut css = self.browser_css(styling == Styling::Tailwind);
        if !layout.is_empty() {
            css.insert_str(0, ":where(body){margin:0}");
        }
        let has_css = !css.trim().is_empty();
        let mut taken = BTreeSet::from(["Html".into(), "Schema".into(), "View".into(), "String".into()]);
        if has_css {
            taken.extend(["HtmlHead", "css"].map(str::to_owned));
        }
        if plays {
            taken.extend(["Effect", "Component", "Mount", "SheetPrototype", "mountSheetPrototype"].map(str::to_owned));
        }
        let mut w = Writer::new(self, styling, &mut taken);
        let base = match root.and_then(|r| self.element(r)) {
            Some(e) => pascal(&self.layer_name(&e.id)),
            None => pascal(&self.name),
        };
        let main = unique_name(&mut taken, base);
        w.omit_hidden = true;
        w.layout = layout;
        w.play_ids = plays;
        let wrap = plays || roots.len() != 1;
        let base_depth = if wrap { 3 } else { 2 };
        let rendered_roots: Vec<String> = roots.iter().filter_map(|r| w.node(r, base_depth)).collect();

        // Component definitions, including components used only by other components.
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

        let needs_view_type = defs.iter().any(|d| d.contains("View.Input"));

        let mut out = format!(
            "// {} — exported from Sheet.\n",
            self.name.replace(['\n', '\r', '\u{2028}', '\u{2029}'], " ")
        );
        if plays {
            out.push_str("import { Effect, Schema } from \"effect\";\n");
            if needs_view_type {
                out.push_str("import { Component, Mount, type View } from \"effect/ui\";\n");
            } else {
                out.push_str("import { Component, Mount } from \"effect/ui\";\n");
            }
        } else {
            out.push_str("import { Schema } from \"effect\";\n");
            if needs_view_type {
                out.push_str("import type { View } from \"effect/ui\";\n");
            }
        }
        if has_css {
            out.push_str("import { Html, HtmlHead } from \"effect/ui/html\";\n");
        } else {
            out.push_str("import { Html } from \"effect/ui/html\";\n");
        }
        if plays {
            out.push_str(crate::interactions::RUNTIME);
            out.push_str(
                "\nconst SheetPrototype = Mount.make(\n  \"SheetPrototype\",\n  {},\n  (node: HTMLDivElement) =>\n    Effect.acquireRelease(\n      Effect.sync(() => mountSheetPrototype((selector?: string) => node.querySelectorAll(selector ?? \"*\"), node)),\n      (cleanup) => Effect.sync(() => cleanup?.()),\n    ).pipe(Effect.andThen(Effect.never), Effect.as(Component.noop)),\n);\n",
            );
        }
        out.push('\n');
        if has_css {
            out.push_str(&format!(
                "export const css = {};\n\n",
                serde_json::to_string(&css).unwrap_or_default()
            ));
        }
        for d in defs {
            out.push_str(&d);
            out.push('\n');
        }

        let head_line = if has_css {
            "  head: () => [HtmlHead.style(css)],\n"
        } else {
            ""
        };

        let view_expr = if wrap {
            let mut wrapper = format!("h.div.attr({}, \"\")", js_string(CANVAS_ATTRIBUTE));
            if plays {
                wrapper.push_str(".onMount(SheetPrototype({}))");
            }
            let style = if plays && roots.len() == 1 {
                "{ display: \"contents\" }"
            } else {
                "{ position: \"relative\" }"
            };
            wrapper.push_str(&format!(".style({style})"));
            append_children(&mut wrapper, &rendered_roots, 2);
            wrapper
        } else {
            rendered_roots.into_iter().next().unwrap_or_else(|| "h.div".into())
        };

        out.push_str(&format!(
            "export const {main} = Html.component({{\n  name: {},\n  model: Schema.Null,\n  message: Schema.Never,\n}}).make({{\n  init: () => null,\n  update: ($) => $.model,\n{head_line}  view: (h) =>\n    {view_expr},\n}});\n\nexport default {main};\n",
            js_string(&main)
        ));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interactions::{Action, Interaction, Trigger};
    use crate::{Operation, Transaction, html::Target, jsx::Import};

    fn from_html(html: &str) -> Document {
        let doc = Document::empty("d", "Landing", 0.0);
        let plan = doc.import_html(html, Target::Append { parent: None }).expect("import html");
        doc.apply(&Transaction::new("Fixture", plan.operations)).expect("apply").document
    }

    #[test]
    fn exports_html_void_textarea_svg_and_tailwind_to_effect_ui() {
        let doc = from_html(
            r#"<style>.hero{color:#111}</style>
            <section id="top" class="hero" style="display:flex;gap:16px">
              <img src="https://example.com/a.png" alt="Logo" />
              <textarea name="bio">Hello</textarea>
              <button disabled>Save</button>
              <svg viewBox="0 0 24 24"><text x="2" y="12">Hi</text></svg>
            </section>"#,
        );
        let inline = doc.to_effect_ui(None, Styling::Inline).expect("inline effect ui");
        for expected in [
            r#"import { Schema } from "effect";"#,
            r#"import { Html, HtmlHead } from "effect/ui/html";"#,
            "export const css =",
            "head: () => [HtmlHead.style(css)],",
            r#"h.section.id("top").class("hero")"#,
            r#"display: "flex""#,
            r#"h.img.attrs({ src: "https://example.com/a.png", alt: "Logo" })"#,
            r#"h.textarea.attr("name", "bio").value("Hello")"#,
            r#"h.button.attr("disabled", "").children("Save")"#,
            r#"h.svg.attr("viewBox", "0 0 24 24").children(h.svgText"#,
            "export const Landing = Html.component({",
            "export default Landing;",
        ] {
            assert!(inline.contains(expected), "missing `{expected}` in:\n{inline}");
        }

        let tw = doc.to_effect_ui(None, Styling::Tailwind).expect("tailwind effect ui");
        assert!(tw.contains(".class(\"hero ") && tw.contains("flex") && tw.contains("gap-4") && tw.contains("w-full"), "{tw}");
    }

    #[test]
    fn exports_prototype_interactions_using_effect_ui_mount() {
        let doc = from_html(r#"<div id="box"><button id="btn">Toggle</button></div>"#);
        let root = doc.ordered_roots()[0].clone();
        let btn = doc.index().children(&root)[0].clone();
        let doc = doc
            .apply(&Transaction::new(
                "Wire",
                vec![Operation::InteractionAdd {
                    id: btn,
                    interaction: Interaction {
                        id: "i1".into(),
                        trigger: Trigger::Click,
                        action: Action::ToggleClass { target: root, class: "open".into() },
                    },
                }],
            ))
            .expect("interaction")
            .document;
        let out = doc.to_effect_ui(None, Styling::Inline).expect("interactive effect ui");
        for expected in [
            r#"import { Effect, Schema } from "effect";"#,
            r#"import { Component, Mount } from "effect/ui";"#,
            "const SheetPrototype = Mount.make(",
            ".onMount(SheetPrototype({}))",
            "mountSheetPrototype(",
        ] {
            assert!(out.contains(expected), "missing `{expected}` in:\n{out}");
        }
    }

    #[test]
    fn round_trips_effect_ui_component_import_and_export() {
        let doc = Document::empty("d", "Kit", 0.0);
        let source = r#"
export type ChipProps<M> = {
  readonly tone?: "brand" | "ink";
  readonly label?: string;
  readonly children?: View.Input<M>;
};

export const Chip = <M>(
  h: Html.H<M>,
  { tone = "ink", label = "New", children }: ChipProps<M> = {},
) =>
  h.span.attr("data-tone", tone).children(label, children);
"#;
        let plan = doc
            .import_component(&Import {
                symbol: "Chip".into(),
                code: source.into(),
                path: Some("src/Chip.ts".into()),
                repository: None,
                component_id: None,
                base_revision: None,
                css: None,
                dependencies: Default::default(),
                defaults: Default::default(),
                options: Default::default(),
                reviewed_baseline: None,
            })
            .expect("import effect ui component");
        let doc = doc.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
        let exported = doc.component_effect_ui(&plan.component_id).expect("component_effect_ui");
        assert!(exported.contains("export type ChipProps<M> = {"), "{exported}");
        assert!(exported.contains("export const Chip = <M>(h: Html.H<M>,"), "{exported}");
        assert!(exported.contains(r#"readonly tone?: "brand" | "ink" | undefined;"#), "{exported}");
        assert!(exported.contains("readonly children?: View.Input<M> | undefined;"), "{exported}");
        // Re-parsing the exported Effect UI component succeeds cleanly.
        assert!(sheet_jsx::parse(&exported, "Chip").is_ok(), "re-parse failed:\n{exported}");
    }

    #[test]
    fn custom_elements_use_attr_instead_of_html_only_builder_methods() {
        let doc = from_html(r#"<my-card id="c" class="a" style="color:red">Hi</my-card>"#);
        let out = doc.to_effect_ui(None, Styling::Inline).expect("custom element effect ui");
        let view = out.split("view: (h) =>").nth(1).expect("view");
        assert!(view.contains(r#"h.el("my-card").attrs("#), "{view}");
        assert!(view.contains(r#"class: "a""#) && view.contains(r#"id: "c""#) && view.contains("color:red"), "{view}");
        assert!(!view.contains(".id(") && !view.contains(".class(") && !view.contains(".style("), "{view}");
    }

    #[test]
    fn component_sync_patches_effect_ui_usages_and_guards_definition_edits() {
        use crate::component_sync::{LinkUsage, Scope, Sync};

        let doc = Document::empty("d", "Kit", 0.0);
        let badge_code = r#"export const Badge = <M>(h: Html.H<M>, { label = "New" }: { readonly label?: string } = {}) =>
  h.span.style({ color: "navy" }).children(label);"#;
        let plan = doc
            .import_component(&Import {
                symbol: "Badge".into(),
                code: badge_code.into(),
                path: Some("src/Badge.ts".into()),
                repository: None,
                component_id: None,
                base_revision: None,
                css: None,
                dependencies: Default::default(),
                defaults: Default::default(),
                options: Default::default(),
                reviewed_baseline: None,
            })
            .expect("import badge");
        let cid = plan.component_id.clone();
        let doc = doc.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
        let doc = doc
            .apply(&Transaction::new(
                "Place",
                vec![Operation::InstanceCreate {
                    id: Some("inst1".into()),
                    root_id: Some("live1".into()),
                    component_id: cid.clone(),
                    parent_id: None,
                    order: 1.0,
                    props: [("label".into(), PropValue::Text("Old".into()))].into(),
                    slots: Default::default(),
                }],
            ))
            .expect("place")
            .document;

        let owner_code = r#"export const Page = <M>(h: Html.H<M>) => h.div.children(Badge(h, { label: "Old" }));"#;
        let link_ops = doc
            .link_usage(&LinkUsage {
                instance_id: "inst1".into(),
                path: "src/Page.ts".into(),
                base_revision: None,
                owner: "Page".into(),
                tag: Some("Badge".into()),
                key: None,
                code: owner_code.into(),
            })
            .expect("link usage");
        let doc = doc.apply(&Transaction::new("Link", link_ops)).expect("apply link").document;
        let doc = doc
            .apply(&Transaction::new(
                "Edit prop",
                vec![Operation::InstanceSetProps {
                    instance_id: "inst1".into(),
                    props: [("label".into(), Some(PropValue::Text("Updated".into())))].into(),
                }],
            ))
            .expect("edit prop")
            .document;

        let preview = doc
            .preview_component_sync(&Sync {
                scope: Scope::Instance,
                component_id: None,
                instance_id: Some("inst1".into()),
                code: owner_code.into(),
                usage_code: Some(owner_code.into()),
                include_slots: false,
                variant_name: None,
                variant_value: None,
                proposed_definition: None,
            })
            .expect("preview usage sync");
        let mut patch = preview.files[0].clone();
        let patched = patch.apply(owner_code).expect("apply patch");
        assert_eq!(
            patched,
            r#"export const Page = <M>(h: Html.H<M>) => h.div.children(Badge(h, { label: "Updated" }));"#
        );

        // Multi-prop insertion on a 0-prop Effect UI call `Badge(h)` produces one object literal.
        let badge2_code = r#"export const Badge2 = <M>(h: Html.H<M>, { tone = "ink", label = "New" }: { readonly tone?: "brand" | "ink"; readonly label?: string } = {}) =>
  h.span.attr("data-tone", tone).children(label);"#;
        let plan2 = doc
            .import_component(&Import {
                symbol: "Badge2".into(),
                code: badge2_code.into(),
                path: Some("src/Badge2.ts".into()),
                repository: None,
                component_id: None,
                base_revision: None,
                css: None,
                dependencies: Default::default(),
                defaults: Default::default(),
                options: Default::default(),
                reviewed_baseline: None,
            })
            .expect("import badge2");
        let cid2 = plan2.component_id.clone();
        let doc = doc.apply(&Transaction::new("Import2", plan2.operations)).expect("apply2").document;
        let doc = doc
            .apply(&Transaction::new(
                "Place2",
                vec![Operation::InstanceCreate {
                    id: Some("inst2".into()),
                    root_id: Some("live2".into()),
                    component_id: cid2,
                    parent_id: None,
                    order: 2.0,
                    props: Default::default(),
                    slots: Default::default(),
                }],
            ))
            .expect("place2")
            .document;
        let owner2 = r#"export const Page2 = <M>(h: Html.H<M>) => h.div.children(Badge2(h));"#;
        let link2 = doc
            .link_usage(&LinkUsage {
                instance_id: "inst2".into(),
                path: "src/Page2.ts".into(),
                base_revision: None,
                owner: "Page2".into(),
                tag: Some("Badge2".into()),
                key: None,
                code: owner2.into(),
            })
            .expect("link2");
        let doc = doc.apply(&Transaction::new("Link2", link2)).expect("apply link2").document;
        let doc = doc
            .apply(&Transaction::new(
                "Edit two props",
                vec![Operation::InstanceSetProps {
                    instance_id: "inst2".into(),
                    props: [
                        ("tone".into(), Some(PropValue::Text("brand".into()))),
                        ("label".into(), Some(PropValue::Text("Go".into()))),
                    ]
                    .into(),
                }],
            ))
            .expect("edit two props")
            .document;
        let preview2 = doc
            .preview_component_sync(&Sync {
                scope: Scope::Instance,
                component_id: None,
                instance_id: Some("inst2".into()),
                code: owner2.into(),
                usage_code: Some(owner2.into()),
                include_slots: false,
                variant_name: None,
                variant_value: None,
                proposed_definition: None,
            })
            .expect("preview multi-prop");
        let mut patch2 = preview2.files[0].clone();
        let patched2 = patch2.apply(owner2).expect("apply patch2");
        assert_eq!(
            patched2,
            r#"export const Page2 = <M>(h: Html.H<M>) => h.div.children(Badge2(h, { label: "Go", tone: "brand" }));"#
        );
    }
}
