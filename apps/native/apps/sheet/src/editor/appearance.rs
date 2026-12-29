use super::{Editor, StyleGroup, bound_instance, style_operation};
use rune::TextEdit;
use sheet_css::cascade::{Declaration, Origin, split_important};
use sheet_css::style::{Direction, physical_property};
use sheet_css::{ComputedStyle, StyledTree};
use sheet_db::Db;
use sheet_model::{Document, Operation, Override, Transaction, ops::RulePatch};
use std::collections::{BTreeMap, HashSet};

pub(crate) struct PropertyEditor {
    pub anchor: String,
    pub property: String,
    pub shared: Option<Declaration>,
    pub value: TextEdit,
    pub review: Option<Impact>,
    pub error: Option<String>,
    pub group: Option<StyleGroup>,
    pub variables: Option<(TextEdit, Vec<crate::variables::Variable>)>,
}

pub(crate) struct Impact {
    pub value: String,
    pub affected: usize,
    pub examples: Vec<String>,
    pub(super) transaction: Transaction,
    pub(super) revision: i64,
}

pub(super) fn local_value(inspection: &sheet_css::cascade::Inspection, id: &str, key: &str, value: &mut String) -> Result<(), String> {
    let Some(source) = inspection.sources.get(key).map(|s| &s.declaration).filter(|d| d.node.as_deref() == Some(id)) else { return Ok(()) };
    let later = source.property.as_str() > key && matches!(source.origin, Origin::Inline | Origin::Override { .. } | Origin::Template { .. });
    if later && source.important {
        return Err(format!("{} !important would hide this edit. Edit the shorthand in CSS first.", source.property));
    }
    if (source.important || later) && !split_important(value).1 { value.push_str(" !important"); }
    Ok(())
}

/// Compare declarations in the same physical coordinates as the cascade.
/// Only comparison keys change. Authored logical properties stay logical.
fn longhands(name: &str, direction: Direction) -> impl Iterator<Item = String> {
    let sample = match name {
        "font" => "16px sans-serif",
        "flex-flow" => "row nowrap",
        "border-radius" => "0",
        _ => "initial",
    };
    sheet_css::shorthand::expand(name, sample).into_iter().map(move |(key, _)| {
        physical_property(&key, direction).map_or(key, |side| side.into_owned())
    })
}

/// Split a partly masked shorthand instead of clearing its unrelated sides.
/// Preserve explicit longhands, priorities and unrelated attribute overrides.
fn unmask_styles(properties: &mut BTreeMap<String, Option<String>>, edited: &HashSet<String>, direction: Direction) -> Result<bool, String> {
    let mut changed = false;
    let mut keep: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut put = |name: String, value: Option<String>| {
        let important = |v: &Option<String>| v.as_ref().is_some_and(|s| split_important(s).1);
        // A null suppresses the template's declaration. It cannot cancel a
        // concrete value supplied by another local declaration.
        if value.is_none() {
            keep.entry(name).or_default();
        } else if !keep.get(&name).is_some_and(important) || important(&value) {
            keep.insert(name, value);
        }
    };
    for (name, value) in properties.iter() {
        let parts: Vec<_> = longhands(name, direction).collect();
        if !parts.iter().any(|k| edited.contains(k)) {
            put(name.clone(), value.clone());
            continue;
        }
        if parts.iter().all(|k| edited.contains(k)) {
            changed = true;
            continue;
        }
        // A null override just suppresses the template shorthand. It cannot
        // mask a newly authored longhand, so retain that suppression.
        let Some(value) = value else { put(name.clone(), None); continue };
        let (raw, important) = split_important(value);
        let expanded = sheet_css::shorthand::expand(name, &raw);
        if raw.contains("var(") || expanded.is_empty() {
            return Err(tr!("This local shorthand cannot be split safely. Edit it in CSS before sharing the style.").into());
        }
        changed = true;
        for (key, mut part) in expanded {
            if edited.contains(physical_property(&key, direction).as_deref().unwrap_or(&key)) { continue; }
            if important { part.push_str(" !important"); }
            put(key, Some(part));
        }
    }
    if changed { *properties = keep; }
    Ok(changed)
}

impl Editor {
    fn style_direction(&self, id: &str) -> Direction {
        self.styled.by_id.get(id).map(|&i| self.styled.nodes[i].style.direction).unwrap_or_default()
    }

    pub fn target_style(&self) -> Option<&ComputedStyle> {
        let id = self.style_target()?;
        Some(&self.styled.nodes[*self.styled.by_id.get(&id)?].style)
    }

    pub fn effective(&self, key: &str) -> Option<&str> {
        self.inspection.effective.get(key).map(String::as_str)
    }

