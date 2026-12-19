//! Component props in the inspector: an instance's values, and turning parts of a component
//! into props (a text, a slot, a visibility toggle, a variant) as code components have them.

use std::collections::BTreeMap;

use rune::TextEdit;
use sheet_db::Db;
use sheet_model::components::{data_attribute, prop_name_from};
use sheet_model::ops::{NodePatch, RulePatch};
use sheet_model::{Component, Instance, Node, NodeId, Operation, Override, PropDef, PropKind, PropValue, StyleRule, Transaction};

use crate::editor::Editor;

/// A field open in the instance inspector.
pub enum PropEdit {
    /// The value of a text or attribute prop of one instance.
    Value { instance: String, prop: String, original: String, base: Base, field: TextEdit },
    /// A new variant prop, typed as `size: sm, md, lg`.
    NewVariant { component: String, field: TextEdit },
}

impl PropEdit {
    pub fn field_mut(&mut self) -> &mut TextEdit {
        match self {
            PropEdit::Value { field, .. } | PropEdit::NewVariant { field, .. } => field,
        }
    }
}

/// The selection inside an instance: its record, the template node it mirrors, the component.
pub struct Bound {
    pub instance: Instance,
    pub template: NodeId,
    pub component: Component,
}

/// The document revision and branch a pending edit was planned against.
pub type Base = (i64, Option<String>);

pub struct ResetPreview {
    base: Base,
    transaction: Transaction,
    changes: Vec<sheet_model::ResetChange>,
}

pub fn reset_dialog(t: &crate::theme::Theme, preview: &ResetPreview) -> rune::El {
    use crate::App;
    use crate::theme::ty;
    use crate::widgets::{ghost, label, modal, primary};
    use rune::{ScrollSpec, col, el, row};

    let dismiss = |s: &mut App| {
        if let Some(e) = s.editor_mut() { e.reset_preview = None; }
    };
    let mut list = col().key("reset-preview/list").w_full().max_h(244.0).scroll(ScrollSpec::default());
    for change in &preview.changes {
        let title = format!("{} · {}", change.action, change.layer);
        list = list.child(col().w_full().py(6.0).gap(3.0)
            .child(label(title, ty::MEDIUM, t.ink).truncate().w_full())
            .children((!change.detail.is_empty()).then(|| label(change.detail.clone(), ty::SM, t.muted_fg).wrap().w_full())));
    }
    let title = &preview.transaction.label;
    let body = col().key("reset-preview/content").role("dialog").label(title.clone()).modal(true, dismiss)
        .w(396.0).padding(18.0).gap(10.0)
        .child(label(title.clone(), ty::TITLE, t.ink).w_full().truncate())
        .child(label("Review these changes. The instance stays in place and keeps its source link.", ty::SM, t.muted_fg).wrap().w_full())
        .child(list)
        .child(row().w_full().items_center().gap(8.0).child(el().grow(1.0))
            .child(ghost(t, "reset-preview/cancel", "Cancel").autofocus().on_press(dismiss))
            .child(primary(t, "reset-preview/apply", "Reset").on_press(|s: &mut App| s.with_editor(|e, db| e.apply_reset(db)))));
    modal(t, "reset-preview", body, dismiss)
}

/// The attribute that marks a component's root, so its stylesheet rules match its copies.
const MARK: &str = "data-component";

