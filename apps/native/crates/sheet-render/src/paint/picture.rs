//! SVG layers whose gradients, clips, masks, transforms or text are more than flat paths, drawn
//! as one picture.

use std::collections::{HashMap, HashSet};

use sheet_css::cascade::{Source, Styled};
use sheet_css::style::Display;
use sheet_model::Node;

use super::*;

/// The most pixels a side, and how many a point gets, so shapes stay sharp when zoomed in.
const SIDE: f32 = 2_048.0;
const SHARPNESS: f32 = 4.0;
/// Rune draws no larger file than this.
const MOST_BYTES: usize = 32 << 20;
/// A line with more dashes than this is drawn solid. Rune leaves out one with more than 65,536.
const MOST_DASHES: f32 = 60_000.0;

/// What says how a line is drawn, each part of which is inherited.
const LINE: [&str; 3] = ["stroke-width", "stroke-dasharray", "stroke-dashoffset"];
type Line<'a> = [Option<&'a str>; 3];

/// The SVG in box `b` as a picture, or `None` when its paths can be drawn one by one.
pub(super) fn draw(doc: &Document, styled: &StyledTree, b: &LaidBox) -> Option<rune::Pixels> {
    if is_rich(styled, b) { flat(doc, styled, b) } else { None }
}

/// The SVG in box `b` as a picture, however simple it is.
pub(crate) fn flat(doc: &Document, styled: &StyledTree, b: &LaidBox) -> Option<rune::Pixels> {
    let [_, _, w, h] = b.rect;
    raster(doc, styled, b, (w.max(h) * SHARPNESS).clamp(64.0, SIDE), true, |svg| svg)
}

/// One-off artwork in a native export. It needs no GPU, page capture, or
/// long-lived entry in the canvas's raster cache.
pub fn svg_thumbnail(doc: &Document, styled: &StyledTree, b: &LaidBox, side: u32) -> Option<rune::Pixels> {
    if !matches!(b.content, Content::Svg) || b.rect[2] <= 0. || b.rect[3] <= 0. { return None; }
    raster(doc, styled, b, side.clamp(1, 1024) as f32, false, |svg| svg)
}

