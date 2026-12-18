//! Laid-out boxes → Rune elements: the design drawn the way a browser draws its HTML and CSS.

use std::borrow::Cow;

use rune::{Align, Color, El, LineCap, Shadow, Shape, el, rich};
use sheet_css::cascade::StyledTree;
use sheet_css::color::{ColorValue, parse_color};
use sheet_css::length::Length;
use sheet_css::paint::{Image, Stop, Transform};
use sheet_css::style::{BorderStyle, ComputedStyle, Position, TextAlign};
use sheet_layout::{Content, LaidBox, Layout, TextRun};
use sheet_model::Document;

use crate::text_host::{color, span_boxes, spans, style};

/// The transform the canvas painter applies to a laid-out box and its subtree: the CSS
/// `transform` list composed into one 2×3 matrix about `transform-origin`.
pub struct BoxTransform {
    pub(crate) pivot: [f32; 2],
    /// `[a, b, c, d, e, f]`, mapping `(x, y)` relative to `pivot` to `(a x + c y + e, b x + d y + f)`.
    pub(crate) matrix: [f32; 6],
}

/// A transform that is only translate, rotate and uniform scale.
pub(crate) struct Similarity {
    pub(crate) offset: [f32; 2],
    pub(crate) scale: f32,
    pub(crate) rotation: f32,
}

impl BoxTransform {
    const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    pub fn new(rect: [f32; 4], style: &ComputedStyle) -> Self {
        Self::of(rect, style.transforms(), style.transform_origin())
    }

    pub(crate) fn of(rect: [f32; 4], transforms: &[Transform], origin: [f32; 2]) -> Self {
        let [x, y, w, h] = rect;
        let matrix = transforms.iter().fold(Self::IDENTITY, |m, transform| {
            let next = match *transform {
                Transform::Translate(tx, ty) => [1.0, 0.0, 0.0, 1.0, tx.resolve(w).unwrap_or(0.0), ty.resolve(h).unwrap_or(0.0)],
                Transform::Scale(sx, sy) => [sx, 0.0, 0.0, sy, 0.0, 0.0],
                Transform::Rotate(r) => {
                    let (sin, cos) = r.sin_cos();
                    [cos, sin, -sin, cos, 0.0, 0.0]
                }
                Transform::Skew(ax, ay) => [1.0, ay.tan(), ax.tan(), 1.0, 0.0, 0.0],
                Transform::Matrix(matrix) => matrix,
            };
            multiply(m, next)
        });
        Self {
            pivot: [x + w * origin[0], y + h * origin[1]],
            matrix: if matrix.iter().all(|v| v.is_finite()) { matrix } else { Self::IDENTITY },
        }
    }

    /// The transform as translate, rotate and uniform scale, when it is exactly that. Rune
    /// draws these crisply without an offscreen layer.
    pub(crate) fn similarity(&self) -> Option<Similarity> {
        let [a, b, c, d, e, f] = self.matrix;
        let scale = a.hypot(b);
        let close = |p: f32, q: f32| (p - q).abs() <= 1e-5 * scale.max(1.0);
        (scale > 1e-6 && close(a, d) && close(b, -c)).then(|| Similarity { offset: [e, f], scale, rotation: b.atan2(a) })
    }

    /// Applies this transform to a rune element.
    pub(crate) fn apply(&self, e: El, origin: [f32; 2]) -> El {
        let e = match self.similarity() {
            Some(s) => e.scale(s.scale).rotate(s.rotation).offset(s.offset[0], s.offset[1]),
            None => e.transform_matrix(self.matrix),
        };
        e.origin(origin[0], origin[1])
    }

    pub fn project(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [px, py] = self.pivot;
        let [a, b, c, d, e, f] = self.matrix;
        let (x, y) = (x - px, y - py);
        [px + a * x + c * y + e, py + b * x + d * y + f]
    }

    pub fn bounds(&self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        let [p, q, r, s] = [[x, y], [x + w, y], [x, y + h], [x + w, y + h]].map(|point| self.project(point));
        let left = p[0].min(q[0]).min(r[0]).min(s[0]);
        let top = p[1].min(q[1]).min(r[1]).min(s[1]);
        let right = p[0].max(q[0]).max(r[0]).max(s[0]);
        let bottom = p[1].max(q[1]).max(r[1]).max(s[1]);
        [left, top, right - left, bottom - top]
    }

    pub fn unproject(&self, [x, y]: [f32; 2]) -> Option<[f32; 2]> {
        let [px, py] = self.pivot;
        let [a, b, c, d, e, f] = self.matrix;
        let det = a * d - b * c;
        if det.abs() <= f32::EPSILON { return None; }
        let (x, y) = (x - px - e, y - py - f);
        Some([px + (d * x - c * y) / det, py + (a * y - b * x) / det])
    }
}

