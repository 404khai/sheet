//! Plans a Penpot import as Sheet operations, board by board.

use std::collections::HashSet;

use serde_json::Value;
use sheet_model::{
    Document, ElementNode, MAX_NODES, NAME_ATTRIBUTE, Namespace, Node, NodeId, Operation, Props,
    TextNode,
    frames::{FrameSpec, PageSpec, frame_node, page_node},
    new_id,
};

use crate::{Fill, PenpotImport, PenpotPage, ROOT_ID, Shape};

pub enum Placement<'a> {
    Pages,
    Selection {
        page: Option<&'a str>,
        origin: [f32; 2],
    },
}

pub struct ImportPlan {
    pub operations: Vec<Operation>,
    pub roots: Vec<NodeId>,
    pub layer_count: usize,
    pub warnings: Vec<String>,
}

pub(crate) fn plan(
    import: &PenpotImport,
    doc: &Document,
    placement: Placement<'_>,
) -> Result<ImportPlan, String> {
    let mut map = Mapper {
        operations: Vec::new(),
        roots: Vec::new(),
        warnings: import.warnings.clone(),
        layer_count: 0,
        node_count: 0,
        limit: MAX_NODES.saturating_sub(doc.nodes.len()),
    };
    match placement {
        Placement::Pages => {
            let mut pages = import.pages.iter();
            let mut order = doc.next_order(None);
            if doc.nodes.is_empty()
                && let Some(first) = pages.next()
            {
                map.operations.push(Operation::PageSetName {
                    name: Some(first.name.clone()),
                });
                map.page_roots(first, None, 1024.0, [0.0, 0.0])?;
                order += 1024.0;
            }
            let (width, height) = doc.page_box();
            for page in pages {
                let id = map.push(page_node(PageSpec {
                    name: &page.name,
                    order,
                    width,
                    height,
                    background: None,
                    open: true,
                }))?;
                if let Some(background) = page
                    .background
                    .as_deref()
                    .and_then(|color| css_color(color, None))
                    && let Some(Operation::NodeInsert {
                        node: Node::Element(element),
                    }) = map.operations.last_mut()
                {
                    element.styles.insert("background".into(), background);
                }
                map.roots.push(id.clone());
                order += 1024.0;
                map.page_roots(page, Some(&id), 1024.0, [0.0, 0.0])?;
            }
        }
        Placement::Selection { page, origin } => {
            if page.is_some_and(|id| !doc.is_page_node(id)) {
                return Err(
                    "The destination page was removed. Switch to another page and import again."
                        .into(),
                );
            }
            let Some(first) = import.pages.first() else {
                return Err("The Penpot file has no pages to import.".into());
            };
            let order = doc.next_order(page);
            map.page_roots(first, page, order, [origin[0] as f64, origin[1] as f64])?;
        }
    }
    if map.layer_count == 0 {
        return Err("No editable Penpot layers were found. Import a .penpot file that contains boards, shapes or text.".into());
    }
    Ok(ImportPlan {
        operations: map.operations,
        roots: map.roots,
        layer_count: map.layer_count,
        warnings: map.warnings,
    })
}

struct Mapper {
    operations: Vec<Operation>,
    roots: Vec<NodeId>,
    warnings: Vec<String>,
    layer_count: usize,
    node_count: usize,
    limit: usize,
}

impl Mapper {
    fn push(&mut self, node: Node) -> Result<NodeId, String> {
        if self.node_count >= self.limit {
            let existing = MAX_NODES.saturating_sub(self.limit);
            let required = self.node_count + 1;
            let total = existing + required;
            return Err(format!(
                "Import needs at least {required} additional nodes ({total} total with the design's {existing} existing nodes), but only {} node slots remain under Sheet's {MAX_NODES}-node limit. No layers were imported. Remove layers from the design or reduce the import.",
                self.limit
            ));
        }
        let id = node.id().to_owned();
        self.operations.push(Operation::NodeInsert { node });
        self.node_count += 1;
        self.layer_count += 1;
        Ok(id)
    }

    fn warn(&mut self, layer: &str, message: &str) {
        self.warnings.push(format!("{layer}: {message}"));
    }

