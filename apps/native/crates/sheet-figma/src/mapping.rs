use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use grafta_model::{
    AxisSizing, EffectType, Fill, FillType, LayoutMode, NodeType, SceneGraph, SceneNode, TextRun,
    VariableValue, fill_to_css, style_to_weight, trim_float,
};
use grafta_schema::Guid;
use sheet_model::{
    Component, Document, ElementNode, MAX_NODES, NAME_ATTRIBUTE, Namespace, Node, NodeId,
    Operation, Override, PropDef, PropKind, PropValue, StyleRule, StyleSheet, TextNode,
    components::{MAX_PROPS, prop_name_from},
    frames::{PageSpec, page_node},
    new_id,
};

pub enum Placement<'a> {
    Pages,
    Selection {
        page: Option<&'a str>,
        origin: [f32; 2],
    },
}

pub struct ImportPlan {
    pub sources: sheet_model::ops::FigmaSources,
    pub operations: Vec<Operation>,
    pub roots: Vec<NodeId>,
    pub layer_count: usize,
    pub flex_count: usize,
    pub warnings: Vec<String>,
    /// Important document advisories, also present in `warnings` for plain-text consumers.
    /// UIs should keep these visible separately from any truncated detail list.
    pub advisories: Vec<String>,
}

type Styles = sheet_model::Props;

const NO_AUTO_LAYOUT: &str = "No Auto Layout was found in this import, so layers keep fixed positions. To get responsive flex layers in Sheet, turn on Auto Layout for the containers in Figma and import again.";

const LARGE_DOCUMENT_NODES: usize = 25_000;

struct Mapper<'a> {
    provenance: sheet_model::ops::FigmaSources,
    graph: &'a SceneGraph,
    grids: &'a HashSet<Guid>,
    sources: &'a BTreeMap<String, String>,
    tokens: HashMap<Guid, String>,
    operations: Vec<Operation>,
    roots: Vec<NodeId>,
    warnings: Vec<String>,
    limit: usize,
    layer_count: usize,
    flex_count: usize,
    nested: bool,
    /// Auto layouts imported with fixed positions, by Figma id.
    fixed: HashSet<Guid>,
    masters: Vec<(Guid, String, Range<usize>)>,
    instances: Vec<(Guid, String, Range<usize>)>,
    node_count: usize,
}

pub fn plan(
    graph: &SceneGraph,
    grids: &HashSet<Guid>,
    doc: &Document,
    placement: Placement<'_>,
    sources: &BTreeMap<String, String>,
    warnings: Vec<String>,
) -> Result<ImportPlan, String> {
    let (tokens, rules) = tokens(doc, graph);
    let mut map = Mapper {
        provenance: Default::default(),
        graph,
        grids,
        sources,
        tokens,
        warnings,
        operations: Vec::new(),
        roots: Vec::new(),
        limit: MAX_NODES.saturating_sub(doc.nodes.len()),
        layer_count: 0,
        flex_count: 0,
        nested: false,
        fixed: HashSet::new(),
        masters: Vec::new(),
        instances: Vec::new(),
        node_count: 0,
    };
    let page_nodes: Vec<&SceneNode> = graph
        .visible_pages()
        .filter(|page| page.node_type == NodeType::Canvas)
        .collect();
    let offset_roots = || {
        if !page_nodes.is_empty() {
            return page_nodes
                .iter()
                .flat_map(|page| graph.children(page.id))
                .collect();
        }
        graph
            .nodes
            .values()
            .filter(|node| !matches!(node.node_type, NodeType::Document | NodeType::Canvas))
            .filter(|node| {
                !node.internal_only
                    && node
                        .parent_id
                        .and_then(|id| graph.node(id))
                        .is_none_or(|parent| {
                            matches!(parent.node_type, NodeType::Document | NodeType::Canvas)
                        })
            })
            .collect::<Vec<_>>()
    };
    match placement {
        Placement::Pages if !page_nodes.is_empty() => {
            let mut order = doc.next_order(None);
            let (width, height) = doc.page_box();
            let mut pages = page_nodes.into_iter();
            // An empty design takes the first Figma page as Page 1 instead of leaving it blank.
            if doc.nodes.is_empty()
                && let Some(first) = pages.next()
            {
                map.operations.push(Operation::PageSetName {
                    name: Some(first.name.clone()),
                });
                let children: Vec<_> = graph.children(first.id).collect();
                map.roots(&children, None, order, [0.0, 0.0], true)?;
                order += children.len() as f64 * 1024.0;
            }
            for page in pages {
                let id = map.push(page_node(PageSpec {
                    name: &page.name,
                    order,
                    width,
                    height,
                    background: None,
                    open: true,
                }))?;
                map.roots.push(id.clone());
                order += 1024.0;
                let children: Vec<_> = graph.children(page.id).collect();
                map.roots(&children, Some(&id), 1024.0, [0.0, 0.0], false)?;
            }
        }
        Placement::Pages => {
            map.roots(
                &offset_roots(),
                None,
                doc.next_order(None),
                [40.0, 40.0],
                true,
            )?;
        }
        Placement::Selection { page, origin } => {
            if page.is_some_and(|id| !doc.is_page_node(id)) {
                return Err(
                    "The destination page was removed. Switch to another page and import again."
                        .into(),
                );
            }
            map.roots(&offset_roots(), page, doc.next_order(page), origin, true)?;
        }
    }
    if map.layer_count == 0 {
        return Err("No editable Figma layers were found. Select visible design layers or import a .fig file that contains layers.".into());
    }
    let component_limit = sheet_model::components::MAX_COMPONENTS.saturating_sub(doc.components.len());
    let visible_layers = if component_limit > map.masters.len() {
        map.stage_clipboard_components()
    } else {
        map.operations.len()
    };
    map.link_components(
        visible_layers,
        component_limit,
        sheet_model::components::MAX_INSTANCES.saturating_sub(doc.instances.len()),
    );
    let total_nodes = doc.nodes.len() + map.node_count;
    let mut advisories = Vec::new();
    if total_nodes > LARGE_DOCUMENT_NODES {
        let advisory = format!(
            "This import brings the design to {total_nodes} nodes. Designs above {LARGE_DOCUMENT_NODES} nodes may be slower to edit and render."
        );
        map.warnings.insert(0, advisory.clone());
        advisories.push(advisory);
    }
    // A lone layer has no children to flow, so the hint only applies to nested ones.
    if map.flex_count == 0 && map.fixed.is_empty() && map.nested && !map.flex_in_templates() {
        map.warnings.insert(0, NO_AUTO_LAYOUT.into());
    }
    if let Some(stylesheet) = rules {
        map.operations
            .push(Operation::StylesheetInsert { stylesheet });
    }
    Ok(ImportPlan {
        sources: map.provenance,
        operations: map.operations,
        roots: map.roots,
        warnings: map.warnings,
        advisories,
        layer_count: map.layer_count,
        flex_count: map.flex_count,
    })
}

