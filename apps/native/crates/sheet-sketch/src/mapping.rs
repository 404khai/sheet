use sheet_model::frames::{PageSpec, page_node, px};
use sheet_model::{Document, ElementNode, MAX_NODES, NAME_ATTRIBUTE, Namespace, Node, NodeId, Operation, Props, TextNode, new_id};

use crate::model::{
    RawColor, RawFill, RawGradient, RawLayer, RawParagraphStyle, RawStyle, RawTextAttributes,
};
use crate::{ImportPlan, SketchImport};

const MAX_DEPTH: usize = 64;

pub enum Placement<'a> {
    Pages,
    Selection {
        page: Option<&'a str>,
        origin: [f64; 2],
    },
}

struct Mapper {
    operations: Vec<Operation>,
    roots: Vec<NodeId>,
    warnings: Vec<String>,
    limit: usize,
    node_count: usize,
    layer_count: usize,
}

pub(crate) fn plan(
    import: &SketchImport,
    doc: &Document,
    placement: Placement<'_>,
) -> Result<ImportPlan, String> {
    let mut map = Mapper {
        operations: Vec::new(),
        roots: Vec::new(),
        warnings: import.warnings().to_vec(),
        limit: MAX_NODES.saturating_sub(doc.nodes.len()),
        node_count: 0,
        layer_count: 0,
    };
    let (width, height) = doc.page_box();
    match placement {
        Placement::Pages => {
            let mut order = doc.next_order(None);
            let pages = import.pages();
            let mut remaining = pages.iter();
            if doc.nodes.is_empty()
                && let Some(first) = remaining.next()
            {
                map.operations.push(Operation::PageSetName {
                    name: Some(first.name.clone()),
                });
                let layers: Vec<&RawLayer> = first.layers.iter().collect();
                map.roots(&layers, None, order, [0.0, 0.0], true)?;
                order += layers.len().max(1) as f64 * 1024.0;
            }
            for page in remaining {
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
                let layers: Vec<&RawLayer> = page.layers.iter().collect();
                map.roots(&layers, Some(&id), 1024.0, [0.0, 0.0], false)?;
            }
        }
        Placement::Selection { page, origin } => {
            if page.is_some_and(|id| !doc.is_page_node(id)) {
                return Err(
                    "The destination page was removed. Switch to another page and import again."
                        .into(),
                );
            }
            let layers: Vec<&RawLayer> = import
                .pages()
                .iter()
                .flat_map(|page| page.layers.iter())
                .collect();
            map.roots(&layers, page, doc.next_order(page), origin, true)?;
        }
    }
    if map.layer_count == 0 {
        return Err(
            "No editable Sketch layers were found. Import a .sketch file that contains artboards, shapes, or text."
                .into(),
        );
    }
    Ok(ImportPlan {
        operations: map.operations,
        roots: map.roots,
        layer_count: map.layer_count,
        warnings: map.warnings,
    })
}

impl Mapper {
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

    fn warn(&mut self, layer: &RawLayer, message: &str) {
        let name = if layer.name.trim().is_empty() { layer.class.as_str() } else { layer.name.as_str() };
        self.warnings.push(format!("{name}: {message}"));
    }

    fn roots(
        &mut self,
        layers: &[&RawLayer],
        parent: Option<&str>,
        order: f64,
        origin: [f64; 2],
        reveal: bool,
    ) -> Result<(), String> {
        let min_x = layers
            .iter()
            .map(|layer| layer.frame.x)
            .filter(|value| value.is_finite())
            .reduce(f64::min)
            .unwrap_or(0.0);
        let min_y = layers
            .iter()
            .map(|layer| layer.frame.y)
            .filter(|value| value.is_finite())
            .reduce(f64::min)
            .unwrap_or(0.0);
        let offset = [origin[0] - min_x, origin[1] - min_y];
        for (index, layer) in layers.iter().enumerate() {
            if let Some(id) = self.layer(layer, parent, order + index as f64 * 1024.0, offset, 0)? {
                if reveal {
                    self.roots.push(id);
                }
            }
        }
        Ok(())
    }