    /// Places a Penpot page's top-level shapes at `origin`, shifted together so the
    /// page's top-left shape lands on `origin` instead of far outside the canvas.
    fn page_roots(
        &mut self,
        page: &PenpotPage,
        parent: Option<&str>,
        mut order: f64,
        origin: [f64; 2],
    ) -> Result<(), String> {
        let mut min = [f64::INFINITY, f64::INFINITY];
        for id in &page.roots {
            if let Some(shape) = page.shapes.get(id)
                && matches!(
                    shape.kind.as_str(),
                    "frame" | "group" | "rect" | "circle" | "text"
                )
            {
                let (x, y) = shape.position();
                min[0] = min[0].min(x);
                min[1] = min[1].min(y);
            }
        }
        if !min[0].is_finite() {
            min = [0.0, 0.0];
        }
        let offset = [origin[0] - min[0], origin[1] - min[1]];
        let mut seen = HashSet::new();
        for id in &page.roots {
            if let Some(root) = self.layer(page, id, parent, order, offset, None, 0, &mut seen)? {
                self.roots.push(root);
            }
            order += 1024.0;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn layer(
        &mut self,
        page: &PenpotPage,
        id: &str,
        parent: Option<&str>,
        order: f64,
        root_offset: [f64; 2],
        parent_position: Option<(f64, f64)>,
        depth: usize,
        seen: &mut HashSet<String>,
    ) -> Result<Option<NodeId>, String> {
        if depth > 64 {
            self.warn(id, "layers are nested deeper than Sheet imports.");
            return Ok(None);
        }
        if !seen.insert(id.to_owned()) {
            self.warn(id, "a cycle in the Penpot layer tree was ignored.");
            return Ok(None);
        }
        let Some(shape) = page.shapes.get(id).cloned() else {
            return Ok(None);
        };
        let label = shape.label().to_owned();
        let kind = shape.kind.as_str();
        if !matches!(kind, "frame" | "group" | "rect" | "circle" | "text") {
            self.warn(&label, &format!("{kind} layers are not imported yet."));
            return Ok(None);
        }
        let (x, y) = shape.position();
        let (left, top) = match parent_position {
            Some((px, py)) => (x - px, y - py),
            None => (x + root_offset[0], y + root_offset[1]),
        };
        let (width, height) = shape.size();
        if !matches!(kind, "group") && width <= 0.0 && height <= 0.0 {
            self.warn(&label, "a shape without a size was dropped.");
            return Ok(None);
        }

        let mut node = if kind == "frame" {
            let mut node = frame_node(FrameSpec {
                parent: parent.map(str::to_owned),
                order,
                name: &label,
                width,
                height,
                left,
                top,
            });
            if let Node::Element(element) = &mut node {
                element
                    .styles
                    .insert("background".into(), "transparent".into());
                element
                    .styles
                    .insert("box-sizing".into(), "border-box".into());
                if shape.show_content == Some(true) {
                    element.styles.insert("overflow".into(), "visible".into());
                }
            }
            node
        } else {
            let mut element = ElementNode {
                id: new_id("element"),
                parent_id: parent.map(str::to_owned),
                order,
                namespace: Namespace::Html,
                tag: "div".into(),
                attributes: Props::new(),
                styles: Props::new(),
            };
            element
                .attributes
                .insert(NAME_ATTRIBUTE.into(), label.clone());
            for (key, value) in [
                ("position", "absolute".to_owned()),
                ("left", px(left)),
                ("top", px(top)),
                ("width", px(width)),
                ("height", px(height)),
                ("box-sizing", "border-box".to_owned()),
            ] {
                element.styles.insert(key.into(), value);
            }
            if kind == "group" {
                element.styles.insert("overflow".into(), "visible".into());
            }
            Node::Element(element)
        };

        self.apply_appearance(&shape, &label, kind, &mut node);
        let element_id = self.push(node)?;

        match kind {
            "frame" | "group" => {
                let children = if !shape.shapes.is_empty() {
                    shape.shapes.clone()
                } else {
                    let mut ids: Vec<String> = page
                        .shapes
                        .iter()
                        .filter(|(child_id, child)| {
                            *child_id != ROOT_ID && child.parent_id.as_deref() == Some(id)
                        })
                        .map(|(child_id, _)| child_id.clone())
                        .collect();
                    ids.sort();
                    ids
                };
                let mut child_order = 1024.0;
                for child in children {
                    self.layer(
                        page,
                        &child,
                        Some(&element_id),
                        child_order,
                        root_offset,
                        Some((x, y)),
                        depth + 1,
                        seen,
                    )?;
                    child_order += 1024.0;
                }
            }
            "text" => {
                let text = text_content(&shape, &label, &mut self.warnings);
                let mut text_node = TextNode {
                    id: new_id("text"),
                    parent_id: Some(element_id.clone()),
                    order: 1024.0,
                    text: text.text,
                };
                if let Some(element) = self.text_element(&element_id) {
                    for (key, value) in text.styles {
                        element.styles.insert(key.into(), value);
                    }
                }
                self.push_text(&mut text_node)?;
            }
            _ => {}
        }
        Ok(Some(element_id))
    }

    fn text_element(&mut self, id: &str) -> Option<&mut ElementNode> {
        for operation in self.operations.iter_mut().rev() {
            if let Operation::NodeInsert {
                node: Node::Element(element),
            } = operation
                && element.id == id
            {
                return Some(element);
            }
        }
        None
    }

    fn push_text(&mut self, node: &mut TextNode) -> Result<NodeId, String> {
        let id = node.id.clone();
        if self.node_count >= self.limit {
            let existing = MAX_NODES.saturating_sub(self.limit);
            let required = self.node_count + 1;
            return Err(format!(
                "Import needs at least {required} additional nodes ({} total with the design's {existing} existing nodes), but only {} node slots remain under Sheet's {MAX_NODES}-node limit. No layers were imported.",
                existing + required,
                self.limit
            ));
        }
        self.operations.push(Operation::NodeInsert {
            node: Node::Text(node.clone()),
        });
        self.node_count += 1;
        Ok(id)
    }

    fn apply_appearance(&mut self, shape: &Shape, label: &str, kind: &str, node: &mut Node) {
        let Node::Element(element) = node else { return };
        if shape.hidden == Some(true) {
            element.styles.insert("display".into(), "none".into());
        }
        if let Some(opacity) = shape.opacity.filter(|opacity| *opacity < 1.0) {
            element
                .styles
                .insert("opacity".into(), number(opacity.clamp(0.0, 1.0)));
        }
        if shape.rotated() {
            self.warn(
                label,
                "rotation and skew are not imported yet; the layer stays upright.",
            );
        }
        if shape.shadow.as_ref().is_some_and(present) {
            self.warn(label, "shadows are not imported yet.");
        }
        if shape.blur.as_ref().is_some_and(present) {
            self.warn(label, "blur is not imported yet.");
        }
        if shape.interactions.as_ref().is_some_and(present) {
            self.warn(label, "prototype links are not imported yet.");
        }
        if shape.grids.as_ref().is_some_and(present) {
            self.warn(label, "layout grids are not imported yet.");
        }
        if shape.applied_tokens.as_ref().is_some_and(present) {
            self.warn(
                label,
                "Penpot design tokens are not imported; their resolved values were kept.",
            );
        }
        if kind == "circle" {
            element.styles.insert("border-radius".into(), "50%".into());
        } else if kind != "text" {
            match node_radius(shape) {
                Ok(Some(radius)) => {
                    element.styles.insert("border-radius".into(), px(radius));
                }
                Ok(None) => {}
                Err(()) => self.warn(
                    label,
                    "per-corner radii are not imported yet; the layer has square corners.",
                ),
            }
        }

        if kind != "text" && shape.fills.is_empty() && kind == "frame" {
            element
                .styles
                .insert("background".into(), "transparent".into());
        }
        let mut kept_fill = false;
        for fill in &shape.fills {
            if fill.fill_color_gradient.is_some()
                || fill.fill_image.is_some()
                || fill.fill_opacity_gradient.is_some()
            {
                self.warn(label, "gradient and image fills are not imported yet.");
                continue;
            }
            let Some(color) = fill.fill_color.as_deref() else {
                continue;
            };
            if kept_fill {
                self.warn(
                    label,
                    "additional fills were dropped; the first fill was kept.",
                );
                continue;
            }
            if let Some(css) = css_color(color, fill.fill_opacity) {
                element.styles.insert("background".into(), css);
                kept_fill = true;
            }
        }
        self.apply_stroke(shape, label, element);
    }

    fn apply_stroke(&mut self, shape: &Shape, label: &str, element: &mut ElementNode) {
        let Some(stroke) = shape.strokes.first() else {
            return;
        };
        if shape.strokes.len() > 1 {
            self.warn(
                label,
                "additional strokes were dropped; the first stroke was kept.",
            );
        }
        if stroke.stroke_color_gradient.is_some() || stroke.stroke_image.is_some() {
            self.warn(label, "gradient and image strokes are not imported yet.");
            return;
        }
        let Some(color) = stroke
            .stroke_color
            .as_deref()
            .and_then(|c| css_color(c, stroke.stroke_opacity))
        else {
            return;
        };
        let style = match stroke.stroke_style.as_deref().unwrap_or("solid") {
            "solid" => "solid",
            "dashed" => "dashed",
            "dotted" => "dotted",
            other => {
                self.warn(
                    label,
                    &format!("the {other} stroke style is not imported yet."),
                );
                return;
            }
        };
        let width = stroke.stroke_width.unwrap_or(1.0);
        if width <= 0.0 {
            return;
        }
        let alignment = stroke.stroke_alignment.as_deref().unwrap_or("center");
        if matches!(alignment, "center" | "outer" | "outside") {
            self.warn(
                label,
                "the Penpot stroke alignment was approximated as an inside border.",
            );
        }
        element
            .styles
            .insert("border".into(), format!("{} {style} {color}", px(width)));
    }
}

fn present(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        _ => true,
    }
}

fn node_radius(shape: &Shape) -> Result<Option<f64>, ()> {
    let radii = [
        shape.r1.unwrap_or(0.0),
        shape.r2.unwrap_or(0.0),
        shape.r3.unwrap_or(0.0),
        shape.r4.unwrap_or(0.0),
    ];
    let first = radii[0];
    if radii.iter().any(|r| (*r - first).abs() > 1e-6) {
        return Err(());
    }
    Ok((first > 0.0).then_some(first))
}

fn number(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded}")
    }
}