/// What the `<mask>` called `id` in the SVG of box `b` leaves of all of that box, as the alpha of a
/// picture stretched over it. `None` for a box with no size.
pub(crate) fn mask(doc: &Document, styled: &StyledTree, b: &LaidBox, id: &str) -> Option<rune::Pixels> {
    let [_, _, w, h] = b.rect;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let attributes = &styled.nodes[b.styled].attributes;
    raster(doc, styled, b, effect::shape_side(w, h), true, |svg| {
        // The SVG only lends what it defines to one that has the same view, and nothing to inherit.
        let mut out = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}""#);
        for name in ["viewBox", "preserveAspectRatio"] {
            if let Some(value) = attributes.get(name) {
                out.push_str(&format!(" {name}=\""));
                escape(value, &mut out);
                out.push('"');
            }
        }
        let [x, y, w, h] = svg_box(attributes, w, h);
        out.push_str(&format!(r##"><defs>{svg}</defs><rect x="{x}" y="{y}" width="{w}" height="{h}" fill="#fff" mask="url(#"##));
        escape(id, &mut out);
        out.push_str(r#")"/></svg>"#);
        out
    })
}

/// The SVG in box `b` as a picture with `side` pixels along its longer side, drawn from what `whole`
/// makes of its source.
fn raster(doc: &Document, styled: &StyledTree, b: &LaidBox, side: f32, cache: bool, whole: impl FnOnce(String) -> String) -> Option<rune::Pixels> {
    let [_, _, w, h] = b.rect;
    let side = side as u32;
    let (view, to_box) = svg_view(&styled.nodes[b.styled].attributes, w, h);
    let mut writer = Writer {
        doc, styled, view, sharp: side as f32 / w.max(h).max(f32::MIN_POSITIVE), fonts: Vec::new(),
        named: HashMap::new(), copies: HashMap::new(), next_copy: 0, queue: Vec::new(),
    };
    writer.name(b.styled, [false; 2]);
    let mut svg = String::new();
    writer.write(b.styled, Role::Root(w, h), [None; 3], [false; 2], to_box, &mut svg);
    let svg = whole(svg);
    let draw = || {
        let options = writer.fonts.into_iter().fold(rune::SvgRasterOptions::new(side), rune::SvgRasterOptions::font_bytes);
        let (w, h, rgba) = rune::svg_rgba_with_options(svg.as_bytes(), &options).ok()?;
        Some(rune::Pixels::from_rgba(w, h, rgba))
    };
    if cache { effect::kept(format!("{side} {svg}"), draw) } else { draw() }
}

fn has_dashes(styled: &StyledTree, i: usize) -> bool {
    let node = &styled.nodes[i];
    node.attributes.get("stroke-dasharray").is_some_and(|v| !svg_dashes(v).is_empty()) || node.children.iter().any(|&child| has_dashes(styled, child))
}

/// Whether a transform changes how thick a line is, or how thick it is in some direction.
fn reshapes_lines(transform: Option<&String>) -> bool {
    let [a, b, c, d, ..] = parse_svg_transform(transform);
    [a.hypot(b) - 1.0, c.hypot(d) - 1.0, a * c + b * d].iter().any(|off| off.abs() > 0.001)
}

/// Whether the SVG in box `b` has to be drawn as a picture. One with a mask for its box in it is,
/// because only a picture fits its view to the box as that mask does.
pub(crate) fn is_rich(styled: &StyledTree, b: &LaidBox) -> bool {
    mask_layers(&styled.nodes[b.styled].style).iter().any(|layer| own_mask(styled, b, layer).is_some())
        || needs_picture(styled, b.styled, true, has_dashes(styled, b.styled))
}

/// What CSS masks a box with.
pub(crate) fn mask_layers(s: &ComputedStyle) -> &[Image] {
    s.effects.as_deref().map_or(&[], |fx| &fx.mask_images)
}

/// The id of the `<mask>` inside the SVG of box `b` that `layer` of the box's own mask names, as in
/// `mask:url(#fade)`. CSS keeps that as an image, but there is no picture to load, and nobody may take
/// it for one that is missing.
pub(crate) fn own_mask<'a>(styled: &StyledTree, b: &LaidBox, layer: &'a Image) -> Option<&'a str> {
    let Image::Url(src) = layer else { return None };
    let id = src.trim().strip_prefix('#').filter(|_| matches!(b.content, Content::Svg) && !b.anonymous)?;
    holds_mask(styled, b.styled, id).then_some(id)
}

fn holds_mask(styled: &StyledTree, i: usize, id: &str) -> bool {
    let node = &styled.nodes[i];
    node.style.display != Display::None
        && (node.tag() == Some("mask") && node.attributes.get("id").is_some_and(|own| own == id) || node.children.iter().any(|&child| holds_mask(styled, child, id)))
}

fn needs_picture(styled: &StyledTree, i: usize, root: bool, dashed: bool) -> bool {
    let node = &styled.nodes[i];
    let Some(tag) = node.tag() else { return false };
    if matches!(tag, "defs" | "symbol" | "clippath" | "mask" | "pattern" | "marker" | "filter") || node.style.display == Display::None {
        return false;
    }
    let set = |name: &str| node.attributes.get(name).is_some_and(|v| !v.trim().is_empty() && v.trim() != "none");
    let server = |name: &str| node.attributes.get(name).is_some_and(|v| v.trim_start().starts_with("url("));
    let shifted = root && node.attributes.get("viewBox").is_some_and(|v| {
        v.split(|c: char| c == ',' || c.is_whitespace()).filter(|n| !n.is_empty()).take(2).any(|n| n.parse() != Ok(0.0f32))
    });
    // Such a view goes past the box, where a picture ends and paths go on.
    let slice = root && node.attributes.contains_key("viewBox") && node.attributes.get("preserveAspectRatio").is_some_and(|v| v.contains("slice"));
    matches!(tag, "text" | "image" | "use" | "foreignobject")
        // The path painter measures dashes by SVG's own rules, through any transform.
        || !root && !dashed && reshapes_lines(node.attributes.get("transform"))
        || ["clip-path", "mask", "filter", "marker-start", "marker-mid", "marker-end"].into_iter().any(set)
        || server("fill") || server("stroke")
        || node.attributes.get("fill-rule").is_some_and(|v| v.trim() == "evenodd")
        || shifted || slice
        || node.children.iter().any(|&child| needs_picture(styled, child, false, dashed))
}

