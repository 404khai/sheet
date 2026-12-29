use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use sheet_model::{Condition, Document, Node, Override, PropKind, StyleRule, code::Styling, interactions::Action};
use sheet_model::html::SCOPE_MARKER;

/// Only rule out impossible subjects. Ancestors, states, attributes, and query conditions
/// can all change on the receiving page, so a match against today's layout isn't enough.
#[derive(Default)]
struct Subjects {
    tags: HashSet<String>,
    classes: HashSet<String>,
    ids: HashSet<String>,
    scopes: HashSet<String>,
    dynamic_class: bool,
    dynamic_id: bool,
    dynamic_values: bool,
}

impl Subjects {
    fn collect(doc: &Document, styling: Styling, react: bool) -> Self {
        let mut subjects = Self::default();
        for element in doc.nodes.values().filter_map(Node::as_element) {
            subjects.tags.insert(element.tag.to_ascii_lowercase());
            subjects.scopes.extend(element.attributes.keys().filter(|k| k.starts_with(SCOPE_MARKER)).map(ToString::to_string));
            if let Some(id) = element.attributes.get("id") { subjects.ids.insert(id.clone()); }
            if let Some(class) = element.attributes.get("class") {
                subjects.classes.extend(class.split_ascii_whitespace().map(str::to_owned));
            }
            if styling == Styling::Tailwind && !sheet_model::tailwind::ambiguous(&element.styles) {
                subjects.classes.extend(sheet_model::tailwind::classes(&element.styles).split_ascii_whitespace().map(str::to_owned));
            }
            for interaction in doc.interactions(&element.id) {
                if let Action::ToggleClass { class, .. } = interaction.action { subjects.classes.insert(class); }
                else if let Action::SetAttribute { name, .. } = interaction.action && name.starts_with(SCOPE_MARKER) { subjects.scopes.insert(name); }
            }
        }
        if react {
            for component in doc.components.values().filter(|c| c.template_root_ids.iter().any(|id| doc.nodes.contains_key(id))) {
                for prop in &component.props {
                    if let PropKind::Attribute { attribute, .. } = &prop.kind {
                        if attribute.starts_with(SCOPE_MARKER) { subjects.scopes.insert(attribute.clone()); }
                        subjects.dynamic_class |= attribute == "class";
                        subjects.dynamic_id |= attribute == "id";
                    }
                }
                if let Some(program) = &component.program {
                    for part in program.parts.values() {
                        subjects.scopes.extend(part.attrs.keys().filter(|k| k.starts_with(SCOPE_MARKER)).cloned());
                        subjects.dynamic_class |= part.attrs.contains_key("class");
                        subjects.dynamic_id |= part.attrs.contains_key("id");
                        subjects.dynamic_values |= !part.styles.is_empty() || !part.forward.is_empty() || !part.attrs.is_empty();
                    }
                }
            }
        }
        subjects
    }

    fn possible(&self, selector: &str, uncertain: &mut bool) -> bool {
        let Some(list) = sheet_css::selector::parse_list(selector).filter(|_| !selector.contains('\\')) else {
            *uncertain = true;
            return true;
        };
        list.iter().any(|s| {
            let subject = &s.parts[0].0;
            subject.tag.as_deref().is_none_or(|tag| matches!(tag, "*" | "div") || self.tags.contains(tag))
                && (self.dynamic_id || subject.id.as_ref().is_none_or(|id| self.ids.contains(id)))
                && (self.dynamic_class || subject.classes.iter().all(|name| self.classes.contains(name)))
                && subject.attrs.iter().all(|(name, ..)| !name.starts_with(SCOPE_MARKER) || self.scopes.contains(name))
        })
    }
}

fn keyframe(rule: &StyleRule) -> Option<&str> {
    rule.conditions.iter().find_map(|c| match c {
        Condition::Keyframes { name, .. } => Some(name.trim_matches(['\'', '"'])),
        _ => None,
    })
}

fn delimiter(c: char) -> bool {
    c.is_ascii() && !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_')
}

