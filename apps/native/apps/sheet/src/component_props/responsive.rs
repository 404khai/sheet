//! A size rule belongs to the component's stylesheet. Each instance answers the
//! query with its own content box, including during a drag. No variant is written
//! to an instance as it crosses a threshold.
use super::{Bound, Editor};
use rune::TextEdit;
use sheet_css::container::Axes;
use sheet_css::style::FlexDirection;
use sheet_db::Db;
use sheet_model::html::{SCOPE_MARKER, new_scope_marker};
use sheet_model::ops::{NodePatch, RulePatch};
use sheet_model::{Condition, ElementNode, Namespace, Node, NodeId, Operation, PropKind, Props, StyleRule, StyleSheet, Transaction, new_id};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Test {
    MaxWidth,
    MinWidth,
    MaxHeight,
    MinHeight,
}

impl Test {
    pub const ALL: [Self; 4] = [Self::MaxWidth, Self::MinWidth, Self::MaxHeight, Self::MinHeight];

    pub fn css(self) -> &'static str {
        match self {
            Self::MaxWidth => "max-width",
            Self::MinWidth => "min-width",
            Self::MaxHeight => "max-height",
            Self::MinHeight => "min-height",
        }
    }

    pub fn height(self) -> bool {
        matches!(self, Self::MinHeight | Self::MaxHeight)
    }

    fn query(self, name: &str, px: u32) -> Condition {
        Condition::Container { query: format!("{name} ({}: {px}px)", self.css()) }
    }

    fn parse(name: &str, rule: &StyleRule) -> Option<(Self, u32)> {
        let [Condition::Container { query }] = rule.conditions.as_slice() else { return None };
        let (feature, px) = query.strip_prefix(name)?.strip_prefix(" (")?.strip_suffix("px)")?.split_once(": ")?;
        Some((Self::ALL.into_iter().find(|t| t.css() == feature)?, px.parse().ok()?))
    }

    pub fn matches(self, px: u32, size: (f32, f32)) -> bool {
        let value = if self.height() { size.1 } else { size.0 };
        match self {
            Self::MaxHeight | Self::MaxWidth => value <= px as f32,
            Self::MinHeight | Self::MinWidth => value >= px as f32,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Hide,
    Row,
    Column,
}

impl Action {
    pub const ALL: [Self; 3] = [Self::Hide, Self::Row, Self::Column];

    pub fn id(self) -> &'static str {
        match self { Self::Hide => "hide", Self::Row => "row", Self::Column => "column" }
    }

    fn declarations(self, layout: bool) -> Props {
        if self == Self::Hide {
            return [("display".into(), "none !important".into())].into();
        }
        // Both properties must beat inline defaults, including display:grid.
        // The selector excludes layers hidden by a visibility prop.
        let mut styles: Props = [
            ("display".into(), "flex !important".into()),
            ("flex-direction".into(), format!("{} !important", self.id())),
        ].into();
        if layout {
            for (key, value) in [
                ("width", "100%"), ("height", "100%"), ("min-width", "0"), ("min-height", "0"),
                ("box-sizing", "border-box"), ("align-items", "inherit"), ("justify-content", "inherit"),
                ("row-gap", "inherit"), ("column-gap", "inherit"),
            ] {
                styles.insert(key.into(), value.into());
            }
        }
        styles
    }
}

pub struct Edit {
    pub target: NodeId,
    pub test: Test,
    pub threshold: TextEdit,
    pub action: Action,
    pub rule: Option<String>,
    pub error: Option<String>,
    instance: String,
    base: i64,
}

pub struct Rule {
    pub id: String,
    pub target: NodeId,
    pub test: Test,
    pub px: u32,
    pub action: Action,
}

// Use Sheet's normal local CSS markers so the library can re-scope the rules
// and their targets together when a component is copied to another project.
const LAYOUT: &str = "data-size-layout";
const VISIBLE: &str = ":not([hidden])";

fn layout_node(id: &str, parent: &str) -> ElementNode {
    ElementNode {
        id: id.into(), parent_id: Some(parent.into()), order: 1., namespace: Namespace::Html, tag: "div".into(),
        attributes: [(sheet_model::NAME_ATTRIBUTE.into(), "Layout".into()), (LAYOUT.into(), String::new())].into(),
        styles: [("display".into(), "contents".into())].into(),
    }
}

