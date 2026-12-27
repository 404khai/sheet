//! Portable material fallbacks for Play and code export. Only the projected
//! copy changes. Defaults must lose to authored hover, media and other rules.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use sheet_css::{ComputedStyle, Env, StyledTree, cascade::{Inspection, Origin, VariableScopes, split_important, substitute}};
use sheet_model::{Condition, Document, Node, Override, Props, StyleRule, StyleSheet, material::{Material, PROPERTY}};

mod presets;
mod priority;
use presets::Presets;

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
    prefix: String,
    tint: String,
    filter: String,
    rim: String,
}

impl Variables {
    fn new(doc: &Document) -> Self {
        let mut prefix = String::from("--ui-surface");
        // A missing token may be intentional. Defining it on an ancestor
        // would replace a descendant's authored var() fallback.
        let taken = |prefix: &str| doc.nodes.values().filter_map(Node::as_element).flat_map(|e| [&e.styles, &e.attributes])
            .chain(doc.stylesheets.values().flat_map(|s| s.rules.values().map(|r| &r.declarations)))
            .any(|props| props.iter().any(|(k, v)| k.starts_with(prefix) || v.contains(prefix)));
        let mut suffix = 0;
        while taken(&prefix) {
            suffix += 1;
            prefix = format!("--ui-surface-{suffix}");
        }
        Self::named(prefix)
    }

    fn named(prefix: String) -> Self {
        Self { tint: format!("{prefix}-tint"), filter: format!("{prefix}-filter"), rim: format!("{prefix}-rim"), prefix }
    }

    fn keys(&self) -> [&str; 3] { [&self.tint, &self.filter, &self.rim] }

    fn values(&self, style: Option<&ComputedStyle>, important: bool) -> Props {
        self.assign(paint(style), important)
    }

    fn assign(&self, values: [String; 3], important: bool) -> Props {
        self.keys().into_iter().zip(values).map(|(key, mut v)| {
            if important { v.push_str(" !important"); }
            (key.into(), v)
        }).collect()
    }

