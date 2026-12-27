//! React sets inline properties with CSSOM. A priority belongs in a CSS
//! declaration, never in the value passed to style.setProperty().

use super::*;
use sheet_model::Key;

pub(super) fn move_inline(doc: &mut Document, surface: &str, vars: &Variables, tokens: &HashSet<String>) {
    let mut names = BTreeMap::<Props, String>::new();
    let mut protected = BTreeMap::<Key, Vec<String>>::new();
    let binding = format!("var({}", vars.prefix);
    for (_, node) in doc.nodes.iter_mut() {
        let Node::Element(e) = node else { continue };
        let mut priority = Props::new();
        e.styles.retain(|key, value| {
            let generated = key.starts_with(&vars.prefix) || value.starts_with(&binding);
            if !(generated || tokens.contains(key.as_str())) || !split_important(value).1 { return true; }
            priority.insert(key.clone(), value.clone());
            false
        });
        if priority.is_empty() { continue; }
        let next = names.len();
        let marker = names.entry(priority.clone()).or_insert_with(|| {
            let marker = format!("i{next}");
            for key in priority.keys() {
                protected.entry(key.clone()).or_default().push(format!("[{surface}~=\"{marker}\"]"));
            }
            marker
        });
        let tags = e.attributes.entry(surface.into()).or_default();
        if !tags.is_empty() { tags.push(' '); }
        tags.push_str(marker);
    }
    if names.is_empty() { return; }

    // Inline !important beats every author selector, including IDs. Exclude
    // only the competing properties on those elements, preserving all other
    // declarations, specificity, source order and responsive conditions.
    for sheet in doc.stylesheets.values_mut() {
        let order: Vec<_> = sheet.ordered_rules().iter().map(|r| r.id.clone()).collect();
        sheet.rule_order.clear();
        for id in order {
            sheet.rule_order.push(id.clone());
            let Some(rule) = sheet.rules.get_mut(&id) else { continue };
            let mut guarded = BTreeMap::<&[String], Props>::new();
            rule.declarations.retain(|key, value| {
                let Some(exclude) = protected.get(key) else { return true };
                if !split_important(value).1 { return true; }
                guarded.entry(exclude).or_default().insert(key.clone(), value.clone());
                false
            });
            let extra = guarded.into_iter().map(|(exclude, declarations)| {
                let guard = format!(":where(:not({}))", exclude.join(","));
                let parsed = sheet_css::selector::parse_element_list(&rule.selector).is_some();
                let selector = sheet_css::tokens::split_top(&rule.selector, ',').into_iter()
                    .map(|part| {
                        let part = part.trim();
                        if parsed && sheet_css::selector::parse_list(part).is_none() {
                            part.to_owned()
                        } else {
                            format!("{part}{guard}")
                        }
                    }).collect::<Vec<_>>().join(",");
                StyleRule { id: sheet_model::new_id("rule"), selector, declarations, conditions: rule.conditions.clone(), order: rule.order }
            }).collect::<Vec<_>>();
            for rule in extra {
                sheet.rule_order.push(rule.id.clone());
                sheet.rules.insert(rule.id.clone(), rule);
            }
        }
    }
    let id = sheet_model::new_id("sheet");
    let mut sheet = StyleSheet { id: id.clone(), name: "Inline material priorities".into(), order: 0., rules: Default::default(), rule_order: Vec::new() };
    for (declarations, marker) in names {
        let id = sheet_model::new_id("rule");
        let selector = format!("[{surface}~=\"{marker}\"]");
        sheet.rule_order.push(id.clone());
        sheet.rules.insert(id.clone(), StyleRule { id, selector, declarations, conditions: Vec::new(), order: 0. });
    }
    doc.stylesheet_order.push(id.clone());
    doc.stylesheets.insert(id, sheet);
}
