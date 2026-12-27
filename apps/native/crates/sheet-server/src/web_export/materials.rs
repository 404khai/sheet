//! Portable material fallbacks for Play and code export. Only the projected
//! copy changes. Defaults must lose to authored hover, media and other rules.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use sheet_css::{ComputedStyle, Env, StyledTree, cascade::{Inspection, Origin, VariableScopes, split_important, substitute}};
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

/// Keep the material's cascade independent from the cascade of the properties
/// it supplies. A later `none` resets these variables, revealing the original
/// fill and filter via var() fallbacks.
struct Variables {
    tint: String,
    filter: String,
    rim: String,
}

impl Variables {
    fn new(doc: &Document) -> Self {
        let mut prefix = String::from("--ui-surface");
        let taken = |prefix: &str| doc.nodes.values().filter_map(Node::as_element).map(|e| &e.styles)
            .chain(doc.stylesheets.values().flat_map(|s| s.rules.values().map(|r| &r.declarations)))
            .any(|props| props.keys().any(|k| k.starts_with(prefix)));
        while taken(&prefix) { prefix.push('-'); }
        Self { tint: format!("{prefix}-tint"), filter: format!("{prefix}-filter"), rim: format!("{prefix}-rim") }
    }

    fn keys(&self) -> [&str; 3] { [&self.tint, &self.filter, &self.rim] }

    fn values(&self, style: Option<&ComputedStyle>, important: bool) -> Props {
        let mut values = self.keys().map(|k| (k.into(), String::from("initial")));
        if let Some(style) = style && let Some(fx) = &style.effects && let Some(m) = fx.material {
            values[0].1 = style.box_color().map_or_else(|| "transparent".into(), |c| c.to_hex());
            values[1].1 = fx.backdrop_css();
            values[2].1 = if m.kind.glass() { "inset 0 1px 0 #ffffff80,inset 0 -1px 3px #00000021" } else { "none" }.into();
        }
        if important { for (_, v) in &mut values { v.push_str(" !important"); } }
        values.into()
    }

    // Bind fills and filters supplied in the very same rule, even when it
    // doesn't match any box yet. Leave background images and shadows alone.
    fn translate(&self, rule: &mut StyleRule, env: Env) -> bool {
        let Some(raw) = rule.declarations.get(PROPERTY) else { return false };
        let (material, important) = split_important(raw);
        let style = rule_paint(rule, env, None);
        let props = &mut rule.declarations;
        props.remove(PROPERTY);
        props.extend(self.values(Some(&style), important));
        if style.material().is_none() && !material.contains("var(") && !material.eq_ignore_ascii_case("inherit") {
            // A reset must still win in the cascade, but supplies no paint.
            return false;
        }
        if let Some(value) = props.get(TINT) {
            props.insert(TINT.into(), binding(&self.tint, value));
        } else if let Some(raw) = props.get("background") {
            let (background, important) = split_important(raw);
            let expanded = sheet_css::shorthand::expand("background", &background);
            if let Some((_, mut color)) = expanded.into_iter().find(|(k, _)| k == TINT) {
                if important { color.push_str(" !important"); }
                props.insert(TINT.into(), binding(&self.tint, &color));
            }
        }
        if let Some(value) = props.get(FILTER).or_else(|| props.get(WEBKIT)) {
            let value = binding(&self.filter, value);
            props.insert(FILTER.into(), value.clone());
            props.insert(WEBKIT.into(), value);
        }
        true
    }

    fn bindings(&self) -> Props {
        let filter = format!("var({},none)", self.filter);
        [
            (FILTER.into(), filter.clone()), (WEBKIT.into(), filter),
            (TINT.into(), format!("var({},transparent)", self.tint)),
            (RIM.into(), format!("var({},none)", self.rim)),
        ].into()
    }
}