/// `m · n`: `n` applies first, as in a CSS transform list.
fn multiply(m: [f32; 6], n: [f32; 6]) -> [f32; 6] {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

pub struct Paint<'a> {
    pub layout: &'a Layout,
    pub styled: &'a StyledTree,
    pub doc: &'a Document,
    /// Pixels for shaders, by node ID.
    pub media: &'a dyn Media,
    pub images: &'a crate::Images,
    /// A subtree drawn separately by the editor during a drag.
    pub skip: Option<&'a str>,
}

/// The current frame of a box with dedicated rendering.
pub trait Media {
    fn frame(&self, node: &str) -> Option<rune::Pixels>;
}

/// No media: shader boxes draw as their CSS alone.
pub struct NoMedia;

impl Media for NoMedia {
    fn frame(&self, _: &str) -> Option<rune::Pixels> {
        None
    }
}

fn radius(l: Length, w: f32, h: f32) -> f32 {
    l.resolve(w.min(h)).unwrap_or(0.0).max(0.0).min(w.min(h) / 2.0)
}

pub(crate) fn corners(s: &ComputedStyle, w: f32, h: f32) -> [f32; 4] {
    s.radius.map(|r| radius(r, w, h))
}

/// Stops resolved to 0..=1 along a gradient line `line` points long.
pub(crate) fn gradient_stops(list: &[Stop], current: sheet_css::Rgba, line: f32) -> Vec<(f32, sheet_css::Rgba)> {
    let n = list.len();
    if n == 0 {
        return Vec::new();
    }
    let mut at: Vec<Option<f32>> = list.iter().map(|s| s.at.map(|a| a.resolve(line))).collect();
    if at[0].is_none() {
        at[0] = Some(0.0);
    }
    if at[n - 1].is_none() {
        at[n - 1] = Some(1.0);
    }
    // Spread unpositioned stops evenly between their positioned neighbours.
    let mut i = 0;
    while i < n {
        if at[i].is_some() {
            i += 1;
            continue;
        }
        let start = i - 1;
        let mut end = i;
        while at[end].is_none() {
            end += 1;
        }
        let (a, b) = (at[start].unwrap_or(0.0), at[end].unwrap_or(1.0));
        for (k, slot) in at.iter_mut().enumerate().take(end).skip(i) {
            *slot = Some(a + (b - a) * (k - start) as f32 / (end - start) as f32);
        }
        i = end;
    }
    let mut last = 0.0f32;
    list.iter()
        .zip(at)
        .take(16)
        .map(|(s, t)| {
            let t = t.unwrap_or(0.0).clamp(0.0, 1.0).max(last);
            last = t;
            (t, s.color.resolve(current))
        })
        .collect()
}

fn stops(list: &[Stop], current: sheet_css::Rgba, line: f32) -> Vec<(f32, Color)> {
    gradient_stops(list, current, line).into_iter().map(|(at, rgba)| (at, color(rgba))).collect()
}

