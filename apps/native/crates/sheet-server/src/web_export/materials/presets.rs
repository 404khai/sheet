//! A material token can change in a media query, on hover, or on an ancestor.
//! Give each definition its matching tint, filter and rim in the same CSS
//! declaration block. The browser then chooses them with the token's own
//! cascade, including inline overrides and inheritance.

use super::*;
use crate::web_export::projection::selectors_can_change;
use sheet_css::rules::{preview_matches_element, preview_matches_scope};
use sheet_css::selector::{Selector, parse_list};
use sheet_css::tokens::{function, split_once_top, split_ws};

#[derive(Clone, Eq, Hash, PartialEq)]
struct PresetUse {
    name: String,
    tone: String,
    // Two consumers of a token may have different authored fills or blurs.
    inputs: Inputs,
}

// A token defined inline can only affect the declaring node and its
// descendants. Keep distinct tints off unrelated panels using the same name.
#[derive(Default)]
struct Consumers {
    general: bool,
    nodes: HashSet<String>,
}

impl Consumers {
    fn include_ancestors(&mut self, doc: &Document) {
        if self.general { return; }
        for id in std::mem::take(&mut self.nodes) {
            let mut at = Some(id.as_str());
            while let Some(node) = at {
                if !self.nodes.insert(node.into()) { break; }
                at = doc.nodes.get(node).and_then(Node::parent_id);
            }
        }
    }
}

struct Definition<'a> {
    sheet: &'a str,
    rule: &'a str,
    value: &'a str,
    // Unknown, dynamic and root selectors can supply any consumer.
    selectors: Option<Rc<[Selector]>>,
}

fn definitions<'a>(doc: &'a Document, index: &sheet_model::Index, prefix: &str, react: bool) -> HashMap<&'a str, Vec<Definition<'a>>> {
    let dynamic = selectors_can_change(doc, react);
    let mut result = HashMap::<&str, Vec<_>>::new();
    for sheet in doc.stylesheets.values() {
        for rule in sheet.rules.values() {
            let mut local = rule.declarations.iter().filter(|(k, _)| k.starts_with("--") && !k.starts_with(prefix)).peekable();
            if local.peek().is_none() { continue; }
            let selectors = if dynamic { None } else {
                parse_list(&rule.selector).filter(|s| !preview_matches_scope(doc, index, s)).map(Rc::from)
            };
            for (key, value) in local {
                result.entry(key.as_str()).or_default().push(Definition {
                    sheet: &sheet.id, rule: &rule.id, value, selectors: selectors.clone(),
                });
            }
        }
    }
    result
}

pub(super) struct Presets<'a> {
    vars: &'a Variables,
    env: Env,
    uses: HashMap<PresetUse, usize>,
    pending: Vec<PresetUse>,
    consumers: HashMap<Inputs, Consumers>,
}

impl<'a> Presets<'a> {
    pub fn new(vars: &'a Variables, env: Env) -> Self {
        Self { vars, env, uses: HashMap::new(), pending: Vec::new(), consumers: HashMap::new() }
    }

    pub fn values(&mut self, raw: &str, inputs: &Inputs, measured: Option<&ComputedStyle>, node: Option<&str>) -> Props {
        let (value, important) = split_important(raw);
        if value.contains("var(") {
            let targets = self.consumers.entry(inputs.clone()).or_default();
            if let Some(id) = node { targets.nodes.insert(id.into()); }
            else { targets.general = true; }
        }
        let values = self.resolve(&value, inputs, measured, 0);
        self.vars.assign(values, important)
    }

    fn keys(&self, index: usize) -> Variables {
        Variables::named(format!("{}-{index}", self.vars.prefix))
    }

    fn resolve(&mut self, value: &str, inputs: &Inputs, measured: Option<&ComputedStyle>, depth: u8) -> [String; 3] {
        if depth > 16 { return paint(None); }
        if let Some((name, fallback, tone)) = reference(value) {
            let usage = PresetUse { name: name.into(), tone: tone.into(), inputs: inputs.clone() };
            let index = *self.uses.entry(usage.clone()).or_insert_with(|| {
                self.pending.push(usage);
                self.pending.len() - 1
            });
            let fallback = fallback.map(|v| self.resolve(&with_tone(v, tone), inputs, None, depth + 1));
            let keys = self.keys(index);
            let names = keys.keys();
            return std::array::from_fn(|i| match &fallback {
                Some(defaults) => format!("var({},{})", names[i], defaults[i]),
                None => format!("var({})", names[i]),
            });
        }
        if let Some(style) = measured { return paint(Some(style)); }
        let mut props = inputs.clone();
        props.insert(PROPERTY.into(), value.into());
        let style = sheet_css::style::compute(&props, &ComputedStyle::root(), 16., self.env.viewport);
        paint(Some(&style))
    }