/// Rules that don't currently apply still need the panel's own tint,
/// backdrop functions and locally scoped variables when they do apply.
fn alternatives(doc: &Document, tree: &StyledTree) -> HashMap<String, Vec<Source>> {
    let rules = doc.stylesheets.values().flat_map(|sheet| sheet.rules.values().filter_map(|rule| {
        rule.declarations.get(PROPERTY)?;
        let uses_vars = [PROPERTY, TINT, "background", FILTER, WEBKIT].iter()
            .any(|&key| rule.declarations.get(key).is_some_and(|v| v.contains("var(")));
        let selectors = sheet_css::selector::parse_list(&rule.selector)?;
        Some(((sheet.id.clone(), rule.id.clone()), selectors, uses_vars))
    })).collect::<Vec<_>>();
    let mut result = HashMap::<String, Vec<Source>>::new();
    if rules.is_empty() { return result; }
    let index = doc.index();
    let has_vars = rules.iter().any(|(_, _, uses_vars)| *uses_vars);
    for node in &tree.nodes {
        let Some(id) = node.node_id().filter(|_| node.tag().is_some()) else { continue };
        let custom = node.style.background_color.is_visible() || node.style.has_backdrop()
            || doc.element(id).is_some_and(|e| [TINT, "background", FILTER, WEBKIT].iter().any(|&k| e.styles.contains_key(k)));
        if !custom && !has_vars { continue; }
        for (source, selectors, uses_vars) in &rules {
            if (custom || *uses_vars) && sheet_css::rules::preview_matches_element(doc, &index, selectors, id) {
                result.entry(id.to_owned()).or_default().push(source.clone());
            }
        }
    }
    result
}

type Scope = Rc<HashMap<String, Rc<str>>>;

/// Calculate just the paint a material declaration supplies. Use the same
/// shorthand expansion, units, tint and preset calculation as the canvas.
fn rule_paint(rule: &StyleRule, env: Env, context: Option<(&Inspection, &Scope)>) -> ComputedStyle {
    let mut props = BTreeMap::new();
    let mut variables = Scope::default();
    if let Some((info, scope)) = context {
        variables.clone_from(scope);
        for key in [TINT, FILTER, WEBKIT, "font-size", "color"] {
            if let Some(value) = info.declared.get(key) { props.insert(key.to_owned(), split_important(value).0); }
        }
    }
    for (name, value) in &rule.declarations {
        if name.starts_with("--") { Rc::make_mut(&mut variables).insert(name.to_string(), split_important(value).0.into()); }
    }
    for key in ["color", "font-size", "background", TINT, WEBKIT, FILTER, PROPERTY] {
        let Some(raw) = rule.declarations.get(key) else { continue };
        let (raw, _) = split_important(raw);
        let Some(value) = substitute(&raw, &variables, 0) else { continue };
        sheet_css::shorthand::expand_into(key, &value, |k, v| { props.insert(k.to_owned(), v.to_owned()); });
    }
    sheet_css::style::compute(&props, &ComputedStyle::root(), 16., env.viewport)
}

fn binding(var: &str, value: &str) -> String {
    let (original, important) = split_important(value);
    let mut value = format!("var({var},{original})");
    if important { value.push_str(" !important"); }
    value
}

/// Share one rule across boxes with the same paint, source and conditions.
/// A :where() qualifier adds no specificity. An authored fill or filter is
/// adjusted immediately after its source, so later responsive rules still win.
#[derive(Default)]
struct Fallbacks {
    names: HashMap<(Option<Source>, Props), String>,
    rules: BTreeMap<Option<Source>, Vec<StyleRule>>,
}

