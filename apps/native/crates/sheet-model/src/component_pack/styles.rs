//! Capture the source cascade that has explicit links to the packed layers. Guessing which
//! arbitrary document selectors affect their appearance would pull unrelated page styling in.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use super::{Definition, inputs};
use crate::{Condition, Document, Namespace, Node, Operation, Override, PropKind, PropValue, StyleSheet, html, new_id, variables};

pub(super) fn capture(doc: &Document, key: &str, definitions: &mut [Definition]) -> Vec<StyleSheet> {
    let markers: BTreeSet<_> = definitions.iter().flat_map(|def| &def.template).flat_map(html::scope_markers).map(str::to_owned).collect();
    let marker_set = markers.iter().map(String::as_str).collect::<HashSet<_>>();
    let owned: HashSet<_> = definitions.iter().filter_map(|def| def.stylesheet.as_ref().map(|s| s.id.clone())).collect();
    let mut sheets = Vec::new();
    let mut theme_rules = HashMap::<_, Vec<_>>::new();
    let mut dependencies = HashMap::<String, BTreeSet<String>>::new();
    let mut needed = BTreeSet::new();

    for sheet in doc.ordered_stylesheets().into_iter().filter(|s| !owned.contains(&s.id)) {
        let mut copy = StyleSheet { id: sheet.id.clone(), name: "Pack styles".into(), order: sheet.order, rules: Default::default(), rule_order: Vec::new() };
        for rule in sheet.ordered_rules() {
            if !markers.is_empty() && html::needs_marker(&rule.selector, &marker_set) {
                for value in rule.declarations.values() {
                    references(value, |name| { needed.insert(name.to_owned()); });
                }
                copy.rules.insert(rule.id.clone(), rule.clone());
            } else if rule.selector.trim() == variables::ROOT_SELECTOR || variables::mode_of(&rule.selector).is_some() {
                theme_rules.entry(sheet.id.as_str()).or_default().push(rule);
                for (property, value) in &rule.declarations {
                    if let Some(name) = property.strip_prefix("--") {
                        let refs = dependencies.entry(name.to_owned()).or_default();
                        references(value, |name| { refs.insert(name.to_owned()); });
                    }
                }
            }
        }
        sheets.push((sheet, copy));
    }
    let mut collect = |value: &str| references(value, |name| { needed.insert(name.to_owned()); });
    let inputs = inputs::values(definitions);
    let paint_props = paint_props(definitions);
    for def in &mut *definitions {
        if let Some(sheet) = &def.stylesheet {
            for value in sheet.rules.values().flat_map(|r| r.declarations.values()) {
                collect(value);
            }
        }
        visit_values(def, &inputs[&def.component.id], &paint_props, &mut |value| collect(value));
    }
    let mut queue: VecDeque<_> = needed.iter().cloned().collect();
    while let Some(name) = queue.pop_front() {
        if let Some(refs) = dependencies.get(&name) {
            queue.extend(refs.iter().filter(|&name| needed.insert(name.clone())).cloned());
        }
    }
    let names = needed.into_iter().filter(|name| dependencies.contains_key(name)).enumerate().map(|(i, name)| {
        (name, format!("{key}-{i}"))
    }).collect::<HashMap<_, _>>();
    drop(marker_set);
    let markers = markers.into_iter().enumerate().map(|(i, old)| (old, format!("data-scope_{key}_{i}"))).collect::<Vec<_>>();

    let mut rest = Vec::new();
    for (sheet, mut copy) in sheets {
        for rule in theme_rules.remove(sheet.id.as_str()).into_iter().flatten() {
            let mut rule = rule.clone();
            rule.declarations.retain(|name, _| name.strip_prefix("--").is_some_and(|name| names.contains_key(name)));
            if !rule.declarations.is_empty() {
                copy.rules.insert(rule.id.clone(), rule);
            }
        }
        if !copy.rules.is_empty() {
            copy.rule_order = sheet.ordered_rules().into_iter().filter(|rule| copy.rules.contains_key(&rule.id)).map(|r| r.id.clone()).collect();
            rewrite_sheet(&mut copy, &names, &markers);
            rest.push(copy);
        }
    }
    for def in definitions {
        visit_values(def, &inputs[&def.component.id], &paint_props, &mut |value| rewrite(value, &names));
        if let Some(sheet) = &mut def.stylesheet {
            rewrite_sheet(sheet, &names, &markers);
        }
        for node in &mut def.template {
            if let Node::Element(e) = node {
                rename_declarations(&mut e.styles, &names);
                rename_markers(&mut e.attributes, &markers);
            }
        }
        for instance in &mut def.instances {
            for value in instance.overrides.values_mut() {
                if let Override::Attributes { attributes, .. } = value {
                    rename_markers(attributes, &markers);
                }
                if let Override::Attributes { properties, .. } | Override::CustomProperties { properties } = value {
                    rename_declarations(properties, &names);
                }
            }
        }
        if let Some(program) = &mut def.component.program {
            for part in program.parts.values_mut() {
                rename_declarations(&mut part.styles, &names);
            }
        }
    }
    rest
}