fn background_layer(img: &Image, s: &ComputedStyle, w: f32, h: f32, size: Option<&String>, images: &crate::Images) -> Option<El> {
    let base = el().absolute(0.0, 0.0).size(w, h).corners(corners(s, w, h));
    // A layer tiled by `background-size` (grid paper, dots) repeats its first tile.
    let tile = size.and_then(|sz| {
        let parts: Vec<f32> = sz.split_whitespace().filter_map(|p| p.trim_end_matches("px").parse().ok()).collect();
        match parts.as_slice() {
            [a] => Some((*a, *a)),
            [a, b] => Some((*a, *b)),
            _ => None,
        }
    });
    match img {
        Image::Linear { angle, stops: st, .. } => {
            // The gradient line: as long as the box's projection onto the angle.
            let line = |bw: f32, bh: f32| (bw * angle.sin()).abs() + (bh * angle.cos()).abs();
            match tile {
                Some((tw, th)) if tw >= 2.0 && th >= 2.0 && (w / tw) * (h / th) <= 4_000.0 => {
                    let st = stops(st, s.color, line(tw, th));
                    if st.is_empty() {
                        return None;
                    }
                    let mut layer = base.clip_corners(corners(s, w, h));
                    let (cols, rows) = ((w / tw).ceil() as i32, (h / th).ceil() as i32);
                    for r in 0..rows {
                        for c in 0..cols {
                            layer = layer.child(el().absolute(c as f32 * tw, r as f32 * th).size(tw, th).linear_gradient(*angle, &st));
                        }
                    }
                    Some(layer)
                }
                _ => {
                    let st = stops(st, s.color, line(w, h));
                    if st.is_empty() { None } else { Some(base.linear_gradient(*angle, st)) }
                }
            }
        }
        Image::Radial { center, circle, stops: st } => {
            // `farthest-corner`, as CSS defaults.
            let (cx, cy) = (center[0] * w, center[1] * h);
            let fx = cx.max(w - cx);
            let fy = cy.max(h - cy);
            let r: [f32; 2] = if *circle {
                let d = (fx * fx + fy * fy).sqrt();
                [d, d]
            } else {
                [fx * std::f32::consts::SQRT_2, fy * std::f32::consts::SQRT_2]
            };
            let st = stops(st, s.color, r[0]);
            if st.is_empty() {
                return None;
            }
            Some(base.radial_gradient(*center, r, st))
        }
        Image::Conic { from, center, stops: st } => {
            let st = stops(st, s.color, 0.0);
            if st.is_empty() { None } else { Some(base.conic_gradient(*center, *from, st)) }
        }
        Image::Url(src) => {
            let (px, natural) = images.get(src)?;
            let layer = base.clip_corners(corners(s, w, h));
            Some(match size.map(|z| z.trim()) {
                Some("cover") => layer.child(el().size(w, h).pixels_fit(&px, rune::SurfaceFit::Fill)),
                Some("contain") => layer.child(el().size(w, h).pixels_fit(&px, rune::SurfaceFit::Fit)),
                _ => match tile {
                    Some((tw, th)) => layer.pixels_wrap(&px, [0.0, 0.0, tw, th], rune::PixelsWrap::Repeat),
                    // `auto`: the image at its own size, repeated, as CSS draws it.
                    None => layer.pixels_wrap(&px, [0.0, 0.0, natural.0, natural.1], rune::PixelsWrap::Repeat),
                },
            })
        }
    }
}

/// Where an image of `natural` size lands in a `w`×`h` box under `object-fit`.
pub(crate) fn fitted(fit: sheet_css::style::ObjectFit, natural: (f32, f32), w: f32, h: f32) -> [f32; 4] {
    use sheet_css::style::ObjectFit;
    let (nw, nh) = (natural.0.max(1.0), natural.1.max(1.0));
    let k = match fit {
        ObjectFit::Fill => return [0.0, 0.0, w, h],
        ObjectFit::Contain => (w / nw).min(h / nh),
        ObjectFit::Cover => (w / nw).max(h / nh),
        ObjectFit::None => 1.0,
        ObjectFit::ScaleDown => (w / nw).min(h / nh).min(1.0),
    };
    let (dw, dh) = (nw * k, nh * k);
    [(w - dw) / 2.0, (h - dh) / 2.0, dw, dh]
}

#[derive(Clone, Copy)]
enum SvgPaint {
    None,
    Solid(ColorValue),
    PaintServer(Option<ColorValue>),
}

impl SvgPaint {
    fn from_value(value: Option<&String>, inherited: Self) -> Self {
        match value.map(|v| v.trim()) {
            None | Some("inherit" | "unset" | "revert") => inherited,
            Some("none") => Self::None,
            Some(v) if v.starts_with("url(") => {
                let fallback = v.rsplit_once(')').map(|(_, fallback)| fallback.trim()).unwrap_or("");
                let paint = if fallback.is_empty() { inherited.color() } else { parse_color(fallback) };
                Self::PaintServer(paint)
            }
            Some(v) => parse_color(v).map_or(inherited, Self::Solid),
        }
    }

    fn color(self) -> Option<ColorValue> {
        match self {
            Self::None => None,
            Self::Solid(color) => Some(color),
            Self::PaintServer(fallback) => fallback,
        }
    }

    fn rgba(self, current: sheet_css::Rgba) -> Option<sheet_css::Rgba> {
        self.color().map(|color| color.resolve(current))
    }
}

fn svg_alpha(value: Option<&String>) -> Option<f32> {
    let value = value?.trim();
    let (value, scale) = value.strip_suffix('%').map_or((value, 1.0), |v| (v, 100.0));
    value.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| (v / scale).clamp(0.0, 1.0))
}

fn num(v: Option<&String>) -> f32 {
    v.and_then(|x| x.trim().trim_end_matches("px").parse().ok()).unwrap_or(0.0)
}

#[derive(Clone, Copy)]
struct SvgInherit {
    fill: SvgPaint,
    stroke: SvgPaint,
    fill_alpha: f32,
    stroke_alpha: f32,
    width: f32,
    opacity: f32,
    round: bool,
}

