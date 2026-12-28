//! Keyframe names are global in exported HTML, even for rules with scoped selectors.
use std::collections::{HashMap, HashSet};

use super::{Definition, inputs, styles};
use crate::{Condition, Node, Operation, Override, new_id};

pub(super) type Names = HashMap<String, String>;

/// Rename the copied rules at placement so previously saved libraries are isolated too.
/// All steps and conditional definitions of a given animation must keep the same name.
pub(super) fn names(definitions: &[Definition]) -> Names {
    let mut names = Names::new();
    for sheet in definitions.iter().filter_map(|d| d.stylesheet.as_ref()) {
        for condition in sheet.rules.values().flat_map(|rule| &rule.conditions) {
            if let Condition::Keyframes { name, .. } = condition {
                names.entry(unquote(name.trim()).to_owned()).or_insert_with(|| new_id("animation"));
            }
        }
    }
    names
}

pub(super) fn scope(definitions: &[Definition], mapped: &HashMap<String, String>, names: &Names, ops: &mut [Operation]) {
    if names.is_empty() { return }
    for op in &mut *ops {
        let Operation::ComponentDefine { stylesheet: Some(sheet), .. } = op else { continue };
        for condition in sheet.rules.values_mut().flat_map(|rule| &mut rule.conditions) {
            if let Condition::Keyframes { name, .. } = condition {
                name.clone_from(&names[unquote(name.trim())]);
            }
        }
    }
    let inputs = inputs::values(definitions).into_iter().filter_map(|(id, values)| {
        mapped.get(&id).map(|id| (id.as_str(), values))
    }).collect();
    // A name like "linear" can be a keyframe in animation-name and an easing
    // in the shorthand. Give each grammar its own copies of affected variables.
    for (property, longhand) in [("animation-name", true), ("animation", false)] {
        let prefixed = format!("-webkit-{property}");
        let animation = |key: &str| key == property || key == prefixed;
        let mut refs = HashMap::<String, Vec<String>>::new();
        let mut users = HashMap::<String, Vec<String>>::new();
        let mut changed = Vec::new();
        visit(ops, &inputs, &Names::new(), |key, value| {
            if !animation(key) && !key.starts_with("--") { return }
            styles::references(value, |name| {
                refs.entry(key.into()).or_default().push(format!("--{name}"));
                users.entry(format!("--{name}")).or_default().push(key.into());
            });
            if key.starts_with("--") {
                let mut copy = value.clone();
                rewrite(&mut copy, names, longhand);
                if copy != *value { changed.push(key.to_owned()); }
            }
        });
        // Copy only the paths from an animation to a renamed keyframe. Other
        // inputs (e.g. duration) stay live, and colour consumers keep the originals.
        let mut affected = HashSet::new();
        while let Some(key) = changed.pop() {
            if let Some(parents) = users.remove(&key) { changed.extend(parents); }
            affected.insert(key);
        }
        let mut copies = Names::new();
        let mut queue = vec![property.to_owned(), prefixed.clone()];
        while let Some(key) = queue.pop() {
            if !affected.remove(&key) { continue }
            if let Some(deps) = refs.remove(&key) { queue.extend(deps); }
            if let Some(name) = key.strip_prefix("--") { copies.insert(name.into(), new_id("motion")); }
        }
        visit(ops, &inputs, &copies, |key, value| {
            if animation(key) || key.strip_prefix("--").is_some_and(|name| copies.contains_key(name)) {
                styles::rewrite(value, &copies);
                rewrite(value, names, longhand);
            }
        });
    }
}