/// Follow all definitions of a name, including modes, fallbacks and conditional keyframes.
/// A conservative identifier scan can keep extra definitions but never has to choose a winner.
fn dependencies(doc: &Document) -> Option<HashSet<String>> {
    let mut definitions = HashMap::<&str, Vec<&str>>::new();
    let mut pending = Vec::new();
    for sheet in doc.stylesheets.values() {
        for rule in sheet.rules.values() {
            for condition in &rule.conditions {
                match condition {
                    Condition::Keyframes { .. } => {}
                    Condition::Media { query } | Condition::Container { query } | Condition::Supports { query } => pending.push(query.as_str()),
                }
            }
            let animation = keyframe(rule);
            if animation.is_some_and(|name| name.contains(delimiter)) { return None; }
            for (property, value) in &rule.declarations {
                if let Some(name) = animation.or_else(|| property.starts_with("--").then_some(property.as_str())) {
                    if name.contains('\\') { return None; }
                    definitions.entry(name).or_default().push(value);
                } else {
                    pending.push(value);
                }
            }
        }
    }
    if definitions.is_empty() { return Some(HashSet::new()); }
    for element in doc.nodes.values().filter_map(Node::as_element) {
        pending.extend(element.styles.values().map(String::as_str));
        for (name, value) in &element.attributes {
            if !matches!(name.as_str(), "src" | "href" | "srcset" | "poster" | "xlink:href") {
                pending.push(value);
            }
        }
    }
    for instance in doc.instances.values().filter(|i| doc.nodes.contains_key(&i.root_id)) {
        pending.extend(instance.props.values().filter_map(|prop| prop.as_text()));
        for patch in instance.overrides.values() {
            if let Override::Attributes { properties, .. } | Override::CustomProperties { properties } = patch {
                pending.extend(properties.values().filter_map(Option::as_deref));
            }
            if let Override::Attributes { attributes, .. } = patch {
                pending.extend(attributes.values().filter_map(Option::as_deref));
            }
        }
    }
    let mut needed = HashSet::new();
    while let Some(value) = pending.pop() {
        if value.contains('\\') { return None; }
        for word in value.split(delimiter) {
            if let Some(values) = definitions.get(word) && needed.insert(word.to_owned()) {
                pending.extend(values);
            }
        }
    }
    Some(needed)
}

/// Component props and interactions can add classes and attributes later.
pub(super) fn selectors_can_change(doc: &Document, react: bool) -> bool {
    (react && doc.components.values()
        .any(|c| c.template_root_ids.iter().any(|id| doc.nodes.contains_key(id)) && (!c.props.is_empty() || c.program.is_some())))
        || doc.nodes.keys().flat_map(|id| doc.interactions(id)).any(|i| matches!(i.action,
            Action::ToggleClass { .. } | Action::SetAttribute { .. } | Action::SetVariant { .. } | Action::SetVariableMode { .. }))
}

/// Whether a rule's local assets may be needed: false only when its selector provably matches no
/// exported element in any state, ancestors included.
pub(super) fn assets_reachable(doc: &Document, react: bool) -> impl Fn(&StyleRule) -> bool + '_ {
    let dynamic = selectors_can_change(doc, react);
    let index = doc.index();
    move |rule| {
        dynamic || keyframe(rule).is_some() || sheet_css::selector::parse_list(&rule.selector).is_none()
            || sheet_css::rules::preview_selector_matches(doc, &index, &rule.selector)
    }
}

/// Returns whether dependencies were retained because their use could not be established.
pub(super) fn compact(doc: &mut Document, styling: Styling, react: bool) -> bool {
    let subjects = Subjects::collect(doc, styling, react);
    let mut uncertain = subjects.dynamic_class || subjects.dynamic_id;
    for sheet in doc.stylesheets.values_mut() {
        sheet.rules.retain(|_, rule| keyframe(rule).is_some() || subjects.possible(&rule.selector, &mut uncertain));
    }
    if subjects.dynamic_values { return true; }
    let Some(needed) = dependencies(doc) else { return true };
    for sheet in doc.stylesheets.values_mut() {
        sheet.rules.retain(|_, rule| {
            if let Some(name) = keyframe(rule) { return needed.contains(name); }
            rule.declarations.retain(|name, _| !name.starts_with("--") || needed.contains(name.as_str()));
            !rule.declarations.is_empty()
        });
    }
    uncertain
}

