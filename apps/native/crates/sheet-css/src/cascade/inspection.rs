use super::{Capture, CompiledRule, DynamicState, Env, StyledTree, capture_inherited_text};
use crate::style::{Align, ComputedStyle, Display, FlexDirection, Wrap};
use crate::ContainerSizes;
use sheet_model::{Document, Node, NodeId, Override, PageId};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Inline,
    Attribute,
    Rule { sheet: String, rule: String, selector: String },
    Template { instance: String, template: NodeId },
    Override { instance: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub node: Option<NodeId>,
    pub origin: Origin,
    pub property: String,
    pub value: String,
    pub important: bool,
    /// Matching selector specificity and source order before media filtering.
    pub rule_rank: Option<(crate::selector::Specificity, usize)>,
}

impl Declaration {
    pub(super) fn new(doc: &Document, node: Option<&Node>, property: &str, value: &str, important: bool, inline: bool,
        rule: Option<(&CompiledRule, crate::selector::Specificity)>,
    ) -> Self {
        let id = node.map(Node::id);
        let origin = if let Some((r, _)) = rule {
            Origin::Rule { sheet: r.sheet.clone(), rule: r.rule_id.clone(), selector: r.selector.clone() }
        } else if !inline {
            Origin::Attribute
        } else if let Some(id) = id && let Some((instance, template)) = doc.instances.values().find_map(|i| i.bindings.get(id).map(|t| (i, t))) {
            match instance.overrides.get(id) {
                Some(Override::CustomProperties { properties } | Override::Attributes { properties, .. }) if properties.contains_key(property) => {
                    Origin::Override { instance: instance.id.clone() }
                }
                _ => Origin::Template { instance: instance.id.clone(), template: template.clone() },
            }
        } else {
            Origin::Inline
        };
        let rule_rank = rule.map(|(rule, specificity)| (specificity, rule.order));
        Self { node: id.map(str::to_owned), origin, property: property.to_owned(), value: value.to_owned(), important, rule_rank }
    }
}

#[derive(Clone, Debug)]
pub struct StyleSource {
    pub declaration: Declaration,
    pub variables: Vec<Declaration>,
}

#[derive(Clone, Debug, Default)]
pub struct Inspection {
    pub declared: BTreeMap<String, String>,
    pub effective: BTreeMap<String, String>,
    pub sources: BTreeMap<String, StyleSource>,
}

#[derive(Default)]
pub(super) struct Trace(HashMap<usize, BTreeMap<String, (Declaration, Vec<String>)>>, HashMap<usize, Vec<&'static str>>);

impl Trace {
    pub(super) fn insert(&mut self, i: usize, key: &str, source: Declaration, variables: Vec<String>) {
        self.0.entry(i).or_default().insert(key.to_owned(), (source, variables));
    }

    /// Inherited properties the user-agent sheet sets on node `i`.
    pub(super) fn user_agent(&mut self, i: usize, keys: Vec<&'static str>) {
        if !keys.is_empty() { self.1.insert(i, keys); }
    }

    fn source(&self, tree: &StyledTree, start: usize, key: &str) -> Option<StyleSource> {
        let mut at = start;
        loop {
            if let Some((declaration, names)) = self.0.get(&at).and_then(|m| m.get(key)) {
                let variables = names.iter().filter_map(|name| {
                    std::iter::successors(Some(at), |&i| tree.nodes[i].parent)
                        .find_map(|i| self.0.get(&i)?.get(name).map(|(d, _)| d.clone()))
                }).collect();
                return Some(StyleSource { declaration: declaration.clone(), variables });
            }
            if self.1.get(&at).is_some_and(|keys| keys.contains(&key)) { return None; }
            let parent = tree.nodes[at].parent?;
            let a = &tree.nodes[at].style;
            let b = &tree.nodes[parent].style;
            let inherited = match key {
                "color" => a.color == b.color,
                "font-size" => a.font_size == b.font_size,
                "font-weight" => a.font_weight == b.font_weight,
                "font-family" => a.font_family == b.font_family,
                "font-style" => a.italic == b.italic,
                "line-height" => a.line_height == b.line_height,
                "letter-spacing" => a.letter_spacing == b.letter_spacing,
                "font-variant-numeric" => a.numeric == b.numeric,
                "font-feature-settings" => a.font_features == b.font_features,
                "text-align" => a.text_align == b.text_align,
                "text-transform" => a.text_transform == b.text_transform,
                "white-space" => a.white_space == b.white_space,
                "text-decoration-line" => a.underline == b.underline && a.overline == b.overline && a.line_through == b.line_through,
                _ => false,
            };
            if !inherited { return None; }
            at = parent;
        }
    }
}

fn alignment(value: Option<Align>) -> &'static str {
    match value {
        Some(Align::Start) => "flex-start",
        Some(Align::Center) => "center",
        Some(Align::End) => "flex-end",
        Some(Align::Stretch) => "stretch",
        Some(Align::Baseline) => "baseline",
        Some(Align::SpaceBetween) => "space-between",
        Some(Align::SpaceAround) => "space-around",
        Some(Align::SpaceEvenly) => "space-evenly",
        None => "normal",
    }
}