/// Scope the copies at placement, including libraries saved with unscoped selectors.
/// Context stylesheets carry their own markers and document-wide theme variables.
pub(super) fn scope_owned(definitions: &[Definition], ops: &mut [Operation]) {
    let held = definitions.iter().flat_map(|def| &def.template).flat_map(html::scope_markers).collect();
    let mut scope = None;
    for op in &mut *ops {
        let Operation::ComponentDefine { stylesheet: Some(sheet), .. } = op else { continue };
        for rule in sheet.rules.values_mut() {
            if rule.conditions.iter().any(|c| matches!(c, Condition::Keyframes { .. })) || html::needs_marker(&rule.selector, &held) {
                continue;
            }
            let marker = scope.get_or_insert_with(|| new_id(html::SCOPE_MARKER.trim_end_matches('_')));
            let scoped = html::scope_selector(&rule.selector, marker);
            rule.selector = if variables::mode_of(&rule.selector).is_some() {
                // Inherit the mode above the root and allow switches anywhere inside it.
                format!("{} :where([{marker}]), {scoped}", rule.selector.trim())
            } else { scoped };
        }
    }
    let Some(marker) = scope else { return };
    // A nested instance's root mirrors its own component's template root.
    let nested: HashSet<_> = ops.iter().filter_map(|op| match op {
        Operation::InstanceRestore { instance } => Some(instance.root_id.clone()),
        _ => None,
    }).collect();
    for op in ops {
        let Operation::ComponentDefine { template, .. } = op else { continue };
        for node in template {
            if let Node::Element(e) = node && (e.parent_id.is_none() || nested.contains(&e.id)) {
                e.attributes.insert(marker.as_str().into(), String::new());
            }
        }
    }
}

/// Visual attribute props drive a single target directly, without a JSX expression.
fn paint_props(definitions: &[Definition]) -> HashMap<String, BTreeSet<String>> {
    definitions.iter().map(|def| {
        let svg = svg_ids(&def.template);
        let names = def.component.props.iter().filter_map(|p| match &p.kind {
            PropKind::Attribute { target, attribute } if svg.contains(target) && paint(attribute) => Some(p.name.clone()),
            _ => None,
        }).collect();
        (def.component.id.clone(), names)
    }).collect()
}

fn svg_ids(template: &[Node]) -> HashSet<String> {
    template.iter().filter_map(Node::as_element).filter(|e| e.namespace == Namespace::Svg).map(|e| e.id.clone()).collect()
}

fn paint(name: &str) -> bool {
    variables::SVG_PAINT_ATTRIBUTES.contains(&name)
}