impl Editor {
    pub fn component_request(&self, id: &str, action: &str) -> Result<String, String> {
        let instance = self.doc.instances.get(id).ok_or("Select the instance again before copying a request.")?;
        let component = self.doc.components.get(&instance.component_id).ok_or("The component is no longer available.")?;
        let draft = self.branch.as_ref().map(|b| format!(", draftId {}", b.id)).unwrap_or_default();
        let read = format!("Read getComponent for Sheet designId {}{draft}, instanceId {id}.", self.design.id);
        if action == "connect" {
            return Ok(format!("{read} Help me connect this component to my project. Compare the definition with the repository, preserve the existing Sheet componentId and instances, and show me any differences before using importComponent. Don't edit files or replace local work without my approval."));
        }
        if component.source().is_none() {
            return Err("Connect the component to a source file first.".into());
        }
        if action == "link" {
            return Ok(format!("{read} Identify where this instance is used in the repository. Show me the exact call site and confirm it with me before using linkComponentUsage. Don't guess between matches or change any source files."));
        }
        if action != "component" && instance.source.is_none() {
            return Err("Link this instance to a call site first.".into());
        }
        let goal = match action {
            "instance" => "Change only this linked usage. Leave the shared definition and other uses untouched.",
            "component" => "Promote my visual edits to the shared definition. Show which other uses will change.",
            "variant" => "Turn my visual edits into a new variant and select it only at this linked usage. Ask me for the variant name if needed.",
            _ => return Err("Choose what to sync first.".into()),
        };
        Ok(format!("{read} {goal} Read the linked files from the repository, use previewComponentSync with scope \"{action}\", and show me the diff. Wait for my approval before editing files. Verify the patch and project checks before calling confirmComponentSync. Stop if the files or design have changed."))
    }

    pub fn bound_selection(&self) -> Option<Bound> {
        let id = self.selected.as_deref()?;
        let instance = self.selected_instance()?.0.clone();
        let template = instance.bindings.get(id)?.clone();
        let component = self.doc.components.get(&instance.component_id)?.clone();
        Some(Bound { instance, template, component })
    }

    /// The value an instance shows for prop `name`: its own, else the template's.
    pub fn prop_value(&self, instance: &Instance, component: &Component, name: &str) -> PropValue {
        if let Some(v) = self.doc.effective_props(instance).ok().and_then(|mut props| props.remove(name)) {
            return v;
        }
        match component.prop(name).map(|p| &p.kind) {
            Some(PropKind::Text { target }) => match self.doc.nodes.get(target) {
                Some(Node::Text(t)) => PropValue::Text(t.text.clone()),
                _ => PropValue::Text(String::new()),
            },
            Some(PropKind::Attribute { target, attribute }) => PropValue::Text(self.doc.element(target).and_then(|e| e.attributes.get(attribute.as_str())).cloned().unwrap_or_default()),
            Some(PropKind::String { default } | PropKind::Variant { default, .. }) => PropValue::Text(default.clone()),
            Some(PropKind::Number { default, .. }) => PropValue::Number(default.clone()),
            Some(PropKind::Boolean { default, .. }) => PropValue::Bool(*default),
            Some(PropKind::Slot { .. }) | None => PropValue::Text(String::new()),
        }
    }

    pub fn set_prop(&mut self, db: &Db, instance: &str, name: &str, value: Option<PropValue>) {
        if let Some(inst) = self.doc.instances.get(instance)
            && inst.props.get(name) == value.as_ref()
            && !inst.overrides.values().any(|v| matches!(v, Override::Text { .. }))
        {
            return;
        }
        let label = format!("Set {name}");
        self.transact(db, Transaction::new(label, vec![Operation::InstanceSetProps { instance_id: instance.to_owned(), props: BTreeMap::from([(name.to_owned(), value)]) }]));
    }

    pub fn preview_reset(&mut self, instance: &str, slot: Option<&str>) {
        self.reset_preview = None;
        let plan = self.doc.plan_reset(instance, slot).and_then(|tx| {
            let changes = self.doc.review_reset(&tx)?;
            Ok(ResetPreview { base: self.edit_base(), transaction: tx, changes })
        });
        match plan {
            Ok(preview) if preview.changes.is_empty() => self.status = Some("Already at the component defaults.".into()),
            Ok(preview) => self.reset_preview = Some(preview),
            Err(error) => self.status = Some(error),
        }
    }

    fn edit_base(&self) -> Base {
        (self.revision(), self.branch.as_ref().map(|b| b.id.clone()))
    }