impl ComputedStyle {
    pub fn typography(&self) -> BTreeMap<String, String> {
        let mut values = BTreeMap::new();
        capture_inherited_text(self, &mut values);
        values
    }

    pub fn effective_properties(&self) -> BTreeMap<String, String> {
        let mut values = self.typography();
        let display = match self.display {
            Display::Block => "block",
            Display::InlineBlock => "inline-block",
            Display::Inline => "inline",
            Display::Flex => "flex",
            Display::InlineFlex => "inline-flex",
            Display::Grid => "grid",
            Display::InlineGrid => "inline-grid",
            Display::Contents => "contents",
            Display::None => "none",
        };
        values.insert("display".into(), display.into());
        values.insert("background-color".into(), self.background_color.to_hex());
        if let Some(material) = self.material() {
            values.insert(sheet_model::material::PROPERTY.into(), material.css());
        }
        if let Some(fx) = &self.effects && !fx.backdrop_filter.is_empty() {
            values.insert("backdrop-filter".into(), fx.backdrop_css());
        }
        values.insert("opacity".into(), self.opacity.to_string());
        if self.display.is_flex() {
            let direction = match self.flex_direction {
                FlexDirection::Row => "row",
                FlexDirection::RowReverse => "row-reverse",
                FlexDirection::Column => "column",
                FlexDirection::ColumnReverse => "column-reverse",
            };
            let wrap = match self.flex_wrap {
                Wrap::NoWrap => "nowrap",
                Wrap::Wrap => "wrap",
                Wrap::WrapReverse => "wrap-reverse",
            };
            values.insert("flex-direction".into(), direction.into());
            values.insert("flex-wrap".into(), wrap.into());
        }
        if self.display.is_flex() || self.display.is_grid() {
            values.insert("row-gap".into(), self.row_gap.to_string());
            values.insert("column-gap".into(), self.column_gap.to_string());
            values.insert("justify-content".into(), alignment(self.justify_content).into());
            values.insert("align-items".into(), alignment(self.align_items).into());
        }
        values
    }
}

impl StyledTree {
    pub fn inspect(doc: &Document, page: &PageId, env: Env, ids: &HashSet<NodeId>, sizes: &ContainerSizes, state: DynamicState<'_>) -> HashMap<NodeId, Inspection> {
        Self::inspect_roots(doc, &doc.visible_root_ids(page), env, ids, sizes, state, None)
    }

    /// Also used by portable component exports, whose template roots live outside the page.
    pub fn inspect_roots(doc: &Document, roots: &[NodeId], env: Env, ids: &HashSet<NodeId>, sizes: &ContainerSizes,
        state: DynamicState<'_>, scopes: Option<&mut super::VariableScopes>,
    ) -> HashMap<NodeId, Inspection> {
        let mut snapshots = HashMap::new();
        let mut trace = Trace::default();
        let include_tokens = scopes.is_some();
        let capture = Capture { trace: Some(&mut trace), scopes, ..Capture::new(ids, &mut snapshots) };
        let tree = Self::build_inner(doc, roots, env, sizes, state, Some(capture), None);
        snapshots.into_iter().filter_map(|(id, declared)| {
            let &at = tree.by_id.get(&id)?;
            let effective = tree.nodes[at].style.effective_properties();
            let mut sources = BTreeMap::new();
            // An alternate declaration can reference a local variable that no
            // resting property uses. Preserve its origin and priority as well.
            if include_tokens && let Some(local) = trace.0.get(&at) {
                for (key, (declaration, _)) in local {
                    if key.starts_with("--") {
                        sources.insert(key.clone(), StyleSource { declaration: declaration.clone(), variables: Vec::new() });
                    }
                }
            }
            for key in declared.keys().chain(effective.keys()) {
                if !sources.contains_key(key) && let Some(source) = trace.source(&tree, at, key) {
                    sources.insert(key.clone(), source);
                }
            }
            Some((id, Inspection { declared, effective, sources }))
        }).collect()
    }
}
