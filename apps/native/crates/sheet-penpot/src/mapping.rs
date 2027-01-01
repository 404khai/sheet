//! Plans a Penpot import as Sheet operations, board by board.

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::Value;
use sheet_model::{
    Document, ElementNode, MAX_NODES, NAME_ATTRIBUTE, Namespace, Node, NodeId, Operation, Props,
    TextNode,
    frames::{FrameSpec, PageSpec, frame_node, page_node},
    new_id,
};

use crate::{Fill, PenpotImport, PenpotPage, Shape, warning_label};

const MAX_WARNINGS: usize = 1_000;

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
                map.page_background(first, None);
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
                map.page_background(page, Some(&id));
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
        Ok(id)
    }

    fn warn(&mut self, layer: &str, message: &str) {
        if self.warnings.len() < MAX_WARNINGS {
            self.warnings
                .push(format!("{}: {message}", warning_label(layer)));
        } else if self.warnings.len() == MAX_WARNINGS {
            self.warnings
                .push("Further Penpot import warnings were omitted.".into());
        }
    }

    fn page_background(&mut self, page: &PenpotPage, id: Option<&str>) {
        let Some(background) = &page.background else {
            return;
        };
        if let Some(color) = css_color(background, None) {
            self.operations.push(Operation::PageSetStage {
                page_id: id.map(str::to_owned),
                color: Some(color),
            });
        } else {
            self.warn(
                &page.name,
                "the page background color could not be imported.",
            );
        }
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
                && import_size(shape).is_ok()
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
        let Some(shape) = page.shapes.get(id) else {
            return Ok(None);
        };
        if !seen.insert(id.to_owned()) {
            self.warn(id, "a cycle in the Penpot layer tree was ignored.");
            return Ok(None);
        }
        let label = shape.label();
        let kind = shape.kind.as_str();
        let (width, height) = match import_size(shape) {
            Ok(size) => size,
            Err(message) => {
                self.warn(label, &message);
                return Ok(None);
            }
        };
        let (x, y) = shape.position();
        let (left, top) = match parent_position {
            Some((px, py)) => (x - px, y - py),
            None => (x + root_offset[0], y + root_offset[1]),
        };

        let mut node = if kind == "frame" {
            let mut node = frame_node(FrameSpec {
                parent: parent.map(str::to_owned),
                order,
                name: label,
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
                .insert(NAME_ATTRIBUTE.into(), label.to_owned());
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

        self.apply_appearance(shape, label, kind, &mut node);
        let element_id = self.push(node)?;
        // A page container uses a node slot, but only shapes count as imported layers.
        self.layer_count += 1;

        match kind {
            "frame" | "group" => {
                let mut child_order = 1024.0;
                for child in &shape.shapes {
                    self.layer(
                        page,
                        child,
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
                let text = text_content(shape, &mut |message| self.warn(label, message));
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

        let (width, height) = shape.size();
        apply_fills(&shape.fills, width, height, element, &mut |message| {
            self.warn(label, message)
        });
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
                    &format!(
                        "the {} stroke style is not imported yet.",
                        warning_label(other)
                    ),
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

/// Use the same eligibility check for placement and for insertion.
fn import_size(shape: &Shape) -> Result<(f64, f64), String> {
    let kind = shape.kind.as_str();
    if !matches!(kind, "frame" | "group" | "rect" | "circle" | "text") {
        return Err(format!(
            "{} layers are not imported yet.",
            warning_label(kind)
        ));
    }
    let (width, height) = shape.size();
    if kind != "group" && width <= 0.0 && height <= 0.0 {
        return Err("a shape without a size was dropped.".into());
    }
    Ok((width, height))
}

enum FillLayer {
    Solid(String),
    Gradient(String),
}

fn apply_fills(
    fills: &[Fill],
    width: f64,
    height: f64,
    element: &mut ElementNode,
    warn: &mut impl FnMut(&str),
) {
    let mut layers: Vec<FillLayer> = Vec::new();
    for fill in fills {
        if let Some(gradient) = &fill.fill_color_gradient {
            match gradient_css(gradient, fill.fill_opacity, width, height) {
                Some(css) => layers.push(FillLayer::Gradient(css)),
                None => warn("gradient and image fills are not imported yet."),
            }
        } else if fill.fill_image.is_some() || fill.fill_opacity_gradient.is_some() {
            warn("gradient and image fills are not imported yet.");
        } else if let Some(css) = fill
            .fill_color
            .as_deref()
            .and_then(|c| css_color(c, fill.fill_opacity))
        {
            layers.push(FillLayer::Solid(css));
        } else {
            warn("a fill without a supported color was dropped.");
        }
    }
    let gradients = layers.iter().any(|layer| matches!(layer, FillLayer::Gradient(_)));
    if !gradients {
        let mut solids = layers.into_iter().filter_map(|layer| match layer {
            FillLayer::Solid(color) => Some(color),
            FillLayer::Gradient(_) => None,
        });
        if let Some(color) = solids.next() {
            element.styles.insert("background".into(), color);
            if solids.next().is_some() {
                warn("additional fills were dropped; the first solid fill was kept.");
            }
        }
        return;
    }
    let css: Vec<String> = layers
        .into_iter()
        .map(|layer| match layer {
            FillLayer::Gradient(css) => css,
            FillLayer::Solid(color) => format!("linear-gradient({color}, {color})"),
        })
        .collect();
    element.styles.insert("background-image".into(), css.join(", "));
    element.styles.insert("background-origin".into(), "border-box".into());
}

fn apply_fill(
    fill: &Fill,
    width: f64,
    height: f64,
    color: &mut Option<String>,
    images: &mut Vec<String>,
    warn: &mut impl FnMut(&str),
) {
    if let Some(gradient) = &fill.fill_color_gradient {
        match gradient_css(gradient, fill.fill_opacity, width, height) {
            Some(css) => images.push(css),
            None => warn("gradient and image fills are not imported yet."),
        }
    } else if fill.fill_image.is_some() || fill.fill_opacity_gradient.is_some() {
        warn("gradient and image fills are not imported yet.");
    } else if color.is_some() {
        warn("additional fills were dropped; the first solid fill was kept.");
    } else if let Some(css) = fill
        .fill_color
        .as_deref()
        .and_then(|c| css_color(c, fill.fill_opacity))
    {
        *color = Some(css);
    } else {
        warn("a fill without a supported color was dropped.");
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ValueGradient {
    #[serde(rename = "type")]
    kind: String,
    start_x: Option<f64>,
    start_y: Option<f64>,
    end_x: Option<f64>,
    end_y: Option<f64>,
    width: Option<f64>,
    #[serde(default)]
    stops: Vec<ValueGradientStop>,
}

#[derive(Deserialize)]
struct ValueGradientStop {
    color: Option<String>,
    opacity: Option<f64>,
    offset: f64,
}

fn gradient_css(value: &Value, fill_opacity: Option<f64>, width: f64, height: f64) -> Option<String> {
    let gradient: ValueGradient = serde_json::from_value(value.clone()).ok()?;
    if gradient.stops.is_empty() {
        return None;
    }
    let mut stops: Vec<_> = gradient.stops.iter().collect();
    stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    let fill_opacity = fill_opacity.unwrap_or(1.0);
    let (from_x, from_y) = (gradient.start_x?, gradient.start_y?);
    let (to_x, to_y) = (gradient.end_x?, gradient.end_y?);
    let (w, h) = (finite_size(width), finite_size(height));
    let (fx, fy) = (from_x * w, from_y * h);
    let (tx, ty) = (to_x * w, to_y * h);
    let (dx, dy) = (tx - fx, ty - fy);
    if ![fx, fy, tx, ty, dx, dy, fill_opacity].iter().all(|v| v.is_finite()) {
        return None;
    }
    match gradient.kind.as_str() {
        "linear" => {
            let distance = dx.hypot(dy);
            if distance < f64::EPSILON {
                return None;
            }
            let (ux, uy) = (dx / distance, dy / distance);
            let line = (w * ux).abs() + (h * uy).abs();
            if !line.is_finite() || line <= 0.0 {
                return None;
            }
            let start = 0.5 + ((fx - w / 2.0) * ux + (fy - h / 2.0) * uy) / line;
            let mut parts = Vec::with_capacity(stops.len());
            for stop in stops {
                let alpha = stop.opacity.unwrap_or(1.0) * fill_opacity;
                let color = css_color(stop.color.as_deref()?, Some(alpha))?;
                let offset = if stop.offset.is_finite() { stop.offset.clamp(0.0, 1.0) } else { 0.0 };
                let position = start + offset * distance / line;
                if !position.is_finite() {
                    return None;
                }
                parts.push(format!("{color} {}%", number(position * 100.0)));
            }
            Some(format!("linear-gradient({}deg, {})", number(angle_degrees(dx, dy)), parts.join(", ")))
        }
        "radial" => {
            let radius = dx.hypot(dy);
            if !radius.is_finite() || radius <= 0.0 {
                return None;
            }
            let across = radius * gradient.width.unwrap_or(1.0) * (w / h);
            let (rx, ry) = if dx.abs() > dy.abs() { (radius, across) } else { (across, radius) };
            if !rx.is_finite() || !ry.is_finite() || rx <= 0.0 || ry <= 0.0 {
                return None;
            }
            let mut parts = Vec::with_capacity(stops.len());
            for stop in stops {
                let alpha = stop.opacity.unwrap_or(1.0) * fill_opacity;
                let color = css_color(stop.color.as_deref()?, Some(alpha))?;
                let offset = if stop.offset.is_finite() { stop.offset.clamp(0.0, 1.0) } else { 0.0 };
                parts.push(format!("{color} {}%", number(offset * 100.0)));
            }
            Some(format!(
                "radial-gradient(ellipse {}% {}% at {}% {}%, {})",
                number(rx / w * 100.0),
                number(ry / h * 100.0),
                number(from_x * 100.0),
                number(from_y * 100.0),
                parts.join(", ")
            ))
        }
        _ => None,
    }
}

fn finite_size(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 { value } else { 1.0 }
}

fn angle_degrees(dx: f64, dy: f64) -> f64 {
    let degrees = dx.atan2(-dy).to_degrees();
    let normalized = if degrees < 0.0 { degrees + 360.0 } else { degrees };
    (normalized * 100.0).round() / 100.0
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
    if !matches!(hex.len(), 3 | 6 | 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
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

fn text_content(shape: &Shape, warn: &mut impl FnMut(&str)) -> TextContent {
    let parsed;
    let value = match &shape.content {
        Some(Value::String(raw)) => {
            parsed = serde_json::from_str::<Value>(raw).unwrap_or(Value::Null);
            &parsed
        }
        Some(value) => value,
        None => &Value::Null,
    };

    let mut styles = Vec::new();
    let mut runs = 0;
    let mut paragraphs = paragraph_texts(value, &mut |run| {
        // Only the first run supplies styles, but report unsupported fills in every run.
        let mut color = None;
        if let Some(fills) = run.get("fills").and_then(Value::as_array) {
            for fill in fills {
                match Fill::deserialize(fill) {
                    Ok(fill) => {
                        let mut images = Vec::new();
                        apply_fill(&fill, 1.0, 1.0, &mut color, &mut images, warn);
                        if !images.is_empty() {
                            warn("gradient and image fills are not imported yet.");
                        }
                    }
                    Err(_) => warn("a malformed text fill was dropped."),
                }
            }
        }
        if runs == 0 {
            for (key, property) in [
                ("fontSize", "font-size"),
                ("fontFamily", "font-family"),
                ("fontWeight", "font-weight"),
                ("fontStyle", "font-style"),
                ("lineHeight", "line-height"),
                ("letterSpacing", "letter-spacing"),
            ] {
                if let Some(value) = run.get(key) {
                    match text_property(property, value) {
                        Some(css) => styles.push((property.into(), css)),
                        None => warn(&format!("an unsupported {property} value was dropped.")),
                    }
                }
            }
            if let Some(color) = color {
                styles.push(("color".into(), color));
            }
        }
        runs += 1;
    });
    while paragraphs.last().is_some_and(|p| p.is_empty()) {
        paragraphs.pop();
    }
    if runs > 1 {
        warn("rich text runs were flattened to the first run's style.");
    }
    if let Some(align) = first_paragraph_align(value) {
        match text_property("text-align", align) {
            Some(css) => styles.push(("text-align".into(), css)),
            None => warn("an unsupported text-align value was dropped."),
        }
    }
    styles.push(("white-space".into(), "pre-wrap".into()));
    TextContent {
        text: paragraphs.join("\n"),
        styles,
    }
}

fn paragraph_texts(node: &Value, visit_run: &mut impl FnMut(&Value)) -> Vec<String> {
    let kind = node.get("type").and_then(Value::as_str);
    let text = node.get("text").and_then(Value::as_str);
    let characters = node.get("characters").and_then(Value::as_str);
    if kind == Some("text") || (kind.is_none() && text.is_some()) || characters.is_some() {
        visit_run(node);
        return vec![text.or(characters).unwrap_or_default().to_owned()];
    }
    let children = node
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|child| paragraph_texts(child, visit_run));
    if kind == Some("paragraph") {
        vec![children.collect()]
    } else {
        children.collect()
    }
}

fn first_paragraph_align(node: &Value) -> Option<&Value> {
    if node.get("type").and_then(Value::as_str) == Some("paragraph") {
        return node.get("textAlign");
    }
    let children = node.get("children").and_then(Value::as_array)?;
    children.iter().find_map(first_paragraph_align)
}

/// These values are also exported in inline CSS. Accept only the property's own syntax.
fn text_property(property: &str, value: &Value) -> Option<String> {
    if property == "font-family" {
        let family = value.as_str()?.trim();
        if family.is_empty()
            || family.contains(['"', '\\', ';', '{', '}', '<', '>'])
            || family.contains(char::is_control)
        {
            return None;
        }
        let family = family.replace(['-', '_'], " ");
        return Some(format!("\"{family}\", sans-serif"));
    }
    let text = match value {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_ascii_lowercase(),
        _ => return None,
    };
    match (property, text.as_str()) {
        ("font-weight", "normal" | "bold" | "bolder" | "lighter")
        | ("font-style", "normal" | "italic" | "oblique")
        | ("text-align", "left" | "right" | "center" | "justify" | "start" | "end")
        | ("line-height" | "letter-spacing", "normal") => Some(text),
        ("font-weight", _) => {
            let weight = text.parse::<f64>().ok()?;
            (1.0..=1000.0).contains(&weight).then(|| weight.to_string())
        }
        ("font-size" | "line-height" | "letter-spacing", _) => {
            let numeric = text.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
            let n = numeric.parse::<f64>().ok()?;
            if !(n as f32).is_finite() || (n < 0.0 && property != "letter-spacing") {
                return None;
            }
            match &text[numeric.len()..] {
                "" if property == "line-height" => Some(number(n)),
                "" => Some(px(n)),
                unit @ ("px" | "pt" | "em" | "rem" | "%" | "ex" | "ch" | "vw" | "vh" | "vmin"
                | "vmax" | "pc" | "in" | "cm" | "mm" | "q") => Some(format!("{n}{unit}")),
                _ => None,
            }
        }
        _ => None,
    }
}
