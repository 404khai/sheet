//! Preserve the cascade of material tokens without copying every consumer's
//! colors into every definition. Definitions select a keyword. The consuming
//! box supplies its own tint, filter and rim for each possible keyword.
//!
//! A CSS switch is guaranteed-invalid (`initial`) when selected and an empty
//! token stream otherwise. Thus `var(--choice, red)` contributes red only for
//! the selected choice. A separate switch represents a missing variable, so
//! a defined but invalid material never activates the author's var() fallback.

use super::*;
use sheet_css::tokens::{function, split_once_top, split_ws};
use std::collections::BTreeSet;

// None is missing. Invalid strings share one defined value, "none".
type Value = Option<String>;

fn keyword(value: &str) -> String {
    let value = value.split_ascii_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
    if matches!(value.as_str(), "" | "dark" | "light") || Material::parse(&value).is_some() {
        value
    } else {
        "none".into()
    }
}

struct Token {
    prefix: String,
    values: BTreeSet<Value>,
}

impl Token {
    fn choices(&self) -> impl Iterator<Item = (String, &Value)> {
        self.values.iter().enumerate().map(|(i, value)| (format!("{}-{i}", self.prefix), value))
    }
}

#[derive(Clone)]
struct Choice {
    value: Value,
    // Each named switch must be selected for this alternative.
    switches: Vec<String>,
}

impl Choice {
    fn literal(value: &str) -> Self {
        Self { value: Some(keyword(value)), switches: Vec::new() }
    }

    fn emit(&self, mut selected: Option<String>) -> String {
        for name in self.switches.iter().rev() {
            selected = Some(match selected {
                Some(value) => format!("var({name},{value})"),
                None => format!("var({name})"),
            });
        }
        selected.unwrap_or_else(|| "initial".into())
    }

    // Many substitutions can lead to the same keyword (especially "none").
    // Collapse those paths before the next word. An invalid reference anywhere
    // in the helper selects that value, so the number of paths carried forward
    // is bounded by the material vocabulary, even through nested fallbacks.
    fn merge(choices: Vec<Self>, prefix: &str, helpers: &mut Props) -> Vec<Self> {
        let mut groups = BTreeMap::<Value, Vec<Self>>::new();
        for choice in choices {
            groups.entry(choice.value.clone()).or_default().push(choice);
        }
        groups.into_iter().map(|(value, mut paths)| {
            if paths.len() == 1 { return paths.swap_remove(0); }
            let name = format!("{prefix}-c{}", helpers.len());
            helpers.insert(name.clone().into(), paths.iter().map(|c| c.emit(None)).collect::<Vec<_>>().join(" "));
            Choice { value, switches: vec![name] }
        }).collect()
    }
}

pub(super) struct Presets<'a> {
    vars: &'a Variables,
    env: Env,
    rem: f32,
    root: ComputedStyle,
    tokens: BTreeMap<String, Token>,
}

impl<'a> Presets<'a> {
    pub fn new(vars: &'a Variables, env: Env, doc: &Document, rem: f32) -> Self {
        // Follow only references in material expressions, including aliases
        // and fallbacks. Conditions stay on the original CSS rules.
        let mut definitions = HashMap::<&str, BTreeSet<&str>>::new();
        let mut pending = Vec::new();
        for props in doc.nodes.values().filter_map(Node::as_element).map(|e| &e.styles)
            .chain(doc.stylesheets.values().flat_map(|s| s.rules.values().map(|r| &r.declarations)))
        {
            for (key, value) in props {
                if key == PROPERTY {
                    pending.push(value.as_str());
                } else if key.starts_with("--") {
                    definitions.entry(key.as_str()).or_default().insert(value);
                }
            }
        }
        let mut names = BTreeSet::new();
        while let Some(expr) = pending.pop() {
            for arg in expr.split("var(").skip(1) {
                let name = arg.split([',', ')']).next().unwrap_or("").trim();
                if let Some(values) = definitions.get(name) && names.insert(name) {
                    pending.extend(values.iter().copied());
                }
            }
        }
        let tokens = names.iter().enumerate().map(|(i, name)| {
            let prefix = format!("{}-{i}", vars.prefix);
            let mut values = BTreeSet::from([None]);
            for definition in &definitions[name] {
                let value = split_important(definition).0;
                if !css_wide(&value) { values.insert(Some(definition_value(&value))); }
            }
            (name.to_string(), Token { prefix, values })
        }).collect();
        Self { vars, env, rem, root: ComputedStyle::root(), tokens }
    }

    pub fn values(&self, raw: &str, inputs: &Inputs, measured: Option<&ComputedStyle>, parent: Option<&ComputedStyle>) -> Props {
        let (value, important) = split_important(raw);
        let mut props = inputs.clone();
        let compute = |props: &Inputs| sheet_css::style::compute(props, parent.unwrap_or(&self.root), self.rem, self.env.viewport);
        if !value.contains("var(") {
            if measured.is_some() { return self.vars.values(measured, important); }
            props.insert(PROPERTY.into(), value);
            return self.vars.values(Some(&compute(&props)), important);
        }
        let mut expression = Expression { presets: self, helpers: Props::new(), cache: HashMap::new() };
        let mut values: [String; 3] = Default::default();
        for choice in expression.expand(&value, 0) {
            props.insert(PROPERTY.into(), choice.value.clone().unwrap_or_default());
            let style = compute(&props);
            for (output, mut v) in values.iter_mut().zip(paint(Some(&style))) {
                if !output.is_empty() { output.push(' '); }
                // Inside another var(), "initial" is just a token. An
                // unavailable reference releases the original paint binding.
                if v == "initial" && !choice.switches.is_empty() { v = format!("var({})", self.vars.prefix); }
                output.push_str(&choice.emit(Some(v)));
            }
        }
        let mut helpers = expression.helpers;
        if important { for value in helpers.values_mut() { value.push_str(" !important"); } }
        helpers.extend(self.vars.assign(values, important));
        helpers
    }

