use super::*;
use crate::{Node, code::{camel, js_string, jsx_attr}, jsx};

fn changes(before: &crate::Props, after: &crate::Props) -> BTreeMap<String, Option<String>> {
    before.keys().chain(after.keys()).filter(|k| before.get(*k) != after.get(*k))
        .map(|k| (k.to_string(), after.get(k).cloned())).collect()
}

fn assign(old: Option<String>, value: Option<&str>, variant: Option<(&str, &str)>) -> String {
    let new = value.map(js_string).unwrap_or_else(|| "undefined".into());
    match variant {
        Some((prop, choice)) => format!("{prop} === {} ? {new} : {}", js_string(choice), old.as_deref().unwrap_or("undefined")),
        None => new,
    }
}

fn patch_styles(
    file: &mut FilePatch, code: &str, usage: &sheet_jsx::Usage, styles: BTreeMap<String, Option<String>>,
    part: Option<&jsx::Part>, variant: Option<(&str, &str)>,
) -> Result<(), String> {
    let mut added = Vec::new();
    for (property, value) in styles {
        if property.is_empty() || !property.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(format!("`{property}` isn't a CSS property. Check the style before syncing."));
        }
        if variant.is_none() && part.is_some_and(|p| p.styles.contains_key(&property)) {
            return Err(format!("`{property}` is computed. Change its input, make a variant, or supply a proposedDefinition preserving the expression."));
        }
        let key = camel(&property);
        let key = if key.starts_with("--") { js_string(&key) } else { key };
        if let Some(field) = usage.style_values.get(&property) {
            let old = code[field.range.clone()].to_owned();
            let replacement = assign(Some(old), value.as_deref(), variant);
            file.replace(code, field.range.clone(), if field.shorthand { format!("{key}: {replacement}") } else { replacement });
        } else if value.is_some() {
            added.push(format!("{key}: {}", assign(None, value.as_deref(), variant)));
        }
    }
    if !added.is_empty() {
        let body = added.join(", ");
        if let Some(at) = usage.style_insert {
            let end = if usage.style_values.is_empty() { " " } else { ", " };
            file.replace(code, at..at, format!(" {body}{end}"));
        } else {
            file.attribute(code, usage, "style", Some(format!("{{{{ {body} }}}}")));
        }
    }
    Ok(())
}

fn add_variant(file: &mut FilePatch, code: &str, symbol: &str, component: &Component, prop: &str, choice: &str) -> Result<(), String> {
    if let Some(existing) = component.prop(prop) {
        match &existing.kind {
            PropKind::String { default } if default != choice => return Ok(()),
            PropKind::Variant { options, .. } if options.iter().any(|o| o == choice) => {
                return Err(format!("`{prop}={choice}` already exists. Change the instance prop or choose a new variant."));
            }
            PropKind::Variant { .. } => {}
            _ => return Err(format!("Choose a new string variant distinct from the current `{prop}` values.")),
        }
    }
    if component.prop(prop).is_none() && choice == "default" {
        return Err("Choose a new variant distinct from `default`.".into());
    }
    let parameters = match sheet_jsx::variant_parameter(code, symbol, prop, component.prop(prop).is_some())? {
        sheet_jsx::VariantParameter::New(parameters) => parameters,
        sheet_jsx::VariantParameter::Empty(at) => {
            file.replace(code, at..at, format!("{{ {prop} = \"default\" }}"));
            return Ok(());
        }
        sheet_jsx::VariantParameter::Extend(at) => {
            file.replace(code, at..at, format!(" | {}", js_string(choice)));
            return Ok(());
        }
        sheet_jsx::VariantParameter::Untyped => return Ok(()),
    };
    let pattern = parameters.pattern;
    let comma = if code[pattern.start+1..pattern.end-1].trim().is_empty() { "" } else { ", " };
    file.replace(code, pattern.start+1..pattern.start+1, format!(" {prop} = \"default\"{comma}"));
    if let Some(annotation) = parameters.annotation {
        let at = annotation.start + 1;
        file.replace(code, at..at, format!(" {prop}?: \"default\" | {}; ", js_string(choice)));
    }
    Ok(())
}