impl Mapper<'_> {
    fn push(&mut self, node: Node) -> Result<NodeId, String> {
        if self.node_count >= self.limit {
            let existing = MAX_NODES.saturating_sub(self.limit);
            let required = self.node_count + 1;
            let total = existing + required;
            let available = self.limit;
            return Err(format!(
                "Import needs at least {required} additional nodes ({total} total with the design's {existing} existing nodes), but only {available} node slots remain under Sheet's {MAX_NODES}-node limit. The import stopped counting at the limit; no layers were imported. Remove layers from the design or reduce the import."
            ));
        }
        let id = node.id().to_owned();
        self.operations.push(Operation::NodeInsert { node });
        self.node_count += 1;
        Ok(id)
    }

    fn warn(&mut self, node: &SceneNode, message: &str) {
        self.warnings.push(format!("{}: {message}", node.name));
    }

    fn roots(
        &mut self,
        nodes: &[&SceneNode],
        page: Option<&str>,
        order: f64,
        origin: [f32; 2],
        reveal_layers: bool,
    ) -> Result<(), String> {
        let min = [
            nodes
                .iter()
                .map(|node| node.x)
                .reduce(f32::min)
                .unwrap_or(0.0),
            nodes
                .iter()
                .map(|node| node.y)
                .reduce(f32::min)
                .unwrap_or(0.0),
        ];
        // Figma pages often sit far from the origin; move every set of roots to `origin`.
        let offset = [origin[0] - min[0], origin[1] - min[1]];
        for (index, node) in nodes.iter().enumerate() {
            let id = self.layer(
                node,
                page,
                order + index as f64 * 1024.0,
                None,
                offset,
                0,
                None,
            )?;
            if reveal_layers {
                self.roots.push(id);
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn layer(
        &mut self,
        source: &SceneNode,
        parent: Option<&str>,
        order: f64,
        parent_layer: Option<&SceneNode>,
        offset: [f32; 2],
        depth: usize,
        overrides: Option<&[grafta_model::SymbolOverride]>,
    ) -> Result<NodeId, String> {
        if depth > 128 {
            return Err("The Figma file contains too many nested layers. Simplify the layer tree and import again.".into());
        }
        self.layer_count += 1;
        self.nested |= parent_layer.is_some();
        let start = self.operations.len();
        let mut overridden;
        let node = if let Some(overrides) = overrides {
            overridden = source.clone();
            for change in overrides.iter().filter(|change| {
                let key = source.override_key.unwrap_or(source.id);
                change.path.as_slice() == [key] || change.path.as_slice() == [source.id]
            }) {
                if let Some(name) = &change.name {
                    overridden.name.clone_from(name);
                }
                if let Some(text) = &change.text {
                    overridden.text = Some(text.clone());
                    overridden.text_runs.clear();
                }
                if let Some(visible) = change.visible {
                    overridden.visible = visible;
                }
                if let Some(fills) = &change.fills {
                    overridden.fills.clone_from(fills);
                }
                if let Some(strokes) = &change.strokes {
                    overridden.strokes.clone_from(strokes);
                }
                if let Some((width, height)) = change.size {
                    overridden.width = width;
                    overridden.height = height;
                }
                if let Some(component) = change.symbol_id {
                    overridden.component_id = Some(component);
                }
            }
            &overridden
        } else {
            source
        };

        let mut styles = self.layout(node, parent_layer, offset, order);
        let vector = !node.fill_geometry.is_empty() || !node.stroke_geometry.is_empty();
        let mut attributes = sheet_model::Props::new();
        attributes.insert(NAME_ATTRIBUTE.into(), node.name.clone());
        self.appearance(node, &mut styles, vector);
        let id = self.push(element(
            parent,
            order,
            Namespace::Html,
            "div",
            attributes,
            styles,
        ))?;
        if vector {
            self.vector(node, &id)?;
        } else if node.node_type.is_vector_shape() {
            self.warn(node, "vector geometry was missing");
        }
        if let Some(text) = &node.text {
            self.text(node, &id, text)?;
        }
        let master = (node.node_type == NodeType::Instance && node.children.is_empty())
            .then(|| self.graph.component_of(node))
            .flatten();
        let children = master.unwrap_or(node);
        if !node.layout.mode.is_auto() {
            let grid = "grid imported with fixed positions";
            let component = (node.node_type == NodeType::Instance)
                .then(|| self.graph.component_of(node))
                .flatten();
            let fixed = if self.grids.contains(&node.id) {
                Some((node.id, grid))
            } else {
                component.and_then(|component| {
                    if self.grids.contains(&component.id) {
                        Some((component.id, grid))
                    } else if component.layout.mode.is_auto() {
                        Some((component.id, "Auto Layout from its component imported with fixed positions"))
                    } else {
                        None
                    }
                })
            };
            if let Some((id, message)) = fixed
                && self.fixed.insert(id)
            {
                self.warn(node, message);
            }
        }
        // Boolean geometry is already composited into its editable SVG paths.
        if !(vector && node.node_type == NodeType::BooleanOperation) {
            let next_overrides = if master.is_some() {
                Some(node.symbol_overrides.as_slice())
            } else {
                overrides
            };
            for (index, child) in self.graph.children(children.id).enumerate() {
                self.layer(
                    child,
                    Some(&id),
                    (index + 1) as f64 * 1024.0,
                    Some(node),
                    [0.0, 0.0],
                    depth + 1,
                    next_overrides,
                )?;
            }
        }
        let range = start..self.operations.len();
        if node.node_type == NodeType::Component && overrides.is_none() {
            self.masters
                .push((node.id, node.name.clone(), range.clone()));
            self.instances.push((node.id, node.name.clone(), range));
        } else if node.node_type == NodeType::Instance {
            if let Some(master) = node.component_id {
                self.instances.push((master, node.name.clone(), range));
            } else {
                self.warn(node, "linked component unavailable");
            }
        }
        Ok(id)
    }

    fn stage_clipboard_components(&mut self) -> usize {
        let visible_layers = self.operations.len();
        let visible_counts = (self.node_count, self.layer_count, self.flex_count);
        let mut defined: HashSet<_> = self.masters.iter().map(|(id, _, _)| *id).collect();
        let mut needed: Vec<_> = self.instances.iter().map(|(id, _, _)| *id).collect();
        while let Some(master) = needed.pop() {
            if !defined.insert(master) {
                continue;
            }
            let Some(source) = self
                .graph
                .node(master)
                .filter(|node| node.node_type == NodeType::Component)
            else {
                continue;
            };
            let first = self.instances.len();
            let (operations, masters, warnings) = (self.operations.len(), self.masters.len(), self.warnings.len());
            let counts = (self.node_count, self.layer_count, self.flex_count);
            let fixed = self.fixed.clone();
            if self.layer(source, None, 0.0, None, [0.0, 0.0], 0, None).is_err() {
                self.operations.truncate(operations);
                self.masters.truncate(masters);
                self.instances.truncate(first);
                self.warnings.truncate(warnings);
                self.fixed = fixed;
                (self.node_count, self.layer_count, self.flex_count) = counts;
                self.warn(source, "component master could not fit; imported its instances as editable layers");
                continue;
            }
            needed.extend(self.instances[first..].iter().map(|(id, _, _)| *id));
        }
        (self.node_count, self.layer_count, self.flex_count) = visible_counts;
        visible_layers
    }

    /// Whether a component kept by `link_components` has an Auto Layout layer.
    fn flex_in_templates(&self) -> bool {
        self.operations.iter().any(|op| {
            matches!(op, Operation::ComponentDefine { template, .. } if template.iter().any(|node| {
                node.as_element().is_some_and(|element| element.styles.contains_key("flex-direction"))
            }))
        })
    }

    fn link_components(
        &mut self,
        visible_layers: usize,
        component_limit: usize,
        instance_limit: usize,
    ) {
        // Keep references before replacement consumes nested ranges. A nested
        // usage belongs to its template, not to one generated live copy.
        let symbols: HashMap<_, _> = self.instances.iter().map(|(master, _, range)| (range.start, *master)).collect();
        let mut components = Vec::new();
        let mut templates = HashMap::new();
        for (figma_id, name, range) in std::mem::take(&mut self.masters) {
            let remaining = component_limit.saturating_sub(components.len());
            if remaining == 0 || range.len() > self.limit.saturating_sub(self.node_count) {
                self.warnings.push(format!(
                    "{name}: imported as a regular layer because the component library is full"
                ));
                continue;
            }
            let nodes: Vec<_> = self.operations[range.clone()]
                .iter()
                .filter_map(|op| match op {
                    Operation::NodeInsert { node } => Some(node),
                    _ => None,
                })
                .collect();
            let mut copies = HashMap::new();
            let mut template = Vec::with_capacity(nodes.len());
            for (offset, original) in nodes.into_iter().enumerate() {
                let parent = original.parent_id().and_then(|id| copies.get(id).cloned());
                let mut node = original.clone();
                let id = match &mut node {
                    Node::Element(element) => {
                        element.id = new_id("element");
                        element.parent_id = parent;
                        if template.is_empty() {
                            for property in ["position", "left", "top", "right", "bottom"] {
                                element.styles.remove(property);
                            }
                        }
                        &element.id
                    }
                    Node::Text(text) => {
                        text.id = new_id("text");
                        text.parent_id = parent;
                        &text.id
                    }
                };
                if offset > 0 && let Some(master) = symbols.get(&(range.start + offset)) {
                    self.provenance.references.insert(id.clone(), master.to_string());
                }
                copies.insert(original.id(), id.clone());
                template.push(node);
            }
            let Some(root) = template.first() else {
                continue;
            };
            let name = if name.trim().is_empty() {
                "Figma component".into()
            } else {
                name.trim().chars().take(200).collect()
            };
            let component = Component {
                id: new_id("component"),
                name,
                template_root_ids: vec![root.id().into()],
                stylesheet_id: None,
                description: None,
                props: text_props(&template),
                program: None,
            };
            self.node_count += template.len();
            self.provenance.definitions.insert(component.id.clone(), figma_id.to_string());
            templates.insert(figma_id, components.len());
            components.push(Operation::ComponentDefine {
                component,
                template,
                stylesheet: None,
            });
        }
        let mut instances = std::mem::take(&mut self.instances);
        instances.retain(|(_, _, range)| range.start < visible_layers);
        // An outer instance already includes the nested content from its template.
        instances.sort_by_key(|(_, _, range)| range.start);
        let mut replacements = Vec::new();
        let mut consumed = 0;
        for (master, name, range) in instances {
            if range.start < consumed {
                continue;
            }
            if let Operation::NodeInsert { node } = &self.operations[range.start] {
                self.provenance.references.insert(node.id().to_owned(), master.to_string());
            }
            let linked = templates
                .get(&master)
                .filter(|_| replacements.len() < instance_limit)
                .and_then(|index| {
                    let Operation::ComponentDefine {
                        component,
                        template,
                        ..
                    } = &components[*index]
                    else {
                        return None;
                    };
                    instance_from_layers(component, template, &self.operations[range.clone()])
                });
            match linked {
                Some(linked) => {
                    consumed = range.end;
                    replacements.push((range, linked));
                }
                None => self.warnings.push(format!(
                    "{name}: component instance imported as editable layers"
                )),
            }
        }
        let mut layers = std::mem::take(&mut self.operations)
            .into_iter()
            .take(visible_layers)
            .enumerate()
            .peekable();
        let mut linked = Vec::new();
        for (range, replacement) in replacements {
            while layers.peek().is_some_and(|(index, _)| *index < range.start) {
                components.extend(layers.next().map(|(_, op)| op));
            }
            for _ in range {
                layers.next();
            }
            linked.extend(replacement);
        }
        components.extend(layers.map(|(_, op)| op));
        // A linked root replaces its entire subtree, so it can be attached after all
        // ordinary layers. Existing bindings then stay small during bulk node inserts.
        components.extend(linked);
        self.operations = components;
    }

    fn layout(
        &mut self,
        node: &SceneNode,
        parent: Option<&SceneNode>,
        offset: [f32; 2],
        order: f64,
    ) -> Styles {
        let mut styles = Styles::new();
        let size = [node.width, node.height];
        let mut sizes = [
            self.measure(node, "width", size[0]),
            self.measure(node, "height", size[1]),
        ];
        let l = &node.layout;
        let flow = parent.is_some_and(|p| p.layout.mode.is_auto()) && l.positioning != "ABSOLUTE";
        if l.mode.is_auto() {
            self.flex_count += 1;
            let vertical = l.mode == LayoutMode::Vertical;
            let primary = usize::from(vertical);
            let counter = 1 - primary;
            for (axis, sizing) in [
                (primary, l.primary_axis_sizing),
                (counter, l.counter_axis_sizing),
            ] {
                sizes[axis] = match sizing {
                    AxisSizing::Hug => "max-content".into(),
                    AxisSizing::Fill if flow => "auto".into(),
                    _ => sizes[axis].clone(),
                };
            }
            put(&mut styles, "display", "flex");
            put(
                &mut styles,
                "flex-direction",
                if vertical { "column" } else { "row" },
            );
            put(
                &mut styles,
                "justify-content",
                alignment(&l.primary_axis_align),
            );
            put(&mut styles, "align-items", alignment(&l.counter_axis_align));
            if l.wrap {
                put(&mut styles, "flex-wrap", "wrap");
                let values = if vertical {
                    [l.item_spacing, l.counter_axis_spacing]
                } else {
                    [l.counter_axis_spacing, l.item_spacing]
                };
                put(
                    &mut styles,
                    "gap",
                    format!("{} {}", px(values[0].max(0.0)), px(values[1].max(0.0))),
                );
                if l.item_spacing < 0.0 || l.counter_axis_spacing < 0.0 {
                    self.warn(node, "negative spacing in a wrapping layout approximated");
                }
            } else {
                put(
                    &mut styles,
                    "gap",
                    self.measure(node, "itemSpacing", l.item_spacing.max(0.0)),
                );
            }
            put(
                &mut styles,
                "padding",
                format!(
                    "{} {} {} {}",
                    self.measure(node, "paddingTop", l.padding_top),
                    self.measure(node, "paddingRight", l.padding_right),
                    self.measure(node, "paddingBottom", l.padding_bottom),
                    self.measure(node, "paddingLeft", l.padding_left)
                ),
            );
        }
        if let Some(text) = &node.text_style {
            match text.text_auto_resize.as_str() {
                "WIDTH_AND_HEIGHT" => sizes = ["max-content".into(), "auto".into()],
                "HEIGHT" => sizes[1] = "auto".into(),
                _ => {}
            }
        }
        put(&mut styles, "box-sizing", "border-box");
        for (name, value) in [
            ("min-width", node.min_width),
            ("max-width", node.max_width),
            ("min-height", node.min_height),
            ("max-height", node.max_height),
        ] {
            if let Some(value) = value.filter(|v| *v >= 0.0) {
                put(&mut styles, name, px(value));
            }
        }
        if let Some(p) = parent.filter(|_| flow) {
            put(&mut styles, "position", "relative");
            let primary = usize::from(p.layout.mode == LayoutMode::Vertical);
            if p.layout.item_spacing < 0.0 && !p.layout.wrap {
                let previous = p
                    .children
                    .iter()
                    .take_while(|id| **id != node.id)
                    .filter_map(|id| self.graph.node(*id))
                    .any(|sibling| sibling.visible && sibling.layout.positioning != "ABSOLUTE");
                if previous || p.children.is_empty() && order > 1024.0 {
                    put(
                        &mut styles,
                        ["margin-left", "margin-top"][primary],
                        px(p.layout.item_spacing),
                    );
                }
            }
            if l.grow > 0.0 {
                put(&mut styles, "flex", format!("{} 1 0px", trim_float(l.grow)));
                sizes[primary] = "auto".into();
            } else {
                put(&mut styles, "flex-shrink", "0");
            }
            if l.align_self == "STRETCH" {
                sizes[1 - primary] = "auto".into();
            }
            if l.align_self != "AUTO" && l.align_self != "INHERIT" {
                put(&mut styles, "align-self", alignment(&l.align_self));
            }
            if p.layout.reverse_z_index {
                put(
                    &mut styles,
                    "z-index",
                    (1_000_000i64 - node_order(p, node)).to_string(),
                );
            }
        } else {
            put(&mut styles, "position", "absolute");
            let left = node.x + offset[0];
            let top = node.y + offset[1];
            put(&mut styles, "left", px(left));
            put(&mut styles, "top", px(top));
            if let Some(parent) = parent {
                constrain(
                    &mut styles,
                    ("left", "right"),
                    &mut sizes[0],
                    node.x,
                    node.width,
                    parent.width,
                    &node.horizontal_constraint,
                );
                constrain(
                    &mut styles,
                    ("top", "bottom"),
                    &mut sizes[1],
                    node.y,
                    node.height,
                    parent.height,
                    &node.vertical_constraint,
                );
            }
        }
        put(&mut styles, "width", &sizes[0]);
        put(&mut styles, "height", &sizes[1]);
        if node.rotation != 0.0 || node.flip_x {
            let scale = if node.flip_x { " scaleX(-1)" } else { "" };
            put(
                &mut styles,
                "transform",
                format!("rotate({}deg){scale}", trim_float(node.rotation)),
            );
        }
        styles
    }

    fn appearance(&mut self, node: &SceneNode, styles: &mut Styles, vector: bool) {
        if !node.visible {
            put(styles, "display", "none");
        }
        if let Some(token) = self.token(node, "opacity") {
            put(
                styles,
                "opacity",
                format!(
                    "var(--{token}, {})",
                    trim_float(node.opacity.clamp(0.0, 1.0))
                ),
            );
        } else if node.opacity < 1.0 {
            put(styles, "opacity", trim_float(node.opacity.clamp(0.0, 1.0)));
        }
        if node.clips_content {
            put(styles, "overflow", "hidden");
        }
        if node.node_type == NodeType::Ellipse {
            put(styles, "border-radius", "50%");
            if node
                .arc
                .is_some_and(|(start, end, inner)| start.abs() > 0.01 || end < 6.27 || inner > 0.0)
            {
                self.warn(node, "ellipse arc approximated");
            }
        } else if self.token(node, "cornerRadius").is_some() && node.corner_radii.is_uniform() {
            put(
                styles,
                "border-radius",
                self.measure(node, "cornerRadius", node.corner_radii.top_left),
            );
        } else if !node.corner_radii.is_zero() {
            put(styles, "border-radius", node.corner_radii.to_css());
        }
        if node.is_mask {
            self.warn(node, "mask imported as a regular layer");
        }
        if let Some(blend) = &node.blend_mode
            && matches!(
                blend.as_str(),
                "MULTIPLY"
                    | "SCREEN"
                    | "OVERLAY"
                    | "DARKEN"
                    | "LIGHTEN"
                    | "COLOR_DODGE"
                    | "COLOR_BURN"
                    | "HARD_LIGHT"
                    | "SOFT_LIGHT"
                    | "DIFFERENCE"
                    | "EXCLUSION"
                    | "HUE"
                    | "SATURATION"
                    | "COLOR"
                    | "LUMINOSITY"
            )
        {
            put(
                styles,
                "mix-blend-mode",
                blend.to_ascii_lowercase().replace('_', "-"),
            );
        }
        if let Some(text) = &node.text_style {
            put(styles, "font-family", font_family(&text.font_family));
            put(
                styles,
                "font-size",
                self.measure(node, "fontSize", text.font_size),
            );
            put(styles, "font-weight", text.font_weight.to_string());
            put(
                styles,
                "font-style",
                if text.italic { "italic" } else { "normal" },
            );
            put(
                styles,
                "white-space",
                if text.text_auto_resize == "WIDTH_AND_HEIGHT" {
                    "pre"
                } else {
                    "pre-wrap"
                },
            );
            put(
                styles,
                "text-align",
                text.text_align_horizontal.to_ascii_lowercase(),
            );
            if let Some(line_height) = text.line_height {
                put(styles, "line-height", line_height.to_css());
            }
            if let Some(max_lines) = text.max_lines.filter(|lines| *lines > 0) {
                put(styles, "line-clamp", max_lines.to_string());
                put(styles, "overflow", "hidden");
            }
            if let Some(spacing) = text.letter_spacing {
                put(styles, "letter-spacing", spacing.to_letter_spacing_css());
            }
            text_options(styles, &text.text_decoration, &text.text_case);
            if let Some(fill) = node.fills.iter().find_map(|fill| self.solid(fill)) {
                put(styles, "color", fill);
            }
            if !node.paragraphs.is_empty() {
                self.warn(node, "list formatting approximated as plain paragraphs");
            }
        } else if !vector {
            self.background(node, styles);
        }
        let mut shadows = Vec::new();
        if !vector
            && let Some(color) = node.visible_strokes().find_map(|fill| self.solid(fill))
            && node.stroke_weight > 0.0
        {
            if node.stroke_align == "INSIDE" {
                shadows.push(format!("inset 0 0 0 {} {color}", px(node.stroke_weight)));
            } else {
                let outer = if node.stroke_align == "CENTER" {
                    node.stroke_weight / 2.0
                } else {
                    node.stroke_weight
                };
                shadows.push(format!("0 0 0 {} {color}", px(outer)));
                if node.stroke_align == "CENTER" {
                    shadows.push(format!("inset 0 0 0 {} {color}", px(outer)));
                }
            }
            if node.stroke_weights.is_some() || !node.dash_pattern.is_empty() {
                self.warn(node, "per-side or dashed stroke approximated");
            }
        }
        for effect in node.effects.iter().filter(|effect| effect.visible) {
            match (effect.effect_type, effect.to_css()) {
                (EffectType::DropShadow | EffectType::InnerShadow, Some(css)) => shadows.push(css),
                (EffectType::LayerBlur, Some(css)) => put(styles, "filter", css),
                (EffectType::BackgroundBlur, Some(css)) => put(styles, "backdrop-filter", css),
                _ => self.warn(node, "unsupported effect omitted"),
            }
        }
        if !shadows.is_empty() {
            put(styles, "box-shadow", shadows.join(", "));
        }
    }

    fn solid(&self, fill: &Fill) -> Option<String> {
        if !fill.visible || fill.fill_type != FillType::Solid {
            return None;
        }
        let color = fill.color.map(|color| color.to_css(fill.opacity));
        match fill.variable_id.and_then(|id| self.tokens.get(&id)) {
            Some(token) if fill.opacity >= 0.999 => Some(match color {
                Some(fallback) => format!("var(--{token}, {fallback})"),
                None => format!("var(--{token})"),
            }),
            _ => color,
        }
    }

    fn background(&mut self, node: &SceneNode, styles: &mut Styles) {
        let mut layers = Vec::new();
        let mut sizes = Vec::new();
        let mut repeats = Vec::new();
        let mut paints = node.fills.iter().filter(|fill| fill.visible).peekable();
        while let Some(fill) = paints.next() {
            let mut size = "auto";
            let mut repeat = "no-repeat";
            let layer = if let Some(color) = self.solid(fill) {
                if paints.peek().is_none() {
                    put(styles, "background-color", color);
                    continue;
                }
                Some(format!("linear-gradient({color}, {color})"))
            } else if fill.fill_type == FillType::Image {
                let url = fill
                    .image_hash
                    .as_ref()
                    .and_then(|hash| self.sources.get(hash));
                size = match fill.image_scale_mode.as_deref() {
                    Some("FIT") => "contain",
                    Some("TILE") => {
                        repeat = "repeat";
                        "auto"
                    }
                    _ => "cover",
                };
                if url.is_none() {
                    self.warn(
                        node,
                        "image missing. Import the .fig file or link to include image fills",
                    );
                    put(styles, "background-color", "#d4d4d8");
                }
                url.map(|url| format!("url({url})"))
            } else {
                if matches!(
                    fill.fill_type,
                    FillType::GradientDiamond
                        | FillType::GradientRadial
                        | FillType::GradientAngular
                ) {
                    self.warn(node, "gradient geometry approximated");
                }
                let value = fill_to_css(fill);
                if value.is_none() {
                    self.warn(node, "unsupported fill omitted");
                }
                value
            };
            if let Some(layer) = layer {
                layers.push(layer);
                sizes.push(size);
                repeats.push(repeat);
            }
        }
        if !layers.is_empty() {
            put(styles, "background-image", layers.join(", "));
            put(styles, "background-size", sizes.join(", "));
            put(styles, "background-repeat", repeats.join(", "));
            put(styles, "background-position", "center");
        }
    }

    fn vector(&mut self, node: &SceneNode, id: &str) -> Result<(), String> {
        let (min_x, min_y, max_x, max_y) =
            node.vector_bounds
                .unwrap_or((0.0, 0.0, node.width, node.height));
        let view_box = format!(
            "{} {} {} {}",
            trim_float(min_x),
            trim_float(min_y),
            trim_float((max_x - min_x).max(1.0)),
            trim_float((max_y - min_y).max(1.0))
        );
        let mut attributes = sheet_model::Props::new();
        attributes.insert("viewBox".into(), view_box);
        let mut styles = Styles::new();
        put(&mut styles, "width", "100%");
        put(&mut styles, "height", "100%");
        put(&mut styles, "display", "block");
        let svg = self.push(element(
            Some(id),
            1.0,
            Namespace::Svg,
            "svg",
            attributes,
            styles,
        ))?;
        let fills = node
            .fills
            .iter()
            .find_map(|fill| self.solid(fill))
            .unwrap_or_else(|| "none".into());
        let strokes = node
            .strokes
            .iter()
            .find_map(|fill| self.solid(fill))
            .unwrap_or_else(|| "none".into());
        for (index, (path, color)) in node
            .fill_geometry
            .iter()
            .map(|p| (p, &fills))
            .chain(node.stroke_geometry.iter().map(|p| (p, &strokes)))
            .enumerate()
        {
            let variable = color.starts_with("var(");
            let mut attributes = sheet_model::Props::new();
            attributes.insert("d".into(), path.d.clone());
            attributes.insert("fill-rule".into(), path.fill_rule.clone());
            attributes.insert(
                "fill".into(),
                if variable {
                    "currentColor".into()
                } else {
                    color.clone()
                },
            );
            let mut style = Styles::new();
            if variable {
                style.insert("color".into(), color.clone());
            }
            self.push(element(
                Some(&svg),
                index as f64,
                Namespace::Svg,
                "path",
                attributes,
                style,
            ))?;
        }
        if node
            .fills
            .iter()
            .chain(&node.strokes)
            .any(|fill| fill.visible && fill.fill_type != FillType::Solid)
        {
            self.warn(node, "non-solid vector fill omitted");
        }
        Ok(())
    }

    fn text(&mut self, node: &SceneNode, id: &str, text: &str) -> Result<(), String> {
        let mut from = 0;
        let mut order = 1.0;
        let offsets = (!node.text_runs.is_empty()).then(|| utf16_offsets(text)).unwrap_or_default();
        let byte_at = |offset| offsets.get(offset).copied().unwrap_or(text.len());
        for run in &node.text_runs {
            let start = byte_at(run.start).max(from);
            let end = byte_at(run.end).max(start);
            if start > from {
                self.push(text_node(id, order, &text[from..start]))?;
                order += 1.0;
            }
            if end > start {
                let mut styles = self.run_styles(run);
                let (tag, attributes) = match run
                    .hyperlink
                    .as_deref()
                    .filter(|url| sheet_model::interactions::web_url(url))
                {
                    Some(url) => {
                        styles
                            .entry("color".into())
                            .or_insert_with(|| "inherit".into());
                        styles
                            .entry("text-decoration".into())
                            .or_insert_with(|| "inherit".into());
                        let mut attributes = sheet_model::Props::new();
                        attributes.insert("href".into(), url.into());
                        ("a", attributes)
                    }
                    None => ("span", sheet_model::Props::new()),
                };
                let span = self.push(element(
                    Some(id),
                    order,
                    Namespace::Html,
                    tag,
                    attributes,
                    styles,
                ))?;
                self.push(text_node(&span, 1.0, &text[start..end]))?;
                order += 1.0;
            }
            from = end;
        }
        if from < text.len() {
            self.push(text_node(id, order, &text[from..]))?;
        }
        Ok(())
    }

    fn token(&self, node: &SceneNode, key: &str) -> Option<&str> {
        node.bound_variables
            .get(key)
            .and_then(|id| self.tokens.get(id))
            .map(String::as_str)
    }

    fn measure(&self, node: &SceneNode, key: &str, value: f32) -> String {
        match self.token(node, key) {
            Some(token) => format!("calc(var(--{token}, {}) * 1px)", trim_float(value)),
            None => px(value),
        }
    }

    fn run_styles(&self, run: &TextRun) -> Styles {
        let mut styles = Styles::new();
        if let Some(family) = &run.font_family {
            put(&mut styles, "font-family", font_family(family));
        }
        if let Some(style) = &run.font_style {
            put(
                &mut styles,
                "font-weight",
                style_to_weight(style).to_string(),
            );
            put(
                &mut styles,
                "font-style",
                if style.to_ascii_lowercase().contains("italic") {
                    "italic"
                } else {
                    "normal"
                },
            );
        }
        if let Some(size) = run.font_size {
            put(&mut styles, "font-size", px(size));
        }
        if let Some(spacing) = run.letter_spacing {
            put(
                &mut styles,
                "letter-spacing",
                spacing.to_letter_spacing_css(),
            );
        }
        if let Some(height) = run.line_height {
            put(&mut styles, "line-height", height.to_css());
        }
        if let Some(color) = run
            .fills
            .as_ref()
            .and_then(|fills| fills.iter().find_map(|f| self.solid(f)))
        {
            put(&mut styles, "color", color);
        }
        text_options(
            &mut styles,
            run.text_decoration.as_deref().unwrap_or(""),
            run.text_case.as_deref().unwrap_or(""),
        );
        styles
    }
}

fn put(styles: &mut Styles, key: &str, value: impl Into<String>) {
    styles.insert(key.into(), value.into());
}

fn px(value: f32) -> String {
    format!(
        "{}px",
        trim_float(if value.is_finite() { value } else { 0.0 })
    )
}

fn alignment(value: &str) -> &'static str {
    match value {
        "CENTER" => "center",
        "MAX" => "flex-end",
        "SPACE_BETWEEN" => "space-between",
        "STRETCH" => "stretch",
        "BASELINE" => "baseline",
        _ => "flex-start",
    }
}

fn node_order(parent: &SceneNode, node: &SceneNode) -> i64 {
    parent
        .children
        .iter()
        .position(|id| *id == node.id)
        .unwrap_or(0) as i64
}

fn constrain(
    styles: &mut Styles,
    (near, far): (&str, &str),
    size: &mut String,
    offset: f32,
    extent: f32,
    total: f32,
    constraint: &str,
) {
    let trailing = total - offset - extent;
    match constraint {
        "MAX" | "RIGHT" | "BOTTOM" => {
            styles.remove(near);
            put(styles, far, px(trailing));
        }
        "STRETCH" | "LEFT_RIGHT" | "TOP_BOTTOM" => {
            put(styles, far, px(trailing));
            *size = "auto".into();
        }
        "CENTER" => {
            let from_center = offset - total / 2.0;
            let sign = if from_center < 0.0 { '-' } else { '+' };
            put(
                styles,
                near,
                format!("calc(50% {sign} {})", px(from_center.abs())),
            );
        }
        "SCALE" if total > 0.0 => {
            put(
                styles,
                near,
                format!("{}%", trim_float(100.0 * offset / total)),
            );
            *size = format!("{}%", trim_float(100.0 * extent / total));
        }
        _ => {}
    }
}

fn element(
    parent: Option<&str>,
    order: f64,
    namespace: Namespace,
    tag: &str,
    attributes: sheet_model::Props,
    styles: Styles,
) -> Node {
    Node::Element(ElementNode {
        id: new_id("element"),
        parent_id: parent.map(str::to_owned),
        order,
        namespace,
        tag: tag.into(),
        attributes,
        styles,
    })
}

fn text_node(parent: &str, order: f64, text: &str) -> Node {
    Node::Text(TextNode {
        id: new_id("text"),
        parent_id: Some(parent.into()),
        order,
        text: text.into(),
    })
}

fn font_family(name: &str) -> String {
    format!(
        "\"{}\", sans-serif",
        name.replace(['"', '\\', '\n', '\r', ';', '{', '}', '<', '>'], "")
    )
}

fn text_options(styles: &mut Styles, decoration: &str, case: &str) {
    if let Some(value) = match decoration {
        "UNDERLINE" => Some("underline"),
        "STRIKETHROUGH" => Some("line-through"),
        "NONE" => Some("none"),
        _ => None,
    } {
        put(styles, "text-decoration", value);
    }
    if let Some(value) = match case {
        "UPPER" => Some("uppercase"),
        "LOWER" => Some("lowercase"),
        "TITLE" => Some("capitalize"),
        "ORIGINAL" => Some("none"),
        _ => None,
    } {
        put(styles, "text-transform", value);
    }
}

fn utf16_offsets(text: &str) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(text.len() + 1);
    for (index, ch) in text.char_indices() {
        offsets.push(index);
        if ch.len_utf16() == 2 {
            offsets.push(index + ch.len_utf8());
        }
    }
    offsets.push(text.len());
    offsets
}

