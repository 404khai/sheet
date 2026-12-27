//! Design variables (theme tokens): CSS custom properties such as `--ink: #111113`, declared
//! on `:root` rules. Reading them, and planning the operations that set, delete or rename them,
//! is shared by the editor's Variables panel and the MCP tools, so both write the same shape:
//! new variables land in an unconditioned `:root` rule, in a `theme` stylesheet made first.

use std::borrow::Borrow;
use std::collections::BTreeMap;

use sheet_jsx::{Expr, Value};

use crate::jsx::Part;
use crate::ops::{NodePatch, Operation, RulePatch};
use crate::{Document, ElementNode, Namespace, Node, Override, Props, StyleRule, StyleSheet, new_id};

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

/// SVG presentation attributes that the CSS cascade resolves as CSS values.
pub const SVG_PAINT_ATTRIBUTES: &[&str] = &[
    "fill",
    "stroke",
    "color",
    "fill-opacity",
    "stroke-opacity",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "vector-effect",
    "stop-color",
    "stop-opacity",
    "opacity",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "letter-spacing",
    "visibility",
];

/// `value` with every `var(--from…)` reference pointed at `--to`; `None` when it names none.
pub fn rename_references(value: &str, from: &str, to: &str) -> Option<String> {
    let old_name = format!("--{from}");
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    let mut hit = false;
    while let Some(at) = rest.find("var(") {
        out.push_str(&rest[..at + 4]);
        let after_open = &rest[at + 4..];
        let ws_len = after_open.bytes().take_while(|b| b.is_ascii_whitespace()).count();
        let ws = &after_open[..ws_len];
        let body = &after_open[ws_len..];
        // `var(--ink)`, `var( --ink, red)` match; `var(--ink-2)` is another variable, and
        // `var(--ink` cut short by a template expression may go on to name one.
        if let Some(after_name) = body.strip_prefix(&old_name)
            && after_name.chars().next().is_some_and(|c| c == ')' || c == ',' || c.is_whitespace())
        {
            out.push_str(ws);
            out.push_str("--");
            out.push_str(to);
            rest = after_name;
            hit = true;
        } else {
            rest = after_open;
        }
    }
    out.push_str(rest);
    hit.then_some(out)
}

/// Whether an attribute of `e` is a CSS presentation attribute resolved by the cascade.
fn holds_css(e: &ElementNode, attribute: &str) -> bool {
    e.namespace == Namespace::Svg && SVG_PAINT_ATTRIBUTES.contains(&attribute)
}

/// One variable's rename, applied to each shape a design stores CSS in. The `bool`s say
/// whether anything changed.
struct Rename<'a> {
    from: &'a str,
    to: &'a str,
    old_key: String,
    new_key: String,
}

