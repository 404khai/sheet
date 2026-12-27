//! Pictures, still frames of shaders, and inline SVGs.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use sheet_css::Rgba;
use sheet_css::StyledTree;
use sheet_css::cascade::{Source, Styled};
use sheet_css::color::{ColorValue, parse_color};
use sheet_css::paint::BoxArea;
use sheet_css::style::{ComputedStyle, Display};
use sheet_layout::LaidBox;
use sheet_model::Props;

use super::Writer;
use super::fill::{Paint, overlap, painted, stop, stroked};
use super::lettering::{self, Letters};
use super::space::{Affine, shape};
use super::svg11::{self, Fate};
use super::text::families;
use super::typeset::Shape;
use super::xml::{Element, Ids, num, nums};
use crate::capture::{ImageFormat, encode};
use crate::css_geom::{Radii, area_box, content_insets, inner_radii, object_fit_rect};
use crate::paint::{picture, svg_box, svg_dashes, svg_inherited, svg_length, svg_view, transform_svg_path};

/// Image data drawn over exactly `to`.
pub(super) fn image([x, y, w, h]: [f32; 4], data: String) -> Element {
    Element::new("image").with("x", x).with("y", y).with("width", w).with("height", h).with("preserveAspectRatio", "none").with("xlink:href", data)
}

/// What SVG 1.1 has as attributes and CSS can set too. Those with a value of their own here
/// (colors, fonts, visibility) are worked out apart.
const PRESENTATION: &[&str] = &[
    "baseline-shift", "clip-path", "clip-rule", "color-interpolation", "color-interpolation-filters", "direction", "dominant-baseline",
    "fill-rule", "filter", "image-rendering", "mask", "opacity", "overflow", "shape-rendering", "stroke-dasharray", "stroke-dashoffset",
    "stroke-linecap", "stroke-linejoin", "stroke-miterlimit", "stroke-width", "text-anchor", "text-decoration", "text-rendering",
    "unicode-bidi", "word-spacing", "writing-mode",
];

/// Those of them that only text has.
const LETTERS: &[&str] = &[
    "baseline-shift", "direction", "dominant-baseline", "text-anchor", "text-decoration", "text-rendering", "unicode-bidi", "word-spacing", "writing-mode",
];

/// Maps CSS or SVG `writing-mode` keywords to valid SVG 1.1 values.
fn svg_writing_mode(v: &str) -> Option<&'static str> {
    match v.trim().to_ascii_lowercase().as_str() {
        "lr" => Some("lr"),
        "lr-tb" | "horizontal-tb" | "initial" => Some("lr-tb"),
        "rl" => Some("rl"),
        "rl-tb" => Some("rl-tb"),
        "tb" => Some("tb"),
        "tb-rl" | "vertical-rl" | "vertical-lr" | "sideways-rl" => Some("tb-rl"),
        _ => None,
    }
}

/// Each paint, its opacity, and what it is when nothing says so.
const PAINTS: [(&str, &str); 2] = [("fill", "fill-opacity"), ("stroke", "stroke-opacity")];
/// Paints that nothing is inherited of.
const COLORS: [(&str, Option<&str>); 3] = [("stop-color", Some("stop-opacity")), ("flood-color", Some("flood-opacity")), ("lighting-color", None)];

/// The common elements that some apps can't read, or that aren't in SVG 1.1.
const FLATTENED: &[&str] = &["pattern", "marker", "fedropshadow", "foreignobject"];