fn marker(rule: &StyleRule) -> Option<&str> {
    let selector = if rule.conditions.is_empty() { &rule.selector } else { rule.selector.strip_suffix(VISIBLE)? };
    let key = selector.strip_prefix('[')?.strip_suffix(']')?;
    let name = key.strip_prefix(SCOPE_MARKER)?;
    if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') { return None; }
    Some(key)
}

fn container_rule<'a>(sheet: &'a StyleSheet, root: &ElementNode) -> Option<(&'a StyleRule, &'a str)> {
    sheet.rules.values().find_map(|rule| {
        if !rule.conditions.is_empty() { return None }
        let name = rule.declarations.get("container-name")?.split_whitespace().next()?;
        // Scope markers on imported CSS are not ours. Only the size editor
        // stamps its own marker with the name of the container it created.
        (name.starts_with("cq_") && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            && root.attributes.get(marker(rule)?).is_some_and(|owner| owner == name)).then_some((rule, name))
    })
}

fn mark(id: &str, key: &str, owner: Option<&str>) -> Operation {
    Operation::NodePatch {
        id: id.into(),
        patch: NodePatch::Element {
            tag: None, attributes: [(key.into(), owner.map(str::to_owned))].into(), styles: Default::default(),
        },
    }
}

fn add(sheet: &StyleSheet, order: f64, key: &str, declarations: Props, conditions: Vec<Condition>) -> Operation {
    let guard = if conditions.is_empty() { "" } else { VISIBLE };
    Operation::RuleInsert {
        stylesheet_id: sheet.id.clone(),
        rule: StyleRule { id: new_id("rule"), selector: format!("[{key}]{guard}"), declarations, conditions, order },
    }
}

impl Editor {
    /// The collapsed header still shows the number of matching rules.
    /// Keep the canvas-only drag path for other selections and hidden panels.
    pub(crate) fn resize_updates_inspector(&self) -> bool {
        self.inspector_open() && self.right == crate::editor::RightTab::Design
            && self.selected.as_ref().is_some_and(|id| self.in_instance.contains(id))
            && (self.size_rules_open || self.selected_instance().is_some_and(|(i, _)| self.doc.responsive_component(&i.component_id)))
    }

    pub fn size_box(&self, b: &Bound) -> Option<(f32, f32)> {
        Some(self.layout.boxes.get(*self.layout.by_node.get(&b.instance.root_id)?)?.content_size)
    }