/// Serializes the CSS that `root`'s subtree (and its inherited ancestors) can use without cloning the document or its rules.
pub(super) fn scoped_css(doc: &Document, root: &str) -> String {
    let index = doc.index();
    let mut ids = super::subtree_ids(&index, root);
    let mut parent = doc.nodes.get(root).and_then(Node::parent_id);
    while let Some(ancestor) = parent {
        ids.push(ancestor);
        parent = doc.nodes.get(ancestor).and_then(Node::parent_id);
    }
    let mut tags = HashSet::<Cow<'_, str>>::new();
    let mut classes = HashSet::<Cow<'_, str>>::new();
    let mut attr_ids = HashSet::<&str>::new();
    for &id in &ids {
        let Some(element) = doc.element(id) else { continue };
        if element.tag.bytes().any(|b| b.is_ascii_uppercase()) {
            tags.insert(Cow::Owned(element.tag.to_ascii_lowercase()));
        } else {
            tags.insert(Cow::Borrowed(element.tag.as_str()));
        }
        if let Some(attr_id) = element.attributes.get("id") {
            attr_ids.insert(attr_id.as_str());
        }
        if let Some(class) = element.attributes.get("class") {
            classes.extend(class.split_ascii_whitespace().map(Cow::Borrowed));
        }
    }
    let mut incoming_animations = Vec::<String>::new();
    let mut id_set = None::<HashSet<&str>>;
    for element in doc.nodes.values().filter_map(Node::as_element) {
        if !element.attributes.contains_key(sheet_model::interactions::ATTRIBUTE) { continue; }
        let set = id_set.get_or_insert_with(|| ids.iter().copied().collect());
        for interaction in doc.interactions(&element.id) {
            match interaction.action {
                Action::ToggleClass { target, class } if set.contains(target.as_str()) => {
                    classes.insert(Cow::Owned(class));
                }
                Action::PlayAnimation { target, name } if set.contains(target.as_str()) => {
                    incoming_animations.push(name);
                }
                _ => {}
            }
        }
    }
    let possible = |selector: &str| {
        let Some(list) = sheet_css::selector::parse_list(selector).filter(|_| !selector.contains('\\')) else {
            return true;
        };
        list.iter().any(|s| {
            let subject = &s.parts[0].0;
            subject.tag.as_deref().is_none_or(|tag| matches!(tag, "*" | "div" | "html" | "body") || tags.contains(tag))
                && subject.id.as_deref().is_none_or(|id| attr_ids.contains(id))
                && subject.classes.iter().all(|name| classes.contains(name.as_str()))
        })
    };
    let mut definitions = HashMap::<&str, Vec<&str>>::new();
    let mut pending = Vec::new();
    let mut kept_rules = HashSet::<&str>::new();
    let mut uncertain_deps = false;
    for sheet in doc.stylesheets.values() {
        for rule in sheet.rules.values() {
            if keyframe(rule).is_none() && !possible(&rule.selector) { continue; }
            kept_rules.insert(rule.id.as_str());
            if uncertain_deps { continue; }
            for condition in &rule.conditions {
                match condition {
                    Condition::Keyframes { .. } => {}
                    Condition::Media { query } | Condition::Container { query } | Condition::Supports { query } => pending.push(query.as_str()),
                }
            }
            let animation = keyframe(rule);
            if animation.is_some_and(|name| name.contains(delimiter)) { uncertain_deps = true; continue; }
            for (property, value) in &rule.declarations {
                if let Some(name) = animation.or_else(|| property.starts_with("--").then_some(property.as_str())) {
                    if name.contains('\\') { uncertain_deps = true; break; }
                    definitions.entry(name).or_default().push(value.as_str());
                } else {
                    pending.push(value.as_str());
                }
            }
        }
    }
    let needed: Option<HashSet<&str>> = if uncertain_deps {
        None
    } else if definitions.is_empty() {
        Some(HashSet::new())
    } else {
        for &id in &ids {
            let Some(element) = doc.element(id) else { continue };
            pending.extend(element.styles.values().map(String::as_str));
            for (name, value) in &element.attributes {
                if !matches!(name.as_str(), "src" | "href" | "srcset" | "poster" | "xlink:href") {
                    pending.push(value.as_str());
                }
            }
        }
        pending.extend(incoming_animations.iter().map(String::as_str));
        if !doc.instances.is_empty() {
            let id_set = id_set.get_or_insert_with(|| ids.iter().copied().collect());
            for instance in doc.instances.values().filter(|i| id_set.contains(i.root_id.as_str())) {
                pending.extend(instance.props.values().filter_map(|prop| prop.as_text()));
                for patch in instance.overrides.values() {
                    if let Override::Attributes { properties, .. } | Override::CustomProperties { properties } = patch {
                        pending.extend(properties.values().filter_map(Option::as_deref));
                    }
                    if let Override::Attributes { attributes, .. } = patch {
                        pending.extend(attributes.values().filter_map(Option::as_deref));
                    }
                }
            }
        }
        let mut needed = HashSet::new();
        let mut escape = false;
        while let Some(value) = pending.pop() {
            if value.contains('\\') { escape = true; break; }
            for word in value.split(delimiter) {
                if let Some(values) = definitions.get(word) && needed.insert(word) {
                    pending.extend(values);
                }
            }
        }
        if escape { None } else { Some(needed) }
    };
    doc.to_css_filtered(
        |rule| {
            if !kept_rules.contains(rule.id.as_str()) { return false; }
            match (&needed, keyframe(rule)) {
                (Some(needed), Some(name)) => needed.contains(name),
                _ => true,
            }
        },
        |_, name| match &needed {
            Some(needed) => !name.starts_with("--") || needed.contains(name),
            None => true,
        },
    )
}
