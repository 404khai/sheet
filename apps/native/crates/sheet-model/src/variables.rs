//! Design variables (theme tokens): CSS custom properties such as `--ink: #111113`, declared
//! on `:root` rules. Reading them, and planning the operations that set, delete or rename them,
//! is shared by the editor's Variables panel and the MCP tools, so both write the same shape:
//! new variables land in an unconditioned `:root` rule, in a `theme` stylesheet made first.

use std::collections::{BTreeMap, HashSet};

use crate::ops::{NodePatch, Operation, RulePatch};
use crate::{Document, Node, StyleRule, StyleSheet, new_id};

/// The stylesheet created for variables when the design has no `:root` rule yet.
pub const THEME_STYLESHEET: &str = "theme";
pub const ROOT_SELECTOR: &str = ":root";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VariableError {
    /// Not 1–64 of `a-z A-Z 0-9 - _`, or it starts with a digit.
    BadName { name: String },
    /// Empty, longer than 500 characters, or holding `;`, `{` or `}`.
    BadValue { name: String },
    Missing { name: String },
    Exists { name: String },
    MissingMode { mode: String },
}

impl std::fmt::Display for VariableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VariableError::BadName { name } => write!(f, "\"{name}\" is not a variable name: use 1 to 64 letters, digits, - or _, starting with a letter, without the leading --. Nothing was changed."),
            VariableError::BadValue { name } => write!(f, "The value for --{name} must be 1 to 500 characters of CSS without ; {{ or }}. Nothing was changed."),
            VariableError::Missing { name } => write!(f, "This design has no variable --{name}. Nothing was changed."),
            VariableError::Exists { name } => write!(f, "This design already has a variable --{name}; pick another name. Nothing was changed."),
            VariableError::MissingMode { mode } => write!(f, "This design has no mode \"{mode}\"; listVariables shows its modes. Nothing was changed."),
        }
    }
}

impl std::error::Error for VariableError {}

/// Whether `name` (without `--`) is a variable name the panel and the tools accept.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 64 && chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_value(value: &str) -> bool {
    let v = value.trim();
    !v.is_empty() && v.chars().count() <= 500 && !v.contains([';', '{', '}'])
}

/// `value` with every `var(--from…)` reference pointed at `--to`; `None` when it names none.
pub fn rename_references(value: &str, from: &str, to: &str) -> Option<String> {
    let needle = format!("var(--{from}");
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    let mut hit = false;
    while let Some(at) = rest.find(&needle) {
        let after = &rest[at + needle.len()..];
        // `var(--ink)` and `var(--ink, red)` match; `var(--ink-2)` is another variable.
        let whole = after.chars().next().is_none_or(|c| c == ')' || c == ',' || c.is_whitespace());
        out.push_str(&rest[..at]);
        if whole {
            out.push_str(&format!("var(--{to}"));
            hit = true;
        } else {
            out.push_str(&needle);
        }
        rest = after;
    }
    out.push_str(rest);
    hit.then_some(out)
}

/// One rule's place: its stylesheet and id.
type RuleAt = (String, String);

impl Document {
    /// Every variable (name without `--`) and its value. A later rule in cascade order wins,
    /// and an unconditioned rule wins over an `@media`/`@supports` one.
    pub fn variables(&self) -> BTreeMap<String, String> {
        let mut plain = BTreeMap::new();
        let mut conditioned = BTreeMap::new();
        for (_, rule) in self.rules_in_order() {
            if mode_of(&rule.selector).is_some() {
                continue;
            }
            let target = if rule.conditions.is_empty() { &mut plain } else { &mut conditioned };
            for (k, v) in &rule.declarations {
                if let Some(name) = k.strip_prefix("--") {
                    target.insert(name.to_owned(), v.trim().to_owned());
                }
            }
        }
        for (k, v) in conditioned {
            plain.entry(k).or_insert(v);
        }
        plain
    }

    /// The operations that apply `changes` (name → new value, or `None` to delete): an
    /// existing variable changes where it is declared (its winning unconditioned rule), a new
    /// one lands in the last unconditioned `:root` rule, or in a new `theme` stylesheet made
    /// first when the design has none. Deleting removes every declaration of it.
    pub fn variable_ops(&self, changes: &BTreeMap<String, Option<String>>) -> Result<Vec<Operation>, VariableError> {
        let mut patches: BTreeMap<RuleAt, BTreeMap<String, Option<String>>> = BTreeMap::new();
        let mut fresh = crate::Props::new();
        let root = self.root_rule();
        for (name, value) in changes {
            if !valid_name(name) {
                return Err(VariableError::BadName { name: name.clone() });
            }
            let key = format!("--{name}");
            match value {
                Some(v) => {
                    if !valid_value(v) {
                        return Err(VariableError::BadValue { name: name.clone() });
                    }
                    let v = v.trim().to_owned();
                    match self.declaring(&key, false).last().cloned().or_else(|| root.clone()) {
                        Some(at) => {
                            patches.entry(at).or_default().insert(key, Some(v));
                        }
                        None => {
                            fresh.insert(key.into(), v);
                        }
                    }
                }
                None => {
                    let all = self.declaring(&key, true);
                    if all.is_empty() {
                        return Err(VariableError::Missing { name: name.clone() });
                    }
                    for at in all {
                        patches.entry(at).or_default().insert(key.clone(), None);
                    }
                }
            }
        }
        let mut ops: Vec<Operation> = Vec::new();
        if !fresh.is_empty() {
            ops.push(Operation::StylesheetInsert { stylesheet: self.theme_sheet(fresh) });
        }
        ops.extend(patches.into_iter().map(|((sheet, id), declarations)| Operation::RulePatch {
            stylesheet_id: sheet,
            id,
            patch: RulePatch { selector: None, declarations: Some(declarations), conditions: None },
        }));
        Ok(ops)
    }