fn px(value: f64) -> String {
    format!("{}px", number(value))
}

pub(crate) fn css_color(hex: &str, opacity: Option<f64>) -> Option<String> {
    let hex = hex.trim().strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    let (r, g, b, alpha) = match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1].repeat(2), 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2].repeat(2), 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3].repeat(2), 16).ok()?;
            (r, g, b, 1.0)
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            (r, g, b, 1.0)
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            (r, g, b, f64::from(a) / 255.0)
        }
        _ => return None,
    };
    let alpha = (alpha * opacity.unwrap_or(1.0)).clamp(0.0, 1.0);
    if alpha >= 1.0 {
        Some(format!("#{r:02X}{g:02X}{b:02X}"))
    } else {
        Some(format!("rgba({r}, {g}, {b}, {})", number(alpha)))
    }
}

struct TextContent {
    text: String,
    styles: Vec<(String, String)>,
}

fn text_content(shape: &Shape, label: &str, warnings: &mut Vec<String>) -> TextContent {
    let value = match &shape.content {
        Some(Value::String(raw)) => serde_json::from_str::<Value>(raw).unwrap_or(Value::Null),
        Some(value) => value.clone(),
        None => Value::Null,
    };
    let mut style = None;
    let mut runs = 0;
    let mut paragraphs = paragraph_texts(&value, &mut style, &mut runs);
    while paragraphs.last().is_some_and(|p| p.is_empty()) {
        paragraphs.pop();
    }
    if runs > 1 {
        warnings.push(format!(
            "{label}: rich text runs were flattened to the first run's style."
        ));
    }
    let mut styles = Vec::new();
    if let Some(font) = style {
        for (key, value) in font {
            styles.push((key, value));
        }
    }
    if let Some(align) = first_paragraph_align(&value) {
        styles.push(("text-align".into(), align));
    }
    styles.push(("white-space".into(), "pre-wrap".into()));
    TextContent {
        text: paragraphs.join("\n"),
        styles,
    }
}