/// An SVG basic shape (`path`, `rect`, `circle`, `ellipse`, `line`, `polyline`, `polygon`) as
/// path data, its attributes read through `a`.
pub fn shape_d<'v>(tag: &str, a: &dyn Fn(&str) -> Option<&'v String>) -> Option<String> {
    match tag {
        "path" => a("d").cloned(),
        "rect" => {
            let (x, y, w, h) = (num(a("x")), num(a("y")), num(a("width")), num(a("height")));
            let r = num(a("rx")).max(num(a("ry")));
            if r > 0.0 {
                let r = r.min(w / 2.0).min(h / 2.0);
                Some(format!("M{} {}h{}a{r} {r} 0 0 1 {r} {r}v{}a{r} {r} 0 0 1 -{r} {r}h-{}a{r} {r} 0 0 1 -{r} -{r}v-{}a{r} {r} 0 0 1 {r} -{r}z", x + r, y, w - 2.0 * r, h - 2.0 * r, w - 2.0 * r, h - 2.0 * r))
            } else {
                Some(format!("M{x} {y}h{w}v{h}h-{w}z"))
            }
        }
        "circle" | "ellipse" => {
            let (cx, cy) = (num(a("cx")), num(a("cy")));
            let (rx, ry) = if tag == "circle" { (num(a("r")), num(a("r"))) } else { (num(a("rx")), num(a("ry"))) };
            Some(format!("M{} {cy}a{rx} {ry} 0 1 0 {} 0a{rx} {ry} 0 1 0 -{} 0z", cx - rx, 2.0 * rx, 2.0 * rx))
        }
        "line" => Some(format!("M{} {}L{} {}", num(a("x1")), num(a("y1")), num(a("x2")), num(a("y2")))),
        "polyline" | "polygon" => a("points").map(|pts| {
            let n: Vec<&str> = pts.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).collect();
            let mut d = String::new();
            for (k, pair) in n.chunks(2).enumerate() {
                if pair.len() == 2 {
                    d.push_str(&format!("{}{} {}", if k == 0 { "M" } else { "L" }, pair[0], pair[1]));
                }
            }
            if tag == "polygon" {
                d.push('z');
            }
            d
        }),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SvgPaintKind {
    Fill,
    Stroke,
}

impl SvgPaintKind {
    pub fn property(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Stroke => "stroke",
        }
    }
}

struct SvgPath<'a> {
    id: &'a str,
    data: String,
    fill: Option<sheet_css::Rgba>,
    stroke: Option<sheet_css::Rgba>,
    editable_fill: bool,
    editable_stroke: bool,
    width: f32,
    round: bool,
    opacity: f32,
    fill_alpha: f32,
    stroke_alpha: f32,
}

fn svg_paths<'a>(styled: &'a StyledTree, root: usize, visit: &mut impl FnMut(SvgPath<'a>)) {
    fn walk<'a>(styled: &'a StyledTree, i: usize, inh: SvgInherit, root: bool, visit: &mut impl FnMut(SvgPath<'a>)) {
        let node = &styled.nodes[i];
        let (Some(tag), Some(id)) = (node.tag(), node.node_id()) else { return };
        if matches!(tag, "defs" | "symbol" | "clippath" | "mask" | "pattern" | "marker" | "filter") || node.style.display == sheet_css::style::Display::None {
            return;
        }
        let a = |k: &str| node.attributes.get(k);
        let here = SvgInherit {
            fill: SvgPaint::from_value(a("fill"), inh.fill),
            stroke: SvgPaint::from_value(a("stroke"), inh.stroke),
            fill_alpha: svg_alpha(a("fill-opacity")).unwrap_or(inh.fill_alpha),
            stroke_alpha: svg_alpha(a("stroke-opacity")).unwrap_or(inh.stroke_alpha),
            width: a("stroke-width").and_then(|w| w.trim_end_matches("px").parse().ok()).unwrap_or(inh.width),
            // The outer layout box applies the SVG root opacity.
            opacity: if root { 1.0 } else { inh.opacity * node.style.opacity },
            round: a("stroke-linecap").map(|c| c == "round").unwrap_or(inh.round),
        };
        if node.style.visible && let Some(data) = shape_d(tag, &a) {
            let can_fill = tag != "line";
            visit(SvgPath {
                id, data, width: here.width, round: here.round, opacity: here.opacity,
                fill: here.fill.rgba(node.style.color).filter(|_| can_fill),
                stroke: here.stroke.rgba(node.style.color).filter(|_| here.width > 0.0),
                editable_fill: can_fill && !matches!(here.fill, SvgPaint::PaintServer(_)),
                editable_stroke: here.width > 0.0 && !matches!(here.stroke, SvgPaint::PaintServer(_)),
                fill_alpha: here.fill_alpha, stroke_alpha: here.stroke_alpha,
            });
        }
        for &child in &node.children {
            walk(styled, child, here, false, visit);
        }
    }
    walk(styled, root, SvgInherit {
        fill: SvgPaint::Solid(ColorValue::Rgba(sheet_css::Rgba::BLACK)), stroke: SvgPaint::None,
        fill_alpha: 1.0, stroke_alpha: 1.0, width: 1.0, opacity: 1.0, round: false,
    }, true, visit);
}