    fn layer(
        &mut self,
        layer: &RawLayer,
        parent: Option<&str>,
        order: f64,
        offset: [f64; 2],
        depth: usize,
    ) -> Result<Option<NodeId>, String> {
        if depth > MAX_DEPTH {
            return Err(
                "The Sketch file contains too many nested layers. Simplify the layer tree and import again."
                    .into(),
            );
        }
        match layer.class.as_str() {
            "artboard" => self.container(layer, parent, order, offset, depth, true).map(Some),
            "group" => self.container(layer, parent, order, offset, depth, false).map(Some),
            "shapeGroup" => self.shape_group(layer, parent, order, offset),
            "rectangle" => self.rectangle(layer, parent, order, offset).map(Some),
            "oval" => self.oval(layer, parent, order, offset).map(Some),
            "text" => self.text(layer, parent, order, offset),
            "bitmap" => {
                self.warn(layer, "bitmap image omitted: Sketch images are not imported yet.");
                Ok(None)
            }
            other => {
                let class = if other.trim().is_empty() { "unknown" } else { other };
                self.warn(
                    layer,
                    &format!("{class} layer omitted: Sheet does not import this Sketch layer type yet."),
                );
                Ok(None)
            }
        }
    }

    fn container(
        &mut self,
        layer: &RawLayer,
        parent: Option<&str>,
        order: f64,
        offset: [f64; 2],
        depth: usize,
        artboard: bool,
    ) -> Result<NodeId, String> {
        self.layer_count += 1;
        let mut styles = self.base_styles(layer, offset);
        if artboard {
            styles.insert("overflow".into(), "hidden".into());
            if layer.has_background_color
                && let Some(color) = layer.background_color.as_ref().and_then(css_color)
            {
                styles.insert("background-color".into(), color);
            }
        }
        self.appearance(layer, &mut styles);
        let id = self.element(layer, parent, order, styles)?;
        for (index, child) in layer.layers.iter().enumerate() {
            self.layer(child, Some(&id), (index + 1) as f64 * 1024.0, [0.0, 0.0], depth + 1)?;
        }
        Ok(id)
    }

    fn shape_group(
        &mut self,
        layer: &RawLayer,
        parent: Option<&str>,
        order: f64,
        offset: [f64; 2],
    ) -> Result<Option<NodeId>, String> {
        let child = match layer.layers.as_slice() {
            [child] => child,
            [] => {
                self.warn(layer, "shape group has no shapes and was omitted.");
                return Ok(None);
            }
            _ => {
                self.warn(
                    layer,
                    "shape group with several shapes was omitted: only single rectangles and ovals are imported.",
                );
                return Ok(None);
            }
        };
        match child.class.as_str() {
            "rectangle" => self.shape(layer, Some(child), parent, order, offset, false).map(Some),
            "oval" => self.shape(layer, Some(child), parent, order, offset, true).map(Some),
            other => {
                let class = if other.trim().is_empty() { "unknown" } else { other };
                self.warn(
                    layer,
                    &format!("{class} shape was omitted: only rectangles and ovals are imported."),
                );
                Ok(None)
            }
        }
    }

    fn rectangle(
        &mut self,
        layer: &RawLayer,
        parent: Option<&str>,
        order: f64,
        offset: [f64; 2],
    ) -> Result<NodeId, String> {
        self.shape(layer, Some(layer), parent, order, offset, false)
    }

    fn oval(
        &mut self,
        layer: &RawLayer,
        parent: Option<&str>,
        order: f64,
        offset: [f64; 2],
    ) -> Result<NodeId, String> {
        self.shape(layer, None, parent, order, offset, true)
    }

    fn shape(
        &mut self,
        layer: &RawLayer,
        geometry: Option<&RawLayer>,
        parent: Option<&str>,
        order: f64,
        offset: [f64; 2],
        oval: bool,
    ) -> Result<NodeId, String> {
        self.layer_count += 1;
        let mut styles = self.base_styles(layer, offset);
        self.appearance(layer, &mut styles);
        if oval {
            styles.insert("border-radius".into(), "50%".into());
        } else if let Some(radius) = geometry.and_then(corner_radius) {
            styles.insert("border-radius".into(), radius);
        }
        self.element(layer, parent, order, styles)
    }

