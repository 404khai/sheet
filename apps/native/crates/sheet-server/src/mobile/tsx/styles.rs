//! Emit lengths in design points. A screen rebuilds this stylesheet only
//! when its available width changes, never on a keypress or tap.

use sheet_layout::TextSpan;

use super::{Imports, Layer, number, quote};
use super::super::model::Font;

pub(super) fn color(argb: u32) -> String {
    if argb >> 24 == 255 {
        format!("\"#{:06x}\"", argb & 0x00ff_ffff)
    } else {
        format!("\"#{:08x}\"", argb.rotate_left(8))
    }
}

fn px(n: f32) -> String {
    if n == 0. { "0".into() } else { format!("{} * scale", number(n)) }
}

fn weight(n: f32) -> String {
    format!("\"{}\"", (n / 100.).round().clamp(1., 9.) as u32 * 100)
}

fn decoration(props: &mut Vec<String>, underline: bool, overline: bool, strike: bool) {
    let mut lines = Vec::new();
    if underline { lines.push("underline"); }
    if overline { lines.push("overline"); }
    if strike { lines.push("line-through"); }
    if !lines.is_empty() { props.push(format!("textDecorationLine: \"{}\"", lines.join(" "))); }
}

fn typography(imports: &mut Imports, props: &mut Vec<String>, f: &Font) {
    props.push(format!("color: {}, fontSize: {}, lineHeight: {}", color(f.ink), px(f.size), px(f.leading)));
    props.push(format!("fontWeight: {}, textAlign: \"{}\", includeFontPadding: false", weight(f.weight), f.align));
    if f.italic { props.push("fontStyle: \"italic\"".into()); }
    if f.spacing != 0. { props.push(format!("letterSpacing: {}", px(f.spacing))); }
    if f.rtl { props.push("writingDirection: \"rtl\"".into()); }
    if !f.family.is_empty() {
        imports.native.insert("Platform");
        let (ios, android) = if f.family == "mono" { ("Menlo", "monospace") } else { ("Georgia", "serif") };
        props.push(format!("fontFamily: Platform.OS === \"ios\" ? \"{ios}\" : \"{android}\""));
    }
    decoration(props, f.underline, f.overline, f.strike);
}

pub(super) fn span(span: &TextSpan) -> String {
    let mut props = Vec::new();
    if let Some(c) = span.color { props.push(format!("color: {}", quote(&c.to_hex()))); }
    if let Some(c) = span.background { props.push(format!("backgroundColor: {}", quote(&c.to_hex()))); }
    if let Some(size) = span.size { props.push(format!("fontSize: {}", px(size))); }
    if let Some(n) = span.weight { props.push(format!("fontWeight: {}", weight(n))); }
    if let Some(n) = span.letter_spacing { props.push(format!("letterSpacing: {}", px(n))); }
    if span.italic { props.push("fontStyle: \"italic\"".into()); }
    decoration(&mut props, span.underline.is_some(), span.overline, span.line_through);
    props.join(", ")
}

fn edges<T: Copy + PartialEq + Default>(
    props: &mut Vec<String>, values: [T; 4], sides: [&str; 4], property: &str, format: fn(T) -> String,
) {
    if values.iter().all(|v| *v == values[0]) {
        if values[0] != T::default() || property == "Color" { props.push(format!("border{property}: {}", format(values[0]))); }
    } else {
        for (side, value) in sides.into_iter().zip(values) {
            if value != T::default() || property == "Color" { props.push(format!("border{side}{property}: {}", format(value))); }
        }
    }
}

pub(super) fn corners(values: [f32; 4]) -> Vec<String> {
    let mut props = Vec::new();
    edges(&mut props, values, ["TopLeft", "TopRight", "BottomRight", "BottomLeft"], "Radius", px);
    props
}

pub(super) fn layer(imports: &mut Imports, layer: &Layer, root: bool, inset: [f32; 2]) -> String {
    let p = &layer.paint;
    let mut props = Vec::new();
    if root {
        props.push(format!("width: {}, height: {}", px(layer.w), px(layer.h)));
    } else {
        let [left, top, width, height] = [layer.x - inset[0], layer.y - inset[1], layer.w, layer.h].map(number);
        props.push(format!("...box({left}, {top}, {width}, {height})"));
    }
    if p.fill != 0 { props.push(format!("backgroundColor: {}", color(p.fill))); }
    if let Some(alpha) = p.opacity { props.push(format!("opacity: {}", number(alpha))); }
    if p.clip { props.push("overflow: \"hidden\"".into()); }
    props.extend(corners(p.corners));
    if p.borders.iter().any(|w| *w > 0.) {
        let sides = ["Top", "Right", "Bottom", "Left"];
        edges(&mut props, p.borders, sides, "Width", px);
        edges(&mut props, p.strokes, sides, "Color", color);
    }
    if p.shadow != 0 {
        props.push(format!("boxShadow: [{{ offsetX: {}, offsetY: {}, blurRadius: {}, spreadDistance: {}, color: {} }}]",
            px(p.shadow_x), px(p.shadow_y), px(p.blur), px(p.spread), color(p.shadow)));
    }
    if let Some([a, b, c, d, x, y]) = p.matrix {
        let [a, b, c, d] = [a, b, c, d].map(number);
        props.push(format!("transform: [{{ matrix: [{a}, {b}, 0, 0, {c}, {d}, 0, 0, 0, 0, 1, 0, {}, {}, 0, 1] }}]", px(x), px(y)));
    }
    if let Some(font) = &layer.font { typography(imports, &mut props, font); }
    if let Some(field) = &layer.field {
        if layer.font.is_some() {
            props.push(format!("paddingHorizontal: {}, paddingVertical: {}", px(field.pad_x), px(field.pad_y)));
            if field.input == "textarea" { props.push("textAlignVertical: \"top\"".into()); }
        } else {
            props.push("alignItems: \"center\", justifyContent: \"center\"".into());
        }
    }
    if props.len() == 1 { format!("{{ {} }}", props[0]) }
    else { format!("{{\n      {},\n    }}", props.join(",\n      ")) }
}
