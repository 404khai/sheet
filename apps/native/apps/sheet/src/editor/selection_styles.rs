use super::{Editor, Node, NodeId, Transaction, bound_instance, style_operation};
use super::appearance::{Impact, PropertyEditor, local_value};
use crate::variables::{Kind, Variable};
use rune::TextEdit;
use sheet_css::cascade::{Inspection, split_important};
use sheet_css::{Env, StyledTree};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone)]
pub(crate) struct StyleGroup {
    pub title: &'static str,
    pub value: Option<String>,
    pub variable: Option<String>,
    pub mode: Option<String>,
    pub targets: Vec<(NodeId, &'static str)>,
}

fn binding(style: &Inspection, property: &str) -> Option<String> {
    style.sources.get(property)?.variables.first().map(|v| v.property.clone())
}

fn compatible(property: &str, variable: &Variable) -> bool {
    match property {
        "color" | "-webkit-text-fill-color" | "background-color" | "border-color" => variable.kind == Kind::Color,
        "font-weight" => variable.kind == Kind::FontWeight
            || variable.kind == Kind::Other && variable.value.parse::<u16>().is_ok_and(|v| (1..=1000).contains(&v)),
        "font-family" => variable.kind == Kind::FontFamily,
        "opacity" => variable.kind == Kind::Other && variable.value.parse::<f32>().is_ok_and(|v| (0.0..=1.0).contains(&v)),
        "width" | "height" | "font-size" | "line-height" | "letter-spacing" | "border-radius" | "row-gap" | "column-gap"
        | "padding" | "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => variable.kind == Kind::Dimension,
        _ => false,
    }
}

impl Editor {
    pub fn active_mode(&self, id: &str) -> Option<&str> {
        std::iter::successors(self.doc.nodes.get(id), |n| self.doc.nodes.get(n.parent_id()?))
            .find_map(|n| n.as_element()?.attributes.get("data-theme").map(String::as_str))
    }

    fn binding_mode(&self) -> Option<&str> {
        let group = self.property_editor.as_ref().and_then(|p| p.group.as_ref());
        let id = group.and_then(|g| g.targets.first().map(|(id, _)| id)).or(self.selected.as_ref());
        id.and_then(|id| self.active_mode(id))
    }

    fn binding_choices(&self, property: &str) -> Vec<Variable> {
        match self.binding_mode() {
            Some(mode) => Variable::collect_in(&self.doc, Some(mode)),
            None => self.variables.to_vec(),
        }.into_iter().filter(|v| compatible(property, v)).collect()
    }

    pub fn show_bindings(&mut self) {
        let Some(panel) = &self.property_editor else { return };
        let variables = self.binding_choices(&panel.property);
        if let Some(panel) = &mut self.property_editor {
            panel.variables = Some((TextEdit::new(""), variables));
        }
    }

    pub fn bindable(&self, property: &str) -> bool {
        match self.binding_mode() {
            Some(_) => !self.binding_choices(property).is_empty(),
            None => self.variables.iter().any(|v| compatible(property, v)),
        }
    }

    fn rendered(&self, id: &str) -> bool {
        std::iter::successors(self.doc.nodes.get(id), |n| self.doc.nodes.get(n.parent_id()?)).all(|n| {
            self.styled.by_id.get(n.id()).is_none_or(|&i| self.styled.nodes[i].style.display != sheet_css::style::Display::None)
        })
    }

    pub fn choose_binding(&mut self, name: &str) {
        if let Some(panel) = &mut self.property_editor {
            panel.value = TextEdit::new(format!("var(--{name})"));
            panel.review = None;
            panel.variables = None;
            panel.error = None;
        }
    }

    fn inspect_many(&self, ids: &HashSet<NodeId>) -> HashMap<NodeId, Inspection> {
        let env = Env { viewport: sheet_render::page_box(&self.doc, &self.page) };
        let sizes = sheet_render::container_sizes(&self.styled, &self.layout);
        StyledTree::inspect(&self.doc, &self.page, env, ids, &sizes, Default::default())
    }