fn literal_replacement(file: &mut FilePatch, request: &Sync, link: &ComponentLink, proposed: &str) -> Result<(), String> {
    let replacement = proposed.trim();
    let range = sheet_jsx::function_range(replacement, &link.symbol)?;
    if range != (0..replacement.len()) {
        return Err("Supply just the replacement declaration without export, imports or unrelated statements.".into());
    }
    sheet_jsx::parse(replacement, &link.symbol)?;
    file.replace(&request.code, sheet_jsx::function_range(&request.code, &link.symbol)?, replacement.into());
    Ok(())
}

impl Document {
    pub(super) fn patch_definition(&self, component: &Component, instance: Option<&Instance>, request: &Sync) -> Result<FilePatch, String> {
        let link = component.source().ok_or("This component has no source link.")?;
        let code = &request.code;
        let mut file = FilePatch::new(&link.path, &link.revision, code)?;
        if let Some(proposed) = &request.proposed_definition {
            literal_replacement(&mut file, request, link, proposed)?;
            return Ok(file);
        }
        let input = link.input(&component.id, code);
        let source = jsx::compile(self, &input, &component.id)?;
        let locals = sheet_jsx::locals(code, &link.symbol)?;
        let variant = if request.scope == Scope::Variant { Some(request.variant()?) } else { None };
        if let Some((prop, _)) = variant
            && component.prop(prop).is_none()
            && locals.values().any(|local| local == prop)
        {
            return Err(format!("`{prop}` already names a renamed prop in the signature. Choose another variantName."));
        }
        let selector = variant.map(|(prop, choice)| (locals.get(prop).map_or(prop, String::as_str), choice));
        if variant.is_some() && self.component_fingerprint(component)? != link.baseline {
            return Err("Sync shared changes before extracting a new variant.".into());
        }
        if component.props != source.component.props {
            return Err("The prop interface changed. Supply a proposedDefinition with its updated signature.".into());
        }
        let original: BTreeSet<_> = source.nodes.iter().map(Node::id).chain(source.calls.keys().map(String::as_str)).collect();
        if self.component_parts(&component.template_root_ids[0]).iter().any(|id| !original.contains(id.as_str())) {
            return Err("The template contains new layers. Provide a proposedDefinition that keeps them before syncing.".into());
        }
        for (id, call) in &source.calls {
            let Some(nested) = self.instance_rooted_at(id) else {
                return Err("A nested component was removed. Supply a proposedDefinition with the new structure.".into());
            };
            let node = &self.nodes[id];
            let style_matches = if call.styles.is_empty() {
                nested.overrides.is_empty()
            } else {
                nested.overrides.len() == 1 && matches!(nested.overrides.get(id), Some(Override::CustomProperties { properties }) if *properties == call.styles)
            };
            if nested.component_id != call.component || nested.props != call.props || !style_matches
                || node.parent_id() != Some(&call.parent) || node.order() != call.order
            {
                return Err("A nested component changed. Supply a proposedDefinition preserving its props and overrides.".into());
            }
        }
        let mut overrides = BTreeMap::new();
        if let Some(inst) = instance {
            for (live, value) in &inst.overrides {
                let template = inst.bindings.get(live).ok_or("An override lost its template part. Repair that binding before syncing.")?;
                overrides.insert(template.as_str(), value);
            }
        }
        for original in &source.nodes {
            let id = original.id();
            let current = self.nodes.get(id).ok_or("A component part was removed. Provide the updated proposedDefinition.")?;
            let local = overrides.remove(id);
            match (original, current) {
                (Node::Element(before), Node::Element(after)) => {
                    if before.tag != after.tag || before.parent_id != after.parent_id || before.order != after.order {
                        return Err("The component structure changed. Provide a reviewed proposedDefinition.".into());
                    }
                    let mut attrs = changes(&before.attributes, &after.attributes);
                    attrs.retain(|k, _| k != crate::NAME_ATTRIBUTE && !k.starts_with("data-sheet"));
                    let mut styles = changes(&before.styles, &after.styles);
                    if let Some(Override::Attributes { attributes, .. }) = local {
                        attrs.extend(attributes.clone());
                    }
                    if let Some(Override::Attributes { properties, .. } | Override::CustomProperties { properties }) = local {
                        styles.extend(properties.iter().filter(|(k, _)| before.parent_id.is_some() || !is_placement(k)).map(|(k, v)| (k.clone(), v.clone())));
                    }
                    if attrs.is_empty() && styles.is_empty() { continue }
                    let usage = source.locations.get(id).ok_or("A generated wrapper changed. Edit the source element instead.")?;
                    let is_effect_ui = !code[usage.range.clone()].trim_start().starts_with('<');
                    let part = source.component.program.as_ref().and_then(|p| p.parts.get(id));
                    if !attrs.is_empty() && is_effect_ui {
                        return Err("Supply a proposedDefinition (for example from getComponent with format: \"effect-ui\") to sync attribute edits on an Effect UI component.".into());
                    }
                    if !styles.is_empty() && usage.style_insert.is_none() && is_effect_ui {
                        return Err("Supply a proposedDefinition (for example from getComponent with format: \"effect-ui\") to add inline styles on an Effect UI component.".into());
                    }
                    for (key, value) in attrs {
                        jsx::check_attr(&key)?;
                        if variant.is_none() && part.is_some_and(|p| p.attrs.contains_key(&key)) {
                            return Err(format!("`{key}` is computed. Change its input or supply a proposedDefinition preserving the expression."));
                        }
                        let previous = part.and_then(|p| p.attrs.get(&key)).map(|e| e.optional_jsx_with(&locals))
                            .or_else(|| before.attributes.get(key.as_str()).map(|s| js_string(s)));
                        let attr = jsx_attr(&key, before.namespace == crate::Namespace::Svg);
                        let expr = assign(previous, value.as_deref(), selector);
                        file.attribute(code, usage, &attr, (value.is_some() || variant.is_some()).then(|| format!("{{{expr}}}")));
                    }
                    patch_styles(&mut file, code, usage, styles, part, selector)?;
                }
                (Node::Text(before), Node::Text(after)) => {
                    let value = match local {
                        Some(Override::Text { text }) => text,
                        _ if before.text != after.text => &after.text,
                        _ => continue,
                    };
                    let parent = before.parent_id.as_ref().ok_or("The text has no parent.")?;
                    if self.index().children(parent).len() != 1 {
                        return Err("Text shares its element with other layers. Provide a proposedDefinition to preserve the other children.".into());
                    }
                    let parent_loc = source.locations.get(parent);
                    if parent_loc.is_some_and(|loc| !code[loc.range.clone()].trim_start().starts_with('<')) {
                        return Err("Supply a proposedDefinition (for example from getComponent with format: \"effect-ui\") to sync text edits on an Effect UI component.".into());
                    }
                    let range = parent_loc.and_then(|location| location.children.clone()).ok_or("Cannot locate this text in JSX.")?;
                    let previous = source.component.program.as_ref().and_then(|p| p.parts.get(id)).and_then(|p| p.text.as_ref());
                    if previous.is_some() && variant.is_none() {
                        return Err("This text is computed. Change its prop on the usage or supply a proposedDefinition preserving the expression.".into());
                    }
                    let old = previous.map(|e| e.jsx_with(&locals)).unwrap_or_else(|| js_string(&before.text));
                    file.replace(code, range, format!("{{{}}}", assign(Some(old), Some(value), selector)));
                }
                _ => return Err("A part changed type. Provide a reviewed proposedDefinition.".into()),
            }
        }
        if !overrides.is_empty() {
            return Err("Nested component changes must be synced at their own definition or usage.".into());
        }
        if file.edits.is_empty() {
            return Err("No compatible visual change to promote. Change a layer or provide a proposedDefinition; slot and prop edits belong to the usage.".into());
        }
        if let Some((prop, value)) = variant {
            add_variant(&mut file, code, &link.symbol, component, prop, value)?;
        }
        Ok(file)
    }
}