/// Paint on drawable SVG shapes, including inherited colours and resolved currentColor.
/// Empty paints are included so the inspector can add them back to a shape.
pub fn svg_paints(styled: &StyledTree, id: &str) -> Vec<(String, SvgPaintKind, Option<sheet_css::Rgba>)> {
    let mut paints = Vec::new();
    if let Some(&root) = styled.by_id.get(id) {
        svg_paths(styled, root, &mut |p| {
            if p.editable_fill {
                paints.push((p.id.to_owned(), SvgPaintKind::Fill, p.fill));
            }
            if p.editable_stroke {
                paints.push((p.id.to_owned(), SvgPaintKind::Stroke, p.stroke));
            }
        });
    }
    paints
}

fn svg(p: &Paint<'_>, b: &LaidBox) -> El {
    let node = &p.styled.nodes[b.styled];
    let (w, h) = (b.rect[2], b.rect[3]);
    let vb: Vec<f32> = node
        .attributes
        .get("viewBox")
        .map(|v| v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.parse().ok()).collect())
        .unwrap_or_default();
    let (vw, vh) = if vb.len() == 4 && vb[2] > 0.0 && vb[3] > 0.0 { (vb[2], vb[3]) } else { (w.max(1.0), h.max(1.0)) };
    let mut geometry = Vec::new();
    svg_paths(p.styled, b.styled, &mut |path| geometry.push(path));
    let paths = |ink: Option<Color>| {
        let mut shape = Shape::new().view_box(vw, vh);
        for path in &geometry {
            let tint = |paint: sheet_css::Rgba, alpha: f32| match ink {
                Some(ink) => ink.alpha(paint.a * alpha * path.opacity),
                None => color(paint.with_alpha(paint.a * alpha * path.opacity)),
            };
            if let Some(fill) = path.fill {
                shape = shape.fill_svg(&path.data, tint(fill, path.fill_alpha));
            }
            if let Some(stroke) = path.stroke {
                let cap = if path.round { LineCap::Round } else { LineCap::Butt };
                shape = shape.stroke_svg(&path.data, path.width, cap, tint(stroke, path.stroke_alpha));
            }
        }
        shape
    };
    let mut svg = el().size(w, h);
    for shadow in node.style.drop_shadows().iter().rev() {
        let ink = color(shadow.color.resolve(node.style.color));
        svg = svg.child(el().absolute(shadow.x, shadow.y).size(w, h).shape(paths(Some(ink))).layer_opacity(ink.a).blur(shadow.blur));
    }
    svg.child(el().absolute(0.0, 0.0).size(w, h).shape(paths(None)))
}

fn text_el(run: &TextRun, w: f32, h: f32, tint: Option<Color>) -> El {
    let mut sp = spans(run);
    if run.underline {
        let mut s = rune::text::Span::new(0, run.text.len());
        s.underline = Some(color(run.base.color));
        sp.push(s);
    }
    if let Some(tint) = tint {
        for span in &mut sp {
            span.color = span.color.map(|color| tint.alpha(tint.a * color.a));
            span.underline = span.underline.map(|color| tint.alpha(tint.a * color.a));
        }
    }
    let ink = tint.map_or_else(|| color(run.base.color), |tint| tint.alpha(tint.a * run.base.color.a));
    let mut t = rich(run.text.clone(), sp).font(style(run)).color(ink).w(w + 0.5).h(h).span_boxes(span_boxes(run, tint.is_none()));
    t = match run.align {
        TextAlign::Center => t.align(Align::Center),
        TextAlign::End => t.align(Align::End),
        TextAlign::Justify => t.justify(),
        TextAlign::Start => t,
    };
    if !run.wrap {
        t = t.truncate();
    } else if let Some(n) = run.line_clamp {
        t = t.max_lines(n as usize);
    }
    if tint.is_none() {
        let rings = crate::text_host::nested_borders(run, w + 0.5);
        if !rings.is_empty() {
            let mut text = el().size(w + 0.5, h).child(t.absolute(0.0, 0.0));
            for ([x, y, w, h], radius, ink, stroke) in rings {
                text = text.child(el().absolute(x, y).size(w, h).corners(radius).border(stroke, ink));
            }
            return text;
        }
    }
    t
}