    /// The editable filter list and the blur its slider replaces. The renderer
    /// combines adjacent blurs, but the slider only changes the first one.
    pub fn backdrop_input(&self) -> (String, f32) {
        use sheet_css::length::{Units, parse_length};
        let style = self.target_style();
        let computed = style.map_or(0., ComputedStyle::backdrop_blur);
        let declared = &self.inspection.declared;
        let Some(value) = declared.get("backdrop-filter").or_else(|| declared.get("-webkit-backdrop-filter")) else {
            return (String::new(), computed);
        };
        let (value, _) = split_important(value);
        match value.to_ascii_lowercase().as_str() {
            "initial" | "unset" | "revert" | "revert-layer" | "none" => return (String::new(), computed),
            "inherit" => return (self.effective("backdrop-filter").unwrap_or_default().to_owned(), computed),
            _ => {}
        }
        let amount = crate::props::filter_arg(&value, "blur").and_then(|arg| {
            if arg.is_empty() { return Some(0.); }
            let (vw, vh) = sheet_render::page_box(&self.doc, &self.page);
            let rem = self.styled.nodes.first()?.style.font_size;
            parse_length(arg, &Units { em: style?.font_size, rem, vw, vh })?.fixed()
        });
        (value, amount.unwrap_or(computed))
    }

    pub fn layered_fill(&self) -> bool {
        !self.is_text() && (self.target_style().is_some_and(|s| !s.background_images().is_empty())
            || self.inspection.declared.get("background-image").is_some_and(|v| {
                let v = split_important(v).0;
                !matches!(v.as_str(), "initial" | "unset" | "revert") && !v.split(',').all(|layer| layer.trim().eq_ignore_ascii_case("none"))
            }))
    }