    pub fn apply_reset(&mut self, db: &Db) {
        let Some(preview) = self.reset_preview.take() else { return };
        if self.edit_base() != preview.base {
            self.status = Some("The component changed. Check the reset again.".into());
            return;
        }
        self.transact_reviewed(db, &preview.transaction);
    }

    #[cfg(test)]
    pub fn reset_instance(&mut self, db: &Db, instance: &str, slot: Option<&str>) {
        self.preview_reset(instance, slot);
        self.apply_reset(db);
    }

    pub fn clear_text_override(&mut self, db: &Db, instance_id: String, id: NodeId) {
        if self.doc.instances.get(&instance_id).is_some_and(|i| matches!(i.overrides.get(&id), Some(Override::Text { .. }))) {
            self.transact_reviewed(db, &Transaction::new("Clear text override", vec![Operation::InstanceClearOverride { instance_id, id }]));
        }
    }

    pub fn start_prop_value(&mut self, instance: &str, prop: &str) {
        let Some(inst) = self.doc.instances.get(instance).cloned() else { return };
        let Some(component) = self.doc.components.get(&inst.component_id).cloned() else { return };
        let current = self.prop_value(&inst, &component, prop).display();
        self.prop_edit = Some(PropEdit::Value {
            instance: instance.to_owned(), prop: prop.to_owned(), field: TextEdit::new(current.clone()),
            original: current, base: self.edit_base(),
        });
    }

    pub fn start_new_variant(&mut self, component: &str) {
        self.prop_edit = Some(PropEdit::NewVariant { component: component.to_owned(), field: TextEdit::new("") });
    }

    pub fn commit_prop_edit(&mut self, db: &Db) {
        match self.prop_edit.take() {
            Some(PropEdit::Value { instance, prop, field, original, base }) => {
                if field.text == original { return; }
                if self.edit_base() != base {
                    self.status = Some("The design changed. Check the current prop before editing it again.".into());
                    return;
                }
                let kind = self.doc.instances.get(&instance).and_then(|i| self.doc.components.get(&i.component_id)?.prop(&prop)).map(|p| &p.kind);
                let value = if matches!(kind, Some(PropKind::Number { .. })) {
                    let Ok(n) = field.text.trim().parse() else {
                        self.status = Some(format!("Enter a number for {prop}. The old value was kept."));
                        return;
                    };
                    PropValue::Number(n)
                } else {
                    PropValue::Text(field.text.clone())
                };
                if value.display() != original { self.set_prop(db, &instance, &prop, Some(value)); }
            }
            Some(PropEdit::NewVariant { component, field }) => self.add_variant(db, &component, &field.text),
            None => {}
        }
    }

    /// Replaces component `c`'s props with `props` as one undo step; a refusal goes to the
    /// status line.
    fn set_component_props(&mut self, db: &Db, c: &Component, props: Vec<PropDef>, label: String) {
        self.transact(db, Transaction::new(label, vec![Operation::ComponentSetProps { id: c.id.clone(), props }]));
    }

    fn with_prop(&mut self, db: &Db, c: &Component, def: PropDef) {
        let label = format!("Add {} prop to {}", def.name, c.name);
        let mut props = c.props.clone();
        props.push(def);
        self.set_component_props(db, c, props, label);
    }

    fn taken(c: &Component) -> Vec<&str> {
        c.props.iter().map(|p| p.name.as_str()).collect()
    }

    /// The template text node the selection shows: itself, or an element's only text child.
    fn template_text(&self, template: &str) -> Option<NodeId> {
        match self.doc.nodes.get(template)? {
            Node::Text(_) => Some(template.to_owned()),
            Node::Element(_) => {
                let index = self.doc.index();
                let kids = index.children(template);
                match kids {
                    [only] if matches!(self.doc.nodes.get(only), Some(Node::Text(_))) => Some(only.clone()),
                    _ => None,
                }
            }
        }
    }

    pub fn can_expose_text(&self) -> bool {
        self.bound_selection().is_some_and(|b| self.template_text(&b.template).is_some_and(|t| b.component.text_prop_for(&t).is_none()))
    }