fn paragraph_texts(
    node: &Value,
    style: &mut Option<Vec<(String, String)>>,
    runs: &mut usize,
) -> Vec<String> {
    let kind = node.get("type").and_then(Value::as_str).unwrap_or_default();
    let characters = node.get("characters").and_then(Value::as_str);
    let children = node.get("children").and_then(Value::as_array);
    if kind == "text" || characters.is_some() {
        *runs += 1;
        if style.is_none() {
            *style = Some(text_run_style(node));
        }
        return vec![
            node.get("text")
                .and_then(Value::as_str)
                .or(characters)
                .unwrap_or_default()
                .to_owned(),
        ];
    }
    match kind {
        "paragraph" => {
            let text = children
                .into_iter()
                .flatten()
                .flat_map(|child| paragraph_texts(child, style, runs))
                .collect::<Vec<_>>()
                .join("");
            vec![text]
        }
        _ => children
            .into_iter()
            .flatten()
            .flat_map(|child| paragraph_texts(child, style, runs))
            .collect(),
    }
}

fn first_paragraph_align(node: &Value) -> Option<String> {
    let kind = node.get("type").and_then(Value::as_str).unwrap_or_default();
    if kind == "paragraph" {
        return node
            .get("textAlign")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    let children = node.get("children").and_then(Value::as_array)?;
    children.iter().find_map(first_paragraph_align)
}

fn text_run_style(node: &Value) -> Vec<(String, String)> {
    let mut styles = Vec::new();
    if let Some(size) = node.get("fontSize").and_then(css_length) {
        styles.push(("font-size".into(), size));
    }
    if let Some(family) = node
        .get("fontFamily")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|f| !f.is_empty())
    {
        let family = family
            .replace(['"', '\\', '\n', '\r', ';', '{', '}', '<', '>'], "")
            .replace(['-', '_'], " ");
        styles.push(("font-family".into(), format!("\"{family}\", sans-serif")));
    }
    if let Some(weight) = node.get("fontWeight").and_then(value_text) {
        styles.push(("font-weight".into(), weight));
    }
    if let Some(style) = node
        .get("fontStyle")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        styles.push(("font-style".into(), style.to_owned()));
    }
    if let Some(line) = node.get("lineHeight").and_then(css_line_height) {
        styles.push(("line-height".into(), line));
    }
    if let Some(spacing) = node.get("letterSpacing").and_then(css_length) {
        styles.push(("letter-spacing".into(), spacing));
    }
    if let Some(fill) = node
        .get("fills")
        .and_then(Value::as_array)
        .and_then(|fills| fills.first())
        && let Ok(fill) = serde_json::from_value::<Fill>(fill.clone())
        && let Some(color) = fill
            .fill_color
            .as_deref()
            .and_then(|c| css_color(c, fill.fill_opacity))
    {
        styles.push(("color".into(), color));
    }
    styles
}

fn css_line_height(value: &Value) -> Option<String> {
    match value {
        Value::Number(value) => value.as_f64().map(number),
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() {
                None
            } else if let Ok(number_value) = text.parse::<f64>() {
                Some(number(number_value))
            } else {
                css_length(value)
            }
        }
        _ => None,
    }
}

fn css_length(value: &Value) -> Option<String> {
    match value {
        Value::Number(number) => number.as_f64().map(px),
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() {
                None
            } else if text
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || c == '.')
                && !text.contains(|c: char| c.is_ascii_alphabetic() || c == '%')
            {
                text.parse::<f64>().ok().map(px)
            } else {
                Some(text.to_owned())
            }
        }
        _ => None,
    }
}

fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::Number(number) => Some(number.to_string()),
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_owned()),
        _ => None,
    }
}