    pub fn main_gap(&self) -> &'static str {
        if self.effective("flex-direction").is_some_and(|d| d.starts_with("column")) { "row-gap" } else { "column-gap" }
    }

    pub(super) fn padding_value(&self) -> String {
        let Some(s) = self.target_style() else { return String::new() };
        let p = &s.padding;
        let values = [&p.top, &p.right, &p.bottom, &p.left];
        if values.iter().all(|v| **v == p.top) && let Some(px) = p.top.fixed() { return px.to_string(); }
        let sides: Vec<_> = ["padding-top", "padding-right", "padding-bottom", "padding-left"].into_iter()
            .map(|name| self.inspection.declared.get(name).map_or_else(|| "0px".into(), |s| split_important(s).0)).collect();
        if sides.iter().all(|s| s == &sides[0]) { sides[0].clone() } else { sides.join(" ") }
    }

    pub fn has_local(&self, property: &str) -> bool {
        let Some(id) = self.style_target() else { return false };
        match bound_instance(&self.doc, &id) {
            Some(instance) => matches!(instance.overrides.get(&id),
                Some(Override::CustomProperties { properties } | Override::Attributes { properties, .. }) if properties.contains_key(property)),
            None => self.style(property).is_some(),
        }
    }

    pub(super) fn inspector_style_operations(&self, doc: &Document, id: &str, mut styles: BTreeMap<String, Option<String>>) -> Result<Vec<Operation>, String> {
        let element = doc.element(id).ok_or("Select an element to style.")?;
        if styles.len() == 1 && let Some(value) = styles.remove("gap") {
            styles.insert(self.main_gap().into(), value);
        }
        if styles.contains_key("background-color") && self.layered_fill() {
            return Err("This fill includes an image or gradient. Edit its layers in CSS instead of replacing the colour underneath.".into());
        }
        for (key, value) in &mut styles {
            let Some(value) = value else { continue };
            local_value(&self.inspection, id, key, value)?;
        }
        let overrides = self.shared_style_instance.as_ref().and_then(|iid| doc.instances.get(iid))
            .and_then(|inst| inst.overrides.get(id)).and_then(Override::styles);
        styles.retain(|key, v| element.styles.get(key.as_str()) != v.as_ref() || overrides.is_some_and(|local| {
            // Reapplying the current template value can still unmask a side
            // covered by a local shorthand (or the other way round).
            let direction = self.style_direction(id);
            let changed: HashSet<_> = longhands(key, direction).collect();
            local.keys().any(|name| longhands(name, direction).any(|part| changed.contains(&part)))
        }));
        if styles.is_empty() { return Ok(Vec::new()); }
        if let Some(instance) = bound_instance(doc, id) {
            if styles.contains_key("display") && self.target_style().is_some_and(|s| s.display == sheet_css::style::Display::None)
                && element.styles.get("display").is_some_and(|v| v == "none") && !self.has_local("display")
            {
                return Err("The component hides this layer. Change its visibility prop before changing layout.".into());
            }
            if let Some(ops) = self.shared_style_operations(doc, id, &styles)? {
                return Ok(ops);
            }
            if styles.len() == 1 && styles.values().next() == Some(&None) {
                let Some(mut value) = instance.overrides.get(id).cloned() else { return Ok(Vec::new()) };
                let (properties, has_attributes) = match &mut value {
                    Override::Attributes { attributes, properties } => (properties, !attributes.is_empty()),
                    Override::CustomProperties { properties } => (properties, false),
                    Override::Text { .. } => return Err("Select the text's parent to edit its style.".into()),
                };
                let old = properties.len();
                properties.retain(|k, _| !styles.contains_key(k));
                if properties.len() == old { return Ok(Vec::new()); }
                return Ok(vec![if properties.is_empty() && !has_attributes {
                    Operation::InstanceClearOverride { instance_id: instance.id.clone(), id: id.to_owned() }
                } else {
                    Operation::InstanceSetOverride { instance_id: instance.id.clone(), id: id.to_owned(), value }
                }]);
            }
        }
        style_operation(doc, id, styles).map(|op| vec![op]).ok_or_else(|| "This layer has an incompatible override. Edit the component prop instead.".into())
    }

    pub(super) fn patch_inspector_css(&mut self, db: &Db, id: &str, styles: BTreeMap<String, Option<String>>, label: &str) {
        match self.shared_style_operations(&self.doc, id, &styles) {
            Ok(Some(ops)) => self.transact_reviewed(db, &Transaction::new(label, ops)),
            Ok(None) => self.patch_styles(db, id, styles, label),
            Err(message) => self.status = Some(message),
        }
    }

    /// Apply visual edits to the template. Discard only the matching masks on
    /// the selected copy. Other copies' explicit overrides still take priority.
    pub(super) fn shared_style_operations(&self, doc: &Document, id: &str, styles: &BTreeMap<String, Option<String>>) -> Result<Option<Vec<Operation>>, String> {
        let Some(instance) = self.shared_style_instance.as_ref().and_then(|iid| doc.instances.get(iid)) else { return Ok(None) };
        let Some(template) = instance.bindings.get(id) else { return Ok(None) };
        if !self.additional_selection.is_empty() || (instance.root_id == id && styles.keys().any(|key| {
            sheet_model::is_placement(key) || matches!(key.as_str(), "width" | "height" | "min-width" | "max-width" | "min-height" | "max-height" | "box-sizing")
        })) {
            return Ok(None);
        }
        let dynamic = doc.components.get(&instance.component_id).and_then(|c| c.program.as_ref()).and_then(|p| p.parts.get(template));
        let direction = self.style_direction(id);
        let edited: HashSet<_> = styles.keys().flat_map(|key| longhands(key, direction)).collect();
        if dynamic.is_some_and(|part| part.styles.keys().any(|key| longhands(key, direction).any(|k| edited.contains(&k)))) {
            return Err(tr!("A component prop controls this style. Edit the prop instead.").into());
        }
        if doc.is_bound(template) { return Err(tr!("Select the nested component to edit its styles.").into()); }
        let mut ops = vec![Operation::NodePatch {
            id: template.clone(),
            patch: sheet_model::ops::NodePatch::Element { tag: None, attributes: BTreeMap::new(), styles: styles.clone().into() },
        }];
        if let Some(mut value) = instance.overrides.get(id).cloned() {
            let (properties, attributes) = match &mut value {
                Override::Attributes { attributes, properties } => (properties, !attributes.is_empty()),
                Override::CustomProperties { properties } => (properties, false),
                Override::Text { .. } => return Ok(None),
            };
            if unmask_styles(properties, &edited, direction)? {
                let instance_id = instance.id.clone();
                ops.push(if properties.is_empty() && !attributes {
                    Operation::InstanceClearOverride { instance_id, id: id.into() }
                } else {
                    Operation::InstanceSetOverride { instance_id, id: id.into(), value }
                });
            }
        }
        Ok(Some(ops))
    }

    pub fn inspect_property(&mut self, property: &str, anchor: &str) {
        let key = if property == "-webkit-text-fill-color" { "color" } else { property };
        let value = self.effective(key).map(str::to_owned)
            .or_else(|| self.inspection.declared.get(key).map(|s| split_important(s).0))
            .or_else(|| self.style(key).map(|s| split_important(s).0)).unwrap_or_default();
        self.property_editor = Some(PropertyEditor {
            anchor: anchor.to_owned(), property: property.to_owned(), shared: None,
            value: TextEdit::new(value), review: None, error: None, group: None, variables: None,
        });
    }

    pub fn edit_shared(&mut self, declaration: Declaration) {
        let Some(panel) = &mut self.property_editor else { return };
        panel.value = TextEdit::new(declaration.value.clone());
        panel.shared = Some(declaration);
        panel.review = None;
        panel.error = None;
    }

    pub fn reset_local(&mut self, db: &Db, key: &str) {
        self.property_editor = None;
        if self.has_local(key) {
            // This action explicitly resets an override, even in shared mode.
            let shared = self.shared_style_instance.take();
            self.set_styles(db, [(key.to_owned(), None)].into(), "Reset local style");
            self.shared_style_instance = shared;
        }
    }

    pub fn detach_variable(&mut self, db: &Db, key: &str) {
        let effective = if key == "-webkit-text-fill-color" { "color" } else { key };
        let value = self.effective(effective).map(str::to_owned)
            .or_else(|| self.inspection.declared.get(key).map(|v| split_important(v).0));
        self.property_editor = None;
        if let Some(value) = value {
            self.set_styles(db, [(key.into(), Some(value))].into(), "Detach variable here");
        }
    }

    fn shared_impact(&self, declaration: &Declaration, value: &str) -> Result<Impact, String> {
        if value.is_empty() || value.contains([';', '{', '}']) {
            return Err("Enter a single CSS value, without a semicolon or braces.".into());
        }
        let mut css = value.to_owned();
        if declaration.important && !split_important(value).1 { css.push_str(" !important"); }
        let mut styles = sheet_model::PropsPatch::new();
        styles.insert(declaration.property.clone().into(), Some(css));
        let op = match &declaration.origin {
            Origin::Rule { sheet, rule, .. } => Operation::RulePatch {
                stylesheet_id: sheet.clone(), id: rule.clone(),
                patch: RulePatch { declarations: Some(styles), ..Default::default() },
            },
            Origin::Attribute => return Err("Edit this SVG attribute on its source layer.".into()),
            origin => {
                let id = match origin {
                    Origin::Template { template, .. } => template.as_str(),
                    _ => declaration.node.as_deref().ok_or("Select the layer that owns this value.")?,
                };
                style_operation(&self.doc, id, styles).ok_or("This source has an incompatible component override.")?
            }
        };
        let transaction = Transaction::new(format!("Edit shared {}", declaration.property), vec![op]);
        let next = self.doc.apply(&transaction).map_err(|e| e.to_string())?.document;
        let target = self.style_target().ok_or("Select a layer first.")?;
        let mut affected = 0;
        let mut examples = Vec::new();
        let mut selected = false;
        for page in self.doc.pages() {
            let resolve = |doc: &Document| {
                let viewport = sheet_render::page_box(doc, &page.id);
                let tree = StyledTree::build(doc, &doc.visible_roots(&page.id), sheet_css::Env { viewport });
                if tree.container_queries { sheet_render::lay_out(doc, &page.id, &self.images).0 } else { tree }
            };
            let before = resolve(&self.doc);
            let after = resolve(&next);
            for node in &after.nodes {
                let Some(id) = node.node_id().filter(|id| next.element(id).is_some()) else { continue };
                if before.by_id.get(id).is_some_and(|&i| before.nodes[i].style == node.style) { continue; }
                affected += 1;
                selected |= id == target;
                if examples.len() < 3 { examples.push(next.layer_name(id)); }
            }
        }
        if !selected {
            return Err("The selected layer would not change. Check the value, winning declarations and component overrides.".into());
        }
        Ok(Impact { affected, examples, value: value.to_owned(), transaction, revision: self.revision() })
    }

    pub fn submit_property(&mut self, db: &Db) {
        let Some(mut panel) = self.property_editor.take() else { return };
        let value = panel.value.text.trim();
        if panel.variables.is_some() { self.property_editor = Some(panel); return; }
        if panel.shared.is_some() || panel.group.is_some() {
            if let Some(review) = panel.review.take().filter(|p| p.value == value && p.revision == self.revision()) {
                match self.commit_with_assets(db, &review.transaction, &[], false) {
                    Some(inverse) => { self.record_undo(inverse); return; }
                    None => {
                        if review.revision == self.revision() { panel.review = Some(review); }
                        panel.error = Some(self.status.take().unwrap_or_else(|| "The change was not saved. Try again.".into()));
                        self.property_editor = Some(panel);
                        return;
                    }
                }
            }
            let impact = match (&panel.group, &panel.shared) {
                (Some(group), _) => self.group_impact(group, value),
                (_, Some(shared)) => self.shared_impact(shared, value),
                _ => return,
            };
            match impact {
                Ok(review) => { panel.review = Some(review); panel.error = None; }
                Err(message) => panel.error = Some(message),
            }
        } else if value.is_empty() || value.contains([';', '{', '}']) {
            panel.error = Some("Enter a single CSS value or reset the local style.".into());
        } else {
            self.set_style(db, &panel.property, Some(value.to_owned()));
            return;
        }
        self.property_editor = Some(panel);
    }
}