    /// Makes the selected text of an instance a text prop of its component.
    pub fn expose_text(&mut self, db: &Db) {
        let Some(b) = self.bound_selection() else { return };
        let Some(target) = self.template_text(&b.template) else {
            self.status = Some("Select a text layer of the instance to make its text a prop.".into());
            return;
        };
        let label = match self.doc.nodes.get(&b.template) {
            Some(Node::Element(e)) => e.attributes.get(sheet_model::NAME_ATTRIBUTE).cloned().unwrap_or_else(|| "label".into()),
            _ => "label".into(),
        };
        let name = prop_name_from(&label, &Self::taken(&b.component));
        self.with_prop(db, &b.component, PropDef { name, kind: PropKind::Text { target } });
    }

    /// Makes the selected element of an instance a slot: its children become each
    /// instance's own layers.
    pub fn make_slot(&mut self, db: &Db) {
        let Some(b) = self.bound_selection() else { return };
        if !matches!(self.doc.nodes.get(&b.template), Some(Node::Element(_))) {
            self.status = Some("Only an element can be a slot. Select the box that should hold the instance's own layers.".into());
            return;
        }
        let taken = Self::taken(&b.component);
        let name = if b.component.slot_targets().next().is_none() && !taken.contains(&"children") { "children".to_owned() } else { prop_name_from(&self.doc.layer_name(&b.template), &taken) };
        self.with_prop(db, &b.component, PropDef { name, kind: PropKind::Slot { target: b.template.clone() } });
    }

    /// A boolean prop that shows or hides the selected part of the component.
    pub fn add_visibility(&mut self, db: &Db) {
        let Some(b) = self.bound_selection() else { return };
        if b.component.template_root_ids.contains(&b.template) || !matches!(self.doc.nodes.get(&b.template), Some(Node::Element(_))) {
            self.status = Some("Select a part inside the instance (not its root) to give it a show/hide prop.".into());
            return;
        }
        let name = prop_name_from(&format!("show {}", self.doc.layer_name(&b.template)), &Self::taken(&b.component));
        self.with_prop(db, &b.component, PropDef { name, kind: PropKind::Boolean { default: true, target: Some(b.template.clone()) } });
    }

    /// Adds a variant prop from `spec`, `size: sm, md, lg` (the first option is the default).
    pub fn add_variant(&mut self, db: &Db, component: &str, spec: &str) {
        let Some(c) = self.doc.components.get(component).cloned() else { return };
        let Some((name, options)) = spec.split_once(':') else {
            self.status = Some("Type a variant as name: option, option (for example size: sm, md, lg). Nothing was added.".into());
            return;
        };
        let options: Vec<String> = options.split(',').map(|o| o.trim().to_owned()).filter(|o| !o.is_empty()).collect();
        let Some(default) = options.first().cloned() else {
            self.status = Some("A variant needs at least one option after the colon. Nothing was added.".into());
            return;
        };
        let name = name.trim().to_owned();
        self.with_prop(db, &c, PropDef { name, kind: PropKind::Variant { options, default } });
    }

    pub fn remove_prop(&mut self, db: &Db, component: &str, name: &str) {
        let Some(c) = self.doc.components.get(component).cloned() else { return };
        let props = c.props.iter().filter(|p| p.name != name).cloned().collect();
        self.set_component_props(db, &c, props, format!("Remove {name} prop from {}", c.name));
    }

