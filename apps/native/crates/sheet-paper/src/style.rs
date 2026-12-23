//! Paper's style records as CSS declarations.

use std::fmt::Write as _;

use serde_json::Value;
use sheet_css::color::{ColorValue, parse_color};

use crate::Writer;

/// Declarations in the order they were first set.
#[derive(Clone, Default)]
pub struct Styles(Vec<(String, String)>);

impl Styles {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, v)) => *v = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.0.retain(|(k, _)| k != key);
    }

    /// Removes a property along with its parts: `padding` takes `padding-left` with it.
    pub fn clear(&mut self, key: &str) {
        self.0.retain(|(k, _)| k.strip_prefix(key).is_none_or(|rest| !rest.is_empty() && !rest.starts_with('-')));
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// What a text layer has when nothing says otherwise.
    pub fn text_defaults(&mut self) {
        for (key, value) in [("font-family", "system-ui"), ("font-size", "16px"), ("color", "#000000")] {
            if self.get(key).is_none() {
                self.set(key, value);
            }
        }
        self.set("line-height", line_height(self.get("line-height"), self.get("font-size")));
    }

    pub fn merge(&mut self, other: &Styles) {
        for (k, v) in &other.0 {
            self.set(k, v.clone());
        }
    }

    pub fn attribute(&self) -> String {
        if self.0.is_empty() {
            return String::new();
        }
        let css: Vec<String> = self.0.iter().map(|(k, v)| format!("{k}:{v}")).collect();
        format!(" style=\"{}\"", escape(&css.join(";")))
    }
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Whether a value stays inside its declaration.
pub fn safe(value: &str) -> bool {
    !value.contains([';', '{', '}', '<', '\\']) && !value.contains("/*")
}

pub fn kebab(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// A number as React writes it: pixels, except for the unitless properties.
pub fn number(key: &str, value: f64) -> String {
    let unitless = matches!(key, "opacity" | "font-weight" | "line-height" | "z-index" | "order" | "flex" | "flex-grow" | "flex-shrink" | "column-count" | "grid-row-start" | "grid-row-end" | "grid-column-start" | "grid-column-end" | "grid-row" | "grid-column" | "grid-area" | "aspect-ratio" | "scale" | "zoom" | "tab-size" | "line-clamp" | "-webkit-line-clamp" | "fill-opacity" | "stroke-opacity" | "stroke-miterlimit" | "stroke-dasharray" | "stroke-dashoffset" | "stroke-width" | "flood-opacity" | "stop-opacity" | "orphans" | "widows" | "columns");
    if unitless || value == 0.0 { value.to_string() } else { format!("{value}px") }
}

/// Paper rounds a line up to whole pixels, and to an even number when it isn't set.
fn line_height(value: Option<&str>, font_size: Option<&str>) -> String {
    let size = match font_size {
        None => Some(16.0),
        Some(size) => size.strip_suffix("px").and_then(|s| s.parse::<f64>().ok()),
    };
    let up = |px: f64| format!("{}px", (px - 1e-6).ceil().max(0.0));
    match (value, size) {
        (None | Some("normal"), Some(size)) => up((size * 1.2 / 2.0 - 1e-6).ceil() * 2.0),
        (None, None) => "1.2".into(),
        (Some(value), size) => {
            let number = |unit: &str| value.strip_suffix(unit).and_then(|v| v.trim().parse::<f64>().ok());
            match (number("px"), number("%").map(|p| p / 100.0).or_else(|| number("em")).or_else(|| number("")), size) {
                (Some(px), ..) => up(px),
                (_, Some(times), Some(size)) => up(times * size),
                _ => value.to_owned(),
            }
        }
    }
}

pub fn same_color(a: &str, b: &str) -> bool {
    match (parse_color(a), parse_color(b)) {
        (Some(ColorValue::Rgba(a)), Some(ColorValue::Rgba(b))) => a.to_hex() == b.to_hex(),
        _ => a.trim() == b.trim(),
    }
}

fn visible(item: &Value) -> bool {
    item["isVisible"] != false
}

fn text<'v>(item: &'v Value, key: &str) -> Option<&'v str> {
    item[key].as_str().filter(|v| safe(v))
}

