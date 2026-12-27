//! Portable material fallbacks for Play and code export. Only the projected
//! copy changes. Defaults must lose to authored hover, media and other rules.

use std::collections::{BTreeMap, HashMap, HashSet};

use sheet_css::{Env, StyledTree, cascade::{Inspection, Origin}};
use sheet_model::{Condition, Document, Node, Override, Props, StyleRule, StyleSheet, material::PROPERTY};

const FILTER: &str = "backdrop-filter";
const WEBKIT: &str = "-webkit-backdrop-filter";
const TINT: &str = "background-color";
const RIM: &str = "box-shadow";
type Source = (String, String);

fn source(inspection: &Inspection, key: &str) -> Option<Source> {
    let Origin::Rule { sheet, rule, .. } = &inspection.sources.get(key)?.declaration.origin else { return None };
    Some((sheet.clone(), rule.clone()))
}

/// Share one rule across boxes with the same paint, source and conditions.
/// A :where() qualifier adds no specificity. An authored fill or filter is
/// adjusted immediately after its source, so later responsive rules still win.
#[derive(Default)]
struct Fallbacks {
    names: HashMap<(Option<Source>, Vec<Condition>, Props), String>,
    rules: BTreeMap<Option<Source>, Vec<StyleRule>>,
}

impl Fallbacks {
    fn add(&mut self, sheets: &HashMap<String, StyleSheet>, surface: &str, from: Option<Source>, mut conditions: Vec<Condition>, paint: Props) -> String {
        let rule = from.as_ref().and_then(|(sheet, id)| sheets.get(sheet)?.rules.get(id));
        if let Some(rule) = rule {
            for c in &rule.conditions {
                if !conditions.contains(c) { conditions.push(c.clone()); }
            }
        }
        let key = (from.clone(), conditions.clone(), paint.clone());
        if let Some(name) = self.names.get(&key) { return name.clone(); }
        let name = format!("s{}", self.names.len());
        self.names.insert(key, name.clone());
        let marker = format!(":where([{surface}~=\"{name}\"])");
        let selector = if let Some(rule) = rule {
            sheet_css::tokens::split_top(&rule.selector, ',').into_iter()
                .map(|part| format!("{}{marker}", part.trim())).collect::<Vec<_>>().join(",")
        } else { marker };
        let id = sheet_model::new_id("rule");
        self.rules.entry(from).or_default().push(StyleRule { id, selector, declarations: paint, conditions, order: 0. });
        name
    }

    fn install(mut self, doc: &mut Document) {
        if let Some(defaults) = self.rules.remove(&None) {
            let id = sheet_model::new_id("sheet");
            let rule_order = defaults.iter().map(|r| r.id.clone()).collect();
            let rules = defaults.into_iter().map(|r| (r.id.clone(), r)).collect();
            doc.stylesheet_order.insert(0, id.clone());
            doc.stylesheets.insert(id.clone(), StyleSheet { id, name: "Material defaults".into(), order: 0., rules, rule_order });
        }
        for sheet in doc.stylesheets.values_mut() {
            let ids: Vec<_> = sheet.ordered_rules().iter().map(|r| r.id.clone()).collect();
            sheet.rule_order.clear();
            for id in ids {
                if let Some(rule) = sheet.rules.get_mut(&id) { rule.declarations.remove(PROPERTY); }
                sheet.rule_order.push(id.clone());
                if let Some(extra) = self.rules.remove(&Some((sheet.id.clone(), id))) {
                    for rule in extra {
                        sheet.rule_order.push(rule.id.clone());
                        sheet.rules.insert(rule.id.clone(), rule);
                    }
                }
            }
        }
    }
}