    // Bind fills and filters supplied in the very same rule, even when it
    // doesn't match any box yet. Leave background images and shadows alone.
    fn translate(&self, rule: &mut StyleRule, presets: &mut Presets) -> bool {
        let Some(raw) = rule.declarations.get(PROPERTY) else { return false };
        let material = split_important(raw).0;
        // The qualified rules carry each matching box's own paint. Keep one
        // general binding for a selector that becomes active later.
        let inputs = if material.contains("var(") { Inputs::new() } else { paint_inputs(Some(rule), None) };
        let values = presets.values(raw, &inputs, None, None);
        let props = &mut rule.declarations;
        props.remove(PROPERTY);
        props.extend(values);
        if !supplies_paint(&material) {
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

fn supplies_paint(value: &str) -> bool {
    Material::parse(value).is_some() || value.contains("var(") || value.eq_ignore_ascii_case("inherit")
}

fn paint(style: Option<&ComputedStyle>) -> [String; 3] {
    if let Some(style) = style && let Some(fx) = &style.effects && let Some(m) = fx.material {
        return [
            style.box_color().map_or_else(|| "transparent".into(), |c| c.to_hex()),
            fx.backdrop_css(),
            if m.kind.glass() { "inset 0 1px 0 #ffffff80,inset 0 -1px 3px #00000021" } else { "none" }.into(),
        ];
    }
    std::array::from_fn(|_| "initial".into())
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
type Inputs = BTreeMap<String, String>;

/// Calculate just the paint a material declaration supplies. Use the same
/// shorthand expansion, units, tint and preset calculation as the canvas.
fn paint_inputs(rule: Option<&StyleRule>, context: Option<(&Inspection, &Scope)>) -> Inputs {
    let mut props = BTreeMap::new();
    let mut variables = Scope::default();
    if let Some((info, scope)) = context {
        variables.clone_from(scope);
        for key in [TINT, FILTER, WEBKIT, "font-size", "color"] {
            if let Some(value) = info.declared.get(key) { props.insert(key.to_owned(), split_important(value).0); }
        }
    }
    let Some(rule) = rule else { return props };
    let overridden = |key: &str, important: bool| context.is_some_and(|(info, _)| {
        info.sources.get(key).is_some_and(|s| {
            let d = &s.declaration;
            (d.important && !important) || (d.important == important && !matches!(d.origin, Origin::Rule { .. }))
        })
    });
    for (name, value) in &rule.declarations {
        if !name.starts_with("--") { continue; }
        let (value, important) = split_important(value);
        if !overridden(name, important) { Rc::make_mut(&mut variables).insert(name.to_string(), value.into()); }
    }
    for key in ["color", "font-size", "background", TINT, WEBKIT, FILTER] {
        let Some(raw) = rule.declarations.get(key) else { continue };
        let (raw, important) = split_important(raw);
        let Some(value) = substitute(&raw, &variables, 0) else { continue };
        sheet_css::shorthand::expand_into(key, &value, |k, v| {
            if !overridden(k, important) { props.insert(k.to_owned(), v.to_owned()); }
        });
    }
    props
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

    fn install(mut self, doc: &mut Document, surface: &str, vars: &Variables, presets: &mut Presets) {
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
                if let Some(rule) = sheet.rules.get_mut(&id) && vars.translate(rule, presets)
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
    project(doc, images, false)
}

pub(super) fn project(doc: &mut Document, images: Option<&sheet_render::Images>, react: bool) -> bool {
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
    let affected: HashSet<_> = styled.by_id.iter().filter(|(id, at)| styled.nodes[**at].style.material().is_some() || alternatives.contains_key(*id)
        || doc.element(id).and_then(|e| e.styles.get(PROPERTY)).is_some_and(|raw| supplies_paint(&split_important(raw).0)))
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
    let mut presets = Presets::new(&vars, env);
    let mut fallback = Fallbacks::default();
    for (_, node) in doc.nodes.iter_mut() {
        let Node::Element(e) = node else { continue };
        let inline = e.styles.remove(PROPERTY);
        let style = styled.by_id.get(&e.id).map(|&i| styled.nodes[i].style.as_ref());
        let context = inspections.get(&e.id).zip(scopes.get(&e.id));
        if let Some(value) = &inline {
            let measured = context.filter(|(info, _)| source(info, PROPERTY).is_none()).and(style);
            e.styles.extend(presets.values(value, &paint_inputs(None, context), measured, Some(&e.id)));
        }
        let Some(info) = inspections.get(&e.id) else { continue };
        let mut paints = BTreeMap::<Option<Source>, Props>::new();
        let current = source(info, PROPERTY);
        if let Some(candidates) = alternatives.get(&e.id) && let Some(scope) = scopes.get(&e.id) {
            for candidate in candidates {
                if Some(candidate) == current.as_ref() { continue; }
                let (sheet, id) = candidate;
                let rule = &doc.stylesheets[sheet].rules[id];
                let inputs = paint_inputs(Some(rule), Some((info, scope)));
                paints.insert(Some(candidate.clone()), presets.values(&rule.declarations[PROPERTY], &inputs, None, Some(&e.id)));
            }
        }
        if let Some(rule) = current {
            // The measured instance may use inherited variables or a custom
            // fill/filter from another rule. Keep the material's conditions.
            let raw = &doc.stylesheets[&rule.0].rules[&rule.1].declarations[PROPERTY];
            paints.insert(Some(rule), presets.values(raw, &paint_inputs(None, context), style, Some(&e.id)));
        }
        // A conditional !important rule can hide an inline material only at
        // the export viewport. Keep its bindings available at other widths.
        if inline.is_some() {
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
    fallback.install(doc, surface, &vars, &mut presets);
    let tokens = presets.install(doc, react);
    if react {
        priority::move_inline(doc, surface, &vars, &tokens);
        project_instances(doc, surface, &vars, &tokens);
    }
    true
}

/// React writes the template once. Carry only the material-related differences
/// to each usage, including differences caused solely by an ancestor selector.
fn project_instances(doc: &mut Document, surface: &str, vars: &Variables, tokens: &HashSet<String>) {
    for instance in doc.instances.values_mut() {
        for (id, template) in &instance.bindings {
            let Some(live) = doc.nodes.get(id).and_then(Node::as_element) else { continue };
            let template = doc.nodes.get(template).and_then(Node::as_element);
            let qualifier = live.attributes.get(surface);
            let changed = qualifier != template.and_then(|e| e.attributes.get(surface));
            // A token on a component root can supply a descendant's material
            // even when the root has no material or qualifier of its own.
            let generated = live.styles.keys().chain(template.into_iter().flat_map(|e| e.styles.keys()))
                .filter(|key| key.starts_with(&vars.prefix) || tokens.contains(key.as_str())).map(|k| k.as_str());
            let relevant = changed || qualifier.is_some() || generated.clone().next().is_some();
            if !relevant && !instance.overrides.contains_key(id) { continue; }

            let mut edits = BTreeMap::new();
            if relevant {
                for key in generated.chain([TINT, FILTER, WEBKIT]) {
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
                for (key, value) in properties.iter_mut() {
                    if matches!(key.as_str(), TINT | FILTER | WEBKIT) || tokens.contains(key.as_str()) {
                        *value = live.styles.get(key.as_str()).cloned();
                    }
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