    /// Moves the selected instance root's style overrides into component rules for its
    /// current value of variant `prop`: `[data-component="…"][data-size="lg"] { … }`. Template
    /// inline values of those properties move to a base rule so the variant can win.
    pub fn save_variant_style(&mut self, db: &Db, prop: &str) {
        let Some(b) = self.bound_selection() else { return };
        let root_id = b.instance.root_id.clone();
        if self.selected.as_deref() != Some(root_id.as_str()) {
            self.status = Some("Select the instance itself to save its look as a variant.".into());
            return;
        }
        let Some(sheet_id) = b.component.stylesheet_id.clone().filter(|s| self.doc.stylesheets.contains_key(s)) else {
            self.status = Some(format!("\"{}\" has no stylesheet to hold variant styles. Recreate it from the Components panel.", b.component.name));
            return;
        };
        let PropValue::Text(value) = self.prop_value(&b.instance, &b.component, prop) else { return };
        let (attributes, styles) = match b.instance.overrides.get(&root_id) {
            Some(Override::CustomProperties { properties }) => (BTreeMap::new(), properties.clone()),
            Some(Override::Attributes { attributes, properties }) => (attributes.clone(), properties.clone()),
            _ => (BTreeMap::new(), BTreeMap::new()),
        };
        let (look, keep): (BTreeMap<_, _>, BTreeMap<_, _>) = styles.into_iter().partition(|(k, v)| v.is_some() && !sheet_model::is_placement(k));
        if look.is_empty() {
            self.status = Some(format!("Restyle this instance first; its style changes become the {prop}={value} look."));
            return;
        }
        let Some(template_root) = b.component.template_root_ids.first().and_then(|r| self.doc.element(r)).cloned() else { return };
        let mark = template_root.attributes.get(MARK).cloned().unwrap_or_else(|| crate::editor::slug(&b.component.name));
        let base_selector = format!("[{MARK}=\"{mark}\"]");
        let variant_selector = format!("{base_selector}[{}=\"{value}\"]", data_attribute(prop));
        let mut ops = Vec::new();
        // The template root: marked, and without inline values the rules now set.
        let moved: sheet_model::Props = look.keys().filter_map(|k| template_root.styles.get(k.as_str()).map(|v| (k.into(), v.clone()))).collect();
        let mut root_attrs = BTreeMap::new();
        if !template_root.attributes.contains_key(MARK) {
            root_attrs.insert(MARK.to_owned(), Some(mark.clone()));
        }
        if !root_attrs.is_empty() || !moved.is_empty() {
            let styles = moved.keys().map(|k| (k.to_string(), None)).collect();
            ops.push(Operation::NodePatch { id: template_root.id.clone(), patch: NodePatch::Element { tag: None, attributes: root_attrs, styles } });
        }
        let sheet = &self.doc.stylesheets[&sheet_id];
        let mut next_order = sheet.rules.values().map(|r| r.order).fold(0.0_f64, f64::max) + 1.0;
        let mut upsert = |selector: &str, declarations: sheet_model::Props, ops: &mut Vec<Operation>| {
            if declarations.is_empty() {
                return;
            }
            match sheet.rules.values().find(|r| r.selector == selector && r.conditions.is_empty()) {
                Some(rule) => ops.push(Operation::RulePatch {
                    stylesheet_id: sheet_id.clone(),
                    id: rule.id.clone(),
                    patch: RulePatch { declarations: Some(declarations.into_iter().map(|(k, v)| (k.to_string(), Some(v))).collect()), ..Default::default() },
                }),
                None => {
                    let rule = StyleRule { id: sheet_model::new_id("rule"), selector: selector.to_owned(), declarations, conditions: Vec::new(), order: next_order };
                    next_order += 1.0;
                    ops.push(Operation::RuleInsert { stylesheet_id: sheet_id.clone(), rule });
                }
            }
        };
        upsert(&base_selector, moved, &mut ops);
        upsert(&variant_selector, look.into_iter().filter_map(|(k, v)| v.map(|v| (k.into(), v))).collect(), &mut ops);
        // The instance keeps only its placement.
        let instance_id = b.instance.id.clone();
        ops.push(if keep.is_empty() && attributes.is_empty() {
            Operation::InstanceClearOverride { instance_id, id: root_id }
        } else if attributes.is_empty() {
            Operation::InstanceSetOverride { instance_id, id: root_id, value: Override::CustomProperties { properties: keep } }
        } else {
            Operation::InstanceSetOverride { instance_id, id: root_id, value: Override::Attributes { attributes, properties: keep } }
        });
        self.transact(db, Transaction::new(format!("Save {prop}={value} look"), ops));
    }
}