/// Paint order among siblings: in-flow boxes, then positioned ones by `z-index`.
pub fn in_paint_order<'a>(layout: &Layout, styled: &StyledTree, kids: &'a [usize]) -> Cow<'a, [usize]> {
    let layer = |&i: &usize| {
        let b = &layout.boxes[i];
        let style = &styled.nodes[b.styled].style;
        if b.anonymous || style.position == Position::Static {
            0
        } else {
            style.z_index.map_or(1, |z| if z < 0 { -1 } else { i64::from(z) + 1 })
        }
    };
    // Hit testing takes this path for every pointer move. Most sibling lists
    // are already in paint order, especially text runs and in-flow children.
    if kids.len() < 2 || kids.iter().map(layer).is_sorted() {
        return Cow::Borrowed(kids);
    }
    let mut sorted = kids.to_vec();
    sorted.sort_by_key(layer);
    Cow::Owned(sorted)
}

impl Paint<'_> {
    /// True when box `i` and its entire visual subtree (including overflow-visible
    /// children, shadows, blurs, transforms, and device bezels) lie outside the bounds.
    pub fn clipped_outside(&self, i: usize, [left, top, right, bottom]: [f32; 4]) -> bool {
        let b = &self.layout.boxes[i];
        let [mut x0, mut y0, mut x1, mut y1] = b.paint_bounds;
        if !b.anonymous {
            let node = &self.styled.nodes[b.styled];
            if let Some(device) = node.node_id().and_then(|id| self.doc.nodes.get(id)).and_then(sheet_model::frames::DeviceFrame::of) {
                let pad = (device.outset * device.scale(b.rect[2].into(), b.rect[3].into())) as f32 + 64.0;
                x0 -= pad;
                y0 -= pad;
                x1 += pad;
                y1 += pad;
            }
        }
        x1 < left || y1 < top || x0 > right || y0 > bottom
    }

    pub fn boxed(&self, i: usize, parent: [f32; 2], live: &dyn Fn(&str) -> Option<El>) -> Option<El> {
        self.boxed_with(i, parent, live, &|_, _, _, content| content)
    }

    /// Lets the editor wrap a painted design box before applying its transform and live offset.
    pub fn boxed_with(
        &self, i: usize, parent: [f32; 2], live: &dyn Fn(&str) -> Option<El>,
        wrap: &impl Fn(&str, [f32; 4], bool, El) -> El,
    ) -> Option<El> {
        let b = &self.layout.boxes[i];
        let node = &self.styled.nodes[b.styled];
        if !b.anonymous && self.skip.is_some_and(|id| node.node_id() == Some(id)) {
            return None;
        }
        let s = &node.style;
        let clips = s.overflow_x != sheet_css::style::Overflow::Visible
            || s.overflow_y != sheet_css::style::Overflow::Visible;
        let [x, y, w, h] = b.rect;
        // Layout has already resolved inline formatting. A plain paragraph needs one
        // Rune text element after its anonymous run has been positioned.
        if b.anonymous && s.text_shadows().is_empty() && let Content::Text(run) = &b.content {
            return Some(text_el(run, w, h, None).absolute(x - parent[0], y - parent[1]));
        }
        let media = if b.anonymous { None } else { node.node_id().and_then(|id| self.media.frame(id)) };
        if let [only] = b.children.as_slice()
            && !b.anonymous && matches!(b.content, Content::Box)
            && let child = &self.layout.boxes[*only]
            && child.anonymous && child.styled == b.styled
            && let Content::Text(run) = &child.content
            && let Some(id) = node.node_id()
            && media.is_none() && !clips && s.visible && s.opacity == 1.0
            && !s.background_color.is_visible()
            && s.effects.as_deref().is_none_or(|fx| {
                fx.background_images.is_empty()
                    && fx.transforms.is_empty()
                    && fx.shadows.is_empty()
                    && fx.drop_shadows.is_empty()
                    && fx.text_shadows.is_empty()
                    && fx.brightness == 1.0
                    && fx.filter_blur == 0.0
                    && fx.backdrop_blur == 0.0
            })
            && [s.border.top, s.border.right, s.border.bottom, s.border.left].iter().all(|side| side.used_width() == 0.0)
            && self.doc.nodes.get(id).and_then(sheet_model::frames::DeviceFrame::of).is_none()
        {
            let [tx, ty, tw, th] = child.rect;
            let text = text_el(run, tw, th, None).key(id.to_owned()).absolute(tx - parent[0], ty - parent[1]);
            let text = wrap(id, [x - parent[0], y - parent[1], w, h], false, text);
            return Some(match live(id) {
                Some(wrapper) => wrapper.child(text),
                None => text,
            });
        }
        let mut e = el().absolute(x - parent[0], y - parent[1]).size(w.max(0.0), h.max(0.0));
        if !b.anonymous
            && let Some(id) = node.node_id()
        {
            e = e.key(id.to_owned());
        }
        match &b.content {
            Content::Text(run) => {
                for shadow in s.text_shadows().iter().rev() {
                    let ink = color(shadow.color.resolve(run.base.color));
                    let text = text_el(run, w, h, Some(ink));
                    e = e.child(el().absolute(shadow.x, shadow.y).size(w, h).blur(shadow.blur).child(text));
                }
                return Some(e.child(text_el(run, w, h, None).absolute(0.0, 0.0)));
            }
            _ if b.anonymous => {}
            _ => {
                if !s.visible || s.opacity <= 0.001 {
                    return None;
                }
                let radii = corners(s, w, h);
                if radii.iter().any(|r| *r > 0.0) {
                    e = e.corners(radii);
                }
                if s.background_color.is_visible() {
                    e = e.fill(color(s.background_color));
                }
                let widths = [s.border.top.used_width(), s.border.right.used_width(), s.border.bottom.used_width(), s.border.left.used_width()];
                if widths.iter().any(|w| *w > 0.0) {
                    let sides = [s.border.top, s.border.right, s.border.bottom, s.border.left];
                    let shown = sides.iter().find(|b| b.used_width() > 0.0 && b.color.is_visible());
                    if let Some(side) = shown {
                        e = e.border_sides(widths, color(side.color));
                        if matches!(side.style, BorderStyle::Dashed | BorderStyle::Dotted) {
                            let d = side.width.max(1.0);
                            e = if side.style == BorderStyle::Dotted { e.border_dash(d, d) } else { e.border_dash(d * 3.0, d * 3.0) };
                        }
                    }
                }
                if let Some(fx) = s.effects.as_deref() {
                    for sh in &fx.shadows {
                        e = e.box_shadow(Shadow { x: sh.x, y: sh.y, blur: sh.blur, spread: sh.spread, color: color(sh.color.resolve(s.color)), inset: sh.inset });
                    }
                }
                if s.opacity < 0.999 {
                    e = if b.children.is_empty() && !matches!(b.content, Content::Svg) { e.opacity(s.opacity) } else { e.layer_opacity(s.opacity) };
                }
                if let Some(fx) = s.effects.as_deref() {
                    if fx.filter_blur > 0.0 {
                        e = e.blur(fx.filter_blur);
                    }
                    if (fx.brightness - 1.0).abs() > 0.001 {
                        e = e.brightness(fx.brightness);
                    }
                    if fx.backdrop_blur > 0.0 {
                        e = e.backdrop_blur(fx.backdrop_blur);
                    }
                }
                if clips {
                    e = e.clip_corners(radii);
                }
                if let Some(fx) = s.effects.as_deref() {
                    for (k, img) in fx.background_images.iter().enumerate().rev() {
                        if let Some(layer) = background_layer(img, s, w, h, fx.background_size.get(k), self.images) {
                            e = e.child(layer);
                        }
                    }
                }
            }
        }
        if let Some(px) = media {
            e = e.child(el().absolute(0.0, 0.0).size(w, h).clip_corners(corners(s, w, h)).child(el().size(w, h).pixels_fit(&px, rune::SurfaceFit::Fill)));
        }
        match &b.content {
            Content::Svg => {
                e = e.child(svg(self, b).absolute(0.0, 0.0));
            }
            Content::Image { src } => {
                let frame = el().absolute(0.0, 0.0).size(w, h).clip_corners(corners(s, w, h));
                e = e.child(match self.images.get(src) {
                    Some((px, natural)) => {
                        let [x, y, dw, dh] = fitted(s.object_fit, natural, w, h);
                        frame.child(el().absolute(x, y).size(dw, dh).pixels(&px))
                    }
                    // Loading, or broken: a quiet box the image's size, as a browser leaves.
                    None => frame.fill(Color::BLACK.alpha(0.06)),
                });
            }
            Content::Field(run) => {
                let pl = s.padding.left.fixed().unwrap_or(0.0) + s.border.left.used_width();
                let pt = s.padding.top.fixed().unwrap_or(0.0) + s.border.top.used_width();
                let pr = s.padding.right.fixed().unwrap_or(0.0) + s.border.right.used_width();
                let inner_w = (w - pl - pr).max(0.0);
                let line = run.base.line_height;
                let top = if run.wrap { pt } else { ((h - line) / 2.0).max(0.0) };
                e = e.child(text_el(run, inner_w, line, None).absolute(pl, top));
            }
            _ => {}
        }
        for &c in in_paint_order(self.layout, self.styled, &b.children).iter() {
            if let Some(child) = self.boxed_with(c, [x, y], live, wrap) {
                e = e.child(child);
            }
        }
        if !b.anonymous {
            if let Some(id) = node.node_id() {
                e = wrap(id, [x - parent[0], y - parent[1], w, h], clips, e);
            }
            if !s.transforms().is_empty() {
                e = BoxTransform::new(b.rect, s).apply(e, s.transform_origin());
            }
            if let Some(wrapper) = node.node_id().and_then(live) {
                // The box being dragged rides a live offset so a move redraws nothing else.
                e = wrapper.child(e);
            }
        }
        Some(e)
    }

    /// The page's top-level boxes in paint order, for drawing each one on its own (and
    /// rebuilding only the ones that changed).
    pub fn roots(&self) -> Cow<'_, [usize]> {
        self.layout.boxes.first().map(|root| in_paint_order(self.layout, self.styled, &root.children)).unwrap_or_default()
    }

    /// The whole page as one element of the page's laid-out size.
    pub fn world(&self, background: Option<Color>, live: &dyn Fn(&str) -> Option<El>) -> El {
        self.world_in(background, live, None)
    }

    /// An export sees the same paint order, including any overlapping frames.
    /// Skip only clipped roots which cannot contribute to the crop.
    pub(crate) fn world_in(&self, background: Option<Color>, live: &dyn Fn(&str) -> Option<El>, bounds: Option<[f32; 4]>) -> El {
        let Some(root) = self.layout.boxes.first() else { return el() };
        let mut world = el().size(self.layout.size.0, self.layout.size.1);
        if let Some(bg) = background {
            world = world.fill(bg);
        }
        for &c in in_paint_order(self.layout, self.styled, &root.children).iter() {
            if bounds.is_some_and(|area| self.clipped_outside(c, area)) {
                continue;
            }
            if let Some(child) = self.boxed(c, [0.0, 0.0], live) {
                world = world.child(child);
            }
        }
        world
    }
}