    fn text(
        &mut self,
        layer: &RawLayer,
        parent: Option<&str>,
        order: f64,
        offset: [f64; 2],
    ) -> Result<Option<NodeId>, String> {
        let Some(attributed) = layer.attributed_string.as_ref() else {
            self.warn(layer, "text layer has no attributed string and was omitted.");
            return Ok(None);
        };
        if attributed.string.is_empty() {
            self.warn(layer, "empty text layer was omitted.");
            return Ok(None);
        }
        self.layer_count += 1;
        if attributed.attributes.len() > 1 {
            self.warn(layer, "text with multiple style runs uses the first run's style.");
        }
        let fallback = layer
            .style
            .text_style
            .as_ref()
            .and_then(|style| style.encoded_attributes.as_ref());
        let attributes = attributed
            .attributes
            .first()
            .map(|run| &run.attributes)
            .or(fallback);
        let mut styles = self.base_styles(layer, offset);
        styles.insert(
            "white-space".into(),
            if layer.text_behaviour == 1 { "pre" } else { "pre-wrap" }.into(),
        );
        if let Some(attributes) = attributes {
            self.text_appearance(layer, attributes, &mut styles);
        }
        self.effects(layer);
        let id = self.element(layer, parent, order, styles)?;
        let id_text = new_id("text");
        let node = Node::Text(TextNode {
            id: id_text,
            parent_id: Some(id.clone()),
            order: 1.0,
            text: attributed.string.clone(),
        });
        self.push(node)?;
        Ok(Some(id))
    }

    fn base_styles(&self, layer: &RawLayer, offset: [f64; 2]) -> Props {
        let mut styles = Props::new();
        styles.insert("position".into(), "absolute".into());
        styles.insert("left".into(), px(layer.frame.x + offset[0]));
        styles.insert("top".into(), px(layer.frame.y + offset[1]));
        styles.insert("width".into(), px(layer.frame.width));
        styles.insert("height".into(), px(layer.frame.height));
        if !layer.is_visible {
            styles.insert("display".into(), "none".into());
        }
        if let Some(context) = &layer.style.context_settings
            && context.opacity < 1.0
        {
            styles.insert("opacity".into(), trim(context.opacity.clamp(0.0, 1.0)));
        }
        let mut transforms = Vec::new();
        if layer.rotation.abs() > f64::EPSILON {
            transforms.push(format!("rotate({}deg)", trim(layer.rotation)));
        }
        if layer.is_flipped_horizontal {
            transforms.push("scaleX(-1)".into());
        }
        if layer.is_flipped_vertical {
            transforms.push("scaleY(-1)".into());
        }
        if !transforms.is_empty() {
            styles.insert("transform".into(), transforms.join(" "));
        }
        styles
    }

    fn element(
        &mut self,
        layer: &RawLayer,
        parent: Option<&str>,
        order: f64,
        styles: Props,
    ) -> Result<NodeId, String> {
        let mut attributes = Props::new();
        attributes.insert(NAME_ATTRIBUTE.into(), layer.name.clone());
        let node = Node::Element(ElementNode {
            id: new_id("element"),
            parent_id: parent.map(str::to_owned),
            order,
            namespace: Namespace::Html,
            tag: "div".into(),
            attributes,
            styles,
        });
        self.push(node)
    }

    fn appearance(&mut self, layer: &RawLayer, styles: &mut Props) {
        self.fills(layer, &layer.style, styles);
        self.borders(layer, &layer.style, styles);
        self.effects(layer);
    }

    fn effects(&mut self, layer: &RawLayer) {
        if layer.style.shadows.iter().any(|effect| effect.is_enabled) {
            self.warn(layer, "drop shadows omitted.");
        }
        if layer.style.inner_shadows.iter().any(|effect| effect.is_enabled) {
            self.warn(layer, "inner shadows omitted.");
        }
        if layer.style.blur.as_ref().is_some_and(|blur| blur.is_enabled) {
            self.warn(layer, "blur effect omitted.");
        }
        if layer.style.context_settings.as_ref().is_some_and(|context| context.blend_mode != 0) {
            self.warn(layer, "blend mode omitted.");
        }
    }

    fn fills(&mut self, layer: &RawLayer, style: &RawStyle, styles: &mut Props) {
        let mut layers = Vec::new();
        let paints: Vec<&RawFill> = style.fills.iter().filter(|fill| fill.is_enabled).collect();
        for (index, fill) in paints.iter().enumerate() {
            match fill.fill_type {
                0 => {
                    let Some(color) = fill.color.as_ref().and_then(css_color) else { continue };
                    if index + 1 == paints.len() {
                        styles.insert("background-color".into(), color);
                    } else {
                        layers.push(format!("linear-gradient({color}, {color})"));
                    }
                }
                1 => match fill.gradient.as_ref().and_then(|gradient| gradient_css(gradient, layer)) {
                    Some(image) => layers.push(image),
                    None => self.warn(layer, "gradient fill omitted: it has no usable color stops or direction."),
                },
                4 => self.warn(layer, "image fill omitted: Sketch images are not imported yet."),
                other => self.warn(layer, &format!("fill type {other} omitted.")),
            }
        }
        if !layers.is_empty() {
            styles.insert("background-image".into(), layers.join(", "));
        }
    }