    pub fn defaults(&self) -> Props {
        let mut props = Props::new();
        for token in self.tokens.values() {
            for (name, value) in token.choices() {
                let default = if value.is_none() { "initial".into() } else { format!("var({},)", self.vars.prefix) };
                props.insert(name.into(), default);
            }
        }
        props
    }

    fn append(&self, props: &mut Props) {
        let mut extra = Props::new();
        for (name, raw) in props.iter() {
            let Some(token) = self.tokens.get(name.as_str()) else { continue };
            let (value, important) = split_important(raw);
            let selected = (!value.eq_ignore_ascii_case("initial")).then(|| definition_value(&value));
            for (switch, state) in token.choices() {
                let mut css = if css_wide(&value) && selected.is_some() {
                    value.clone()
                } else if selected == *state {
                    "initial".into()
                } else {
                    format!("var({},)", self.vars.prefix)
                };
                if important { css.push_str(" !important"); }
                extra.insert(switch.into(), css);
            }
        }
        props.extend(extra);
    }

    pub fn install(self, doc: &mut Document) -> HashSet<String> {
        if self.tokens.is_empty() { return HashSet::new(); }
        for (_, node) in doc.nodes.iter_mut() {
            if let Node::Element(e) = node { self.append(&mut e.styles); }
        }
        for rule in doc.stylesheets.values_mut().flat_map(|s| s.rules.values_mut()) { self.append(&mut rule.declarations); }
        self.tokens.into_keys().collect()
    }
}

fn css_wide(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "initial" | "unset" | "inherit" | "revert" | "revert-layer")
}

fn definition_value(value: &str) -> String {
    // An inherited alias may refer to a variable declared only on the box
    // using the material. Select the expression here, resolve it there.
    if value.contains("var(") { value.to_owned() } else { keyword(value) }
}

struct Expression<'a> {
    presets: &'a Presets<'a>,
    helpers: Props,
    cache: HashMap<String, Vec<Choice>>,
}

impl Expression<'_> {
    fn token(&mut self, name: &str, depth: u8) -> Vec<Choice> {
        if let Some(choices) = self.cache.get(name) { return choices.clone(); }
        let missing = Choice { value: None, switches: Vec::new() };
        let Some(token) = self.presets.tokens.get(name) else { return vec![missing] };
        // If a definition refers back to a token in progress, that reference
        // is unavailable. Reuse completed branches when several aliases meet.
        self.cache.insert(name.to_owned(), vec![missing.clone()]);
        let mut choices = Vec::new();
        for (switch, value) in token.choices() {
            let alternatives = match value {
                Some(expr) => self.expand(expr, depth + 1),
                None => vec![missing.clone()],
            };
            for mut choice in alternatives {
                choice.switches.push(switch.clone());
                choices.push(choice);
            }
        }
        let choices = Choice::merge(choices, &self.presets.vars.prefix, &mut self.helpers);
        self.cache.insert(name.to_owned(), choices.clone());
        choices
    }

    fn word(&mut self, word: &str, depth: u8) -> Vec<Choice> {
        let Some(("var", args)) = function(word).as_ref().map(|(n, v)| (n.as_str(), *v)) else {
            return vec![Choice::literal(word)];
        };
        let (name, fallback) = split_once_top(args, ',').map_or((args, None), |(n, v)| (n, Some(v.trim())));
        let mut choices = self.token(name.trim(), depth);
        if let Some(fallback) = fallback && let Some(i) = choices.iter().position(|c| c.value.is_none()) {
            let absent = choices.swap_remove(i);
            for mut choice in self.expand(fallback, depth + 1) {
                choice.switches.extend(absent.switches.iter().cloned());
                choices.push(choice);
            }
        }
        choices
    }

    fn expand(&mut self, expression: &str, depth: u8) -> Vec<Choice> {
        if depth > 16 { return vec![Choice { value: None, switches: Vec::new() }]; }
        if !expression.contains("var(") { return vec![Choice::literal(expression)]; }
        let mut result = vec![Choice::literal("")];
        for word in split_ws(expression) {
            let choices = self.word(word, depth);
            let mut combined = Vec::new();
            for left in &result {
                for right in &choices {
                    let value = left.value.as_ref().zip(right.value.as_ref()).map(|(l, r)| keyword(&format!("{l} {r}")));
                    let switches = left.switches.iter().chain(&right.switches).cloned().collect();
                    combined.push(Choice { value, switches });
                }
            }
            result = Choice::merge(combined, &self.presets.vars.prefix, &mut self.helpers);
        }
        result
    }
}