    /// The operations that rename `--from` to `--to`: every declaration moves, and every
    /// `var(--from)` in rules and in element styles points at `--to`. Nodes bound to a
    /// component instance are left alone; their template carries the change to them.
    pub fn rename_variable_ops(&self, from: &str, to: &str) -> Result<Vec<Operation>, VariableError> {
        if !valid_name(to) {
            return Err(VariableError::BadName { name: to.to_owned() });
        }
        let vars = self.variables();
        if !vars.contains_key(from) {
            return Err(VariableError::Missing { name: from.to_owned() });
        }
        if from == to {
            return Ok(Vec::new());
        }
        if vars.contains_key(to) {
            return Err(VariableError::Exists { name: to.to_owned() });
        }
        let (old_key, new_key) = (format!("--{from}"), format!("--{to}"));
        let mut ops = Vec::new();
        for (sheet, rule) in self.rules_in_order() {
            let mut d: BTreeMap<String, Option<String>> = BTreeMap::new();
            for (k, v) in &rule.declarations {
                let v2 = rename_references(v, from, to);
                if **k == *old_key {
                    d.insert(old_key.clone(), None);
                    d.insert(new_key.clone(), Some(v2.unwrap_or_else(|| v.clone())));
                } else if let Some(v2) = v2 {
                    d.insert(k.to_string(), Some(v2));
                }
            }
            if !d.is_empty() {
                ops.push(Operation::RulePatch { stylesheet_id: sheet.id.clone(), id: rule.id.clone(), patch: RulePatch { selector: None, declarations: Some(d), conditions: None } });
            }
        }
        let bound: HashSet<String> = self.bound_index().into_keys().collect();
        let mut nodes: Vec<&Node> = self.nodes.values().collect();
        nodes.sort_by(|a, b| a.id().cmp(b.id()));
        for node in nodes {
            let Node::Element(e) = node else { continue };
            if bound.contains(&e.id) {
                continue;
            }
            let styles: BTreeMap<String, Option<String>> = e.styles.iter().filter_map(|(k, v)| rename_references(v, from, to).map(|v| (k.to_string(), Some(v)))).collect();
            if !styles.is_empty() {
                ops.push(Operation::NodePatch { id: e.id.clone(), patch: NodePatch::Element { tag: None, attributes: BTreeMap::new(), styles } });
            }
        }
        Ok(ops)
    }

    /// Every rule with its stylesheet, in cascade order.
    fn rules_in_order(&self) -> Vec<(&StyleSheet, &StyleRule)> {
        self.ordered_stylesheets().into_iter().flat_map(|s| s.ordered_rules().into_iter().map(move |r| (s, r))).collect()
    }

    /// Rules declaring `key`, in cascade order; with `conditioned`, `@media` ones too.
    fn declaring(&self, key: &str, conditioned: bool) -> Vec<RuleAt> {
        self.rules_in_order()
            .into_iter()
            .filter(|(_, r)| (conditioned || (r.conditions.is_empty() && mode_of(&r.selector).is_none())) && r.declarations.contains_key(key))
            .map(|(s, r)| (s.id.clone(), r.id.clone()))
            .collect()
    }

    /// The last unconditioned `:root` rule, where new variables go.
    fn root_rule(&self) -> Option<RuleAt> {
        self.rules_in_order().into_iter().filter(|(_, r)| r.conditions.is_empty() && r.selector.trim() == ROOT_SELECTOR).map(|(s, r)| (s.id.clone(), r.id.clone())).last()
    }

    /// A `theme` stylesheet ordered before every other, holding one `:root` rule.
    fn theme_sheet(&self, declarations: crate::Props) -> StyleSheet {
        let order = self.stylesheets.values().map(|s| s.order).fold(f64::INFINITY, f64::min);
        let order = if order.is_finite() { order - 1.0 } else { 0.0 };
        let rule = StyleRule { id: new_id("rule"), selector: ROOT_SELECTOR.into(), declarations, conditions: Vec::new(), order: 0.0 };
        StyleSheet { id: new_id("stylesheet"), name: THEME_STYLESHEET.into(), order, rule_order: vec![rule.id.clone()], rules: [(rule.id.clone(), rule)].into_iter().collect() }
    }
}