fn visit_values(def: &mut Definition, inputs: &inputs::Values, paint_props: &HashMap<String, BTreeSet<String>>, visit: &mut impl FnMut(&mut String)) {
    let svg = svg_ids(&def.template);
    for node in &mut def.template {
        if let Node::Element(e) = node {
            e.styles.values_mut().for_each(&mut *visit);
            if e.namespace == Namespace::Svg {
                e.attributes.iter_mut().filter(|(k, _)| paint(k)).for_each(|(_, value)| visit(value));
            }
        }
    }
    for instance in &mut def.instances {
        for name in &paint_props[&instance.component_id] {
            if let Some(PropValue::Text(text)) = instance.props.get_mut(name) { visit(text); }
            if let Some(expr) = def.component.program.as_mut().and_then(|p| p.parts.get_mut(&instance.root_id))
                .and_then(|part| part.forward.get_mut(name))
            {
                inputs::visit(expr, inputs, visit);
            }
        }
        for (id, value) in &mut instance.overrides {
            if let Override::Attributes { attributes, .. } = value && svg.contains(id) {
                attributes.iter_mut().filter(|(k, _)| paint(k)).filter_map(|(_, v)| v.as_mut()).for_each(&mut *visit);
            }
            if let Override::Attributes { properties, .. } | Override::CustomProperties { properties } = value {
                properties.values_mut().flatten().for_each(&mut *visit);
            }
        }
    }
    if let Some(program) = &mut def.component.program {
        for (id, part) in &mut program.parts {
            if svg.contains(id) {
                for (_, expr) in part.attrs.iter_mut().filter(|(name, _)| paint(name)) {
                    inputs::visit(expr, inputs, visit);
                }
            }
            for expr in part.styles.values_mut() {
                inputs::visit(expr, inputs, visit);
            }
        }
    }
}

pub(super) fn references(value: &str, mut name: impl FnMut(&str)) {
    for (_, selected) in reference_ranges(value) {
        name(selected);
    }
}

fn reference_ranges(value: &str) -> impl Iterator<Item = (usize, &str)> {
    value.match_indices("var(").filter_map(move |(at, _)| {
        let tail = &value[at + 4..];
        let name = tail.trim_start().strip_prefix("--")?;
        let start = at + 4 + tail.len() - name.len();
        let end = name.find(|c: char| c == ',' || c == ')' || c.is_ascii_whitespace())?;
        Some((start, &name[..end]))
    })
}

pub(super) fn rewrite(value: &mut String, names: &HashMap<String, String>) {
    let mut last = 0;
    let mut out = String::new();
    for (start, name) in reference_ranges(value) {
        if let Some(new) = names.get(name) {
            out.push_str(&value[last..start]);
            out.push_str(new);
            last = start + name.len();
        }
    }
    if last > 0 {
        out.push_str(&value[last..]);
        *value = out;
    }
}

fn rename_declarations<V>(values: &mut impl crate::key::PropertyMap<V>, names: &HashMap<String, String>) {
    rename_keys(values, |key| names.get(key.strip_prefix("--")?).map(|new| format!("--{new}")));
}

fn rename_markers<V>(values: &mut impl crate::key::PropertyMap<V>, markers: &[(String, String)]) {
    rename_keys(values, |key| markers.iter().find(|(old, _)| old == key).map(|(_, new)| new.clone()));
}

fn rename_keys<V>(values: &mut impl crate::key::PropertyMap<V>, mut name: impl FnMut(&str) -> Option<String>) {
    let changes = values.names().into_iter().filter_map(|key| Some((key.clone(), name(&key)?))).collect::<Vec<_>>();
    for (old, new) in changes {
        if let Some(value) = values.remove_prop(&old) {
            values.insert_prop(new, value);
        }
    }
}

fn rewrite_sheet(sheet: &mut StyleSheet, names: &HashMap<String, String>, markers: &[(String, String)]) {
    for rule in sheet.rules.values_mut() {
        for (old, new) in markers {
            rule.selector = rule.selector.replace(&format!("[{old}]"), &format!("[{new}]"));
        }
        rename_declarations(&mut rule.declarations, names);
        for value in rule.declarations.values_mut() {
            rewrite(value, names);
        }
    }
}
