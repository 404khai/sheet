//! What SVG 1.1 has for a still picture, and what inline SVGs say that it has nothing for.

use sheet_model::Props;

use super::space::Affine;
use super::xml::{num, nums};
use crate::paint::{parse_svg_transform, shape_d, svg_length};

/// The elements that go out as they are, and links, which become what is in them. `pattern` and
/// `marker` aren't here, because some design tools can't read them.
const ELEMENTS: &[&str] = &[
    "a", "circle", "clipPath", "defs", "ellipse", "feBlend", "feColorMatrix", "feComponentTransfer", "feComposite", "feConvolveMatrix",
    "feDiffuseLighting", "feDisplacementMap", "feDistantLight", "feFlood", "feFuncA", "feFuncB", "feFuncG", "feFuncR", "feGaussianBlur",
    "feImage", "feMerge", "feMergeNode", "feMorphology", "feOffset", "fePointLight", "feSpecularLighting", "feSpotLight", "feTile",
    "feTurbulence", "filter", "g", "image", "line", "linearGradient", "mask", "path", "polygon", "polyline", "radialGradient", "rect", "stop",
    "svg", "switch", "symbol", "text", "textPath", "tref", "tspan", "use",
];

/// Elements that draw nothing here, or that a file for other apps has no use for.
const LEFT_OUT: &[&str] = &[
    "script", "style", "title", "desc", "metadata", "animate", "animatetransform", "animatemotion", "animatecolor", "set", "discard", "view",
    "cursor", "font", "font-face", "color-profile",
];

/// The attributes that go out as they are. The ones CSS can set too are worked out apart, except for
/// a few of text and color that few programs know. Any other name does nothing in a still picture.
const ATTRIBUTES: &[&str] = &[
    "alignment-baseline", "amplitude", "azimuth", "baseFrequency", "bias", "clip", "clipPathUnits", "color-rendering", "cx", "cy", "d",
    "diffuseConstant", "divisor", "dx", "dy", "edgeMode", "elevation", "exponent", "filterRes", "filterUnits", "fx", "fy",
    "glyph-orientation-horizontal", "glyph-orientation-vertical", "gradientTransform", "gradientUnits", "height", "in", "in2", "intercept",
    "k1", "k2", "k3", "k4", "kernelMatrix", "kernelUnitLength", "kerning", "lengthAdjust", "limitingConeAngle", "maskContentUnits", "maskUnits",
    "method", "mode", "numOctaves", "offset", "operator", "order", "pathLength", "points", "pointsAtX", "pointsAtY", "pointsAtZ",
    "preserveAlpha", "preserveAspectRatio", "primitiveUnits", "r", "radius", "requiredExtensions", "requiredFeatures", "result", "rotate", "rx",
    "ry", "scale", "seed", "slope", "spacing", "specularConstant", "specularExponent", "spreadMethod", "startOffset", "stdDeviation",
    "stitchTiles", "surfaceScale", "systemLanguage", "tableValues", "targetX", "targetY", "textLength", "transform", "type", "values", "viewBox",
    "width", "x", "x1", "x2", "xChannelSelector", "y", "y1", "y2", "yChannelSelector", "z",
];

const TEXT: &[&str] = &["text", "tspan", "textpath"];

/// Attributes that change a picture only since SVG 2, on which elements, and the values that change
/// nothing. `paint-order`, `vector-effect`, `transform-origin` and `pathLength` have shapes of SVG
/// 1.1 that look the same, and are worked out apart.
const NEWER: &[(&str, &[&str], &[&str])] = &[
    ("fr", &["radialgradient"], &["0", "0%"]),
    ("mask-type", &["mask"], &["luminance"]),
    ("transform", &["symbol"], &["none"]),
    ("x", &["symbol"], &["0"]), ("y", &["symbol"], &["0"]), ("refX", &["symbol"], &["0"]), ("refY", &["symbol"], &["0"]),
    ("width", &["symbol"], &["auto", "100%"]), ("height", &["symbol"], &["auto", "100%"]),
    ("side", &["textpath"], &["left"]), ("path", &["textpath"], &[]),
    ("inline-size", TEXT, &["auto", "0"]), ("shape-inside", TEXT, &["auto", "none"]), ("shape-subtract", TEXT, &["none"]),
    ("white-space", TEXT, &["normal"]),
];

/// Basic shapes, which have a fill and a line.
const SHAPES: &[&str] = &["path", "rect", "circle", "ellipse", "line", "polyline", "polygon"];