/// Keep each copy beside its original so selectors, inheritance, overrides and
/// JSX bindings still determine the winning value.
fn declarations<V: Clone>(
    values: &mut impl crate::key::PropertyMap<V>, copies: &Names, mut apply: impl FnMut(&str, &mut V),
) {
    let mut extra = Vec::new();
    for key in values.names() {
        if let Some(new) = key.strip_prefix("--").and_then(|name| copies.get(name)) {
            let Some(value) = values.get_prop_mut(&key) else { continue };
            let mut copy = value.clone();
            apply(&key, &mut copy);
            extra.push((format!("--{new}"), copy));
        } else if let Some(value) = values.get_prop_mut(&key) {
            apply(&key, value);
        }
    }
    for (key, value) in extra {
        values.insert_prop(key, value);
    }
}

fn visit(ops: &mut [Operation], inputs: &HashMap<&str, inputs::Values>, copies: &Names, mut apply: impl FnMut(&str, &mut String)) {
    for op in ops {
        let sheet = match op {
            Operation::StylesheetInsert { stylesheet } => Some(stylesheet),
            Operation::ComponentDefine { component, template, stylesheet } => {
                for node in template {
                    if let Node::Element(e) = node {
                        declarations(&mut e.styles, copies, &mut apply);
                    }
                }
                if let Some(program) = &mut component.program {
                    for part in program.parts.values_mut() {
                        declarations(&mut part.styles, copies, |key, expr| {
                            inputs::visit(expr, &inputs[component.id.as_str()], &mut |value| apply(key, value));
                        });
                    }
                }
                stylesheet.as_mut()
            }
            Operation::InstanceRestore { instance } => {
                for item in instance.overrides.values_mut() {
                    if let Override::Attributes { properties, .. } | Override::CustomProperties { properties } = item {
                        declarations(properties, copies, |key, value| {
                            if let Some(value) = value { apply(key, value); }
                        });
                    }
                }
                None
            }
            _ => None,
        };
        if let Some(sheet) = sheet {
            for rule in sheet.rules.values_mut() {
                declarations(&mut rule.declarations, copies, &mut apply);
            }
        }
    }
}

fn unquote(token: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(text) = token.strip_prefix(quote).and_then(|s| s.strip_suffix(quote)) { return text }
    }
    token
}

/// Match whole names, including quoted names. Leave timing functions such as
/// steps(2, end) intact and distinguish shorthand keywords from explicit names.
fn rewrite(value: &mut String, names: &Names, longhand: bool) {
    let mut out = String::new();
    let (mut copied, mut start, mut quote, mut escaped) = (0, 0, None, false);
    let mut depth = 0usize;
    let mut variable = false;
    for (i, c) in value.char_indices().chain([(value.len(), ' ')]) {
        if std::mem::take(&mut escaped) { continue }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (_, '"' | '\'') => quote = Some(c),
            // A var() fallback has the surrounding animation grammar. Skip its first
            // argument (the custom property name), then read fallback tokens as usual.
            (_, '(') if depth == 0 && value[start..i].eq_ignore_ascii_case("var") => variable = true,
            (_, '(') => depth += 1,
            (_, ')') if depth > 0 => depth -= 1,
            (_, c) if depth == 0 && (c.is_ascii_whitespace() || matches!(c, ',' | '!' | ')')) => {
                let token = &value[start..i];
                if !variable && let Some(new) = names.get(unquote(token)) && !keyword(token, longhand) {
                    out.push_str(&value[copied..start]);
                    out.push_str(new);
                    copied = i;
                }
                if matches!(c, ',' | ')') { variable = false; }
                start = i + c.len_utf8();
                if c == '!' { break }
            }
            _ => {}
        }
    }
    if copied > 0 {
        out.push_str(&value[copied..]);
        *value = out;
    }
}

fn keyword(token: &str, longhand: bool) -> bool {
    let lower = token.to_ascii_lowercase();
    matches!(lower.as_str(), "none" | "inherit" | "initial" | "revert" | "revert-layer" | "unset") ||
    !longhand && matches!(lower.as_str(),
        "ease" | "linear" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end" |
        "infinite" | "normal" | "reverse" | "alternate" | "alternate-reverse" | "forwards" |
        "backwards" | "both" | "running" | "paused")
}