/// A color with its opacity multiplied. A token stays tied to its variable.
pub fn faded(base: &str, alpha: &str) -> Option<String> {
    let literal = alpha.strip_suffix('%').and_then(|a| a.parse::<f32>().ok());
    Some(match (parse_color(base), literal) {
        (Some(ColorValue::Rgba(rgba)), Some(alpha)) if !base.contains("var(") => rgba.with_alpha(rgba.a * alpha / 100.0).to_hex(),
        _ => format!("color-mix(in oklab, {base} {alpha}, transparent)"),
    })
}

/// Paper stores positions with y upwards; CSS measures from the top.
fn center(at: &Value) -> String {
    let percent = |v: f64| (v * 10_000.0).round() / 100.0;
    let (x, y) = (at["x"].as_f64().unwrap_or(0.5), at["y"].as_f64().unwrap_or(0.5));
    format!("{}% {}%", percent(x), percent(1.0 - y))
}

impl Writer<'_> {
    /// A token reference, a literal color or a color with its opacity changed.
    pub fn color(&self, color: &Value) -> Option<String> {
        if let Some(token) = color.as_str() {
            return self.tokens.get(token).cloned();
        }
        if color["type"] == "alpha" {
            return faded(&self.color(&color["base"])?, &self.alpha(&color["alpha"], 0)?);
        }
        let value = &color["value"];
        if value["mode"] != "oklch" {
            return None;
        }
        let part = |key: &str| value[key].as_f64();
        let css = format!("oklch({} {} {} / {})", part("l")?, part("c")?, part("h").unwrap_or(0.0), part("alpha").unwrap_or(1.0));
        match parse_color(&css)? {
            ColorValue::Rgba(rgba) if color["mode"] == "hex" => Some(rgba.to_hex()),
            _ => Some(css),
        }
    }

    fn paint(&mut self, color: &Value) -> String {
        self.color(color).unwrap_or_else(|| {
            self.warnings.insert("Some colors couldn't be read and were left transparent.".into());
            "transparent".into()
        })
    }

    pub fn styles(&mut self, node: &Value, kind: &str) -> Styles {
        let mut out = Styles::default();
        if kind != "SVGVisualElement" && !node["ref"].is_object() {
            out.set("box-sizing", "border-box");
            reset(node["tag"].as_str().unwrap_or("div"), &mut out);
        }
        if kind == "Text" {
            out.set("white-space", "pre-wrap");
        }
        self.own_styles(node, &mut out);
        if kind == "Text" {
            if out.get("font-size").is_none() {
                out.set("font-size", "16px");
            }
            out.set("line-height", line_height(out.get("line-height"), out.get("font-size")));
        }
        self.meta(&node["styleMeta"], kind == "Text", &mut out);
        if kind == "Text" {
            self.upright(&mut out);
        }
        out
    }

    /// Paper doesn't slant letters of a font that has no italic.
    pub fn upright(&mut self, text: &mut Styles) {
        let family = text.get("font-family").and_then(|f| f.split(',').next()).unwrap_or_default().trim_matches(['"', '\'', ' ']);
        let mut faces = self.data["fonts"].as_object().into_iter().flatten().filter(|(_, font)| font["family"] == family).peekable();
        self.no_italic = faces.peek().is_some() && faces.all(|(_, font)| font["isItalic"] == false);
        self.keep_upright(text);
    }

    pub fn keep_upright(&self, text: &mut Styles) {
        if self.no_italic && text.get("font-style").is_some_and(|s| s != "normal") {
            text.set("font-style", "normal");
        }
    }

    /// A value with its token ids as variables. `None` when a token is missing or it is unsafe.
    fn with_tokens(&self, value: &str) -> Option<String> {
        let mut out = String::new();
        let mut rest = value;
        while let Some(at) = rest.find("t:") {
            let end = rest[at + 2..].find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_').map_or(rest.len(), |e| at + 2 + e);
            out.push_str(&rest[..at]);
            out.push_str(self.tokens.get(&rest[at..end])?);
            rest = &rest[end..];
        }
        out.push_str(rest);
        safe(&out).then_some(out)
    }

    pub fn own_styles(&mut self, node: &Value, out: &mut Styles) {
        for (key, value) in node["styles"].as_object().into_iter().flatten() {
            let key = kebab(key);
            if !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                continue;
            }
            let value = match value {
                Value::Number(n) => number(&key, n.as_f64().unwrap_or_default()),
                Value::String(s) => match self.with_tokens(s) {
                    None => {
                        self.warnings.insert(format!("A Paper value for `{key}` was left out."));
                        continue;
                    }
                    Some(value) if value != *s => value,
                    _ if key == "font-family" && !s.contains(['"', ',']) => format!("'{}', system-ui", s.replace('\'', "")),
                    // Tailwind's `rounded-full`, which Sheet's `calc()` can't work out.
                    _ => s.replace("calc(infinity * 1px)", "9999px"),
                },
                _ => continue,
            };
            out.set(&key, value);
        }
    }

    /// Fills, borders, shadows and filters, which Paper keeps apart from plain styles.
    pub fn meta(&mut self, meta: &Value, text_layer: bool, out: &mut Styles) {
        let list = |key: &str| meta[key].as_array().into_iter().flatten().filter(|i| visible(i));
        let fills: Vec<&Value> = list("fill").collect();
        let fills_letters = text_layer && !matches!(fills[..], [] | [Value::Object(_)]) || text_layer && fills.first().is_some_and(|f| f["type"] != "solid");
        if text_layer && !fills_letters && let [fill] = fills[..] {
            out.set("color", self.paint(&fill["color"]));
        } else if !fills.is_empty() {
            self.fills(&fills, text_layer, out);
            if text_layer {
                out.set("background-clip", "text");
                out.set("color", "transparent");
            }
        }
        for (side, border) in meta["borders"].as_object().into_iter().flatten().filter(|(_, b)| visible(b)) {
            let property = match side.as_str() {
                "all" => "border".to_owned(),
                "top" | "right" | "bottom" | "left" => format!("border-{side}"),
                _ => continue,
            };
            let line = format!("{} {} {}", text(border, "width").unwrap_or("1px"), text(border, "style").unwrap_or("solid"), self.paint(&border["color"]));
            out.set(&property, line);
        }
        let outline = &meta["outline"];
        if outline.is_object() && visible(outline) {
            let line = format!("{} {} {}", text(outline, "width").unwrap_or("1px"), text(outline, "style").unwrap_or("solid"), self.paint(&outline["color"]));
            out.set("outline", line);
            out.set("outline-offset", text(outline, "offset").unwrap_or("0px"));
        }
        let stroke = &meta["textStroke"];
        if stroke.is_object() && visible(stroke) {
            let width = stroke["width"].as_f64().map(|w| format!("{w}px")).or_else(|| text(stroke, "width").map(str::to_owned)).unwrap_or_else(|| "1px".into());
            out.set("-webkit-text-stroke", format!("{width} {}", self.paint(&stroke["color"])));
            // Paper paints the outline under the letters, unless a picture or gradient fills them.
            out.set("paint-order", if stroke["order"] == "fill" || fills_letters { "normal" } else { "stroke" });
        }
        // Letters filled with a picture or gradient cast their shadow as one shape.
        let outline_shadow = if text_layer { fills_letters } else { meta["outerShadowType"] == "filter" };
        let (mut shadows, mut letter_shadows) = (Vec::new(), Vec::new());
        for (key, inset) in [("innerShadow", "inset "), ("outerShadow", "")] {
            if key == "outerShadow" && outline_shadow {
                continue;
            }
            for shadow in list(key).collect::<Vec<_>>().into_iter().rev() {
                let length = |k: &str| text(shadow, k).unwrap_or("0px");
                if text_layer {
                    letter_shadows.push(format!("{} {} {} {}", length("offsetX"), length("offsetY"), length("blur"), self.paint(&shadow["color"])));
                    continue;
                }
                shadows.push(format!("{inset}{} {} {} {} {}", length("offsetX"), length("offsetY"), length("blur"), length("spread"), self.paint(&shadow["color"])));
            }
        }
        // A shadow of the layer's outline, not of its box. Paper lists them the other way around.
        let cast: Vec<String> = if outline_shadow {
            let mut cast: Vec<String> = list("outerShadow").map(|shadow| {
                let length = |k: &str| text(shadow, k).unwrap_or("0px");
                let blur = length("blur");
                // `drop-shadow()` spreads twice as far as the shadow of a letter.
                let blur = if text_layer { blur.trim_end_matches("px").parse::<f64>().map_or_else(|_| blur.to_owned(), |b| format!("{}px", b / 2.0)) } else { blur.to_owned() };
                format!("drop-shadow({} {} {blur} {})", length("offsetX"), length("offsetY"), self.paint(&shadow["color"]))
            }).collect();
            cast.reverse();
            cast
        } else {
            Vec::new()
        };
        if !shadows.is_empty() {
            out.set("box-shadow", shadows.join(","));
        }
        if !letter_shadows.is_empty() {
            out.set("text-shadow", letter_shadows.join(","));
        }
        for (key, property) in [("filter", "filter"), ("backdropFilter", "backdrop-filter")] {
            let mut filters: Vec<String> = list(key).filter_map(|f| {
                let name = text(f, "type").map(kebab).filter(|n| n.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-'))?;
                Some(format!("{name}({})", text(f, "value")?))
            }).collect();
            if key == "filter" {
                filters.splice(0..0, cast.iter().cloned());
            }
            if text_layer && key == "backdropFilter" && !filters.is_empty() {
                self.warnings.insert("A background effect seen through letters was left out.".into());
            } else if !filters.is_empty() {
                out.set(property, filters.join(" "));
            }
        }
        if let Some(lines) = meta["lineClamp"].as_u64().filter(|n| *n > 0) {
            out.set("display", "-webkit-box");
            out.set("-webkit-box-orient", "vertical");
            out.set("-webkit-line-clamp", lines.to_string());
            out.set("overflow", "hidden");
        }
        let decoration = &meta["textDecoration"];
        if decoration.is_object() && visible(decoration) && decoration["thickness"] != "0px" && let Some(line) = text(decoration, "line") {
            let mut css = line.to_owned();
            if let Some(thickness) = text(decoration, "thickness").filter(|t| *t != "auto") {
                let _ = write!(css, " {thickness}");
            }
            if let Some(style) = text(decoration, "style").filter(|s| *s != "solid") {
                let _ = write!(css, " {style}");
            }
            if !decoration["color"].is_null() {
                let _ = write!(css, " {}", self.paint(&decoration["color"]));
            }
            out.set("text-decoration", css);
            if let Some(offset) = text(decoration, "underlineOffset").filter(|o| *o != "auto") {
                out.set("text-underline-offset", offset);
            }
            if let Some(ink) = text(decoration, "skipInk").filter(|i| *i != "auto") {
                out.set("text-decoration-skip-ink", ink);
            }
        }
        for key in meta.as_object().into_iter().flatten().map(|(k, _)| k.as_str()) {
            if !key.starts_with("prev") && !matches!(key, "postscriptName" | "textStroke" | "fill" | "borders" | "outline" | "innerShadow" | "outerShadow" | "outerShadowType" | "filter" | "backdropFilter" | "lineClamp" | "textDecoration" | "svgFill" | "svgStroke") {
                self.warnings.insert(format!("Paper’s “{key}” setting was left out."));
            }
        }
    }

    /// Paper lists fills from the bottom up; CSS paints its first image on top. Fills of
    /// letters ignore where a gradient or picture was moved to.
    fn fills(&mut self, fills: &[&Value], letters: bool, out: &mut Styles) {
        struct Layer {
            image: String,
            size: String,
            position: String,
            repeat: String,
            blend: String,
        }
        let mut layers: Vec<Layer> = Vec::new();
        for (i, fill) in fills.iter().enumerate() {
            let own = |key: &str| text(fill, key).filter(|_| !letters);
            let mut layer = Layer {
                image: String::new(),
                size: "auto".into(),
                position: "50% 50%".into(),
                repeat: own("repeat").unwrap_or("no-repeat").into(),
                blend: text(fill, "blendMode").unwrap_or("normal").into(),
            };
            layer.image = match fill["type"].as_str() {
                Some("solid") => {
                    let color = self.paint(&fill["color"]);
                    if i == 0 {
                        out.set("background-color", color);
                        continue;
                    }
                    format!("linear-gradient({color},{color})")
                }
                Some("gradient") => match self.gradient(fill, letters) {
                    Some(gradient) => gradient,
                    None => continue,
                },
                Some("image") => {
                    let Some(url) = self.image_url(fill) else { continue };
                    let width = own("sizeX").unwrap_or("cover");
                    // One percentage would keep the picture's own proportions; Paper stretches it.
                    let height = own("sizeY").filter(|h| *h != "cover").or(width.ends_with('%').then_some(width));
                    layer.size = match height {
                        Some(height) if !matches!(width, "cover" | "contain") => format!("{width} {height}"),
                        _ => width.to_owned(),
                    };
                    layer.position = format!("{} {}", own("positionX").unwrap_or("50%"), own("positionY").unwrap_or("50%"));
                    format!("url('{url}')")
                }
                kind => {
                    self.warnings.insert(format!("A “{}” fill was left out.", kind.unwrap_or("new")));
                    continue;
                }
            };
            layers.insert(0, layer);
        }
        if layers.is_empty() {
            return;
        }
        let all = |part: fn(&Layer) -> &str| layers.iter().map(part).collect::<Vec<_>>().join(",");
        out.set("background-image", all(|l| &l.image));
        if layers.iter().any(|l| l.size != "auto") {
            out.set("background-size", all(|l| &l.size));
            out.set("background-position", all(|l| &l.position));
            out.set("background-repeat", all(|l| &l.repeat));
        }
        if layers.iter().any(|l| l.blend != "normal") {
            out.set("background-blend-mode", all(|l| &l.blend));
        }
    }

    fn gradient(&mut self, fill: &Value, letters: bool) -> Option<String> {
        let percent = |v: f64| (v * 10_000.0).round() / 100.0;
        let shape = fill["shape"].as_str()?;
        let length = fill["length"].as_f64().filter(|_| !letters).unwrap_or(1.0);
        let at = if letters { &Value::Null } else { &fill["center"] };
        // A linear gradient's ends move with its center and length.
        let start = at["y"].as_f64().unwrap_or(0.5) - length / 2.0;
        let place = |v: f64| if shape == "linear" { start + v * length } else { v };
        let list = fill["stops"].as_array()?;
        let mut stops = Vec::new();
        for (i, stop) in list.iter().enumerate() {
            let at = place(stop["position"].as_f64()?);
            stops.push(format!("{} {}%", self.paint(&stop["color"]), percent(at)));
            // Where the blend to the next stop is halfway.
            if let (Some(middle), Some(next)) = (stop["midpoint"].as_f64().filter(|m| *m != 0.5), list.get(i + 1)) {
                stops.push(format!("{}%", percent(at + (place(next["position"].as_f64()?) - at) * middle)));
            }
        }
        match list.len() {
            0 => return None,
            1 => stops.push(stops[0].clone()),
            _ => {}
        }
        let space = text(fill, "interpolation").map(|s| format!(" in {s}")).unwrap_or_default();
        let (angle, stops) = (fill["angle"].as_f64().unwrap_or(0.0), stops.join(","));
        Some(match shape {
            "linear" => format!("linear-gradient({angle}deg{space},{stops})"),
            "radial" => {
                let reach = match fill["crossAxisLength"].as_f64().filter(|_| !letters) {
                    Some(cross) => format!("ellipse {}% {}%", percent(cross.abs() / 2.0), percent(length / 2.0)),
                    None => "circle farthest-corner".into(),
                };
                format!("radial-gradient({reach} at {}{space},{stops})", center(at))
            }
            "conic" => format!("conic-gradient(from {angle}deg at {}{space},{stops})", center(at)),
            shape => {
                self.warnings.insert(format!("A “{shape}” gradient was left out."));
                return None;
            }
        })
    }

    fn image_url(&mut self, fill: &Value) -> Option<String> {
        self.picture_address(fill["imageId"].as_str()?)
    }

    /// The clipboard names a picture but holds no bytes, so it loads from Paper's file.
    pub fn picture_address(&mut self, id: &str) -> Option<String> {
        let (file, extension) = (self.data["fileId"].as_str()?, self.data["images"][id]["extension"].as_str()?);
        if ![id, file, extension].iter().all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric())) {
            return None;
        }
        let address = format!("https://app.paper.design/file-assets/{file}/{id}.{extension}");
        self.pictures.insert(address.clone());
        Some(address)
    }

    /// The source and fit of a layer an `<img>` can show: one picture, neither moved nor tiled.
    pub fn picture(&mut self, node: &Value) -> Option<(String, String)> {
        let mut fills = node["styleMeta"]["fill"].as_array()?.iter().filter(|f| visible(f));
        let (Some(fill), None) = (fills.next(), fills.next()) else { return None };
        let moved = ["positionX", "positionY", "repeat", "blendMode"].iter().any(|k| fill[*k].is_string());
        let fit = match (fill["sizeX"].as_str(), fill["sizeY"].as_str()) {
            (None | Some("cover"), _) => "cover",
            (Some("contain"), _) => "contain",
            (Some("100%"), None | Some("100%")) => "fill",
            _ => return None,
        };
        (fill["type"] == "image" && !moved).then(|| Some((self.image_url(fill)?, fit.to_owned()))).flatten()
    }

    pub fn svg_attributes(&mut self, node: &Value, kind: &str, attrs: &mut String) {
        for (key, value) in node["props"].as_object().into_iter().flatten() {
            let value = match value {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            if let Some(name) = svg_name(key) {
                let _ = write!(attrs, " {name}=\"{}\"", escape(&self.svg_reference(&name, &value)));
            }
        }
        let shape = matches!(node["tag"].as_str(), Some("path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "text" | "tspan"));
        if kind != "SVGVisualElement" || !shape {
            return;
        }
        let fill = &node["styleMeta"]["svgFill"];
        if !fill.is_object() && node["tag"] != "tspan" {
            attrs.push_str(" fill=\"none\"");
        }
        attrs.push_str(&self.svg_paint(&node["styleMeta"]));
    }

    /// A color, or a gradient or pattern the drawing defines.
    fn svg_ink(&mut self, paint: &Value) -> String {
        match paint["value"].as_str().filter(|v| paint["type"] == "generic" && safe(v)) {
            Some(value) => self.svg_reference("fill", value),
            None => self.paint(&paint["color"]),
        }
    }

    /// `value` with the ids it sets or names made this drawing's own: several drawings may
    /// call their gradients the same.
    pub fn svg_reference(&self, name: &str, value: &str) -> String {
        let own = |id: &str| format!("{}v{}-{id}", self.namespace, self.drawings);
        match name {
            "id" => own(value),
            "href" | "xlink:href" => value.strip_prefix('#').map_or_else(|| value.to_owned(), |id| format!("#{}", own(id))),
            _ => ["url(#", "url('#", "url(\"#"].iter().fold(value.to_owned(), |value, open| value.replace(open, &format!("{open}{}", own("")))),
        }
    }

    /// The same for the styles of a part of the drawing.
    pub fn svg_references(&self, styles: &mut Styles) {
        for (key, value) in &mut styles.0 {
            *value = self.svg_reference(if key == "id" { "" } else { key }, value);
        }
    }

    /// Definitions a drawing uses without showing them: gradients, clips, masks, patterns.
    pub fn svg_definitions(&mut self, parts: &Value, depth: usize) {
        for part in parts.as_array().into_iter().flatten() {
            let Some(tag) = part["name"].as_str() else { continue };
            if tag.is_empty() {
                self.html.push_str(&escape(text(part, "value").unwrap_or_default()));
                continue;
            }
            if depth > 32 || !crate::tag_allowed(tag) || tag.eq_ignore_ascii_case("foreignObject") {
                continue;
            }
            let _ = write!(self.html, "<{tag}");
            for (key, value) in part["attributes"].as_object().into_iter().flatten() {
                let named = !key.is_empty() && !key.to_ascii_lowercase().starts_with("on") && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b':'));
                if let Some(value) = value.as_str().filter(|_| named) {
                    let value = escape(&self.svg_reference(key, value));
                    let _ = write!(self.html, " {key}=\"{value}\"");
                }
            }
            self.html.push('>');
            self.svg_definitions(&part["children"], depth + 1);
            let _ = write!(self.html, "</{tag}>");
        }
    }

    /// A shape's fill and stroke as attributes.
    pub fn svg_paint(&mut self, meta: &Value) -> String {
        let mut attrs = String::new();
        let (fill, stroke) = (&meta["svgFill"], &meta["svgStroke"]);
        if fill.is_object() {
            let color = if visible(fill) { self.svg_ink(fill) } else { "none".into() };
            let _ = write!(attrs, " fill=\"{}\"", escape(&color));
        }
        if stroke.is_object() && visible(stroke) {
            let color = self.svg_ink(stroke);
            let _ = write!(attrs, " stroke=\"{}\"", escape(&color));
            for (key, name) in [("width", "stroke-width"), ("lineCap", "stroke-linecap"), ("lineJoin", "stroke-linejoin"), ("dashOffset", "stroke-dashoffset")] {
                match &stroke[key] {
                    Value::String(v) => { let _ = write!(attrs, " {name}=\"{}\"", escape(v)); }
                    Value::Number(v) => { let _ = write!(attrs, " {name}=\"{v}\""); }
                    _ => {}
                }
            }
            let dashes: Vec<String> = stroke["dashArray"].as_array().into_iter().flatten().filter_map(Value::as_f64).map(|d| d.to_string()).collect();
            if !dashes.is_empty() {
                let _ = write!(attrs, " stroke-dasharray=\"{}\"", dashes.join(" "));
            }
        }
        attrs
    }
}