    fn editable_target(&self, id: &str) -> bool {
        if self.doc.locked_by(id).is_some() || self.doc.hidden_by(id).is_some()
            || !self.doc.element(id).is_some_and(|e| e.namespace == sheet_model::Namespace::Html)
        {
            return false;
        }
        if self.additional_selection.is_empty() && let Some(iid) = &self.shared_style_instance {
            // A slot's contents and nested components have separate owners.
            return self.doc.instances.get(iid).and_then(|i| i.bindings.get(id)).is_some_and(|target| !self.doc.is_bound(target));
        }
        bound_instance(&self.doc, id).is_none_or(|inst| inst.root_id == id && !self.nested_instance(id))
    }

    fn text_paint(&self, id: &str, style: &Inspection) -> Option<&'static str> {
        let text = self.index.children(id).iter().any(|child| {
            matches!(self.doc.nodes.get(child), Some(Node::Text(t)) if !t.text.trim().is_empty()) && !self.doc.layer_state(child).hidden
        });
        text.then(|| if style.declared.contains_key("-webkit-text-fill-color") { "-webkit-text-fill-color" } else { "color" })
    }

    pub(super) fn refresh_common_styles(&mut self) {
        self.common_styles.clear();
        self.selection_colors = None;
        if self.additional_selection.is_empty() || !self.selection().all(|id| self.editable_target(id)) { return; }
        let ids = self.selection().cloned().collect::<Vec<_>>();
        let styles = self.inspect_many(&ids.iter().cloned().collect());
        if styles.len() != ids.len() { return; }
        let mut fields = Vec::new();
        let mut field = |title, properties: Vec<&'static str>| {
            let mut group = StyleGroup { title, value: None, variable: None, mode: None, targets: Vec::new() };
            for (id, key) in ids.iter().zip(properties) {
                let style = &styles[id];
                let effective = if key == "-webkit-text-fill-color" { "color" } else { key };
                let Some(value) = style.effective.get(effective) else { return };
                let variable = binding(style, key);
                let mode = self.active_mode(id);
                if group.targets.is_empty() {
                    group.value = Some(value.clone());
                    group.variable = variable;
                    group.mode = mode.map(str::to_owned);
                } else if group.value.as_ref() != Some(value) || group.variable != variable || group.mode.as_deref() != mode {
                    group.value = None;
                    group.variable = None;
                    group.mode = None;
                }
                group.targets.push((id.clone(), key));
            }
            fields.push(group);
        };
        let text = ids.iter().map(|id| self.text_paint(id, &styles[id])).collect::<Vec<_>>();
        if ids.iter().all(|id| self.styled.by_id.get(id).is_some_and(|&n| self.styled.nodes[n].style.background_images().is_empty())) {
            field("Fill", text.iter().map(|k| k.unwrap_or("background-color")).collect());
        }
        field("Opacity", vec!["opacity"; ids.len()]);
        if text.iter().all(Option::is_some) {
            for (title, key) in [("Family", "font-family"), ("Weight", "font-weight"), ("Size", "font-size"),
                ("Line height", "line-height"), ("Tracking", "letter-spacing"), ("Align", "text-align")]
            {
                field(title, vec![key; ids.len()]);
            }
        }
        for (title, key) in [("Row gap", "row-gap"), ("Column gap", "column-gap")] {
            field(title, vec![key; ids.len()]);
        }
        self.common_styles = fields;
    }

    pub fn toggle_selection_colors(&mut self) {
        if self.selection_colors.take().is_some() { return; }
        let ids: HashSet<_> = self.selection()
            .flat_map(|id| std::iter::once(id.clone()).chain(self.doc.descendants(&self.index, id)))
            .filter(|id| self.editable_target(id)).collect();
        let styles = self.inspect_many(&ids);
        let mut groups = BTreeMap::new();
        for (id, style) in styles {
            let Some(&n) = self.styled.by_id.get(&id) else { continue };
            let computed = &self.styled.nodes[n].style;
            if !computed.visible || !self.rendered(&id) { continue; }
            let background = computed.background_images().is_empty().then_some("background-color");
            for key in [background, self.text_paint(&id, &style)].into_iter().flatten() {
                let color = if key == "background-color" { computed.background_color } else { computed.color };
                if !color.is_visible() { continue; }
                let value = color.to_hex();
                let variable = binding(&style, key);
                let mode = self.active_mode(&id).map(str::to_owned);
                let source = style.sources.get(key).and_then(|s| s.variables.first());
                let identity = source.map(|d| match &d.origin {
                    sheet_css::cascade::Origin::Rule { rule, .. } => rule.clone(),
                    _ => d.node.clone().unwrap_or_default(),
                });
                groups.entry((variable.clone(), identity, mode.clone(), value.clone())).or_insert_with(|| StyleGroup {
                    title: "Replace colour", value: Some(value), variable, mode, targets: Vec::new(),
                }).targets.push((id.clone(), key));
            }
        }
        self.selection_colors = Some(groups.into_values().map(|mut g| { g.targets.sort(); g }).collect());
    }

    pub fn inspect_group(&mut self, colors: bool, index: usize, anchor: &str) {
        let groups = if colors { self.selection_colors.as_deref().unwrap_or_default() } else { &self.common_styles };
        let Some(group) = groups.get(index) else { return };
        let Some((_, property)) = group.targets.first() else { return };
        self.property_editor = Some(PropertyEditor {
            property: (*property).into(), anchor: anchor.into(), shared: None,
            value: TextEdit::new(group.value.clone().unwrap_or_default()), review: None, error: None, variables: None,
            group: Some(group.clone()),
        });
    }

    pub(super) fn group_impact(&self, group: &StyleGroup, input: &str) -> Result<Impact, String> {
        if input.is_empty() || input.contains([';', '{', '}']) { return Err("Enter a value or choose a compatible variable.".into()); }
        let ids = group.targets.iter().map(|(id, _)| id.clone()).collect();
        let inspected = self.inspect_many(&ids);
        let mut patches = BTreeMap::new();
        for (id, key) in &group.targets {
            if !self.editable_target(id) { return Err("The selection contains a protected layer. Review the selection and try again.".into()); }
            let Some(style) = inspected.get(id) else { return Err("The selection changed. Select the layers again.".into()) };
            let mut css = match *key {
                "color" | "background-color" | "-webkit-text-fill-color" if matches!(input.len(), 3 | 6 | 8) && input.bytes().all(|b| b.is_ascii_hexdigit()) => format!("#{input}"),
                "row-gap" | "column-gap" | "font-size" | "letter-spacing" => crate::props::length(input),
                _ => input.into(),
            };
            if !sheet_css::cascade::supports_declaration(key, &split_important(&css).0) {
                return Err(format!("“{input}” isn’t a supported value for {key}. No layers were changed."));
            }
            local_value(style, id, key, &mut css)?;
            if self.doc.element(id).and_then(|e| e.styles.get(*key)) != Some(&css) {
                patches.entry(id).or_insert_with(BTreeMap::new).insert((*key).into(), Some(css));
            }
        }
        if patches.is_empty() { return Err("These layers already have that value.".into()); }
        let examples = patches.keys().take(3).map(|id| self.doc.layer_name(id)).collect();
        let affected = patches.len();
        let mut operations = Vec::new();
        for (id, styles) in patches {
            if let Some(shared) = self.shared_style_operations(&self.doc, id, &styles)? {
                operations.extend(shared);
            } else {
                operations.push(style_operation(&self.doc, id, styles).ok_or("Choose layers without incompatible overrides.")?);
            }
        }
        let transaction = Transaction::new(format!("{} · {affected} layers", group.title), operations);
        let next = self.doc.apply(&transaction).map_err(|e| e.to_string())?.document;
        if input.contains("var(") {
            let env = Env { viewport: sheet_render::page_box(&next, &self.page) };
            let sizes = sheet_render::container_sizes(&self.styled, &self.layout);
            let preview = StyledTree::inspect(&next, &self.page, env, &ids, &sizes, Default::default());
            for (id, key) in &group.targets {
                let inspection = preview.get(id);
                let source = inspection.and_then(|p| p.sources.get(*key));
                if !source.is_some_and(|s| s.declaration.node.as_ref() == Some(id) && s.declaration.value == input) {
                    return Err("The variable does not resolve on every layer. Choose another variable.".into());
                }
                let resolved = inspection.and_then(|p| p.declared.get(*key));
                if !resolved.is_some_and(|v| !v.contains("var(") && sheet_css::cascade::supports_declaration(key, &split_important(v).0)) {
                    return Err(format!("“{input}” doesn’t resolve to a supported value for {key} on every layer. No layers were changed."));
                }
            }
        }
        Ok(Impact { value: input.into(), affected, examples, transaction, revision: self.revision() })
    }
}