    fn size_sheet<'a>(&'a self, b: &Bound) -> Option<(&'a StyleSheet, &'a ElementNode)> {
        let sheet = self.doc.stylesheets.get(b.component.stylesheet_id.as_ref()?)?;
        let root = self.doc.element(b.component.template_root_ids.first()?)?;
        Some((sheet, root))
    }

    pub fn size_rules(&self, b: &Bound) -> Vec<Rule> {
        let Some((sheet, root)) = self.size_sheet(b) else { return Vec::new() };
        let Some((_, name)) = container_rule(sheet, root) else { return Vec::new() };
        let mut targets = HashMap::new();
        for (live, template) in &b.instance.bindings {
            let Some(element) = self.doc.element(template) else { continue };
            for (key, owner) in &element.attributes {
                if key.starts_with(SCOPE_MARKER) && owner == name {
                    targets.insert(key.as_str(), (live, element.attributes.contains_key(LAYOUT)));
                }
            }
        }
        sheet.ordered_rules().into_iter().filter_map(|rule| {
            let (test, px) = Test::parse(name, rule)?;
            let &(live, layout) = targets.get(marker(rule)?)?;
            let action = Action::ALL.into_iter().find(|a| a.declarations(layout) == rule.declarations)?;
            let target = if layout { b.instance.root_id.clone() } else { live.clone() };
            Some(Rule { id: rule.id.clone(), target, test, px, action })
        }).collect()
    }

    pub fn size_targets(&self, b: &Bound) -> Vec<NodeId> {
        let root = &b.instance.root_id;
        let mut targets = Vec::new();
        let mut stack = vec![root];
        while let Some(live) = stack.pop() {
            let Some(template) = b.instance.bindings.get(live) else { continue };
            let Some(e) = self.doc.element(template) else { continue };
            if self.in_instance.contains(template) || e.namespace != Namespace::Html { continue; }
            let kids = self.index.children(live);
            if live == root {
                // A query cannot change its own container. Only offer the inner
                // layout on boxes that can hold an ordinary flow group.
                if matches!(e.tag.as_str(), "div" | "section" | "article" | "nav" | "aside" | "main" | "header" | "footer")
                    && !b.component.slot_targets().any(|id| id == template)
                    && (kids.len() > 1 || kids.first().is_some_and(|id| self.doc.element(id).is_some_and(|e| e.attributes.contains_key(LAYOUT))))
                {
                    targets.push(live.clone());
                }
            } else if !e.attributes.contains_key(LAYOUT) {
                targets.push(live.clone());
            }
            stack.extend(kids.iter().rev());
        }
        targets
    }

    pub fn start_size_rule(&mut self, rule: Option<&Rule>) {
        let Some(b) = self.bound_selection() else { return };
        let targets = self.size_targets(&b);
        let selected = self.style_target().filter(|id| targets.contains(id));
        let Some(target) = rule.map(|r| r.target.clone()).or(selected).or_else(|| targets.first().cloned()) else { return };
        let (width, _) = self.size_box(&b).unwrap_or_default();
        let horizontal = self.styled.by_id.get(&target).is_some_and(|&i| {
            let s = &self.styled.nodes[i].style;
            s.display.is_flex() && matches!(s.flex_direction, FlexDirection::Row | FlexDirection::RowReverse)
        });
        let (test, action) = if target == b.instance.root_id {
            if horizontal { (Test::MaxWidth, Action::Column) } else { (Test::MinWidth, Action::Row) }
        } else { (Test::MaxWidth, Action::Hide) };
        let px = rule.map_or_else(|| width.round().max(1.) as u32, |r| r.px);
        self.size_rules_open = true;
        self.size_rule_edit = Some(Edit {
            instance: b.instance.id, target, base: self.revision(), rule: rule.map(|r| r.id.clone()),
            test: rule.map_or(test, |r| r.test), threshold: TextEdit::new(px.to_string()),
            action: rule.map_or(action, |r| r.action), error: None,
        });
    }

    pub fn save_size_rule(&mut self, db: &Db) {
        let Some(mut edit) = self.size_rule_edit.take() else { return };
        match self.plan_size_rule(&edit) {
            Ok(tx) => self.transact_reviewed(db, &tx),
            Err(error) => {
                edit.error = Some(error);
                self.size_rule_edit = Some(edit);
            }
        }
    }

    fn plan_size_rule(&self, edit: &Edit) -> Result<Transaction, String> {
        let changed = tr!("The component changed. Open the size rule again.");
        let b = self.bound_selection().filter(|b| b.instance.id == edit.instance && edit.base == self.revision()).ok_or(changed)?;
        let (sheet, root) = self.size_sheet(&b).ok_or(changed)?;
        let px = edit.threshold.text.trim().parse::<u32>().ok().filter(|px| (1..=100_000).contains(px))
            .ok_or(tr!("Enter a size from 1 to 100000 px."))?;
        let rules = self.size_rules(&b);
        let previous = edit.rule.as_ref().map(|id| rules.iter().find(|r| &r.id == id).ok_or(changed)).transpose()?;
        if !self.size_targets(&b).contains(&edit.target) || previous.is_some_and(|r| r.target != edit.target) {
            return Err(changed.into());
        }
        let layout = edit.target == b.instance.root_id;
        if layout && edit.action == Action::Hide { return Err(changed.into()); }
        if rules.iter().any(|r| Some(&r.id) != edit.rule.as_ref() && r.target == edit.target && r.test == edit.test
            && r.px == px && (r.action == Action::Hide) == (edit.action == Action::Hide))
        {
            return Err(tr!("This layer already has a rule at that size. Edit the existing rule.").into());
        }
        let mut ops = Vec::new();
        let order = sheet.rules.values().map(|r| r.order).fold(0.0, f64::max) + 1.;
        let height = edit.test.height() || rules.iter().any(|r| Some(&r.id) != edit.rule.as_ref() && r.test.height());
        let name = self.size_container(&b, sheet, root, order, height, &mut ops)?;
        let conditions = vec![edit.test.query(&name, px)];
        let declarations = edit.action.declarations(layout);
        if let Some(old) = previous {
            let rule = &sheet.rules[&old.id];
            let mut patch: sheet_model::PropsPatch = rule.declarations.keys().map(|k| (k.clone(), None)).collect();
            patch.extend(declarations.into_iter().map(|(k, v)| (k, Some(v))));
            ops.push(Operation::RulePatch {
                stylesheet_id: sheet.id.clone(), id: old.id.clone(),
                patch: RulePatch { conditions: Some(conditions), declarations: Some(patch), ..Default::default() },
            });
        } else {
            let target = if layout {
                self.size_layout(&b.component.id, root, &mut ops)?
            } else {
                b.instance.bindings.get(&edit.target).cloned().ok_or(changed)?
            };
            let key = new_scope_marker();
            ops.push(mark(&target, &key, Some(&name)));
            ops.push(add(sheet, order + 1., &key, declarations, conditions));
        }
        Ok(Transaction::new(format!("Set size rule for {}", b.component.name), ops))
    }

    fn size_container(&self, b: &Bound, sheet: &StyleSheet, root: &ElementNode, order: f64, height: bool, ops: &mut Vec<Operation>) -> Result<String, String> {
        let root_id = &b.instance.root_id;
        let Some(&i) = self.styled.by_id.get(root_id) else { return Err(tr!("Show the component before adding a size rule.").into()) };
        let node = &self.styled.nodes[i];
        let existing = container_rule(sheet, root);
        let name = existing.map_or_else(|| new_id("cq"), |(_, name)| name.to_owned());
        let mut decl = existing.map(|(rule, _)| rule.declarations.clone()).unwrap_or_default();
        if existing.is_none() {
            let mut names = vec![name.clone()];
            if let Some(container) = &node.container {
                names.extend(container.names.iter().cloned());
            }
            decl.insert("container-name".into(), format!("{} !important", names.join(" ")));
        }
        // A pre-existing two-axis container already answers both kinds of query.
        // Never narrow it when the last height rule goes away.
        if existing.map_or_else(|| node.container.as_ref().is_none_or(|c| c.axes != Axes::Both),
            |(rule, _)| rule.declarations.contains_key("container-type"))
        {
            let kind = if height { "size" } else { "inline-size" };
            decl.insert("container-type".into(), format!("{kind} !important"));
        }
        // Size containment removes intrinsic contributions in a browser. Supply
        // a fallback for a content-sized component that has no definite size.
        if let Some((w, h)) = self.size_box(b) {
            for (key, len, value) in [("contain-intrinsic-width", &node.style.width, w), ("contain-intrinsic-height", &node.style.height, h)] {
                if !len.is_size() && !decl.contains_key(key) && value > 0. {
                    decl.insert(key.into(), crate::editor::fmt_px(value));
                }
            }
        }
        if let Some((rule, _)) = existing {
            if rule.declarations != decl {
                ops.push(Operation::RulePatch {
                    stylesheet_id: sheet.id.clone(), id: rule.id.clone(),
                    patch: RulePatch { declarations: Some(decl.into_iter().map(|(k, v)| (k, Some(v))).collect()), ..Default::default() },
                });
            }
        } else {
            let key = new_scope_marker();
            ops.push(mark(&root.id, &key, Some(&name)));
            ops.push(add(sheet, order, &key, decl, Vec::new()));
        }
        Ok(name)
    }

    fn size_layout(&self, component: &str, root: &ElementNode, ops: &mut Vec<Operation>) -> Result<NodeId, String> {
        let children = self.index.children(&root.id);
        if let [only] = children && self.doc.element(only).is_some_and(|e| e.attributes.contains_key(LAYOUT)) {
            return Ok(only.clone());
        }
        let start = ops.len();
        let id = new_id("element");
        ops.push(Operation::NodeInsert { node: Node::Element(layout_node(&id, &root.id)) });
        for child in children {
            ops.push(Operation::NodeMove { id: child.clone(), parent_id: Some(id.clone()), order: self.doc.nodes[child].order() });
        }
        // display:contents is transparent to layout but not to child selectors.
        // Test the structural change alone, including inactive rules and every
        // placed copy, before writing any container settings.
        let selectors: Vec<_> = self.doc.stylesheets.values().flat_map(|s| s.rules.values())
            .filter(|rule| rule.selector.contains('>') && !rule.conditions.iter().any(|c| matches!(c, Condition::Keyframes { .. })))
            .filter_map(|rule| sheet_css::selector::parse_list(&rule.selector)).flatten().collect();
        if !selectors.is_empty() {
            let tx = Transaction::new("Check layout selectors", ops[start..].to_vec());
            let after = self.doc.apply(&tx).map_err(|e| e.to_string())?.document;
            let index = after.index();
            let roots = std::iter::once(&root.id).chain(self.doc.instances.values()
                .filter(|instance| instance.component_id == component).map(|instance| &instance.root_id));
            for parent in roots {
                for child in after.descendants(&index, parent) {
                    if after.element(&child).is_none() { continue; }
                    for selector in &selectors {
                        let list = std::slice::from_ref(selector);
                        let before = self.doc.element(&child).is_some()
                            && sheet_css::rules::preview_matches_element(&self.doc, &self.index, list, &child);
                        if before != sheet_css::rules::preview_matches_element(&after, &index, list, &child) {
                            return Err(tr!("This layout would change a CSS child selector. Choose an existing inner group or adjust the selector first.").into());
                        }
                    }
                }
            }
        }
        Ok(id)
    }

    /// Remove only an untouched, generated layout group. Its children keep
    /// their identities and order, including their local text and style edits.
    fn unused_layout(&self, b: &Bound, root: &str, target: &str, key: &str) -> bool {
        let Some(mut group) = self.doc.element(target).cloned() else { return false };
        group.attributes.remove(key);
        if group != layout_node(target, root) || self.index.children(root) != [target]
            || b.component.program.is_some()
            || b.component.props.iter().any(|prop| matches!(&prop.kind,
                PropKind::Boolean { target: Some(id), .. } | PropKind::Attribute { target: id, .. } | PropKind::Slot { target: id } if id == target))
        {
            return false;
        }
        let mut ids = std::collections::HashSet::from([target]);
        for inst in self.doc.instances.values().filter(|inst| inst.component_id == b.component.id) {
            if let Some((id, _)) = inst.bindings.iter().find(|(_, template)| *template == target) {
                if inst.overrides.contains_key(id) || self.doc.metadata.layer_states.contains_key(id) { return false; }
                ids.insert(id);
            }
        }
        !self.doc.nodes.values().filter_map(Node::as_element)
            .filter(|e| e.attributes.contains_key(sheet_model::interactions::ATTRIBUTE))
            .any(|e| self.doc.interactions(&e.id).into_iter().any(|mut link| link.action.target_mut().is_some_and(|t| ids.contains(t.as_str()))))
    }

    pub fn remove_size_rule(&mut self, db: &Db, id: &str) {
        let Some(b) = self.bound_selection() else { return };
        let Some((sheet, root)) = self.size_sheet(&b) else { return };
        let rules = self.size_rules(&b);
        let Some(rule) = rules.iter().find(|r| r.id == id) else { return };
        let Some(key) = marker(&sheet.rules[id]) else { return };
        let Some(target) = b.instance.bindings.values().find(|tid| self.doc.element(tid).is_some_and(|e| e.attributes.contains_key(key))) else { return };
        let mut ops = vec![Operation::RuleDelete { stylesheet_id: sheet.id.clone(), id: id.into() }, mark(target, key, None)];
        if rule.target == b.instance.root_id && self.unused_layout(&b, &root.id, target, key) {
            for child in self.index.children(target) {
                ops.push(Operation::NodeMove { id: child.clone(), parent_id: Some(root.id.clone()), order: self.doc.nodes[child].order() });
            }
            ops.push(Operation::NodeDelete { id: target.clone() });
        }
        if rules.len() == 1 {
            if let Some((base, _)) = container_rule(sheet, root) && let Some(key) = marker(base) {
                let owned: sheet_model::PropsPatch = base.declarations.keys().filter(|k| matches!(k.as_str(),
                    "container-name" | "container-type" | "contain-intrinsic-width" | "contain-intrinsic-height"
                )).map(|k| (k.clone(), None)).collect();
                if owned.len() == base.declarations.len() {
                    ops.push(Operation::RuleDelete { stylesheet_id: sheet.id.clone(), id: base.id.clone() });
                    ops.push(mark(&root.id, key, None));
                } else {
                    // Someone added styles to our generated rule. Its selector
                    // and scope must keep working after the last breakpoint.
                    ops.push(Operation::RulePatch {
                        stylesheet_id: sheet.id.clone(), id: base.id.clone(),
                        patch: RulePatch { declarations: Some(owned), ..Default::default() },
                    });
                }
            }
        } else if rule.test.height() && !rules.iter().any(|r| r.id != id && r.test.height()) {
            if let Err(message) = self.size_container(&b, sheet, root, 0., false, &mut ops) {
                self.status = Some(message);
                return;
            }
        }
        self.size_rule_edit = None;
        self.transact_reviewed(db, &Transaction::new(format!("Remove size rule from {}", b.component.name), ops));
    }
}

#[cfg(test)]
mod tests;