    /// Return the authored names that need the same inline priority handling
    /// as their generated paint when React writes an instance.
    pub fn install(mut self, doc: &mut Document, react: bool) -> HashSet<String> {
        if self.pending.is_empty() { return HashSet::new(); }
        let mut consumers = std::mem::take(&mut self.consumers);
        for targets in consumers.values_mut() { targets.include_ancestors(doc); }
        let index = doc.index();
        let definitions = definitions(doc, &index, &self.vars.prefix, react);
        let mut tokens = HashSet::new();
        let mut inline = HashMap::<String, Props>::new();
        let mut rules = HashMap::<Source, Props>::new();
        // Aliases can enqueue more names. Each (name, tone, paint) is visited
        // once, so even cyclic definitions stay bounded.
        let mut i = 0;
        while let Some(usage) = self.pending.get(i).cloned() {
            let keys = self.keys(i);
            i += 1;
            let Some(targets) = consumers.get(&usage.inputs) else { continue };
            tokens.insert(usage.name.clone());
            let mut cache = HashMap::<String, Props>::new();
            let mut project = |raw: &str| {
                if let Some(props) = cache.get(raw) { return props.clone(); }
                let (value, important) = split_important(raw);
                let result = match value.to_ascii_lowercase().as_str() {
                    "inherit" | "unset" | "initial" | "revert" | "revert-layer" => std::array::from_fn(|_| value.clone()),
                    // "none" is a defined token. It must not select a var() fallback.
                    "none" => [
                        usage.inputs.get(TINT).cloned().unwrap_or_else(|| "transparent".into()),
                        usage.inputs.get(FILTER).or_else(|| usage.inputs.get(WEBKIT)).cloned().unwrap_or_else(|| "none".into()),
                        "none".into(),
                    ],
                    _ => self.resolve(&with_tone(&value, &usage.tone), &usage.inputs, None, 0),
                };
                let props = keys.assign(result, important);
                cache.insert(raw.into(), props.clone());
                props
            };
            let mut add_inline = |e: &sheet_model::ElementNode| {
                if let Some(raw) = e.styles.get(usage.name.as_str()) {
                    inline.entry(e.id.clone()).or_default().extend(project(raw));
                }
            };
            if targets.general {
                for e in doc.nodes.values().filter_map(Node::as_element) { add_inline(e); }
            } else {
                for id in &targets.nodes {
                    if let Some(e) = doc.element(id) { add_inline(e); }
                }
            }
            for def in definitions.get(usage.name.as_str()).into_iter().flatten() {
                if !targets.general && let Some(selectors) = &def.selectors
                    && !targets.nodes.iter().any(|id| preview_matches_element(doc, &index, selectors, id)) { continue; }
                rules.entry((def.sheet.to_owned(), def.rule.to_owned())).or_default().extend(project(def.value));
            }
        }
        for (id, extra) in inline {
            if let Some(Node::Element(e)) = doc.nodes.get_mut(&id) { e.styles.extend(extra); }
        }
        for ((sheet, id), extra) in rules {
            if let Some(rule) = doc.stylesheets.get_mut(&sheet).and_then(|s| s.rules.get_mut(&id)) {
                rule.declarations.extend(extra);
            }
        }
        tokens
    }
}

fn with_tone(value: &str, tone: &str) -> String {
    if tone.is_empty() { value.into() } else { format!("{value} {tone}") }
}

fn reference(value: &str) -> Option<(&str, Option<&str>, &str)> {
    if !value.starts_with("var(") { return None; }
    let words = split_ws(value);
    let tone = match words.as_slice() {
        [_] => "",
        [_, tone] if tone.eq_ignore_ascii_case("light") || tone.eq_ignore_ascii_case("dark") => *tone,
        _ => return None,
    };
    let (_, args) = function(words[0])?;
    let (name, fallback) = split_once_top(args, ',').map_or((args, None), |(n, v)| (n, Some(v.trim())));
    Some((name.trim(), fallback, tone))
}