fn tokens(doc: &Document, graph: &SceneGraph) -> (HashMap<Guid, String>, Option<StyleSheet>) {
    let mut used: HashSet<_> = doc.variables().into_keys().collect();
    let mut names = HashMap::new();
    for (&id, variable) in &graph.variables {
        let base = format!("figma-{}", slug(&variable.name));
        let mut name = base.clone();
        let mut count = 1;
        while !used.insert(name.clone()) {
            count += 1;
            name = format!("{base}-{count}");
        }
        names.insert(id, name);
    }
    let mut declarations = BTreeMap::<String, Styles>::new();
    let mut occupied = HashSet::new();
    let mut selectors = HashMap::new();
    for (&collection_id, collection) in &graph.collections {
        for mode in collection.modes.iter().skip(1) {
            let Some(id) = mode.id.declared() else { continue };
            let base = format!("figma-{}", slug(&mode.name));
            let mut name = base.clone();
            let mut suffix = 1;
            while !occupied.insert(name.clone()) {
                suffix += 1;
                name = format!("{base}-{suffix}");
            }
            selectors.insert((collection_id, id), sheet_model::variables::mode_selector(&name));
        }
    }
    for (&id, variable) in &graph.variables {
        let selector = |mode| selectors.get(&(variable.collection_id, mode)).cloned().unwrap_or_else(|| ":root".into());
        for (&mode, value) in &variable.values_by_mode {
            let css = match value {
                VariableValue::Color { value } => value.to_css(1.0),
                VariableValue::Float { value } => trim_float(*value),
                VariableValue::String { value } => {
                    font_family(value).trim_end_matches(", sans-serif").into()
                }
                VariableValue::Boolean { value } => value.to_string(),
                VariableValue::Alias { variable_id } => match names.get(variable_id) {
                    Some(name) => format!("var(--{name})"),
                    None => continue,
                },
            };
            declarations
                .entry(selector(mode))
                .or_default()
                .insert(format!("--{}", names[&id]).into(), css);
        }
    }
    if declarations.is_empty() {
        return (names, None);
    }
    let mut stylesheet = StyleSheet {
        id: new_id("stylesheet"),
        name: "Figma variables".into(),
        order: doc
            .ordered_stylesheets()
            .last()
            .map_or(0.0, |sheet| sheet.order + 1024.0),
        rules: Default::default(),
        rule_order: Vec::new(),
    };
    for (index, (selector, declarations)) in declarations.into_iter().enumerate() {
        let id = new_id("rule");
        stylesheet.rule_order.push(id.clone());
        stylesheet.rules.insert(
            id.clone(),
            StyleRule {
                id,
                selector,
                declarations,
                conditions: Vec::new(),
                order: index as f64,
            },
        );
    }
    (names, Some(stylesheet))
}

