use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use grafta_model::{
    AxisSizing, Color, CornerRadii, Dimension, Effect, EffectType, Fill, FillType, GradientStop,
    LayoutMode, Matrix, ModeId, NodeType, SceneGraph, SceneNode, TextRun, TextStyle, Unit,
    Variable, VariableCollection, VariableMode, VariableType, VariableValue, VectorPath,
};
use grafta_schema::Guid;
use serde_json::Value;
use url::Url;

use crate::{FigmaImport, MAX_IMAGE};
#[cfg(not(target_arch = "wasm32"))]
use crate::read_bounded;

#[cfg(not(target_arch = "wasm32"))]
const MAX_JSON: u64 = 64 * 1024 * 1024;
const IMAGE_PHASE_LIMIT: Duration = Duration::from_secs(20);
const MAX_MEDIA_TOTAL: u64 = 256 * 1024 * 1024;

pub struct FileLink {
    key: String,
    node: Option<String>,
}

pub fn file_link(text: &str) -> Result<FileLink, String> {
    let url = Url::parse(text.trim()).map_err(|_| "Copy a Figma Design link and try again.")?;
    let segments = url
        .path_segments()
        .ok_or("Copy a Figma Design link and try again.")?;
    let mut segments = segments;
    if url.scheme() != "https"
        || !matches!(url.host_str(), Some("www.figma.com" | "figma.com"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !matches!(segments.next(), Some("design" | "file"))
    {
        return Err("Copy an HTTPS Figma Design link and try again.".into());
    }
    let key = segments
        .next()
        .filter(|key| valid_file_key(key))
        .ok_or("The Figma link has no valid file key.")?;
    let node = url
        .query_pairs()
        .find(|(key, _)| key == "node-id")
        .map(|(_, node)| node.replace('-', ":"));
    if node.as_deref().is_some_and(|node| {
        node.len() > 128
            || node.split(':').count() != 2
            || !node
                .split(':')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    }) {
        return Err("The Figma link has an invalid layer ID.".into());
    }
    Ok(FileLink {
        key: key.into(),
        node,
    })
}

fn valid_file_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 128 && key.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

#[cfg(target_arch = "wasm32")]
pub fn fetch(_: &FileLink, _: &str) -> Result<FigmaImport, String> {
    Err("A browser cannot read Figma links yet. Copy the layers in Figma and paste them here, or import a .fig file.".into())
}

#[cfg(not(target_arch = "wasm32"))]
/// Fetch through Figma's REST API. The personal access token is sent only to api.figma.com.
pub fn fetch(link: &FileLink, token: &str) -> Result<FigmaImport, String> {
    if token.trim().is_empty()
        || token.len() > 1024
        || !token.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err("Use a Figma personal access token with file_content:read scope.".into());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .redirects(0)
        .build();
    fetch_with(
        link,
        |path| request_json(&agent, &format!("https://api.figma.com{path}"), token),
        |src, limit, remaining| {
            let response = agent.get(src).timeout(remaining).call().ok()?;
            (200..300).contains(&response.status()).then_some(())?;
            read_bounded(response.into_reader(), limit, "the Figma image").ok()
        },
    )
}

#[cfg_attr(target_arch = "wasm32", expect(dead_code, reason = "a page has no Figma link import"))]
fn fetch_with(
    link: &FileLink,
    mut api: impl FnMut(&str) -> Result<Value, String>,
    mut image: impl FnMut(&str, u64, Duration) -> Option<Vec<u8>>,
) -> Result<FigmaImport, String> {
    let endpoint = match &link.node {
        Some(node) => format!("/v1/files/{}/nodes?geometry=paths&ids={node}", link.key),
        None => format!("/v1/files/{}?geometry=paths", link.key),
    };
    let file = api(&endpoint)?;
    let (mut import, ids) = scene(&file)?;
    if import.graph.nodes.values().any(|node| {
        !node.bound_variables.is_empty() || node.fills.iter().any(|fill| fill.variable_id.is_some())
    }) {
        let path = format!("/v1/files/{}/variables/local", link.key);
        if let Ok(variables) = api(&path) {
            read_variables(&mut import.graph, &variables, ids);
        }
        if import.graph.variables.is_empty() {
            import.warnings.push("Figma did not return local variables. Using the colors in the design. Import a .fig file to keep its embedded modes.".into());
        }
    }
    let requested: BTreeSet<String> = import
        .graph
        .nodes
        .values()
        .flat_map(|node| node.fills.iter())
        .filter(|fill| fill.visible && fill.fill_type == FillType::Image)
        .filter_map(|fill| fill.image_hash.clone())
        .collect();
    if !requested.is_empty() {
        let path = format!("/v1/files/{}/images", link.key);
        let images = api(&path);
        if let Ok(images) = images {
            let mut remaining = MAX_MEDIA_TOTAL;
            let deadline = Instant::now() + IMAGE_PHASE_LIMIT;
            for reference in requested {
                let Some(src) =
                    string(&images["meta"]["images"][&reference]).filter(|src| valid_asset(src))
                else {
                    continue;
                };
                let budget = deadline.saturating_duration_since(Instant::now());
                if budget.is_zero() {
                    break;
                }
                let Some(bytes) = image(src, remaining.min(MAX_IMAGE), budget) else {
                    continue;
                };
                if crate::image_media(&bytes).is_some() {
                    remaining -= bytes.len() as u64;
                    import.graph.images.push((reference, bytes));
                }
                if remaining == 0 {
                    break;
                }
            }
            if Instant::now() >= deadline {
                import.warnings.push("Some image fills were skipped because the image download timed out.".into());
            }
        } else {
            import
                .warnings
                .push("Figma did not return the image fills.".into());
        }
    }
    Ok(import)
}

fn valid_asset(src: &str) -> bool {
    Url::parse(src).ok().is_some_and(|url| {
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.host_str().is_some_and(|host| {
                host.ends_with(".figma.com")
                    || host.ends_with(".figmausercontent.com")
                    || host.ends_with(".amazonaws.com")
            })
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn request_json(agent: &ureq::Agent, endpoint: &str, token: &str) -> Result<Value, String> {
    use ureq::Error::Status;
    let response = agent.get(endpoint).set("X-Figma-Token", token).call().map_err(|error| match error {
        Status(401 | 403, _) => "Figma denied access. Check the token's file_content:read scope and access to this file.".into(),
        Status(404, _) => "Figma couldn't find that file or layer. Copy a fresh link and try again.".into(),
        Status(429, _) => "Figma rate-limited the import. Try again later or import a saved .fig file.".into(),
        Status(code, _) => format!("Figma returned HTTP {code}. Try again or import a saved .fig file."),
        _ => "Couldn't reach Figma. Check your connection or import a saved .fig file.".into(),
    })?;
    if !(200..300).contains(&response.status()) {
        return Err(format!(
            "Figma returned HTTP {}. Try importing a saved .fig file.",
            response.status()
        ));
    }
    let data = read_bounded(response.into_reader(), MAX_JSON, "the Figma response")?;
    serde_json::from_slice(&data)
        .map_err(|err| format!("Figma returned unreadable design data ({err})."))
}

/// Build the editable scene from a GET file or GET file nodes response.
pub fn from_rest(file: &Value) -> Result<FigmaImport, String> {
    scene(file).map(|(import, _)| import)
}

fn scene(file: &Value) -> Result<(FigmaImport, Ids), String> {
    let mut graph = SceneGraph::default();
    let mut grids = HashSet::new();
    let mut warnings = Vec::new();
    let mut ids = Ids::default();
    if file["document"].is_object() {
        graph.root_id = Some(add(
            &file["document"],
            None,
            (0.0, 0.0),
            &mut graph,
            &mut ids,
            &mut grids,
            &mut warnings,
            0,
        )?);
    } else if let Some(nodes) = file["nodes"].as_object() {
        for layer in nodes.values().filter(|layer| layer["document"].is_object()) {
            add(
                &layer["document"],
                None,
                (0.0, 0.0),
                &mut graph,
                &mut ids,
                &mut grids,
                &mut warnings,
                0,
            )?;
        }
    } else {
        return Err("This JSON isn't a Figma GET file or GET file nodes response.".into());
    }
    if graph.nodes.is_empty() {
        return Err("Figma returned no layers for this link.".into());
    }
    let name = string(&file["name"])
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    // REST may describe a remote symbol in components without a local master
    // node. Preserve its original ID, not the temporary scene-graph GUID.
    let mut rest_symbols = std::collections::BTreeMap::new();
    for scope in std::iter::once(file).chain(file["nodes"].as_object().into_iter().flat_map(|nodes| nodes.values())) {
        if let Some(components) = scope["components"].as_object() {
            for (guid, meta) in components {
                let Some(id) = ids.0.get(guid) else { continue };
                rest_symbols.insert(*id, sheet_model::ops::FigmaMaster {
                    guid: guid.clone(),
                    name: string(&meta["name"]).or_else(|| graph.node(*id).map(|n|n.name.as_str())).unwrap_or_default().into(),
                    key: string(&meta["key"]).filter(|s| !s.is_empty()).map(str::to_owned),
                    history: vec![],
                });
            }
        }
    }
    Ok((
        FigmaImport {
            rest_symbols,
            history: Default::default(),
            graph,
            grids,
            warnings,
            name,
        },
        ids,
    ))
}

#[derive(Default)]
struct Ids(HashMap<String, Guid>);

impl Ids {
    fn get(&mut self, value: &str) -> Guid {
        let numeric = self.0.len() as u32 + 1;
        *self
            .0
            .entry(value.into())
            .or_insert_with(|| Guid::new(1, numeric))
    }
}

#[allow(clippy::too_many_arguments)]
fn add(
    value: &Value,
    parent: Option<Guid>,
    parent_origin: (f32, f32),
    graph: &mut SceneGraph,
    ids: &mut Ids,
    grids: &mut HashSet<Guid>,
    warnings: &mut Vec<String>,
    depth: usize,
) -> Result<Guid, String> {
    if depth > 128 || graph.nodes.len() >= sheet_model::MAX_NODES {
        return Err(
            "The Figma file has too many layers or nesting levels. Import a smaller selection."
                .into(),
        );
    }
    let key = string(&value["id"]).ok_or("The Figma response has a layer without an ID.")?;
    let id = ids.get(key);
    if graph.nodes.contains_key(&id) {
        return Err("The Figma response repeats a layer ID.".into());
    }
    let tag = string(&value["type"]).unwrap_or("UNKNOWN");
    let node_type = if tag == "CANVAS" {
        NodeType::Canvas
    } else {
        NodeType::NAMED
            .into_iter()
            .find(|ty| ty.plugin_name() == tag)
            .unwrap_or(NodeType::Unknown)
    };
    let mut node = SceneNode::new(
        id,
        string(&value["name"]).unwrap_or("Figma layer"),
        node_type,
    );
    if node_type == NodeType::Unknown {
        warnings.push(format!("{}: {tag} imported as a generic layer", node.name));
    }
    let bounds = &value["absoluteBoundingBox"];
    let origin = (
        number(&bounds["x"], parent_origin.0),
        number(&bounds["y"], parent_origin.1),
    );
    let matrix = &value["relativeTransform"];
    node.x = number(&matrix[0][2], origin.0 - parent_origin.0);
    node.y = number(&matrix[1][2], origin.1 - parent_origin.1);
    node.width = number(&value["size"]["x"], number(&bounds["width"], 0.0)).max(0.0);
    node.height = number(&value["size"]["y"], number(&bounds["height"], 0.0)).max(0.0);
    node.rotation = if let (Some(a), Some(b)) = (numeric(&matrix[0][0]), numeric(&matrix[1][0])) {
        let c = number(&matrix[0][1], 0.0);
        let d = number(&matrix[1][1], 1.0);
        let determinant = a * d - b * c;
        // Figma's matrix is based on the local origin. CSS draws around the box centre.
        let (cx, cy) = (node.width / 2.0, node.height / 2.0);
        node.x += a * cx + c * cy - cx;
        node.y += b * cx + d * cy - cy;
        node.flip_x = determinant < 0.0;
        let sign = if node.flip_x { -1.0 } else { 1.0 };
        (b * sign).atan2(a * sign).to_degrees()
    } else {
        -number(&value["rotation"], 0.0).to_degrees()
    };
    node.opacity = number(&value["opacity"], 1.0);
    node.blend_mode = string(&value["blendMode"]).map(str::to_owned);
    node.visible = value["visible"].as_bool().unwrap_or(true);
    node.clips_content = value["clipsContent"].as_bool().unwrap_or(false);
    node.is_mask = value["isMask"].as_bool().unwrap_or(false);
    let default_radius = number(&value["cornerRadius"], 0.0);
    let radii = &value["rectangleCornerRadii"];
    node.corner_radii = CornerRadii {
        top_left: number(&radii[0], default_radius),
        top_right: number(&radii[1], default_radius),
        bottom_right: number(&radii[2], default_radius),
        bottom_left: number(&radii[3], default_radius),
    };
    if number(&value["cornerSmoothing"], 0.0) > 0.0 {
        warnings.push(format!(
            "{}: smoothed corners approximated with border radius",
            node.name
        ));
    }
    node.fills = paints(&value["fills"]);
    node.strokes = paints(&value["strokes"]);
    node.stroke_weight = number(&value["strokeWeight"], 0.0);
    if let Some(align) = string(&value["strokeAlign"]) {
        node.stroke_align = align.into();
    }
    if let Some(weights) = value["individualStrokeWeights"].as_object() {
        let width = |side: &str| {
            weights
                .get(side)
                .and_then(numeric)
                .unwrap_or(node.stroke_weight)
        };
        node.stroke_weights = Some((width("top"), width("right"), width("bottom"), width("left")));
    }
    node.dash_pattern = values(&value["strokeDashes"]).filter_map(numeric).collect();
    node.effects = values(&value["effects"]).map(effect).collect();
    if node_type.is_vector_shape() {
        node.fill_geometry = paths(&value["fillGeometry"]);
        node.stroke_geometry = paths(&value["strokeGeometry"]);
    }
    node.layout.mode = match string(&value["layoutMode"]) {
        Some("HORIZONTAL") => LayoutMode::Horizontal,
        Some("VERTICAL") => LayoutMode::Vertical,
        Some("GRID") => {
            grids.insert(id);
            LayoutMode::None
        }
        _ => LayoutMode::None,
    };
    let primary = if node.layout.mode == LayoutMode::Vertical {
        "layoutSizingVertical"
    } else {
        "layoutSizingHorizontal"
    };
    let counter = if node.layout.mode == LayoutMode::Vertical {
        "layoutSizingHorizontal"
    } else {
        "layoutSizingVertical"
    };
    let sizing = |modern, legacy| match string(&value[modern]).or_else(|| string(&value[legacy])) {
        Some("HUG" | "AUTO") => AxisSizing::Hug,
        Some("FILL") => AxisSizing::Fill,
        _ => AxisSizing::Fixed,
    };
    node.layout.primary_axis_sizing = sizing(primary, "primaryAxisSizingMode");
    node.layout.counter_axis_sizing = sizing(counter, "counterAxisSizingMode");
    node.layout.primary_axis_align = string(&value["primaryAxisAlignItems"])
        .unwrap_or("MIN")
        .into();
    node.layout.counter_axis_align = string(&value["counterAxisAlignItems"])
        .unwrap_or("MIN")
        .into();
    node.layout.wrap = string(&value["layoutWrap"]) == Some("WRAP");
    node.layout.positioning = string(&value["layoutPositioning"]).unwrap_or("AUTO").into();
    node.layout.grow = number(&value["layoutGrow"], 0.0);
    node.layout.align_self = string(&value["layoutAlign"]).unwrap_or("AUTO").into();
    node.layout.reverse_z_index = value["itemReverseZIndex"].as_bool().unwrap_or(false);
    node.layout.padding_top = number(&value["paddingTop"], 0.0);
    node.layout.padding_right = number(&value["paddingRight"], 0.0);
    node.layout.padding_bottom = number(&value["paddingBottom"], 0.0);
    node.layout.padding_left = number(&value["paddingLeft"], 0.0);
    node.layout.item_spacing = number(&value["itemSpacing"], 0.0);
    node.layout.counter_axis_spacing =
        number(&value["counterAxisSpacing"], node.layout.item_spacing);
    node.min_width = numeric(&value["minWidth"]);
    node.max_width = numeric(&value["maxWidth"]);
    node.min_height = numeric(&value["minHeight"]);
    node.max_height = numeric(&value["maxHeight"]);
    if let Some(constraint) = string(&value["constraints"]["horizontal"]) {
        node.horizontal_constraint = constraint.into();
    }
    if let Some(constraint) = string(&value["constraints"]["vertical"]) {
        node.vertical_constraint = constraint.into();
    }
    let text = string(&value["characters"]);
    if let Some(text) = text {
        node.text = Some(text.into());
        node.text_style = Some(text_style(&value["style"]));
        node.text_runs = runs(value);
    }
    if let Some(key) = string(&value["componentId"]) {
        node.component_id = Some(ids.get(key));
    }
    for (fill, paint) in node.fills.iter_mut().zip(values(&value["fills"])) {
        fill.variable_id =
            string(&paint["boundVariables"]["color"]["id"]).map(|alias| ids.get(alias));
    }
    for field in [
        "width",
        "height",
        "cornerRadius",
        "itemSpacing",
        "opacity",
        "paddingTop",
        "paddingRight",
        "paddingBottom",
        "paddingLeft",
        "fontSize",
    ] {
        if let Some(alias) = string(&value["boundVariables"][field]["id"]) {
            node.bound_variables.insert(field.into(), ids.get(alias));
        }
    }
    graph.insert(node, parent);
    if node_type == NodeType::Canvas {
        graph.pages.push(id);
    }
    for child in values(&value["children"]) {
        add(child, Some(id), origin, graph, ids, grids, warnings, depth + 1)?;
    }
    Ok(id)
}

fn paths(value: &Value) -> Vec<VectorPath> {
    values(value)
        .filter_map(|value| {
            Some(VectorPath {
                d: string(&value["path"])?.into(),
                fill_rule: if string(&value["windingRule"]) == Some("EVENODD") {
                    "evenodd"
                } else {
                    "nonzero"
                }
                .into(),
            })
        })
        .collect()
}

fn paints(value: &Value) -> Vec<Fill> {
    values(value)
        .map(|value| {
            let fill_type = match string(&value["type"]) {
                Some("SOLID") => FillType::Solid,
                Some("GRADIENT_LINEAR") => FillType::GradientLinear,
                Some("GRADIENT_RADIAL") => FillType::GradientRadial,
                Some("GRADIENT_ANGULAR") => FillType::GradientAngular,
                Some("GRADIENT_DIAMOND") => FillType::GradientDiamond,
                Some("IMAGE") => FillType::Image,
                _ => FillType::Unknown,
            };
            let handles = &value["gradientHandlePositions"];
            let transform = numeric(&handles[1]["x"]).map(|x| Matrix {
                m00: x - number(&handles[0]["x"], 0.0),
                // CSS zero degrees points up, opposite of Figma's positive y direction.
                m10: number(&handles[0]["y"], 0.0) - number(&handles[1]["y"], 0.0),
                ..Matrix::default()
            });
            Fill {
                fill_type,
                color: color(&value["color"]),
                opacity: number(&value["opacity"], 1.0),
                visible: value["visible"].as_bool().unwrap_or(true),
                blend_mode: string(&value["blendMode"]).map(str::to_owned),
                gradient_stops: values(&value["gradientStops"])
                    .filter_map(|stop| {
                        Some(GradientStop {
                            color: color(&stop["color"])?,
                            position: numeric(&stop["position"])?,
                        })
                    })
                    .collect(),
                gradient_transform: transform,
                image_hash: string(&value["imageRef"]).map(str::to_owned),
                image_scale_mode: string(&value["scaleMode"]).map(str::to_owned),
                variable_id: None,
            }
        })
        .collect()
}

fn effect(value: &Value) -> Effect {
    Effect {
        effect_type: match string(&value["type"]) {
            Some("DROP_SHADOW") => EffectType::DropShadow,
            Some("INNER_SHADOW") => EffectType::InnerShadow,
            Some("LAYER_BLUR") => EffectType::LayerBlur,
            Some("BACKGROUND_BLUR") => EffectType::BackgroundBlur,
            _ => EffectType::Unknown,
        },
        visible: value["visible"].as_bool().unwrap_or(true),
        color: color(&value["color"]),
        radius: number(&value["radius"], 0.0),
        offset_x: number(&value["offset"]["x"], 0.0),
        offset_y: number(&value["offset"]["y"], 0.0),
        spread: number(&value["spread"], 0.0),
    }
}

fn text_style(value: &Value) -> TextStyle {
    let mut style = TextStyle::default();
    if let Some(family) = string(&value["fontFamily"]) {
        style.font_family = family.into();
    }
    style.font_size = number(&value["fontSize"], style.font_size);
    style.font_weight = value["fontWeight"].as_u64().unwrap_or(400).clamp(1, 1000) as u32;
    style.italic = value["italic"].as_bool().unwrap_or(false);
    style.line_height = line_height(value);
    style.letter_spacing = numeric(&value["letterSpacing"]).map(|value| Dimension {
        value,
        unit: Unit::Pixels,
    });
    style.max_lines = value["maxLines"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok());
    for (key, field) in [
        ("textAlignHorizontal", &mut style.text_align_horizontal),
        ("textAlignVertical", &mut style.text_align_vertical),
        ("textCase", &mut style.text_case),
        ("textDecoration", &mut style.text_decoration),
        ("textAutoResize", &mut style.text_auto_resize),
    ] {
        if let Some(value) = string(&value[key]) {
            *field = value.into();
        }
    }
    style
}

fn line_height(value: &Value) -> Option<Dimension> {
    if string(&value["lineHeightUnit"]) == Some("FONT_SIZE_%") {
        return numeric(&value["lineHeightPercentFontSize"]).map(|value| Dimension {
            value,
            unit: Unit::Percent,
        });
    }
    numeric(&value["lineHeightPx"]).map(|value| Dimension {
        value,
        unit: Unit::Pixels,
    })
}

fn runs(value: &Value) -> Vec<TextRun> {
    let base_link = string(&value["style"]["hyperlink"]["url"]);
    let Some(indices) = value["characterStyleOverrides"].as_array() else {
        return base_link
            .map(|url| TextRun {
                start: 0,
                end: string(&value["characters"])
                    .unwrap_or("")
                    .encode_utf16()
                    .count(),
                hyperlink: Some(url.into()),
                ..TextRun::default()
            })
            .into_iter()
            .collect();
    };
    let mut runs = Vec::new();
    let mut start = 0;
    while start < indices.len() {
        let id = indices[start].as_u64().unwrap_or(0);
        let end = start
            + 1
            + indices[start + 1..]
                .iter()
                .take_while(|next| next.as_u64().unwrap_or(0) == id)
                .count();
        let style = &value["styleOverrideTable"][id.to_string()];
        if id != 0 && style.is_object() {
            let named = string(&style["fontStyle"]).map(str::to_owned);
            let weight = style["fontWeight"]
                .as_u64()
                .and_then(|weight| match weight {
                    100 => Some("Thin"),
                    200 => Some("Extra Light"),
                    300 => Some("Light"),
                    400 => Some("Regular"),
                    500 => Some("Medium"),
                    600 => Some("Semi Bold"),
                    700 => Some("Bold"),
                    800 => Some("Extra Bold"),
                    900 => Some("Black"),
                    _ => None,
                });
            let italic = style["italic"].as_bool();
            let font_style = named.or_else(|| {
                weight.or(italic.map(|_| "Regular")).map(|weight| {
                    format!(
                        "{weight}{}",
                        if italic == Some(true) { " Italic" } else { "" }
                    )
                })
            });
            runs.push(TextRun {
                start,
                end,
                font_family: string(&style["fontFamily"]).map(str::to_owned),
                font_style,
                font_size: numeric(&style["fontSize"]),
                fills: style["fills"].is_array().then(|| paints(&style["fills"])),
                text_decoration: string(&style["textDecoration"]).map(str::to_owned),
                text_case: string(&style["textCase"]).map(str::to_owned),
                letter_spacing: numeric(&style["letterSpacing"]).map(|value| Dimension {
                    value,
                    unit: Unit::Pixels,
                }),
                line_height: line_height(style),
                hyperlink: string(&style["hyperlink"]["url"])
                    .or(base_link)
                    .map(str::to_owned),
                ..TextRun::default()
            });
        } else if let Some(url) = base_link {
            runs.push(TextRun {
                start,
                end,
                hyperlink: Some(url.into()),
                ..TextRun::default()
            });
        }
        start = end;
    }
    let end = string(&value["characters"]).unwrap_or("").encode_utf16().count();
    if start < end && let Some(url) = base_link {
        runs.push(TextRun { start, end, hyperlink: Some(url.into()), ..TextRun::default() });
    }
    runs
}

fn color(value: &Value) -> Option<Color> {
    Some(Color {
        r: numeric(&value["r"])?,
        g: numeric(&value["g"])?,
        b: numeric(&value["b"])?,
        a: number(&value["a"], 1.0),
    })
}

fn string(value: &Value) -> Option<&str> {
    value.as_str()
}
fn number(value: &Value, default: f32) -> f32 {
    numeric(value).unwrap_or(default)
}
fn numeric(value: &Value) -> Option<f32> {
    value.as_f64().map(|n| n as f32).filter(|n| n.is_finite())
}
fn values(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn read_variables(graph: &mut SceneGraph, response: &Value, mut ids: Ids) {
    let meta = &response["meta"];
    if let Some(collections) = meta["variableCollections"].as_object() {
        for (key, source) in collections {
            let id = ids.get(key);
            let mut modes: Vec<_> = values(&source["modes"])
                .filter_map(|mode| {
                    let key = string(&mode["modeId"])?;
                    Some((
                        key,
                        VariableMode {
                            id: ModeId::Declared(ids.get(key)),
                            name: string(&mode["name"]).unwrap_or("Mode").into(),
                        },
                    ))
                })
                .collect();
            if let Some(default) = string(&source["defaultModeId"])
                && let Some(index) = modes.iter().position(|(key, _)| *key == default)
            {
                modes[..=index].rotate_right(1);
            }
            graph.collections.insert(
                id,
                VariableCollection {
                    id,
                    name: string(&source["name"]).unwrap_or("Variables").into(),
                    modes: modes.into_iter().map(|(_, mode)| mode).collect(),
                    variable_ids: values(&source["variableIds"])
                        .filter_map(string)
                        .map(|key| ids.get(key))
                        .collect(),
                },
            );
        }
    }
    if let Some(variables) = meta["variables"].as_object() {
        for (key, source) in variables {
            let (Some(collection), Some(modes)) = (
                string(&source["variableCollectionId"]),
                source["valuesByMode"].as_object(),
            ) else {
                continue;
            };
            let var_type = match string(&source["resolvedType"]) {
                Some("COLOR") => VariableType::Color,
                Some("FLOAT") => VariableType::Float,
                Some("STRING") => VariableType::String,
                Some("BOOLEAN") => VariableType::Boolean,
                _ => continue,
            };
            let id = ids.get(key);
            let collection_id = ids.get(collection);
            let values_by_mode = modes
                .iter()
                .filter_map(|(key, value)| {
                    let value = if string(&value["type"]) == Some("VARIABLE_ALIAS") {
                        VariableValue::Alias {
                            variable_id: ids.get(string(&value["id"])?),
                        }
                    } else {
                        match var_type {
                            VariableType::Color => VariableValue::Color {
                                value: color(value)?,
                            },
                            VariableType::Float => VariableValue::Float {
                                value: numeric(value)?,
                            },
                            VariableType::String => VariableValue::String {
                                value: string(value)?.into(),
                            },
                            VariableType::Boolean => VariableValue::Boolean {
                                value: value.as_bool()?,
                            },
                        }
                    };
                    Some((ids.get(key), value))
                })
                .collect();
            graph.variables.insert(
                id,
                Variable {
                    id,
                    collection_id,
                    var_type,
                    values_by_mode,
                    name: string(&source["name"]).unwrap_or("Variable").into(),
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sheet_model::{Document, Transaction};

    #[test]
    fn file_link_import_uses_node_variables_and_image_routes() {
        let link = file_link("https://www.figma.com/design/Ab01/Example?node-id=4-2").unwrap();
        let mut paths = Vec::new();
        let mut downloads = Vec::new();
        let import = fetch_with(&link, |path| {
            paths.push(path.to_owned());
            match path {
                "/v1/files/Ab01/nodes?geometry=paths&ids=4:2" => Ok(json!({"nodes": {"4:2": {"document": {
                    "id":"4:2", "type":"RECTANGLE", "name":"Banner", "size":{"x":200,"y":88},
                    "boundVariables":{"width":{"id":"VariableID:1:2"}},
                    "fills":[{"type":"IMAGE", "imageRef":"hero"}, {"type":"IMAGE","imageRef":"untrusted"}]
                }}}})),
                "/v1/files/Ab01/variables/local" => Ok(json!({"meta":{
                    "variableCollections":{"collection":{"defaultModeId":"1:1","modes":[{"modeId":"1:1","name":"Desktop"},{"modeId":"1:2","name":"Mobile"}]}},
                    "variables":{"VariableID:1:2":{"name":"Banner Width","variableCollectionId":"collection","resolvedType":"FLOAT","valuesByMode":{"1:1":200,"1:2":160}}}
                }})),
                "/v1/files/Ab01/images" => Ok(json!({"meta":{"images":{"hero":"https://figma-alpha-api.s3.amazonaws.com/image.png","untrusted":"https://untrusted.invalid/image.png"}}})),
                _ => panic!("unexpected Figma route {path}"),
            }
        }, |url, limit, _| {
            downloads.push(url.to_owned());
            assert_eq!(limit, MAX_IMAGE);
            Some(b"\x89PNG\r\n\x1a\n".to_vec())
        }).unwrap();
        assert_eq!(paths.len(), 3);
        assert_eq!(
            downloads,
            ["https://figma-alpha-api.s3.amazonaws.com/image.png"]
        );
        assert_eq!(
            import.images().map(|(name, _)| name).collect::<Vec<_>>(),
            ["hero"]
        );
        let doc = Document::empty("test", "Figma link", 1.0);
        let sources = std::collections::BTreeMap::from([("hero".into(), "/api/asset/hero".into())]);
        let plan = import
            .plan(&doc, crate::Placement::Pages, &sources)
            .unwrap();
        let root = plan.roots[0].clone();
        let applied = doc
            .apply(&Transaction::new("Import link", plan.operations))
            .unwrap();
        assert_eq!(
            applied.document.mode_variables("figma-mobile")["figma-banner-width"],
            "160"
        );
        let styles = &applied.document.element(&root).unwrap().styles;
        assert_eq!(
            styles["width"],
            "calc(var(--figma-banner-width, 200) * 1px)"
        );
        assert_eq!(styles["background-image"], "url(/api/asset/hero)");
        assert!(
            plan.warnings
                .iter()
                .any(|message| message.contains("image missing"))
        );
    }
}