impl Fallbacks {
    fn add(&mut self, sheets: &HashMap<String, StyleSheet>, surface: &str, from: Option<Source>, paint: Props) -> String {
        let key = (from.clone(), paint.clone());
        if let Some(name) = self.names.get(&key) { return name.clone(); }
        let name = format!("s{}", self.names.len());
        self.names.insert(key, name.clone());
        let marker = format!(":where([{surface}~=\"{name}\"])");
        let rule = from.as_ref().and_then(|(sheet, id)| sheets.get(sheet)?.rules.get(id));
        let selector = if let Some(rule) = rule {
            sheet_css::tokens::split_top(&rule.selector, ',').into_iter()
                .map(|part| format!("{}{marker}", part.trim())).collect::<Vec<_>>().join(",")
        } else { marker };
        let conditions = rule.map(|r| r.conditions.clone()).unwrap_or_default();
        let id = sheet_model::new_id("rule");
        self.rules.entry(from).or_default().push(StyleRule { id, selector, declarations: paint, conditions, order: 0. });
        name
    }

    fn install(mut self, doc: &mut Document, surface: &str, vars: &Variables, env: Env) {
        // Material values cascade at their authored specificity. The browser
        // selects the right value even for rules that don't match at export.
        let mut defaults = Vec::new();
        let mut add = |selector: String, conditions, declarations| {
            let id = sheet_model::new_id("rule");
            defaults.push(StyleRule { id, selector, declarations, conditions, order: 0. });
        };
        // Custom properties inherit, while -sheet-material does not.
        add(format!(":where([{surface}])"), Vec::new(), vars.values(None, false));
        for sheet in doc.stylesheets.values_mut() {
            let ids: Vec<_> = sheet.ordered_rules().iter().map(|r| r.id.clone()).collect();
            sheet.rule_order.clear();
            for id in ids {
                if let Some(rule) = sheet.rules.get_mut(&id) && vars.translate(rule, env)
                    && !rule.conditions.iter().any(|c| matches!(c, Condition::Keyframes { .. }))
                {
                    add(format!(":where({})", rule.selector), rule.conditions.clone(), vars.bindings());
                }
                sheet.rule_order.push(id.clone());
                if let Some(extra) = self.rules.remove(&Some((sheet.id.clone(), id))) {
                    for rule in extra {
                        sheet.rule_order.push(rule.id.clone());
                        sheet.rules.insert(rule.id.clone(), rule);
                    }
                }
            }
        }
        defaults.extend(self.rules.remove(&None).unwrap_or_default());
        let id = sheet_model::new_id("sheet");
        let rule_order = defaults.iter().map(|r| r.id.clone()).collect();
        let rules = defaults.into_iter().map(|r| (r.id.clone(), r)).collect();
        doc.stylesheet_order.insert(0, id.clone());
        doc.stylesheets.insert(id.clone(), StyleSheet { id, name: "Material defaults".into(), order: 0., rules, rule_order });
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
    let alternatives = alternatives(doc, &styled);
    let affected: HashSet<_> = styled.by_id.iter().filter(|(id, at)| styled.nodes[**at].style.material().is_some() || alternatives.contains_key(*id))
        .map(|(id, _)| id.clone()).collect();
    let mut scopes = VariableScopes::default();
    let inspections = StyledTree::inspect_roots(doc, &roots, env, &affected, &sizes, Default::default(), Some(&mut scopes));
    // Keep an author's own data attributes and selectors intact.
    let mut attribute = String::from("data-ui-surface");
    while doc.nodes.values().any(|n| n.as_element().is_some_and(|e| e.attributes.contains_key(attribute.as_str()))) {
        attribute.push('-');
    }
    let surface = attribute.as_str();
    let vars = Variables::new(doc);
    let mut fallback = Fallbacks::default();
    for (_, node) in doc.nodes.iter_mut() {
        let Node::Element(e) = node else { continue };
        let inline = e.styles.remove(PROPERTY);
        let style = styled.by_id.get(&e.id).map(|&i| styled.nodes[i].style.as_ref());
        if let Some(value) = &inline {
            e.styles.extend(vars.values(style, split_important(value).1));
        }
        let Some(info) = inspections.get(&e.id) else { continue };
        let mut paints = BTreeMap::<Option<Source>, Props>::new();
        let current = source(info, PROPERTY);
        if let Some(candidates) = alternatives.get(&e.id) && let Some(scope) = scopes.get(&e.id) {
            for candidate in candidates {
                if Some(candidate) == current.as_ref() { continue; }
                let (sheet, id) = candidate;
                let rule = &doc.stylesheets[sheet].rules[id];
                let projected = rule_paint(rule, env, Some((info, scope)));
                let important = split_important(&rule.declarations[PROPERTY]).1;
                paints.insert(Some(candidate.clone()), vars.values(Some(&projected), important));
            }
        }
        if let Some(rule) = current {
            // The measured instance may use inherited variables or a custom
            // fill/filter from another rule. Keep the material's conditions.
            let important = info.sources[PROPERTY].declaration.important;
            paints.insert(Some(rule), vars.values(style, important));
        } else if inline.is_some() {
            paints.insert(None, vars.bindings());
        }
        // Project an existing paint at its own position in the cascade.
        // Another state can replace it or turn off the material entirely.
        let mut bind = |key: &str, from: &str, var: &str| {
            let Some(value) = info.declared.get(from) else { return };
            let value = binding(var, value);
            if let Some(rule) = source(info, from) {
                paints.entry(Some(rule)).or_default().insert(key.into(), value);
            } else {
                e.styles.insert(key.into(), value);
            }
        };
        bind(TINT, TINT, &vars.tint);
        let from = if info.sources.contains_key(FILTER) { FILTER } else { WEBKIT };
        bind(FILTER, from, &vars.filter);
        bind(WEBKIT, from, &vars.filter);
        let names = paints.into_iter().map(|(from, paint)| fallback.add(&doc.stylesheets, surface, from, paint)).collect::<Vec<_>>();
        e.attributes.insert(surface.into(), names.join(" "));
    }
    fallback.install(doc, surface, &vars, env);
    project_instances(doc, surface, &vars);
    true
}

/// React writes the template once. Carry only the material-related differences
/// to each usage, including differences caused solely by an ancestor selector.
fn project_instances(doc: &mut Document, surface: &str, vars: &Variables) {
    for instance in doc.instances.values_mut() {
        for (id, template) in &instance.bindings {
            let Some(live) = doc.nodes.get(id).and_then(Node::as_element) else { continue };
            let template = doc.nodes.get(template).and_then(Node::as_element);
            let qualifier = live.attributes.get(surface);
            let changed = qualifier != template.and_then(|e| e.attributes.get(surface));
            let relevant = changed || qualifier.is_some() || live.styles.contains_key(vars.tint.as_str())
                || template.is_some_and(|e| e.styles.contains_key(vars.tint.as_str()));
            if !relevant && !instance.overrides.contains_key(id) { continue; }

            let mut edits = BTreeMap::new();
            if relevant {
                for key in vars.keys().into_iter().chain([TINT, FILTER, WEBKIT]) {
                    let value = live.styles.get(key);
                    if value != template.and_then(|e| e.styles.get(key)) {
                        edits.insert(key.to_owned(), value.cloned());
                    }
                }
            }
            if !changed && edits.is_empty() && !instance.overrides.contains_key(id) { continue; }
            let value = instance.overrides.entry(id.clone()).or_insert_with(|| Override::CustomProperties { properties: BTreeMap::new() });
            let (Override::Attributes { properties, .. } | Override::CustomProperties { properties }) = value else { continue };
            properties.remove(PROPERTY);
            if relevant {
                // An authored override may equal the template after projection.
                for key in [TINT, FILTER, WEBKIT] {
                    if let Some(value) = properties.get_mut(key) { *value = live.styles.get(key).cloned(); }
                }
                properties.extend(edits);
            }
            if changed {
                let properties = std::mem::take(properties);
                let mut attributes = match value {
                    Override::Attributes { attributes, .. } => std::mem::take(attributes),
                    _ => BTreeMap::new(),
                };
                attributes.insert(surface.into(), qualifier.cloned());
                *value = Override::Attributes { attributes, properties };
            }
        }
    }
}