/// The bounds of everything drawn, for fitting the view and for thumbnails.
pub fn content_bounds(layout: &Layout) -> Option<[f32; 4]> {
    content_bounds_in(layout, 0)
}

/// The union of this box's laid-out children, in page coordinates.
pub fn content_bounds_in(layout: &Layout, root: usize) -> Option<[f32; 4]> {
    let root = layout.boxes.get(root)?;
    let mut out: Option<[f32; 4]> = None;
    for &c in &root.children {
        let r = layout.boxes[c].rect;
        if r[2] <= 0.0 || r[3] <= 0.0 {
            continue;
        }
        out = Some(match out {
            None => r,
            Some(o) => {
                let x0 = o[0].min(r[0]);
                let y0 = o[1].min(r[1]);
                let x1 = (o[0] + o[2]).max(r[0] + r[2]);
                let y1 = (o[1] + o[3]).max(r[1] + r[3]);
                [x0, y0, x1 - x0, y1 - y0]
            }
        });
    }
    out
}
/// An icon drawn from its shapes in a 24-unit view box at `size` points, stroked (and filled
/// where a shape asks) in `ink`, for the Icons panel's grid.
pub fn icon_el(shapes: &[(String, std::collections::BTreeMap<String, String>)], size: f32, stroke: f32, ink: Color) -> El {
    icon_el_in(shapes, (24.0, 24.0), size, stroke, ink)
}

/// `icon_el` for shapes drawn in a `view_box` other than 24 × 24 (icons made from SVG).
pub fn icon_el_in(shapes: &[(String, std::collections::BTreeMap<String, String>)], view_box: (f32, f32), size: f32, stroke: f32, ink: Color) -> El {
    let mut shape = Shape::new().view_box(view_box.0.max(1.0), view_box.1.max(1.0));
    for (tag, attrs) in shapes {
        let Some(d) = shape_d(tag, &|k| attrs.get(k)) else { continue };
        let fill = attrs.get("fill").map(String::as_str);
        if fill.is_some_and(|f| f != "none") {
            shape = shape.fill_svg(&d, ink);
        }
        if attrs.get("stroke").map(String::as_str) != Some("none") && !matches!(fill, Some(f) if f != "none" && !attrs.contains_key("stroke")) {
            let w = attrs.get("stroke-width").and_then(|w| w.parse().ok()).unwrap_or(stroke);
            shape = shape.stroke_svg(&d, w, LineCap::Round, ink);
        }
    }
    el().size(size, size).shape(shape)
}