/// What an element is written as.
#[derive(Clone, Copy)]
enum Role<'s> {
    /// The SVG itself, as large as its box.
    Root(f32, f32),
    Own,
    /// A copy with an id of its own. What is in one has none, so that each id stays with the original.
    Copy(Option<&'s str>),
}

/// Writes an SVG with its styles resolved to attributes.
struct Writer<'a> {
    doc: &'a Document,
    styled: &'a StyledTree,
    /// The size of the view of the SVG.
    view: [f32; 2],
    /// How many pixels a point has.
    sharp: f32,
    fonts: Vec<Vec<u8>>,
    /// The element with each id, and whether the fill and stroke around it follow the text color.
    named: HashMap<&'a str, (usize, [bool; 2])>,
    /// The copy of an element that a `<use>` with this line draws, if it needs one.
    copies: HashMap<(usize, Line<'a>, [u32; 4], [u32; 2]), Option<String>>,
    /// The first number that no copy has been named after.
    next_copy: usize,
    /// The copies that aren't written yet. A copy may use another, however many times over.
    queue: Vec<(usize, Line<'a>, [bool; 2], [f32; 6], [f32; 2], String)>,
}

/// Whether element `i` sets the paint `name`, and if so whether to the text color.
fn follows(node: &Styled, name: &str) -> Option<bool> {
    let value = node.attributes.get(name)?.trim();
    let paint = parse_color(value);
    (paint.is_some() || value == "none" || value.starts_with("url(")).then_some(paint == Some(ColorValue::Current))
}

/// Whether element `i` keeps its line as wide however it is scaled. This isn't inherited, and only
/// shapes and text have a line.
pub(super) fn is_steady(node: &Styled) -> bool {
    matches!(node.tag(), Some("path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "text"))
        && node.attributes.get("vector-effect").is_some_and(|v| v.trim() == "non-scaling-stroke")
}

/// The path data of a circle or an ellipse. Rune draws one with a radius of few units as a square with
/// round corners, however large a unit is, and an arc as it should.
fn round_d(node: &Styled) -> Option<String> {
    let length = |name: &str| node.attributes.get(name).map_or(Some(0.0), |v| svg_length(v));
    let [rx, ry] = match node.tag()? {
        "circle" => [length("r")?; 2],
        "ellipse" => [length("rx")?, length("ry")?],
        _ => return None,
    };
    let (cx, cy) = (length("cx")?, length("cy")?);
    let (left, right) = (cx - rx, cx + rx);
    (rx > 0.0 && ry > 0.0).then(|| format!("M{right} {cy}A{rx} {ry} 0 0 1 {left} {cy}A{rx} {ry} 0 0 1 {right} {cy}z"))
}

impl<'a> Writer<'a> {
    /// Finds everything in element `i` that has an id. The last one counts, as in Rune.
    fn name(&mut self, i: usize, mut current: [bool; 2]) {
        let node = &self.styled.nodes[i];
        if node.tag().is_none() || node.style.display == Display::None {
            return;
        }
        if let Some(id) = node.attributes.get("id") {
            self.named.insert(id.trim(), (i, current));
        }
        for (current, name) in current.iter_mut().zip(["fill", "stroke"]) {
            *current = follows(node, name).unwrap_or(*current);
        }
        for &child in &node.children {
            self.name(child, current);
        }
    }

    /// Whether a line in element `i` may be measured by what is around it. Another `<use>` counts,
    /// whatever it draws.
    fn measures(&self, i: usize) -> bool {
        let node = &self.styled.nodes[i];
        node.tag() == Some("use") || is_steady(node) || declared_length(node).is_some() || node.children.iter().any(|&child| self.measures(child))
    }

    /// What a `<use>` points at, and whether the fill and stroke around that follow the text color.
    fn target(&self, node: &Styled) -> Option<(usize, [bool; 2])> {
        let href = node.attributes.get("href").or_else(|| node.attributes.get("xlink:href")).filter(|_| node.tag() == Some("use"))?;
        self.named.get(href.trim().strip_prefix('#')?).copied()
    }

    /// Whether element `i` uses itself, which draws nothing.
    fn circles(&self, i: usize) -> bool {
        let (mut seen, mut next) = (HashSet::new(), vec![i]);
        while let Some(at) = next.pop() {
            let node = &self.styled.nodes[at];
            for inside in node.children.iter().copied().chain(self.target(node).map(|(target, _)| target)) {
                if inside == i {
                    return true;
                }
                if seen.insert(inside) {
                    next.push(inside);
                }
            }
        }
        false
    }

    /// The id of what a `<use>` with this line draws, where that isn't what it points at. A steady
    /// line is written in pixels, and dashes by the length of their shape, so a shape can't leave them
    /// to each element that uses it.
    fn copied(&mut self, node: &Styled, line: Line<'a>, to_box: [f32; 6]) -> Option<String> {
        let (i, current) = self.target(node)?;
        let key = (i, line, [to_box[0], to_box[1], to_box[2], to_box[3]].map(f32::to_bits), self.view.map(f32::to_bits));
        if let Some(copy) = self.copies.get(&key) {
            return copy.clone();
        }
        let copy = (self.measures(i) && !self.circles(i)).then(|| loop {
            let id = format!("copy{}", self.next_copy);
            self.next_copy += 1;
            if !self.named.contains_key(id.as_str()) {
                break id;
            }
        });
        self.copies.insert(key, copy.clone());
        if let Some(id) = &copy {
            self.queue.push((i, line, current, to_box, self.view, id.clone()));
        }
        copy
    }

    fn view_length(&self, value: &str) -> Option<f32> {
        let raw = value.trim();
        if let Some(pct) = raw.strip_suffix('%') {
            let diag = self.view[0].hypot(self.view[1]) / std::f32::consts::SQRT_2;
            pct.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|p| p * diag / 100.0)
        } else {
            svg_length(raw)
        }
    }

    fn axis_length(&self, value: &str, axis: usize) -> Option<f32> {
        let raw = value.trim();
        if let Some(pct) = raw.strip_suffix('%') {
            pct.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|p| p * self.view[axis] / 100.0)
        } else {
            svg_length(raw)
        }
    }

    fn view_dashes(&self, value: &str) -> Vec<f32> {
        if value.split(',').any(|part| part.trim().is_empty()) {
            return Vec::new();
        }
        value.split(|c: char| c == ',' || c.is_whitespace())
            .filter(|v| !v.is_empty())
            .map(|v| self.view_length(v))
            .collect::<Option<_>>()
            .unwrap_or_default()
    }

    /// What the line of an element is written with where Rune would measure it otherwise. It takes one that
    /// stays as wide in pixels of the picture, and knows nothing of `pathLength`.
    fn measured(&self, node: &Styled, [width, dashes, offset]: Line, to_box: [f32; 6]) -> Vec<(&'static str, String)> {
        let steady = is_steady(node);
        let sharp = if steady { self.sharp } else { 1.0 };
        let width = width.map_or(Some(1.0), |v| self.view_length(v)).filter(|_| steady);
        let mut out: Vec<_> = width.map(|width| ("stroke-width", (width * sharp).to_string())).into_iter().collect();
        let dashes = dashes.map(|v| self.view_dashes(v)).unwrap_or_default();
        if dashes.is_empty() {
            return out;
        }
        let shape = node.tag().and_then(|tag| shape_d_in(tag, self.view, &node.attributes));
        let (length, unit) = shape.map_or((0.0, 1.0), |d| {
            let unit = dash_unit(node, &d);
            let length = if steady { path_length(&transform_svg_path(&d, to_box)) } else { path_length(&d) };
            (length, unit)
        });
        let period = dashes.iter().sum::<f32>() * unit;
        if !period.is_finite() || period <= 0.0 || length / period * dashes.len() as f32 / 2.0 > MOST_DASHES {
            out.push(("stroke-dasharray", "none".to_owned()));
        } else if steady || unit != 1.0 {
            let offset = offset.and_then(|v| self.view_length(v)).unwrap_or(0.0);
            out.push(("stroke-dasharray", dashes.iter().map(|v| (v * unit * sharp).to_string()).collect::<Vec<_>>().join(" ")));
            out.push(("stroke-dashoffset", (offset * unit * sharp).to_string()));
        }
        out
    }

    /// Writes element `i` and what is in it. `line` is what it inherits, and `current` says whether
    /// its parent's fill and stroke follow the text color, which each element inside reads anew.
    fn write(&mut self, i: usize, role: Role, mut line: Line<'a>, mut current: [bool; 2], mut to_box: [f32; 6], out: &mut String) {
        use std::fmt::Write;
        let (doc, styled) = (self.doc, self.styled);
        let node: &Styled = &styled.nodes[i];
        let tag = match &node.source {
            // SVG names are case-sensitive and the styled tree keeps them in lower case.
            Source::Element { id, tag, .. } => match doc.nodes.get(id) {
                Some(Node::Element(e)) => e.tag.as_str(),
                _ => tag,
            },
            Source::Text { text, .. } => return escape(text, out),
            Source::Scope => return,
        };
        let s = &node.style;
        if s.display == Display::None {
            return;
        }
        let root = matches!(role, Role::Root(..));
        let above = node.parent.filter(|_| !root).map(|p| &styled.nodes[p].style);
        let mut inherits = [true; 2];
        for (k, name) in ["fill", "stroke"].into_iter().enumerate() {
            if let Some(follows) = follows(node, name) {
                (inherits[k], current[k]) = (false, follows);
            }
        }
        for (own, name) in line.iter_mut().zip(LINE) {
            *own = svg_own(node, name).or(*own);
        }
        let prev_view = self.view;
        if !root {
            to_box = mat_mul(to_box, parse_svg_transform(node.attributes.get("transform")));
            if node.tag() == Some("svg") {
                let x = node.attributes.get("x").and_then(|v| self.axis_length(v, 0)).unwrap_or(0.0);
                let y = node.attributes.get("y").and_then(|v| self.axis_length(v, 1)).unwrap_or(0.0);
                let nested_w = node.attributes.get("width").and_then(|v| self.axis_length(v, 0)).unwrap_or(self.view[0]);
                let nested_h = node.attributes.get("height").and_then(|v| self.axis_length(v, 1)).unwrap_or(self.view[1]);
                let (nested_view, fit) = svg_view(&node.attributes, nested_w, nested_h);
                self.view = nested_view;
                to_box = mat_mul(to_box, mat_mul([1.0, 0.0, 0.0, 1.0, x, y], fit));
            }
        }
        let copy = self.copied(node, line, to_box);
        let round = round_d(node);
        let tag = if round.is_some() { "path" } else { tag };
        let _ = write!(out, "<{tag}");
        let mut set = |name: &str, value: &str| {
            let _ = write!(out, " {name}=\"");
            escape(value, out);
            out.push('"');
        };
        let text = matches!(node.tag(), Some("text" | "tspan"));
        let measured = self.measured(node, line, to_box);
        let written = |name: &str| measured.iter().any(|(own, _)| *own == name);
        for (name, value) in &node.attributes {
            let name = name.as_str();
            let sized = root && matches!(name, "width" | "height" | "xmlns" | "opacity" | "x" | "y");
            let typed = text && matches!(name, "font-family" | "font-size" | "font-weight" | "font-style" | "letter-spacing");
            let renamed = name == "id" && matches!(role, Role::Copy(_)) || matches!(name, "href" | "xlink:href") && copy.is_some();
            // The box is masked by what CSS says, which goes over the attribute.
            let masked = root && name == "mask" && !mask_layers(s).is_empty();
            let rounded = round.is_some() && matches!(name, "cx" | "cy" | "r" | "rx" | "ry" | "d");
            // Dashes that are written anew are in units of the shape.
            let scaled = name == "pathLength" && written("stroke-dasharray");
            // To leave an attribute out is what `unset` means, which Rune doesn't know.
            let unset = sheet_model::variables::SVG_PAINT_ATTRIBUTES.contains(&name) && value.trim().eq_ignore_ascii_case("unset");
            // An event handler or a style could only be ignored, or repeat what is resolved here.
            if unset || sized || typed || renamed || masked || rounded || scaled || written(name) || matches!(name, "style" | "class" | "visibility") || inherits[0] && name == "fill" || inherits[1] && name == "stroke" || name.starts_with("on") || name.starts_with("data-") {
                continue;
            }
            if value.trim().eq_ignore_ascii_case("currentcolor") {
                set(name, &hex(s.color));
            } else {
                set(name, value);
            }
        }
        for (k, name) in ["fill", "stroke"].into_iter().enumerate() {
            if inherits[k] && current[k] && above.is_some_and(|above| above.color != s.color) {
                set(name, &hex(s.color));
            }
        }
        for (name, value) in &measured {
            set(name, value);
        }
        if let Some(d) = &round {
            set("d", d);
        }
        if let Some(copy) = copy {
            set("href", &format!("#{copy}"));
        }
        match role {
            Role::Root(w, h) => {
                set("xmlns", "http://www.w3.org/2000/svg");
                set("xmlns:xlink", "http://www.w3.org/1999/xlink");
                set("width", &w.to_string());
                set("height", &h.to_string());
                if !node.attributes.contains_key("viewBox") {
                    set("viewBox", &format!("0 0 {w} {h}"));
                }
            }
            Role::Copy(Some(id)) => set("id", id),
            Role::Copy(None) | Role::Own => {}
        }
        if text {
            let words: String = node.children.iter().filter_map(|&c| match &styled.nodes[c].source {
                Source::Text { text, .. } => Some(text.as_str()),
                _ => None,
            }).collect();
            let face = crate::fonts::face(&words, s);
            set("font-family", face.as_ref().map_or(&s.font_family, |(family, _)| family));
            set("font-size", &s.font_size.to_string());
            set("font-weight", &s.font_weight.to_string());
            set("font-style", if s.italic { "italic" } else { "normal" });
            if s.letter_spacing != 0.0 || above.is_some_and(|above| above.letter_spacing != 0.0) {
                set("letter-spacing", &s.letter_spacing.to_string());
            }
            if let Some((_, bytes)) = face && !self.fonts.contains(&bytes) {
                self.fonts.push(bytes);
            }
        }
        if s.visible != above.is_none_or(|above| above.visible) {
            set("visibility", if s.visible { "visible" } else { "hidden" });
        }
        out.push('>');
        let inside = if let Role::Copy(_) = role { Role::Copy(None) } else { Role::Own };
        for &child in &node.children {
            self.write(child, inside, line, current, to_box, out);
        }
        if root && !self.queue.is_empty() {
            out.push_str("<defs>");
            while let Some((i, line, current, copy_box, copy_view, id)) = self.queue.pop() && out.len() < MOST_BYTES {
                let saved = self.view;
                self.view = copy_view;
                self.write(i, Role::Copy(Some(&id)), line, current, copy_box, out);
                self.view = saved;
            }
            out.push_str("</defs>");
        }
        let _ = write!(out, "</{tag}>");
        self.view = prev_view;
    }
}

fn hex(c: sheet_css::Rgba) -> String {
    let [r, g, b] = [c.r, c.g, c.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    if c.a >= 1.0 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("rgba({r},{g},{b},{})", c.a) }
}

fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}