/// The attribute that switches a subtree to a mode: `<main data-theme="dark">`.
pub const MODE_ATTRIBUTE: &str = "data-theme";

/// The selector of a mode's rule: `[data-theme="dark"]`.
pub fn mode_selector(mode: &str) -> String {
    format!("[{MODE_ATTRIBUTE}=\"{mode}\"]")
}

/// The mode a rule's selector declares variables for, if it is a mode rule.
pub fn mode_of(selector: &str) -> Option<&str> {
    selector.trim().strip_prefix("[data-theme=\"")?.strip_suffix("\"]").filter(|m| valid_name(m))
}

impl Document {
    /// The design's modes (such as `dark`), in cascade order.
    pub fn modes(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, rule) in self.rules_in_order() {
            if let Some(m) = rule.conditions.is_empty().then(|| mode_of(&rule.selector)).flatten()
                && !out.iter().any(|o| o == m)
            {
                out.push(m.to_owned());
            }
        }
        out
    }

    /// The variables `mode` overrides (name without `--` → value).
    pub fn mode_variables(&self, mode: &str) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (_, rule) in self.rules_in_order() {
            if rule.conditions.is_empty() && mode_of(&rule.selector) == Some(mode) {
                for (k, v) in &rule.declarations {
                    if let Some(name) = k.strip_prefix("--") {
                        out.insert(name.to_owned(), v.trim().to_owned());
                    }
                }
            }
        }
        out
    }

    /// The operations that set (or, with `None`, remove) `mode`'s values. A mode only
    /// overrides variables the design already has; its rule is made after the `:root` rule
    /// the first time, so it wins wherever `data-theme` names it.
    pub fn mode_variable_ops(&self, mode: &str, changes: &BTreeMap<String, Option<String>>) -> Result<Vec<Operation>, VariableError> {
        if !valid_name(mode) {
            return Err(VariableError::BadName { name: mode.to_owned() });
        }
        let base = self.variables();
        let existing = self.mode_rule(mode);
        let mut declarations: BTreeMap<String, Option<String>> = BTreeMap::new();
        for (name, value) in changes {
            if !valid_name(name) {
                return Err(VariableError::BadName { name: name.clone() });
            }
            match value {
                Some(v) if !valid_value(v) => return Err(VariableError::BadValue { name: name.clone() }),
                Some(_) if !base.contains_key(name) => return Err(VariableError::Missing { name: name.clone() }),
                None if !self.mode_variables(mode).contains_key(name) => return Err(VariableError::Missing { name: name.clone() }),
                v => {
                    declarations.insert(format!("--{name}"), v.as_ref().map(|v| v.trim().to_owned()));
                }
            }
        }
        if declarations.is_empty() {
            return Ok(Vec::new());
        }
        if let Some((sheet, id)) = existing {
            return Ok(vec![Operation::RulePatch { stylesheet_id: sheet, id, patch: RulePatch { selector: None, declarations: Some(declarations), conditions: None } }]);
        }
        // `base` is non-empty here, so the design has a rule declaring variables.
        let Some((sheet_id, _)) = self.root_rule().or_else(|| declarations.keys().find_map(|k| self.declaring(k, false).last().cloned())) else {
            return Ok(Vec::new());
        };
        let order = self.stylesheets.get(&sheet_id).map(|s| s.rules.values().map(|r| r.order).fold(0.0, f64::max) + 1.0).unwrap_or(0.0);
        let declarations = declarations.into_iter().filter_map(|(k, v)| v.map(|v| (crate::Key::from(k), v))).collect();
        let rule = StyleRule { id: new_id("rule"), selector: mode_selector(mode), declarations, conditions: Vec::new(), order };
        Ok(vec![Operation::RuleInsert { stylesheet_id: sheet_id, rule }])
    }

    /// The operations that remove `mode` and all its values.
    pub fn delete_mode_ops(&self, mode: &str) -> Result<Vec<Operation>, VariableError> {
        let ops: Vec<Operation> = self
            .rules_in_order()
            .into_iter()
            .filter(|(_, r)| mode_of(&r.selector) == Some(mode))
            .map(|(s, r)| Operation::RuleDelete { stylesheet_id: s.id.clone(), id: r.id.clone() })
            .collect();
        if ops.is_empty() {
            return Err(VariableError::MissingMode { mode: mode.to_owned() });
        }
        Ok(ops)
    }

    fn mode_rule(&self, mode: &str) -> Option<RuleAt> {
        self.rules_in_order().into_iter().filter(|(_, r)| r.conditions.is_empty() && mode_of(&r.selector) == Some(mode)).map(|(s, r)| (s.id.clone(), r.id.clone())).last()
    }
}