/// React's name for an SVG attribute as SVG spells it. `None` for handlers and unsafe names.
pub fn svg_name(key: &str) -> Option<String> {
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') || key.to_ascii_lowercase().starts_with("on") {
        return None;
    }
    // SVG spells these as React does.
    const SAME: [&str; 57] = ["attributeName", "attributeType", "baseFrequency", "baseProfile", "calcMode", "clipPathUnits", "diffuseConstant", "edgeMode",
        "filterUnits", "gradientTransform", "gradientUnits", "kernelMatrix", "kernelUnitLength", "keyPoints", "keySplines", "keyTimes", "lengthAdjust",
        "limitingConeAngle", "markerHeight", "markerUnits", "markerWidth", "maskContentUnits", "maskUnits", "numOctaves", "pathLength", "patternContentUnits",
        "patternTransform", "patternUnits", "pointsAtX", "pointsAtY", "pointsAtZ", "preserveAlpha", "preserveAspectRatio", "primitiveUnits", "refX", "refY",
        "repeatCount", "repeatDur", "requiredExtensions", "specularConstant", "specularExponent", "spreadMethod", "startOffset", "stdDeviation", "stitchTiles",
        "surfaceScale", "systemLanguage", "tableValues", "targetX", "targetY", "textLength", "viewBox", "viewTarget", "xChannelSelector", "yChannelSelector",
        "zoomAndPan", "externalResourcesRequired"];
    if SAME.contains(&key) {
        return Some(key.to_owned());
    }
    // `xlinkHref` is `xlink:href`.
    let spaced = ["xlink", "xmlns", "xml"].iter().find_map(|space| Some((space, key.strip_prefix(space)?.strip_prefix(|c: char| c.is_ascii_uppercase())?)));
    Some(match spaced {
        Some((space, _)) => format!("{space}:{}", key[space.len()..].to_ascii_lowercase()),
        None => kebab(key),
    })
}