    fn borders(&mut self, layer: &RawLayer, style: &RawStyle, styles: &mut Props) {
        let mut shadows = Vec::new();
        for border in style.borders.iter().filter(|border| border.is_enabled) {
            match border.fill_type {
                0 => {
                    if border.thickness <= 0.0 {
                        continue;
                    }
                    let Some(color) = border.color.as_ref().and_then(css_color) else { continue };
                    let width = px(border.thickness);
                    match border.position {
                        1 => shadows.push(format!("inset 0 0 0 {width} {color}")),
                        0 => {
                            let half = px(border.thickness / 2.0);
                            shadows.push(format!("0 0 0 {half} {color}"));
                            shadows.push(format!("inset 0 0 0 {half} {color}"));
                        }
                        _ => shadows.push(format!("0 0 0 {width} {color}")),
                    }
                }
                1 => match border.gradient.as_ref() {
                    Some(_) => self.warn(layer, "gradient border omitted: only solid borders are imported."),
                    None => self.warn(layer, "gradient border omitted: it has no usable color stops."),
                },
                4 => self.warn(layer, "image border omitted: Sketch images are not imported yet."),
                other => self.warn(layer, &format!("border type {other} omitted.")),
            }
        }
        if !shadows.is_empty() {
            styles.insert("box-shadow".into(), shadows.join(", "));
        }
    }

    fn text_appearance(&mut self, layer: &RawLayer, attributes: &RawTextAttributes, styles: &mut Props) {
        if let Some(font) = &attributes.font {
            let (family, weight, italic) = font_style(&font.attributes.name);
            if !family.is_empty() {
                styles.insert("font-family".into(), format!("\"{}\", sans-serif", family.replace('"', "")));
            }
            if font.attributes.size > 0.0 {
                styles.insert("font-size".into(), px(font.attributes.size));
            }
            styles.insert("font-weight".into(), weight.to_string());
            styles.insert("font-style".into(), if italic { "italic" } else { "normal" }.into());
        }
        let color = attributes
            .color
            .as_ref()
            .and_then(css_color)
            .or_else(|| first_solid_fill(&layer.style));
        if let Some(color) = color {
            styles.insert("color".into(), color);
        }
        if let Some(paragraph) = &attributes.paragraph_style {
            paragraph_styles(paragraph, styles);
        }
        if let Some(kerning) = attributes.kerning
            && kerning.abs() > 0.0001
        {
            styles.insert("letter-spacing".into(), px(kerning));
        }
    }
}

fn first_solid_fill(style: &RawStyle) -> Option<String> {
    style
        .fills
        .iter()
        .find(|fill| fill.is_enabled && fill.fill_type == 0)
        .and_then(|fill| fill.color.as_ref())
        .and_then(css_color)
}

fn paragraph_styles(paragraph: &RawParagraphStyle, styles: &mut Props) {
    let alignment = match paragraph.alignment {
        1 => "right",
        2 => "center",
        3 => "justify",
        _ => "left",
    };
    styles.insert("text-align".into(), alignment.into());
    let line_height = paragraph
        .maximum_line_height
        .filter(|height| *height > 0.0)
        .or(paragraph.minimum_line_height.filter(|height| *height > 0.0));
    if let Some(height) = line_height {
        styles.insert("line-height".into(), px(height));
    }
}

fn corner_radius(geometry: &RawLayer) -> Option<String> {
    if geometry.fixed_radius > 0.0 {
        return Some(px(geometry.fixed_radius));
    }
    if geometry.points.is_empty() {
        return None;
    }
    let mut radii = [0.0_f64; 4];
    let mut mapped = false;
    for point in &geometry.points {
        if let Some(index) = corner_index(&point.point) {
            radii[index] = point.corner_radius;
            mapped = true;
        }
    }
    if !mapped {
        let max = geometry
            .points
            .iter()
            .map(|point| point.corner_radius)
            .fold(0.0, f64::max);
        return (max > 0.0).then(|| px(max));
    }
    if radii.iter().all(|radius| *radius <= 0.0) {
        return None;
    }
    if radii.iter().all(|radius| (radius - radii[0]).abs() < 0.001) {
        Some(px(radii[0]))
    } else {
        Some(format!(
            "{} {} {} {}",
            px(radii[0]),
            px(radii[1]),
            px(radii[2]),
            px(radii[3])
        ))
    }
}