/// What becomes of an element.
pub(super) enum Fate {
    /// It goes out under this name.
    Kept(&'static str),
    /// It draws nothing, and neither does what is in it.
    Gone,
    Unknown,
}

pub(super) fn element(tag: &str) -> Fate {
    match ELEMENTS.iter().find(|name| name.eq_ignore_ascii_case(tag)) {
        Some(name) => Fate::Kept(name),
        // Another program's own, in a namespace that no renderer draws.
        None if tag.contains(':') || LEFT_OUT.iter().any(|name| name.eq_ignore_ascii_case(tag)) => Fate::Gone,
        None => Fate::Unknown,
    }
}

/// What becomes of an attribute on an element whose name is `tag` in lower case.
pub(super) fn attribute(tag: &str, name: &str, value: &str) -> Fate {
    let newer = NEWER.iter().find(|(own, tags, _)| *own == name && tags.contains(&tag));
    match (newer, ATTRIBUTES.iter().find(|own| **own == name)) {
        (Some((.., nothing)), _) => if nothing.contains(&value) { Fate::Gone } else { Fate::Unknown },
        // This is what they are without the attribute.
        (None, Some(&("rx" | "ry"))) if value == "auto" => Fate::Gone,
        (None, Some(name)) => Fate::Kept(name),
        (None, None) => Fate::Gone,
    }
}

/// Whether an element draws or takes over what its `href` names.
pub(super) fn points_at_another(name: &str) -> bool {
    matches!(name, "use" | "image" | "feImage" | "textPath" | "tref" | "linearGradient" | "radialGradient" | "filter")
}

pub(super) fn is_shape(tag: &str) -> bool {
    SHAPES.contains(&tag)
}

/// Whether `paint-order` puts the line under the fill, or `None` when it says what is around it does.
pub(super) fn line_first(value: &str) -> Option<bool> {
    match value.split_ascii_whitespace().find(|paint| *paint != "markers") {
        Some("stroke") => Some(true),
        Some("normal" | "fill" | "initial") => Some(false),
        None if !value.is_empty() => Some(false),
        _ => None,
    }
}

/// A `transform` attribute as a matrix, unless it has something in it that isn't followed here.
pub(super) fn matrix(attributes: &Props) -> Option<Affine> {
    let raw = attributes.get("transform");
    let known = raw.is_none_or(|raw| {
        raw.split(|c: char| !c.is_ascii_alphabetic()).all(|word| matches!(word, "" | "translate" | "scale" | "rotate" | "matrix" | "e" | "E" | "none"))
    });
    known.then(|| Affine(parse_svg_transform(raw).map(f64::from)))
}

/// Where `transform-origin` is in a view of this size. `None` for units that aren't followed here,
/// and for shares of a view that isn't known.
pub(super) fn origin(value: &str, view: Option<[f32; 2]>) -> Option<[f32; 2]> {
    let mut words: Vec<&str> = value.split_ascii_whitespace().take(2).collect();
    // The keywords may come in either order.
    if matches!(words[..], ["top" | "bottom", _] | [_, "left" | "right"]) {
        words.reverse();
    }
    let single = if let ["top" | "bottom"] = words[..] { 1 } else { 0 };
    let word = |k: usize| if words.len() == 1 { if k == single { words[0] } else { "center" } } else { words.get(k).copied().unwrap_or("0") };
    let place = |k: usize| {
        let share = match word(k) {
            "left" | "top" => 0.0,
            "center" => 0.5,
            "right" | "bottom" => 1.0,
            word => match word.strip_suffix('%') {
                Some(share) => share.parse::<f32>().ok().filter(|v| v.is_finite())? / 100.0,
                None => return svg_length(word),
            },
        };
        Some(if share == 0.0 { 0.0 } else { share * view?[k] })
    };
    Some([place(0)?, place(1)?])
}

/// A `transform` attribute about a point instead of the origin.
pub(super) fn about(transform: &str, [x, y]: [f32; 2]) -> String {
    format!("translate({}) {transform} translate({})", nums(&[x, y]), nums(&[-x, -y]))
}

/// A basic shape as path data, exactly and from where SVG starts to dash it. That is empty for one
/// without a size, which has no line either. `None` when it has lengths that aren't in its own units.
pub(super) fn outline(tag: &str, attributes: &Props) -> Option<String> {
    let given = |name: &str| attributes.get(name).map(|v| v.trim()).filter(|v| *v != "auto");
    let length = |name: &str| given(name).map_or(Some(0.0), svg_length);
    let ellipse = |cx: f32, cy: f32, rx: f32, ry: f32| {
        if rx <= 0.0 || ry <= 0.0 {
            return String::new();
        }
        let [left, right, cy, rx, ry] = [cx - rx, cx + rx, cy, rx, ry].map(num);
        format!("M{right} {cy}A{rx} {ry} 0 0 1 {left} {cy}A{rx} {ry} 0 0 1 {right} {cy}Z")
    };
    match tag {
        "circle" => Some(ellipse(length("cx")?, length("cy")?, length("r")?, length("r")?)),
        "ellipse" => Some(ellipse(length("cx")?, length("cy")?, length("rx")?, length("ry")?)),
        "rect" => {
            let [x, y, w, h] = [length("x")?, length("y")?, length("width")?, length("height")?];
            if w <= 0.0 || h <= 0.0 {
                return Some(String::new());
            }
            // A radius that isn't there is like the other one, and none goes past the middle.
            let [rx, ry] = [given("rx").or(given("ry")), given("ry").or(given("rx"))].map(|r| r.map_or(Some(0.0), svg_length));
            let (rx, ry) = (rx?.min(w / 2.0), ry?.min(h / 2.0));
            let [left, top, right, bottom] = [x, y, x + w, y + h].map(num);
            if rx <= 0.0 || ry <= 0.0 {
                return Some(format!("M{left} {top}H{right}V{bottom}H{left}Z"));
            }
            let ([l, t, r, b], [rx, ry]) = ([x + rx, y + ry, x + w - rx, y + h - ry].map(num), [rx, ry].map(num));
            Some(format!(
                "M{l} {top}H{r}A{rx} {ry} 0 0 1 {right} {t}V{b}A{rx} {ry} 0 0 1 {r} {bottom}H{l}A{rx} {ry} 0 0 1 {left} {b}V{t}A{rx} {ry} 0 0 1 {l} {top}Z"
            ))
        }
        "line" => {
            let [x1, y1, x2, y2] = [length("x1")?, length("y1")?, length("x2")?, length("y2")?].map(num);
            Some(format!("M{x1} {y1}L{x2} {y2}"))
        }
        _ => shape_d(tag, &|name| attributes.get(name)),
    }
}

/// Whether [`outline`] seen through `m` is still path data of the same shape. An arc is one as long
/// as its axes stay apart, and those of a path may be turned already.
pub(super) fn follows(tag: &str, d: &str, m: Affine) -> bool {
    !d.contains(['A', 'a']) || tag != "path" && m.is_square()
}