pub(crate) fn for_browser(doc: &mut Document, images: Option<&sheet_render::Images>) -> bool {
    let rules = || doc.stylesheets.values().flat_map(|s| s.rules.values());
    if !rules().any(|r| r.declarations.contains_key(PROPERTY))
        && !doc.nodes.values().any(|n| n.as_element().is_some_and(|e| e.styles.contains_key(PROPERTY)))
    {
        return false;
    }
    let mut roots = doc.roots.clone();
    for component in doc.components.values() {
        roots.extend(component.template_root_ids.iter().filter(|id| doc.nodes.contains_key(id)).cloned());
    }
    let page = doc.roots.first().filter(|id| doc.is_page_node(id)).cloned();
    let env = Env { viewport: sheet_render::page_box(doc, &page) };
    let (styled, sizes) = if rules().any(|r| r.conditions.iter().any(|c| matches!(c, Condition::Container { .. }))) {
        // Measuring a guest's CSS must not load arbitrary URLs or local paths.
        let assets = images.map(|images| images.asset_source()).unwrap_or_else(|| std::sync::Arc::new(|_| None));
        let images = sheet_render::Images::embedded(assets);
        let (tree, layout) = sheet_render::lay_out_roots(doc, &roots, env.viewport, &images);
        let sizes = sheet_render::container_sizes(&tree, &layout);
        (tree, sizes)
    } else {
        (StyledTree::build(doc, &roots, env), Default::default())
    };
    let active: HashSet<_> = styled.by_id.iter().filter(|(_, at)| styled.nodes[**at].style.material().is_some())
        .map(|(id, _)| id.clone()).collect();
    let inspections = StyledTree::inspect_roots(doc, &roots, env, &active, &sizes, Default::default());
    // Keep an author's own data attributes and selectors intact.
    let mut attribute = String::from("data-ui-surface");
    while doc.nodes.values().any(|n| n.as_element().is_some_and(|e| e.attributes.contains_key(attribute.as_str()))) {
        attribute.push('-');
    }
    let surface = attribute.as_str();
    let mut fallback = Fallbacks::default();
    for (_, node) in doc.nodes.iter_mut() {
        if let Node::Element(e) = node { e.styles.remove(PROPERTY); }
    }
    for node in &styled.nodes {
        let Some(fx) = &node.style.effects else { continue };
        let Some(material) = fx.material else { continue };
        let Some(id) = node.node_id() else { continue };
        let Some(info) = inspections.get(id) else { continue };
        let Some(Node::Element(e)) = doc.nodes.get_mut(id) else { continue };
        let conditions = source(info, PROPERTY).and_then(|(sheet, key)| doc.stylesheets.get(&sheet)?.rules.get(&key))
            .map(|r| r.conditions.clone()).unwrap_or_default();
        let mut paints = BTreeMap::<Option<Source>, Props>::new();
        let mut put = |key: &str, from: &str, mut value: String| {
            let declaration = info.sources.get(from).map(|s| &s.declaration);
            if declaration.is_some_and(|d| d.important) { value.push_str(" !important"); }
            let rule = source(info, from);
            if declaration.is_some() && rule.is_none() {
                e.styles.insert(key.into(), value);
            } else {
                paints.entry(rule).or_default().insert(key.into(), value);
            }
        };
        if let Some(tint) = node.style.box_color() { put(TINT, TINT, tint.to_hex()); }
        let from = if info.sources.contains_key(FILTER) { FILTER } else { WEBKIT };
        let filter = fx.backdrop_css();
        put(FILTER, from, filter.clone());
        put(WEBKIT, from, filter);
        if material.kind.glass() && !info.sources.contains_key(RIM) && fx.shadows.is_empty() {
            put(RIM, RIM, "inset 0 1px 0 #ffffff80,inset 0 -1px 3px #00000021".into());
        }
        if !paints.is_empty() {
            let names = paints.into_iter().map(|(from, paint)| fallback.add(&doc.stylesheets, surface, from, conditions.clone(), paint)).collect::<Vec<_>>();
            e.attributes.insert(surface.into(), names.join(" "));
        }
    }
    fallback.install(doc);
    // Component writers spread instance edits over the exported template.
    for instance in doc.instances.values_mut() {
        for (id, value) in &mut instance.overrides {
            let (Override::Attributes { properties, .. } | Override::CustomProperties { properties }) = value else { continue };
            let material = properties.remove(PROPERTY).is_some();
            let Some(e) = doc.nodes.get(id).and_then(Node::as_element) else { continue };
            if !material && !active.contains(id) { continue; }
            if material || properties.contains_key(TINT) || properties.contains_key("background") {
                properties.insert(TINT.into(), e.styles.get(TINT).cloned());
            }
            if material || properties.contains_key(FILTER) || properties.contains_key(WEBKIT) {
                for key in [FILTER, WEBKIT] { properties.insert(key.into(), e.styles.get(key).cloned()); }
            }
            // Removing a template fill or filter can expose a preset again.
            // Copy the live qualifier too, including an explicit removal.
            let template = instance.bindings.get(id).and_then(|id| doc.nodes.get(id)).and_then(Node::as_element);
            if e.attributes.get(surface) != template.and_then(|e| e.attributes.get(surface)) {
                let properties = std::mem::take(properties);
                let mut attributes = match value {
                    Override::Attributes { attributes, .. } => std::mem::take(attributes),
                    _ => BTreeMap::new(),
                };
                attributes.insert(surface.into(), e.attributes.get(surface).cloned());
                *value = Override::Attributes { attributes, properties };
            }
        }
    }
    true
}