fn corner_index(point: &str) -> Option<usize> {
    let inner = point.trim().trim_start_matches('{').trim_end_matches('}');
    let (x, y) = inner.split_once(',')?;
    let x: f64 = x.trim().parse().ok()?;
    let y: f64 = y.trim().parse().ok()?;
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    Some(match (x < 0.5, y < 0.5) {
        (true, true) => 0,
        (false, true) => 1,
        (false, false) => 2,
        (true, false) => 3,
    })
}

fn gradient_point(point: &str) -> Option<(f64, f64)> {
    let inner = point.trim().strip_prefix('{')?.strip_suffix('}')?;
    let (x, y) = inner.split_once(',')?;
    let (x, y) = (x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?);
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

fn gradient_angle(dx: f64, dy: f64) -> f64 {
    let degrees = dx.atan2(-dy).to_degrees();
    if degrees < 0.0 { degrees + 360.0 } else { degrees }
}

fn gradient_stop_colors(gradient: &RawGradient) -> Option<Vec<(String, f64)>> {
    if gradient.stops.is_empty() {
        return None;
    }
    let mut stops: Vec<_> = gradient.stops.iter().collect();
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
    stops
        .iter()
        .map(|stop| {
            let color = css_color(stop.color.as_ref()?)?;
            let position = if stop.position.is_finite() { stop.position.clamp(0.0, 1.0) } else { 0.0 };
            Some((color, position))
        })
        .collect()
}

fn stops_css(stops: &[(String, f64)]) -> String {
    let parts: Vec<String> = stops
        .iter()
        .map(|(color, position)| format!("{color} {}%", trim(position * 100.0)))
        .collect();
    parts.join(", ")
}

fn gradient_css(gradient: &RawGradient, layer: &RawLayer) -> Option<String> {
    let stops = gradient_stop_colors(gradient)?;
    let width = if layer.frame.width.is_finite() && layer.frame.width > 0.0 { layer.frame.width } else { 1.0 };
    let height = if layer.frame.height.is_finite() && layer.frame.height > 0.0 { layer.frame.height } else { 1.0 };
    let (from_x, from_y) = gradient_point(&gradient.from)?;
    let (to_x, to_y) = gradient_point(&gradient.to)?;
    let (fx, fy) = (from_x * width, from_y * height);
    let (tx, ty) = (to_x * width, to_y * height);
    let (dx, dy) = (tx - fx, ty - fy);
    if ![fx, fy, tx, ty, dx, dy].iter().all(|v| v.is_finite()) {
        return None;
    }
    match gradient.gradient_type {
        0 => {
            let distance = dx.hypot(dy);
            if distance < f64::EPSILON {
                return None;
            }
            let (ux, uy) = (dx / distance, dy / distance);
            let line = (width * ux).abs() + (height * uy).abs();
            if !line.is_finite() || line <= 0.0 {
                return None;
            }
            let start = 0.5 + ((fx - width / 2.0) * ux + (fy - height / 2.0) * uy) / line;
            let positioned: Vec<(String, f64)> = stops
                .into_iter()
                .map(|(color, position)| (color, start + position * distance / line))
                .collect();
            if !positioned.iter().all(|(_, position)| position.is_finite()) {
                return None;
            }
            Some(format!("linear-gradient({}deg, {})", trim(gradient_angle(dx, dy)), stops_css(&positioned)))
        }
        1 => {
            let length = dx.hypot(dy);
            if !length.is_finite() || length <= 0.0 {
                return None;
            }
            let ratio = gradient.elipse_length.unwrap_or(1.0);
            if !ratio.is_finite() || ratio <= 0.0 {
                return None;
            }
            let (rx, ry) = if dx.abs() >= dy.abs() {
                (length, length * ratio)
            } else {
                (length * ratio, length)
            };
            let (rx, ry) = (rx / width * 100.0, ry / height * 100.0);
            if !rx.is_finite() || !ry.is_finite() || rx <= 0.0 || ry <= 0.0 {
                return None;
            }
            Some(format!(
                "radial-gradient(ellipse {}% {}% at {}% {}%, {})",
                trim(rx),
                trim(ry),
                trim(from_x * 100.0),
                trim(from_y * 100.0),
                stops_css(&stops)
            ))
        }
        2 => Some(format!(
            "conic-gradient(from {}deg at {}% {}%, {})",
            trim(gradient_angle(dx, dy)),
            trim(from_x * 100.0),
            trim(from_y * 100.0),
            stops_css(&stops)
        )),
        _ => None,
    }
}

fn css_color(color: &RawColor) -> Option<String> {
    let channel = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (red, green, blue) = (channel(color.red), channel(color.green), channel(color.blue));
    let alpha = color.alpha.clamp(0.0, 1.0);
    if alpha >= 0.999 {
        Some(format!("#{red:02x}{green:02x}{blue:02x}"))
    } else {
        Some(format!("rgba({red}, {green}, {blue}, {})", trim(alpha)))
    }
}

fn trim(value: f64) -> String {
    let value = if value.is_finite() { value } else { 0.0 };
    let mut text = format!("{value:.3}");
    if text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_owned();
    }
    if text == "-0" { "0".into() } else { text }
}