/// Paper draws every tag as a bare box, without the browser's own margins and chrome.
pub fn reset(tag: &str, out: &mut Styles) {
    match tag {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            out.set("margin", "0");
            out.set("font-size", "16px");
            out.set("font-weight", "400");
        }
        "p" | "figure" | "blockquote" | "pre" | "dl" | "dd" => out.set("margin", "0"),
        "ul" | "ol" | "menu" => {
            out.set("margin", "0");
            out.set("padding", "0");
            out.set("list-style", "none");
        }
        "button" | "input" | "textarea" | "select" | "fieldset" => {
            out.set("margin", "0");
            out.set("padding", "0");
            out.set("border", "0");
            out.set("background-color", "transparent");
        }
        "b" | "strong" | "th" => out.set("font-weight", "400"),
        "em" | "i" | "cite" | "dfn" | "var" | "address" => out.set("font-style", "normal"),
        "u" | "ins" | "s" | "strike" | "del" => out.set("text-decoration", "none"),
        "code" | "kbd" | "samp" | "tt" => {
            out.set("font-family", "system-ui");
            out.set("font-size", "16px");
        }
        "small" | "sub" | "sup" | "big" => {
            out.set("font-size", "16px");
            out.set("vertical-align", "baseline");
        }
        "mark" => {
            out.set("color", "#000000");
            out.set("background-color", "transparent");
        }
        "a" => {
            out.set("color", "inherit");
            out.set("text-decoration", "none");
        }
        _ => {}
    }
}