impl Rename<'_> {
    /// Whether one place declares both names, so the rename would lose a value.
    fn clashes<K: Borrow<str> + Ord, V>(&self, declarations: &BTreeMap<K, V>) -> bool {
        declarations.contains_key(self.old_key.as_str()) && declarations.contains_key(self.new_key.as_str())
    }

    fn patch(&self, declarations: &Props) -> BTreeMap<String, Option<String>> {
        let mut patch = BTreeMap::new();
        for (k, v) in declarations {
            let next = rename_references(v, self.from, self.to);
            if **k == *self.old_key {
                patch.insert(self.old_key.clone(), None);
                patch.insert(self.new_key.clone(), Some(next.unwrap_or_else(|| v.clone())));
            } else if let Some(next) = next {
                patch.insert(k.to_string(), Some(next));
            }
        }
        patch
    }

    fn value(&self, value: &mut String) -> bool {
        let Some(next) = rename_references(value, self.from, self.to) else { return false };
        *value = next;
        true
    }

    /// The override of live layer `e`. `instance.setOverride` replaces the whole record, so
    /// every other entry stays in `value`.
    fn in_override(&self, value: &mut Override, e: &ElementNode) -> bool {
        let mut hit = false;
        if let Override::Attributes { attributes, .. } = value {
            for (_, v) in attributes.iter_mut().filter(|(k, _)| holds_css(e, k)) {
                hit |= v.as_mut().is_some_and(|v| self.value(v));
            }
        }
        if let Override::Attributes { properties, .. } | Override::CustomProperties { properties } = value {
            for v in properties.values_mut().flatten() {
                hit |= self.value(v);
            }
            if let Some(v) = properties.remove(&self.old_key) {
                // `null` removes the template's value, so it gives way to one set here.
                let kept = properties.remove(&self.new_key).flatten();
                properties.insert(self.new_key.clone(), v.or(kept));
                hit = true;
            }
        }
        hit
    }

    /// The styles a code component computes for template layer `e`.
    fn in_part(&self, part: &mut Part, e: &ElementNode) -> bool {
        let mut hit = false;
        for (_, expr) in part.attrs.iter_mut().filter(|(k, _)| holds_css(e, k)) {
            hit |= self.in_expr(expr);
        }
        for expr in part.styles.values_mut() {
            hit |= self.in_expr(expr);
        }
        if let Some(expr) = part.styles.remove(&self.old_key) {
            part.styles.insert(self.new_key.clone(), expr);
            hit = true;
        }
        hit
    }

    /// The literals `expr` can evaluate to. Those it only compares with stay as they are.
    fn in_expr(&self, expr: &mut Expr) -> bool {
        match expr {
            Expr::Literal(Value::Text(text)) => self.value(text),
            Expr::If(_, a, b) | Expr::Coalesce(a, b) => self.in_expr(a) | self.in_expr(b),
            Expr::Concat(items) => items.iter_mut().fold(false, |hit, item| self.in_expr(item) | hit),
            Expr::Literal(_) | Expr::Prop(_) | Expr::Not(_) | Expr::Equal(..) => false,
        }
    }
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
    /// `var(--from)` in rules, layers, instance overrides and a code component's computed
    /// styles points at `--to`. Layers bound to an instance follow their template and
    /// override. Prop values stay: they are a component's inputs, and may be copy.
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
        let rename = Rename { from, to, old_key: format!("--{from}"), new_key: format!("--{to}") };
        let part_clashes = self
            .components
            .values()
            .filter_map(|c| c.program.as_ref())
            .flat_map(|p| p.parts.iter())
            .any(|(id, part)| {
                let static_styles = self.element(id).map(|e| &e.styles);
                let has_old = part.styles.contains_key(rename.old_key.as_str())
                    || static_styles.is_some_and(|s| s.contains_key(rename.old_key.as_str()));
                let has_new = part.styles.contains_key(rename.new_key.as_str())
                    || static_styles.is_some_and(|s| s.contains_key(rename.new_key.as_str()));
                has_old && has_new
            });
        // Live layers hold their template's and override's declarations together; template parts
        // also check static and computed keys together in case a computed branch evaluates to undefined.
        if vars.contains_key(to)
            || self.rules_in_order().iter().any(|(_, rule)| rename.clashes(&rule.declarations))
            || self.nodes.values().filter_map(Node::as_element).any(|e| rename.clashes(&e.styles))
            || part_clashes
        {
            return Err(VariableError::Exists { name: to.to_owned() });
        }
        let mut ops = Vec::new();
        for (sheet, rule) in self.rules_in_order() {
            let declarations = rename.patch(&rule.declarations);
            if !declarations.is_empty() {
                ops.push(Operation::RulePatch { stylesheet_id: sheet.id.clone(), id: rule.id.clone(), patch: RulePatch { selector: None, declarations: Some(declarations), conditions: None } });
            }
        }
        let bound = self.bound_index();
        let mut elements: Vec<&ElementNode> = self.nodes.values().filter_map(Node::as_element).filter(|e| !bound.contains_key(&e.id)).collect();
        elements.sort_by(|a, b| a.id.cmp(&b.id));
        for e in elements {
            let styles = rename.patch(&e.styles);
            let attributes: BTreeMap<_, _> = e.attributes.iter().filter(|(k, _)| holds_css(e, k)).filter_map(|(k, v)| Some((k.to_string(), Some(rename_references(v, from, to)?)))).collect();
            if !styles.is_empty() || !attributes.is_empty() {
                ops.push(Operation::NodePatch { id: e.id.clone(), patch: NodePatch::Element { tag: None, attributes, styles } });
            }
        }
        for component in self.components.values() {
            let Some(mut program) = component.program.clone() else { continue };
            let mut hit = false;
            for (id, part) in &mut program.parts {
                hit |= self.element(id).is_some_and(|e| rename.in_part(part, e));
            }
            if hit {
                ops.push(Operation::ComponentSetProgram { id: component.id.clone(), program: Some(program) });
            }
        }
        for instance in self.instances.values() {
            for (live, value) in &instance.overrides {
                // A nested instance's root takes its overrides from the nested record.
                let Some(e) = self.element(live).filter(|_| bound.get(live).is_some_and(|b| b.instance == instance.id)) else { continue };
                let mut value = value.clone();
                if rename.in_override(&mut value, e) {
                    ops.push(Operation::InstanceSetOverride { instance_id: instance.id.clone(), id: live.clone(), value });
                }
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