fn slug(name: &str) -> String {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase()
        .chars()
        .take(48)
        .collect::<String>()
}

// Keep an instance linked when its subtree can be recreated without losing authored
// content. Root appearance and placement differences remain ordinary Sheet overrides.
fn instance_from_layers(
    component: &Component,
    template: &[Node],
    layers: &[Operation],
) -> Option<Vec<Operation>> {
    if layers.len() != template.len() {
        return None;
    }
    let Operation::NodeInsert {
        node: Node::Element(root),
    } = layers.first()?
    else {
        return None;
    };
    let base = template.first()?.as_element()?;
    if (root.tag.as_str(), root.namespace) != (base.tag.as_str(), base.namespace) {
        return None;
    }
    let mut parents = HashMap::from([(root.id.as_str(), base.id.as_str())]);
    let mut props = BTreeMap::new();
    for (layer, model) in layers.iter().zip(template).skip(1) {
        let Operation::NodeInsert { node } = layer else {
            return None;
        };
        let parent = node
            .parent_id()
            .and_then(|parent| parents.get(parent).copied());
        let same = match (node, model) {
            (Node::Element(a), Node::Element(b)) => {
                a.namespace == b.namespace
                    && a.tag == b.tag
                    && a.attributes == b.attributes
                    && a.styles == b.styles
            }
            (Node::Text(a), Node::Text(b)) if a.text == b.text => true,
            (Node::Text(a), Node::Text(b)) => {
                let prop = component.props.iter().find(
                    |prop| matches!(&prop.kind, PropKind::Text { target } if *target == b.id),
                )?;
                let value = PropValue::Text(a.text.clone());
                component.check_value(&prop.name, &value).ok()?;
                props.insert(prop.name.clone(), value);
                true
            }
            _ => false,
        };
        if !same || parent != model.parent_id() || node.order() != model.order() {
            return None;
        }
        parents.insert(node.id(), model.id());
    }
    let instance_id = new_id("instance");
    let mut ops = vec![Operation::InstanceCreate {
        id: Some(instance_id.clone()),
        root_id: Some(root.id.clone()),
        component_id: component.id.clone(),
        parent_id: root.parent_id.clone(),
        order: root.order,
        props,
        slots: BTreeMap::new(),
    }];
    let attributes = record_changes(&base.attributes, &root.attributes);
    let properties = record_changes(&base.styles, &root.styles);
    if !attributes.is_empty() || !properties.is_empty() {
        ops.push(Operation::InstanceSetOverride {
            instance_id,
            id: root.id.clone(),
            value: Override::Attributes {
                attributes,
                properties,
            },
        });
    }
    Some(ops)
}

fn record_changes(base: &Styles, live: &Styles) -> BTreeMap<String, Option<String>> {
    base.keys()
        .chain(live.keys())
        .filter(|key| base.get(*key) != live.get(*key))
        .map(|key| (key.to_string(), live.get(key).cloned()))
        .collect()
}

fn text_props(template: &[Node]) -> Vec<PropDef> {
    let elements: HashMap<_, _> = template
        .iter()
        .filter_map(Node::as_element)
        .map(|node| (node.id.as_str(), node))
        .collect();
    let mut props: Vec<PropDef> = Vec::new();
    for node in template
        .iter()
        .filter(|node| matches!(node, Node::Text(_)))
        .take(MAX_PROPS)
    {
        let label = node
            .parent_id()
            .and_then(|id| elements.get(id))
            .and_then(|node| node.attributes.get(NAME_ATTRIBUTE))
            .map_or("Text", String::as_str);
        let names: Vec<_> = props.iter().map(|prop| prop.name.as_str()).collect();
        props.push(PropDef {
            name: prop_name_from(label, &names),
            kind: PropKind::Text {
                target: node.id().into(),
            },
        });
    }
    props
}
