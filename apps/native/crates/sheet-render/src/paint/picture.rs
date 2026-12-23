//! SVG layers whose gradients, clips, masks, transforms or text are more than flat paths, drawn
//! as one picture.

use sheet_css::cascade::{Source, Styled};
use sheet_css::style::Display;
use sheet_model::Node;

use super::*;

/// The most pixels a side, and how many a point gets, so shapes stay sharp when zoomed in.
const SIDE: f32 = 2_048.0;
const SHARPNESS: f32 = 4.0;

/// The SVG in box `b` as a picture, or `None` when its paths can be drawn one by one.
pub(super) fn draw(doc: &Document, styled: &StyledTree, b: &LaidBox) -> Option<rune::Pixels> {
    if !is_rich(styled, b.styled, true, has_dashes(styled, b.styled)) {
        return None;
    }
    let [_, _, w, h] = b.rect;
    let mut svg = String::new();
    let mut fonts = Vec::new();
    write(doc, styled, b.styled, Some((w, h)), [false; 2], &mut svg, &mut fonts);
    let side = (w.max(h) * SHARPNESS).clamp(64.0, SIDE) as u32;
    effect::kept(format!("{side} {svg}"), || {
        let options = fonts.into_iter().fold(rune::SvgRasterOptions::new(side), rune::SvgRasterOptions::font_bytes);
        let (w, h, rgba) = rune::svg_rgba_with_options(svg.as_bytes(), &options).ok()?;
        Some(rune::Pixels::from_rgba(w, h, rgba))
    })
}

fn has_dashes(styled: &StyledTree, i: usize) -> bool {
    let node = &styled.nodes[i];
    node.attributes.get("stroke-dasharray").is_some_and(|v| !svg_dashes(v).is_empty()) || node.children.iter().any(|&child| has_dashes(styled, child))
}

/// Whether a transform changes how thick a line is, which the path painter doesn't follow.
fn reshapes_lines(transform: Option<&String>) -> bool {
    let [a, b, c, d, ..] = parse_svg_transform(transform);
    [a.hypot(b) - 1.0, c.hypot(d) - 1.0, a * c + b * d].iter().any(|off| off.abs() > 0.001)
}

fn is_rich(styled: &StyledTree, i: usize, root: bool, dashed: bool) -> bool {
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
    matches!(tag, "text" | "image" | "use" | "foreignobject")
        // The path painter measures dashes by SVG's own rules, through any transform.
        || !root && !dashed && reshapes_lines(node.attributes.get("transform"))
        || ["clip-path", "mask", "filter", "marker-start", "marker-mid", "marker-end"].into_iter().any(set)
        || server("fill") || server("stroke")
        || node.attributes.get("fill-rule").is_some_and(|v| v.trim() == "evenodd")
        || shifted
        || node.children.iter().any(|&child| is_rich(styled, child, false, dashed))
}

/// Writes node `i` with its styles resolved to attributes. The root takes the size of its box.
/// `current` says whether its parent's fill and stroke follow the text color, which each element
/// inside reads anew.
fn write(doc: &Document, styled: &StyledTree, i: usize, size: Option<(f32, f32)>, mut current: [bool; 2], out: &mut String, fonts: &mut Vec<Vec<u8>>) {
    use std::fmt::Write;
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
    let above = node.parent.filter(|_| size.is_none()).map(|p| &styled.nodes[p].style);
    let mut inherits = [true; 2];
    for (k, name) in ["fill", "stroke"].into_iter().enumerate() {
        let Some(value) = node.attributes.get(name).map(|v| v.trim()) else { continue };
        let paint = parse_color(value);
        if paint.is_some() || value == "none" || value.starts_with("url(") {
            (inherits[k], current[k]) = (false, paint == Some(ColorValue::Current));
        }
    }
    let _ = write!(out, "<{tag}");
    let mut set = |name: &str, value: &str| {
        let _ = write!(out, " {name}=\"");
        escape(value, out);
        out.push('"');
    };
    let text = matches!(node.tag(), Some("text" | "tspan"));
    for (name, value) in &node.attributes {
        let sized = size.is_some() && matches!(name.as_str(), "width" | "height" | "xmlns" | "opacity" | "x" | "y");
        let typed = text && matches!(name.as_str(), "font-family" | "font-size" | "font-weight" | "font-style" | "letter-spacing");
        // An event handler or a style could only be ignored, or repeat what is resolved here.
        if sized || typed || matches!(name.as_str(), "style" | "class" | "visibility") || inherits[0] && name == "fill" || inherits[1] && name == "stroke" || name.starts_with("on") || name.starts_with("data-") {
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
    if let Some((w, h)) = size {
        set("xmlns", "http://www.w3.org/2000/svg");
        set("xmlns:xlink", "http://www.w3.org/1999/xlink");
        set("width", &w.to_string());
        set("height", &h.to_string());
        if !node.attributes.contains_key("viewBox") {
            set("viewBox", &format!("0 0 {w} {h}"));
        }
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
        if let Some((_, bytes)) = face && !fonts.contains(&bytes) {
            fonts.push(bytes);
        }
    }
    if s.visible != above.is_none_or(|above| above.visible) {
        set("visibility", if s.visible { "visible" } else { "hidden" });
    }
    out.push('>');
    for &child in &node.children {
        write(doc, styled, child, None, current, out, fonts);
    }
    let _ = write!(out, "</{tag}>");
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