fn font_style(name: &str) -> (String, u32, bool) {
    let lower = name.to_ascii_lowercase();
    let italic = lower.contains("italic") || lower.contains("oblique");
    let weight = if lower.contains("black") || lower.contains("heavy") || lower.contains("extrabold") || lower.contains("ultra") {
        900
    } else if lower.contains("semibold") || lower.contains("demibold") {
        600
    } else if lower.contains("bold") {
        700
    } else if lower.contains("medium") {
        500
    } else if lower.contains("light") {
        300
    } else if lower.contains("thin") {
        200
    } else {
        400
    };
    let family_part = name.split('-').next().unwrap_or(name);
    let family_part = family_part
        .trim_end_matches("PSMT")
        .trim_end_matches("MT")
        .trim_end_matches("PS");
    (split_camel(family_part).trim().to_owned(), weight, italic)
}

fn split_camel(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_uppercase() && index > 0 {
            let previous = chars[index - 1];
            let next = chars.get(index + 1);
            if previous.is_lowercase()
                || previous.is_ascii_digit()
                || (previous.is_uppercase() && next.is_some_and(|ch| ch.is_lowercase()))
            {
                out.push(' ');
            }
        }
        out.push(*ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_names_become_families_and_weights() {
        assert_eq!(font_style("Arial-BoldMT"), ("Arial".into(), 700, false));
        assert_eq!(font_style("ArialMT"), ("Arial".into(), 400, false));
        assert_eq!(font_style("TimesNewRomanPSMT"), ("Times New Roman".into(), 400, false));
        assert_eq!(font_style("Inter-SemiBoldItalic"), ("Inter".into(), 600, true));
        assert_eq!(font_style("SFProText-Regular"), ("SF Pro Text".into(), 400, false));
    }

    #[test]
    fn individually_rounded_corners_stay_distinct() {
        use crate::model::RawCurvePoint;
        let mut layer = RawLayer::default();
        layer.points = vec![
            RawCurvePoint { corner_radius: 4.0, point: "{0, 0}".into() },
            RawCurvePoint { corner_radius: 8.0, point: "{1, 0}".into() },
            RawCurvePoint { corner_radius: 12.0, point: "{1, 1}".into() },
            RawCurvePoint { corner_radius: 16.0, point: "{0, 1}".into() },
        ];
        assert_eq!(corner_radius(&layer).as_deref(), Some("4px 8px 12px 16px"));
        layer.fixed_radius = 6.0;
        assert_eq!(corner_radius(&layer).as_deref(), Some("6px"));
    }

    #[test]
    fn colors_keep_translucent_alpha() {
        let color = RawColor { red: 1.0, green: 0.0, blue: 0.5, alpha: 0.5 };
        assert_eq!(css_color(&color).as_deref(), Some("rgba(255, 0, 128, 0.5)"));
        let opaque = RawColor { red: 0.0, green: 0.0, blue: 0.0, alpha: 1.0 };
        assert_eq!(css_color(&opaque).as_deref(), Some("#000000"));
    }
}