/// What only its line has a use for.
const LINE: &[&str] = &["stroke-opacity", "stroke-width", "stroke-dasharray", "stroke-dashoffset", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit"];

/// What is done to an element as a whole once it is drawn, whatever draws it.
const WHOLE: &[&str] = &["id", "transform", "opacity", "clip-path", "mask", "filter"];

/// A paint as the elements inside another inherit it.
#[derive(Clone, Copy, PartialEq)]
enum Ink {
    None,
    Color(Rgba),
    /// The text color, which each element inside reads anew.
    Current,
    Server,
}

/// What an inline SVG's elements inherit: each paint with its opacity, and what is written as that.
///
/// SVG 1.1 has no see-through colors, so what is written is mostly the opacity times the color's own.
/// Where the two may come from different elements, the color is `apart`, as a gradient that is the
/// same all over: a renderer multiplies what that says and the opacity itself.
///
/// A shape that a `<use>` points at inherits from that too, where it may be anything. So inside one
/// `ink` and `opacity` are only what they are in its own place, until something in it sets them.
#[derive(Clone, Copy)]
struct Inherited {
    ink: [Ink; 2],
    apart: [bool; 2],
    opacity: [f32; 2],
    written: [f32; 2],
    /// Whether each paint, and what is written as its opacity, is the same wherever this is used.
    ink_set: [bool; 2],
    written_set: [bool; 2],
    /// Whether lines go under fills, and whether that is so wherever this is used.
    line_first: bool,
    line_first_set: bool,
    /// Inside a shape that a `<use>` points at.
    used: bool,
    /// Inside a `<clipPath>`, where only the outlines of shapes count.
    clips: bool,
    /// From its units to pixels of the box, where there is one such way.
    place: Option<Affine>,
}

/// What CSS declares on elements inside inline SVGs, by node.
pub(crate) type Declared = HashMap<String, BTreeMap<String, String>>;

/// How SVG 1.1 draws a line that is as wide however its shape is scaled.
pub(super) enum Steady {
    AsItIs,
    /// With a width and dashes that its scale makes right.
    With(Vec<(&'static str, String)>),
    /// As a path already in the pixels of the box, through a transform that undoes all of those
    /// around it.
    Along(String, Affine),
    Never,
}

/// One inline SVG on its way out.
struct Inline<'a> {
    /// Tells it apart from the others.
    n: usize,
    /// Styled index of the inline `<svg>` root.
    root: usize,
    /// Every id its elements have, and the ones that already went out.
    ids: HashSet<&'a str>,
    given: HashSet<&'a str>,
    /// The ids `<use>` draws again, and those that have to stay a single shape.
    used: HashSet<&'a str>,
    single: HashSet<&'a str>,
    /// The elements whose paint something may read that isn't only in this place: each `<use>`, what
    /// one draws, and all that is around either.
    shared: HashSet<usize>,
    /// Whether each opacity of a shared element is only ever that of its color, as none sets its own.
    folds: [bool; 2],
    /// How large its view is, in its own units.
    view: [f32; 2],
    /// What it says that SVG 1.1 has nothing like.
    beyond: BTreeSet<String>,
    /// The outlines of the `<text>` that is on its way out, if it goes out as those.
    letters: Option<Letters>,
}

fn alpha(value: Option<&str>) -> Option<f32> {
    let value = value?.trim();
    let number = match value.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f32>().ok()? / 100.0,
        None => value.parse().ok()?,
    };
    number.is_finite().then(|| number.clamp(0.0, 1.0))
}

/// The value of a property on an element: what CSS `declared` wins over the attribute.
fn resolved<'v>(attributes: &'v Props, declared: Option<&'v BTreeMap<String, String>>, name: &str) -> Option<&'v str> {
    let css = declared.and_then(|declared| declared.get(name)).map(|v| v.trim_end_matches("!important").trim());
    // Paints already are what the cascade makes of them.
    let own = attributes.get(name).map(|v| v.trim());
    if sheet_model::variables::SVG_PAINT_ATTRIBUTES.contains(&name) { own.or(css) } else { css.or(own) }
}

/// [`resolved`] for element `at`.
pub(super) fn said<'v>(styled: &'v StyledTree, declared: &'v Declared, at: usize, name: &str) -> Option<&'v str> {
    let node = &styled.nodes[at];
    resolved(&node.attributes, node.node_id().and_then(|id| declared.get(id)), name)
}

/// What the transform of an element is about, `view` being the size of the view it is in, if known.
fn pivot(attributes: &Props, view: Option<[f32; 2]>) -> Option<[f32; 2]> {
    attributes.get("transform-origin").map_or(Some([0.0; 2]), |raw| svg11::origin(raw, view))
}

/// From the units of an element inside an inline SVG to pixels of the box, where `place` is that of
/// the element around it. `None` where there is no one such way, or none that is followed here.
pub(super) fn placed(node: &Styled, place: Affine, view: [f32; 2]) -> Option<Affine> {
    if matches!(node.tag(), Some("defs" | "symbol" | "mask" | "svg")) {
        return None;
    }
    if !node.attributes.contains_key("transform") {
        return Some(place);
    }
    // Shares of a view that isn't the root's aren't known here.
    let (own, about) = (svg11::matrix(&node.attributes)?, pivot(&node.attributes, Some(view))?);
    Some(place.after(Affine::about(own.0, about.map(f64::from))))
}

/// How SVG 1.1 draws the line of element `at`, which `vector-effect` keeps as wide as it says.
/// `place` is from its units to pixels of the box, `served` whether it is painted with what may be
/// measured in those units, and `boxed` whether something is done to it that may be measured by its box.
pub(super) fn steadied(styled: &StyledTree, at: usize, place: Option<Affine>, served: bool, boxed: bool) -> Steady {
    steady(styled, at, place, served, boxed).unwrap_or(Steady::Never)
}

fn steady(styled: &StyledTree, at: usize, place: Option<Affine>, served: bool, boxed: bool) -> Option<Steady> {
    let node = &styled.nodes[at];
    let place = place?;
    let width = svg_inherited(styled, at, "stroke-width").map_or(Some(1.0), svg_length)?;
    let dashes = match svg_inherited(styled, at, "stroke-dasharray") {
        None | Some("" | "none") => Vec::new(),
        Some(own) => Some(svg_dashes(own)).filter(|dashes| !dashes.is_empty())?,
    };
    let offset = svg_inherited(styled, at, "stroke-dashoffset").map_or(Some(0.0), svg_length)?;
    if !dashes.is_empty() && node.attributes.contains_key("pathLength") {
        return None;
    }
    // The words in a text would each inherit the width.
    let shape = node.tag().filter(|tag| svg11::is_shape(tag));
    if let Some(scale) = place.even_scale() {
        if (scale - 1.0).abs() < 1e-6 {
            return Some(Steady::AsItIs);
        }
        shape?;
        let less = |v: f32| (f64::from(v) / scale) as f32;
        let mut line = vec![("stroke-width", num(less(width)))];
        if !dashes.is_empty() {
            line.push(("stroke-dasharray", nums(&dashes.into_iter().map(less).collect::<Vec<_>>())));
            line.push(("stroke-dashoffset", num(less(offset))));
        }
        return Some(Steady::With(line));
    }
    let tag = shape.filter(|_| !served)?;
    let back = place.inverse()?;
    // The box of the shape only stays the same like this.
    if boxed && !place.is_square() {
        return None;
    }
    let d = svg11::outline(tag, &node.attributes).filter(|d| svg11::follows(tag, d, place))?;
    Some(Steady::Along(transform_svg_path(&d, place.0.map(|v| v as f32)), back))
}

/// The id a whole value points to as `url(#id)`, and what comes after it.
fn pointed(value: &str) -> Option<(&str, &str)> {
    let rest = value.trim().strip_prefix("url(")?;
    let (inner, after) = rest.split_once(')')?;
    Some((inner.trim().trim_matches(['"', '\'']).trim().strip_prefix('#')?, after.trim()))
}

/// A glyph inside a group that has its paint: `fill`, unless that is none or a gradient, and
/// perhaps a line around it.
fn letter(shape: Shape, fill: Option<Rgba>, lined: bool) -> Element {
    match shape {
        Shape::Path { d, color, thicker } => {
            let mut e = Element::new("path").with("d", d);
            if let Some(color) = color {
                e = painted(e, Some(&Paint::Color(color)));
            }
            // A made-up bold is the same letter with a line around it.
            match color.or(fill) {
                Some(ink) if thicker > 0.0 && !lined => stroked(e, ink, thicker),
                _ => e,
            }
        }
        Shape::Picture { png, rect } => image(rect, format!("data:image/png;base64,{}", sheet_db::b64::encode(&png))),
    }
}

/// Keeps what an element says about itself but doesn't draw: its accessible label and role, and the
/// custom properties set on it.
fn labeled(e: &mut Element, attributes: &Props, styles: Option<&Props>) {
    for (name, value) in attributes.iter().filter(|(name, _)| name.starts_with("aria-") || *name == "role") {
        e.set_own(name, value);
    }
    let word = |name: &str| name.len() > 2 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    let own: Vec<String> = styles.into_iter().flatten()
        .filter(|(name, value)| name.starts_with("--") && word(name) && !value.contains([';', '{', '}']))
        .map(|(name, value)| format!("{name}:{value}")).collect();
    if !own.is_empty() {
        e.set("style", own.join(";"));
    }
}

impl Writer<'_> {
    /// Pixels as a PNG file in the document.
    pub(super) fn png(&mut self, rgba: &[u8], w: u32, h: u32) -> Option<String> {
        match encode(rgba, w, h, ImageFormat::Png) {
            Ok(png) => Some(format!("data:image/png;base64,{}", sheet_db::b64::encode(&png))),
            Err(_) => {
                self.note("An image could not be encoded and was left out.");
                None
            }
        }
    }

    /// The image `src` names, stretched over `to`.
    pub(super) fn picture(&mut self, src: &str, to: [f32; 4]) -> Option<Element> {
        let (pixels, _) = self.images.get(src)?;
        // Nobody looked over such a file, so where inline SVGs are looked over it goes out as pixels.
        if let Some(svg) = self.images.svg_file(src).filter(|_| self.allow.is_none()) {
            self.note("SVG image files were embedded as they are: some design tools leave out an SVG inside an SVG.");
            return Some(image(to, format!("data:image/svg+xml;base64,{}", sheet_db::b64::encode(&svg))));
        }
        let (w, h) = pixels.size();
        let data = self.png(&pixels.rgba(), w, h)?;
        Some(image(to, data))
    }

    /// The image `src` names as white where it covers, stretched over `to`.
    pub(super) fn stencil(&mut self, src: &str, to: [f32; 4]) -> Option<Element> {
        let (pixels, _) = self.images.get(src)?;
        self.whitened(&pixels, to)
    }

    /// `pixels` as white where they cover, stretched over `to`.
    pub(super) fn whitened(&mut self, pixels: &rune::Pixels, to: [f32; 4]) -> Option<Element> {
        let (w, h) = pixels.size();
        let mut rgba = pixels.rgba().to_vec();
        rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel[..3].fill(255));
        let data = self.png(&rgba, w, h)?;
        Some(image(to, data))
    }

    /// An `<img>`, inside its border and padding.
    pub(super) fn img(&mut self, src: &str, s: &ComputedStyle, rect: [f32; 4], padding: [f32; 4], radii: &Radii) -> Vec<Element> {
        let frame = area_box(BoxArea::Content, rect, s, padding);
        if frame[2] <= 0.0 || frame[3] <= 0.0 {
            if matches!(s.width, sheet_css::Length::Auto) || matches!(s.height, sheet_css::Length::Auto) {
                let _ = self.images.get(src);
            }
            return Vec::new();
        }
        let inner = inner_radii(*radii, content_insets(s, padding));
        let Some((_, natural)) = self.images.get(src) else {
            // The quiet box the canvas has in place of a picture.
            self.note("Images that were still loading or broken were left out.");
            return vec![painted(shape(frame, inner), Some(&Paint::Color(Rgba { a: 0.06, ..Rgba::BLACK })))];
        };
        let [x, y, w, h] = object_fit_rect(s.object_fit, &s.object_position, natural, frame[2], frame[3]);
        let to = [frame[0] + x, frame[1] + y, w, h];
        let Some(e) = self.picture(src, to) else { return Vec::new() };
        let inside = overlap(to, frame).iter().zip(to).all(|(a, b)| (a - b).abs() < 1e-3);
        if inside && inner == [[0.0; 2]; 4] {
            return vec![e];
        }
        vec![e.with("clip-path", self.clip(frame, inner))]
    }

    /// Browsers draw shaders straight to the screen, and leave no frame to put in a file.
    #[cfg(target_arch = "wasm32")]
    pub(super) fn still(&mut self, _: &str, _: [f32; 4], _: &Radii) -> Vec<Element> {
        self.note("Shaders were left out: no graphics card was there to draw them.");
        Vec::new()
    }

    /// A shader's still frame over its box.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn still(&mut self, id: &str, rect: [f32; 4], radii: &Radii) -> Vec<Element> {
        let Some(frame) = self.scene.shaders.nodes.get(id).cloned() else {
            self.note("Shaders were left out: no graphics card was there to draw them.");
            return Vec::new();
        };
        self.note("Shaders were rasterized as still frames.");
        self.still_pixels(frame, rect, radii)
    }

    pub(super) fn still_pixels(&mut self, frame: rune::Pixels, rect: [f32; 4], radii: &Radii) -> Vec<Element> {
        let (w, h) = frame.size();
        let Some(data) = self.png(&frame.rgba(), w, h) else { return Vec::new() };
        let e = image(rect, data);
        vec![if *radii == [[0.0; 2]; 4] { e } else { e.with("clip-path", self.clip(rect, *radii)) }]
    }

    /// The inline SVG in box `i`, with everything its style says written out.
    pub(super) fn svg(&mut self, i: usize, rect: [f32; 4]) -> Vec<Element> {
        let scene = self.scene;
        let b = &scene.layout.boxes[i];
        let [x, y, w, h] = rect;
        if w <= 0.0 || h <= 0.0 || self.declined(b) {
            return Vec::new();
        }
        // Everything in it that goes out, and whether that is in a `<clipPath>`.
        let mut kept = Vec::new();
        let mut stack = vec![(b.styled, false)];
        while let Some((at, clips)) = stack.pop() {
            let node = &scene.styled.nodes[at];
            let Some(tag) = node.tag().filter(|_| node.style.display != Display::None) else { continue };
            if matches!(svg11::element(tag), Fate::Gone) {
                continue;
            }
            let clips = clips || tag == "clippath";
            kept.push((at, clips));
            stack.extend(node.children.iter().rev().map(|&child| (child, clips)));
        }
        if kept.iter().any(|&(at, _)| scene.styled.nodes[at].tag().is_some_and(|tag| FLATTENED.contains(&tag))) {
            self.note("SVG layers with patterns, markers, drop shadows or HTML in them were flattened to pictures.");
            return self.pictured(b, rect);
        }
        self.inlined += 1;
        let attribute = |at: usize, name: &str| scene.styled.nodes[at].attributes.get(name).map(String::as_str);
        let ids = kept.iter().filter_map(|&(at, _)| attribute(at, "id")).collect();
        let (mut used, mut single) = (HashSet::new(), HashSet::new());
        for &(at, clips) in &kept {
            let Some(target) = attribute(at, "href").or(attribute(at, "xlink:href")).and_then(|v| v.trim().strip_prefix('#')) else { continue };
            match scene.styled.nodes[at].tag() {
                Some("use") => {
                    used.insert(target);
                    if clips {
                        single.insert(target);
                    }
                }
                Some("textpath") => {
                    single.insert(target);
                }
                _ => {}
            }
        }
        let mut shared = HashSet::new();
        let mut inside = HashSet::new();
        for &(at, _) in &kept {
            let node = &scene.styled.nodes[at];
            if node.parent.is_some_and(|parent| inside.contains(&parent)) || attribute(at, "id").is_some_and(|id| used.contains(id)) {
                inside.insert(at);
            } else if node.tag() != Some("use") {
                continue;
            }
            shared.extend(std::iter::successors(Some(at), |&up| scene.styled.nodes[up].parent.filter(|_| up != b.styled)));
        }
        let folds = PAINTS.map(|(name, opacity)| {
            let value = |at: usize, name: &str| said(&scene.styled, self.declared, at, name);
            let clear = |at: usize| match value(at, name).and_then(parse_color) {
                Some(color) => color.resolve(scene.styled.nodes[at].style.color).a < 1.0,
                None => scene.styled.nodes[at].style.color.a < 1.0,
            };
            shared.iter().any(|&at| clear(at)) && !shared.iter().any(|&at| alpha(value(at, opacity)).is_some_and(|own| own < 1.0))
        });
        let (view, place) = svg_view(&scene.styled.nodes[b.styled].attributes, w, h);
        let mut inline = Inline { n: self.inlined, root: b.styled, ids, given: HashSet::new(), used, single, shared, folds, view, beyond: BTreeSet::new(), letters: None };
        let start = Inherited {
            ink: [Ink::Color(Rgba::BLACK), Ink::None], apart: [false; 2], opacity: [1.0; 2], written: [1.0; 2], ink_set: [true; 2], written_set: [true; 2],
            line_first: false, line_first_set: true, used: false, clips: false, place: Some(Affine(place.map(f64::from))),
        };
        let (said, defined) = (self.notes.len(), self.defs.len());
        let own = self.element(b.styled, true, start, &mut inline);
        // The canvas only knows of what attributes say, and so does a picture of it.
        let (flat, styles): (Vec<_>, Vec<_>) = inline.beyond.into_iter().partition(|what| {
            what.starts_with('<') || kept.iter().any(|&(at, _)| attribute(at, what).is_some())
        });
        if !flat.is_empty() {
            self.notes.truncate(said);
            for unused in self.defs.drain(defined..) {
                self.made.retain(|_, id| Some(id.as_str()) != unused.get("id"));
            }
            self.note(&format!("SVG layers with {} in them were flattened to pictures: SVG 1.1 has nothing like it.", flat.join(", ")));
            return self.pictured(b, rect);
        }
        for what in styles {
            self.note(&format!("CSS {what} on shapes inside an SVG layer was left out: SVG 1.1 has nothing like it."));
        }
        let Some(own) = own else { return Vec::new() };
        for id in picture::mask_layers(&scene.styled.nodes[b.styled].style).iter().filter_map(|layer| picture::own_mask(&scene.styled, b, layer)) {
            if inline.given.contains(id) {
                // The mask is measured in the units of the SVG, as if it were on something in there
                // that is as large as the box.
                let [left, top, across, down] = svg_box(&scene.styled.nodes[b.styled].attributes, w, h);
                let all = Element::new("rect").with("x", left).with("y", top).with("width", across).with("height", down)
                    .with("fill", "#ffffff").with("mask", format!("url(#{})", Ids::inner(inline.n, id)));
                let mut view = Element::new("svg").with("x", x).with("y", y).with("width", w).with("height", h);
                for name in ["viewBox", "preserveAspectRatio"] {
                    if let Some(value) = own.get(name) {
                        view.set(name, value);
                    }
                }
                self.own_masks.insert((i, id.to_owned()), view.child(all));
            }
        }
        // A picture ends at its box, and separate paths go on past it, as on the canvas.
        let cut = picture::is_rich(&scene.styled, b) || super::ink::clips(&scene.styled.nodes[b.styled].style);
        let own = own.with("x", x).with("y", y).with("width", w).with("height", h).with("overflow", if cut { "hidden" } else { "visible" });
        if own.is_empty() { Vec::new() } else { vec![own] }
    }

    /// Whether the caller keeps the inline SVG of a box out of the file.
    fn declined(&mut self, b: &LaidBox) -> bool {
        let Some(allow) = self.allow else { return false };
        let declined = self.scene.styled.nodes[b.styled].node_id().is_none_or(|id| !allow(&self.resolved_svg(b.styled), id));
        if declined {
            self.note("Inline SVG with unsupported content or references was omitted.");
        }
        declined
    }

    /// What the `<mask>` called `id` inside the SVG of box `i` leaves of all of that box, in white.
    pub(super) fn own_mask(&mut self, i: usize, id: &str, rect: [f32; 4]) -> Option<Element> {
        if let Some(e) = self.own_masks.get(&(i, id.to_owned())) {
            return Some(e.clone());
        }
        // The SVG went out as a picture, without the mask, or not at all.
        let scene = self.scene;
        let b = &scene.layout.boxes[i];
        let pixels = if self.declined(b) { None } else { picture::mask(&scene.doc, &scene.styled, b, id) };
        let Some(pixels) = pixels else {
            self.note("A mask inside an SVG layer could not be drawn, so nothing of the layer shows.");
            return None;
        };
        self.whitened(&pixels, rect)
    }

    /// The inline SVG of a box as the picture the canvas would draw of it.
    fn pictured(&mut self, b: &LaidBox, rect: [f32; 4]) -> Vec<Element> {
        let scene = self.scene;
        let Some(pixels) = picture::flat(&scene.doc, &scene.styled, b) else {
            self.note("An SVG layer could not be drawn and was left out.");
            return Vec::new();
        };
        let (w, h) = pixels.size();
        self.png(&pixels.rgba(), w, h).map(|data| image(rect, data)).into_iter().collect()
    }

    /// Element `at` of an inline SVG, which is all of it for the `root`.
    fn element(&mut self, at: usize, root: bool, mut above: Inherited, inline: &mut Inline) -> Option<Element> {
        let scene = self.scene;
        let node: &Styled = &scene.styled.nodes[at];
        // The styled tree keeps names in lower case.
        let Source::Element { id, tag: lower, .. } = &node.source else { return None };
        let s = &node.style;
        if s.display == Display::None {
            return None;
        }
        let name = match svg11::element(lower) {
            Fate::Kept(name) => name,
            Fate::Gone => return None,
            Fate::Unknown => {
                inline.beyond.insert(format!("<{lower}>"));
                return None;
            }
        };
        if node.attributes.get("id").is_some_and(|own| inline.used.contains(own.as_str())) {
            above = Inherited { ink_set: [false; 2], written_set: [false; 2], line_first_set: false, used: true, place: None, ..above };
        }
        // SVG 1.1 has no groups in a clip path, and letters as outlines are one.
        let cuts = above.clips || node.attributes.get("id").is_some_and(|own| inline.single.contains(own.as_str()));
        if lower == "text" && cuts {
            inline.letters = None;
            if self.outline_text {
                self.note("Text that clips shapes inside SVG layers was kept as text: SVG 1.1 can't clip along separate letters.");
            }
        } else if lower == "text" {
            let declared = self.declared;
            inline.letters = self.outline_text.then(|| lettering::outlines(&scene.styled, at, self.ratio, |at, name| {
                let node = &scene.styled.nodes[at];
                let css = node.node_id().and_then(|id| declared.get(id)).and_then(|own| own.get(name));
                css.or_else(|| node.attributes.get(name)).map(|v| v.trim_end_matches("!important").trim())
            })).flatten();
            if self.outline_text && inline.letters.is_none() {
                self.note("Some text inside SVG layers was kept as text: it is placed in a way that can't be outlined.");
            }
        }
        // A link has nothing to open from a picture, and is only what is in it.
        let linked = lower == "a" && std::iter::successors(node.parent, |&up| scene.styled.nodes[up].parent).any(|up| scene.styled.nodes[up].tag() == Some("text"));
        let typed = linked || matches!(lower.as_str(), "text" | "tspan" | "textpath" | "tref");
        let outlined = typed && inline.letters.is_some();
        let mut e = Element::new(match name {
            _ if outlined => "g",
            "a" if linked => "tspan",
            "a" => "g",
            _ => name,
        });
        if self.allow.is_some() {
            labeled(&mut e, &node.attributes, scene.doc.element(id).map(|own| &own.styles));
        }
        let declared = self.declared.get(id.as_str()).cloned().unwrap_or_default();
        let attributes = &node.attributes;
        let value = |name: &str| resolved(attributes, Some(&declared), name);

        for (name, raw) in attributes {
            let name = match svg11::attribute(lower, name, raw.trim()) {
                Fate::Kept(name) => name,
                Fate::Gone => continue,
                Fate::Unknown => {
                    inline.beyond.insert(if lower == "symbol" { format!("<symbol {name}>") } else { name.to_string() });
                    continue;
                }
            };
            let sized = root && matches!(name, "x" | "y" | "width" | "height" | "transform");
            let placed = outlined && matches!(name, "x" | "y" | "dx" | "dy" | "rotate" | "textLength" | "lengthAdjust");
            if !sized && !placed && let Some(raw) = self.repointed(raw, inline) {
                e.set(name, raw);
            }
        }
        if let Some(own) = attributes.get("id") && let Some(&own) = inline.ids.get(own.as_str()) && inline.given.insert(own) {
            e.set("id", Ids::inner(inline.n, own));
        }
        // Holds what the SVG has in it. Its own clips, masks and filters go there, because renderers
        // differ on the units those have on a nested `svg`.
        let mut content = Element::new("g");
        for &name in PRESENTATION {
            // The box of the SVG already fades it.
            if root && matches!(name, "opacity" | "overflow") || outlined && LETTERS.contains(&name) {
                continue;
            }
            let Some(own) = value(name).filter(|v| !v.is_empty() && !matches!(*v, "inherit" | "unset" | "revert") && !v.starts_with("var(")) else { continue };
            if name == "writing-mode" {
                match svg_writing_mode(own) {
                    Some(mapped) => e.set(name, mapped),
                    None if own.eq_ignore_ascii_case("sideways-lr") => {
                        e.set(name, "lr-tb");
                        inline.beyond.insert("writing-mode".to_owned());
                    }
                    None => {}
                }
                continue;
            }
            let points = matches!(name, "clip-path" | "mask" | "filter");
            // The box does what CSS says, which goes over what the attribute says.
            let styled = if name == "mask" { declared.contains_key("mask-image") } else { declared.get(name).is_some_and(|css| pointed(css).is_none()) };
            if root && points && (styled || own == "none") {
                continue;
            }
            // Shapes and functions CSS has for these aren't in SVG 1.1.
            if points && own != "none" && pointed(own).is_none_or(|(_, after)| !after.is_empty()) {
                self.note("CSS filters, clips and masks on shapes inside an SVG layer were left out.");
                continue;
            }
            if let Some(own) = self.repointed(own, inline) {
                if root && points { content.set(name, own) } else { e.set(name, own) }
            }
        }
        let recolored = node.parent.is_some_and(|p| scene.styled.nodes[p].style.color != s.color);
        let mut here = self.paints(&mut e, at, recolored, above, inline, &value);
        if let Some(first) = value("paint-order").and_then(svg11::line_first) {
            (here.line_first, here.line_first_set) = (first, true);
        }
        here.clips |= lower == "clippath";
        if let Some(transform) = e.get("transform") {
            let origin = pivot(attributes, here.place.map(|_| inline.view));
            let about = origin.filter(|origin| *origin != [0.0; 2]).map(|origin| svg11::about(transform, origin));
            if let Some(about) = about {
                e.set("transform", about);
            }
            if origin.is_none() {
                inline.beyond.insert("transform-origin".to_owned());
            }
        }
        if !root {
            here.place = here.place.and_then(|place| placed(node, place, inline.view));
        }
        for (name, opacity) in COLORS {
            let Some(own) = value(name).and_then(parse_color) else { continue };
            let own = own.resolve(s.color);
            e.set(name, Rgba { a: 1.0, ..own }.to_hex());
            if let Some(opacity) = opacity {
                let all = own.a * alpha(value(opacity)).unwrap_or(1.0);
                if all < 1.0 {
                    e.set(opacity, all);
                }
            } else if own.a < 1.0 {
                self.note("See-through light colors inside an SVG layer were made solid.");
            }
        }
        for (_, opacity) in COLORS {
            if let Some(opacity) = opacity && e.get(opacity).is_none() && let Some(own) = alpha(value(opacity)) && own < 1.0 {
                e.set(opacity, own);
            }
        }
        let parent = node.parent.filter(|_| !root).map(|p| &scene.styled.nodes[p].style);
        if s.visible != parent.is_none_or(|parent| parent.visible) || here.used && value("visibility").is_some_and(|v| v != "inherit") {
            e.set("visibility", if s.visible { "visible" } else { "hidden" });
        }
        if typed && !outlined {
            e.set("font-family", families(&s.font_family));
            e.set("font-size", s.font_size);
            e.set("font-weight", s.font_weight);
            if s.italic || parent.is_some_and(|parent| parent.italic) {
                e.set("font-style", if s.italic { "italic" } else { "normal" });
            }
            if s.letter_spacing != 0.0 || parent.is_some_and(|parent| parent.letter_spacing != 0.0) {
                e.set("letter-spacing", s.letter_spacing);
            }
            // What says so around the SVG isn't in the file; ignore inheritance keywords inside it.
            if lower == "text" {
                let effective = |name: &str| {
                    std::iter::successors(Some(at), |&up| (up != inline.root).then(|| scene.styled.nodes[up].parent).flatten())
                        .any(|up| said(&scene.styled, self.declared, up, name).is_some_and(|v| !matches!(v, "" | "inherit" | "unset" | "revert")))
                };
                if s.direction.is_rtl() && !effective("direction") {
                    e.set("direction", "rtl");
                }
                if let Some(detail) = s.text.as_deref() {
                    if detail.word_spacing != 0.0 && !effective("word-spacing") {
                        e.set("word-spacing", detail.word_spacing);
                    }
                    if detail.is_vertical() && !effective("writing-mode") {
                        if detail.writing == sheet_css::style::Writing::SidewaysLr {
                            inline.beyond.insert("writing-mode".to_owned());
                        } else {
                            e.set("writing-mode", "tb-rl");
                        }
                    }
                }
            }
            if attributes.get("xml:space").is_some_and(|v| v == "preserve") {
                e.set("xml:space", "preserve");
            }
        }
        if let Some(target) = attributes.get("href").or_else(|| attributes.get("xlink:href")).filter(|_| svg11::points_at_another(name)) {
            let target = target.trim();
            match target.strip_prefix('#') {
                Some(own) if inline.ids.contains(own) => e.set("xlink:href", format!("#{}", Ids::inner(inline.n, own))),
                Some(_) => {
                    self.note("SVG layers that use shapes from outside of them lost those shapes.");
                    if lower == "use" {
                        return None;
                    }
                }
                None if name == "image" => {
                    let (pixels, _) = self.images.get(target).or_else(|| {
                        self.note("Images that were still loading or broken were left out.");
                        None
                    })?;
                    let (w, h) = pixels.size();
                    e.set("xlink:href", self.png(&pixels.rgba(), w, h)?);
                }
                None => {
                    self.note("SVG layers that use shapes from other files lost those shapes.");
                    return None;
                }
            }
        }
        for &child in &node.children {
            match &scene.styled.nodes[child].source {
                Source::Text { text, .. } => match &mut inline.letters {
                    _ if !typed => {}
                    Some(letters) => {
                        let ink = match here.ink[0] {
                            Ink::Color(c) => Some(c),
                            Ink::Current => Some(s.color),
                            Ink::None | Ink::Server => None,
                        };
                        for shape in letters.remove(&child).unwrap_or_default() {
                            e.push(letter(shape, ink, here.ink[1] != Ink::None));
                        }
                    }
                    None => e.push_text(text),
                },
                _ => {
                    if let Some(child) = self.element(child, false, here, inline) {
                        e.push(child);
                    }
                }
            }
        }
        if lower == "text" {
            inline.letters = None;
        }
        if !content.is_plain() {
            e.enclose(content);
        }
        Some(self.recast(e, at, typed, &here, inline, &value))
    }

    /// An element of an inline SVG without what SVG 1.1 has no attributes for: drawn with shapes
    /// that look the same, or left as it is and put on the list of what can't be.
    fn recast<'v>(&self, mut e: Element, at: usize, typed: bool, here: &Inherited, inline: &mut Inline, value: &impl Fn(&str) -> Option<&'v str>) -> Element {
        let styled = &self.scene.styled;
        let Some(tag) = styled.nodes[at].tag() else { return e };
        let attributes = &styled.nodes[at].attributes;
        if tag == "svg" && e.get("transform").is_some() {
            let moved = e.lifted(&["id", "transform"]);
            return moved.child(e);
        }
        let shape = svg11::is_shape(tag);
        // Only paths have a length of their own there.
        if tag != "path" && e.get("pathLength").is_some() {
            e = e.without(&["pathLength"]);
            match svg11::outline(tag, attributes).filter(|_| shape) {
                Some(d) => {
                    let length = attributes.get("pathLength").cloned().unwrap_or_default();
                    e = e.as_path(d).with("pathLength", length);
                }
                None if shape => {
                    inline.beyond.insert("pathLength".to_owned());
                }
                None => {}
            }
        }
        if here.clips {
            return e;
        }
        let paints = |k: usize| !here.ink_set[k] || here.ink[k] != Ink::None;
        let steady = match value("vector-effect") {
            Some("non-scaling-stroke") => (shape || typed) && paints(1),
            None | Some("" | "none" | "inherit" | "initial" | "unset") => false,
            Some(_) => {
                inline.beyond.insert("vector-effect".to_owned());
                false
            }
        };
        let steady = if steady {
            let boxed = ["clip-path", "mask", "filter"].iter().any(|name| e.get(name).is_some());
            steadied(styled, at, here.place, here.ink.contains(&Ink::Server), boxed)
        } else {
            Steady::AsItIs
        };
        let placed = match steady {
            Steady::AsItIs => None,
            Steady::With(line) => {
                line.into_iter().for_each(|(name, value)| e.set(name, value));
                None
            }
            Steady::Along(d, back) => Some((d, back)),
            Steady::Never => {
                inline.beyond.insert("vector-effect".to_owned());
                None
            }
        };
        let again = here.line_first && (tag == "use" || (shape || typed) && paints(0) && paints(1));
        let single = attributes.get("id").is_some_and(|id| inline.single.contains(id.as_str()));
        if again && (!shape || single || !here.line_first_set) {
            inline.beyond.insert("paint-order".to_owned());
        }
        if placed.is_some() && single {
            inline.beyond.insert("vector-effect".to_owned());
        }
        if placed.is_none() && !again {
            return e;
        }
        let whole = e.lifted(WHOLE);
        if let Some((d, back)) = placed {
            e = e.as_path(d);
            if let Some(back) = back.written() {
                e.set("transform", back);
            }
        }
        if !again {
            return whole.child(e);
        }
        let line = e.clone().without(&["fill-opacity", "fill-rule"]).with("fill", "none");
        let fill = e.without(LINE).with("stroke", "none");
        whole.child(line).child(fill)
    }

    /// Sets the fill and stroke of an element, with one opacity for the paint's own and the
    /// property. Returns what it hands down. A paint that this says and inherits both is only written
    /// where the element that uses it might say another.
    fn paints<'v>(&mut self, e: &mut Element, at: usize, recolored: bool, above: Inherited, inline: &Inline, value: &impl Fn(&str) -> Option<&'v str>) -> Inherited {
        let s = &self.scene.styled.nodes[at].style;
        let shared = inline.shared.contains(&at);
        let mut here = above;
        for (k, (name, opacity)) in PAINTS.into_iter().enumerate() {
            let mut set = None;
            let mut own = false;
            if let Some(raw) = value(name) {
                own = true;
                if let Some((target, fallback)) = pointed(raw) {
                    if inline.ids.contains(target) {
                        here.ink[k] = Ink::Server;
                        set = Some(format!("url(#{})", Ids::inner(inline.n, target)));
                    } else {
                        here.ink[k] = parse_color(fallback).map_or(Ink::None, |c| Ink::Color(c.resolve(s.color)));
                    }
                } else if raw == "none" {
                    here.ink[k] = Ink::None;
                } else if let Some(color) = parse_color(raw) {
                    here.ink[k] = if color == ColorValue::Current { Ink::Current } else { Ink::Color(color.resolve(s.color)) };
                } else {
                    own = false;
                }
            }
            let faded = alpha(value(opacity));
            if let Some(own) = faded {
                here.opacity[k] = own;
            }
            let color = match here.ink[k] {
                Ink::Color(c) => Some(c),
                Ink::Current => Some(s.color),
                Ink::None | Ink::Server => None,
            };
            let anew = above.ink[k] != here.ink[k] || own && !above.ink_set[k];
            // The color text has here may not be the one around it.
            let anew = anew || here.ink[k] == Ink::Current && (above.ink_set[k] || recolored);
            let own_alpha = color.map_or(1.0, |c| c.a);
            if set.is_some() || anew {
                here.apart[k] = own_alpha < 1.0 && shared && !inline.folds[k];
                e.set(name, match (set, color) {
                    (Some(set), _) => set,
                    (None, Some(c)) if here.apart[k] => self.even(c),
                    (None, Some(c)) => Rgba { a: 1.0, ..c }.to_hex(),
                    (None, None) => "none".to_owned(),
                });
                here.ink_set[k] = true;
            }
            here.written[k] = if here.apart[k] { here.opacity[k] } else { own_alpha * here.opacity[k] };
            // What uses this may be as see-through as its own color, which then is not for this one.
            let says = if inline.folds[k] { anew && here.ink[k] != Ink::None } else { faded.is_some() };
            if here.written[k] != above.written[k] || !above.written_set[k] && says {
                e.set(opacity, here.written[k]);
                here.written_set[k] = true;
            }
        }
        here
    }

    /// A paint that is `c` all over, and as see-through.
    fn even(&mut self, c: Rgba) -> String {
        // A gradient of one stop is the same, but not every app reads one.
        let ramp = Element::new("linearGradient").with("gradientUnits", "userSpaceOnUse").with("x1", 0.0).with("y1", 0.0).with("x2", 1.0).with("y2", 0.0)
            .child(stop(0.0, c)).child(stop(1.0, c));
        format!("url(#{})", self.define("color", ramp))
    }

    /// A value with every `url(#id)` in it pointed at what that id became. `None` when it points at
    /// something that isn't there.
    fn repointed(&mut self, raw: &str, inline: &Inline) -> Option<String> {
        let mut out = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some(start) = rest.find("url(") {
            let (before, from) = rest.split_at(start);
            let end = from.find(')')?;
            let (target, _) = pointed(&from[..=end])?;
            if !inline.ids.contains(target) {
                return None;
            }
            out.push_str(before);
            out.push_str(&format!("url(#{})", Ids::inner(inline.n, target)));
            rest = &from[end + 1..];
        }
        out.push_str(rest);
        Some(out)
    }
}

/// Everything CSS declares on the elements inside the inline SVGs of `page`, which the styled tree
/// only keeps in part.
pub(crate) fn declarations(scene: &crate::capture::Scene, page: &sheet_model::pages::PageId, viewport: (f32, f32)) -> Declared {
    let mut ids = HashSet::new();
    for b in scene.layout.boxes.iter().filter(|b| b.content == sheet_layout::Content::Svg) {
        let mut stack = vec![b.styled];
        while let Some(at) = stack.pop() {
            let node = &scene.styled.nodes[at];
            ids.extend(node.node_id().map(str::to_owned));
            stack.extend(&node.children);
        }
    }
    if ids.is_empty() {
        return HashMap::new();
    }
    StyledTree::matched_declarations(&scene.doc, page, sheet_css::Env { viewport }, &ids, &Default::default())
}
