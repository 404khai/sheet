//! A material token can change in a media query, on hover, or on an ancestor.
//! Give each definition its matching tint, filter and rim in the same CSS
//! declaration block. The browser then chooses them with the token's own
//! cascade, including inline overrides and inheritance.

use super::*;
use sheet_css::tokens::{function, split_once_top, split_ws};
use std::collections::BTreeSet;

#[derive(Clone, Eq, Hash, PartialEq)]
struct PresetUse {
    name: String,
    tone: String,
    // Two consumers of a token may have different authored fills or blurs.
    inputs: Inputs,
}

pub(super) struct Presets<'a> {
    vars: &'a Variables,
    env: Env,
    uses: HashMap<PresetUse, usize>,
    pending: Vec<PresetUse>,
}

impl<'a> Presets<'a> {
    pub fn new(vars: &'a Variables, env: Env) -> Self {
        Self { vars, env, uses: HashMap::new(), pending: Vec::new() }
    }

    pub fn values(&mut self, raw: &str, inputs: &Inputs, measured: Option<&ComputedStyle>) -> Props {
        let (value, important) = split_important(raw);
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
    pub fn install(mut self, doc: &mut Document) -> HashSet<String> {
        if self.pending.is_empty() { return HashSet::new(); }
        let mut definitions = HashMap::<String, BTreeSet<String>>::new();
        for props in doc.nodes.values().filter_map(Node::as_element).map(|e| &e.styles)
            .chain(doc.stylesheets.values().flat_map(|s| s.rules.values().map(|r| &r.declarations)))
        {
            for (key, value) in props {
                if key.starts_with("--") && !key.starts_with(&self.vars.prefix) {
                    definitions.entry(key.to_string()).or_default().insert(value.clone());
                }
            }
        }
        // Aliases can enqueue more names. Each (name, tone, paint) is visited
        // once, so even cyclic definitions stay bounded.
        let mut additions = HashMap::<String, HashMap<String, Props>>::new();
        let mut i = 0;
        while let Some(usage) = self.pending.get(i).cloned() {
            let keys = self.keys(i);
            i += 1;
            let Some(values) = definitions.get(&usage.name) else { continue };
            let target = additions.entry(usage.name).or_default();
            for raw in values {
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
                target.entry(raw.clone()).or_default().extend(keys.assign(result, important));
            }
        }
        let append = |props: &mut Props| {
            let extra: Props = props.iter().filter_map(|(name, raw)| additions.get(name.as_str())?.get(raw))
                .flat_map(|more| more.iter().map(|(k, v)| (k.clone(), v.clone()))).collect();
            props.extend(extra);
        };
        for (_, node) in doc.nodes.iter_mut() {
            if let Node::Element(e) = node { append(&mut e.styles); }
        }
        for rule in doc.stylesheets.values_mut().flat_map(|s| s.rules.values_mut()) { append(&mut rule.declarations); }
        additions.into_keys().collect()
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
