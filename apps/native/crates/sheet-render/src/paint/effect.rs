//! CSS effects drawn around a box: where background and mask layers land, borders whose sides
//! differ, outlines, and the clip shapes, masks and color filters applied to a whole subtree.

use std::cell::RefCell;

use rune::{BlendMode, ColorMatrix, ElementShader, ShaderSpec};
use sheet_css::paint::{Blend, ClipRadius, ClipShape, ColorFilter, Mix};
use sheet_css::style::{BackgroundRepeat, Border, EffectsStyle};

use super::*;

/// Clip shapes and masks are drawn at up to this many pixels a side.
const MASK_SIDE: f32 = 2_048.0;

/// The first tile of a background or mask layer, and the axes it repeats on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Tiles {
    pub rect: [f32; 4],
    pub repeat: BackgroundRepeat,
}

/// How the layers of one property are sized, placed and repeated.
pub(super) struct Placement<'a> {
    pub size: &'a [String],
    pub position: &'a [[Length; 2]],
    pub repeat: &'a [BackgroundRepeat],
    /// Which CSS layer each picture is, where a `none` still counts as one.
    layers: &'a [usize],
}

impl<'a> Placement<'a> {
    pub fn background(fx: &'a EffectsStyle) -> Self {
        Self { size: &fx.background_size, position: &fx.background_position, repeat: &fx.background_repeat, layers: &fx.background_layers }
    }

    fn mask(fx: &'a EffectsStyle) -> Self {
        Self { size: &fx.mask_size, position: &fx.mask_position, repeat: &fx.mask_repeat, layers: &fx.mask_layers }
    }

    fn layer(&self, k: usize) -> usize {
        self.layers.get(k).copied().unwrap_or(k)
    }

    /// Where picture `k` lands in a `w`×`h` box. `natural` is a picture's own size.
    pub fn tiles(&self, k: usize, w: f32, h: f32, natural: Option<(f32, f32)>) -> Tiles {
        // CSS repeats a shorter list for the remaining layers.
        fn at<T>(list: &[T], k: usize) -> Option<&T> {
            if list.is_empty() { None } else { list.get(k % list.len()) }
        }
        let k = self.layer(k);
        let (tw, th) = match (at(self.size, k).map(|s| s.trim()), natural) {
            (Some(fit @ ("cover" | "contain")), Some((nw, nh))) => {
                let (x, y) = (w / nw.max(1.0), h / nh.max(1.0));
                let k = if fit == "cover" { x.max(y) } else { x.min(y) };
                (nw * k, nh * k)
            }
            (Some(size), natural) => tile_size(size, w, h, natural).unwrap_or(natural.unwrap_or((w, h))),
            (None, natural) => natural.unwrap_or((w, h)),
        };
        let [x, y] = at(self.position, k).copied().unwrap_or([Length::ZERO; 2]);
        let place = |l: Length, room: f32| l.resolve(room).unwrap_or(0.0);
        Tiles { rect: [place(x, w - tw), place(y, h - th), tw, th], repeat: at(self.repeat, k).copied().unwrap_or_default() }
    }
}

impl Tiles {
    /// The corners of every tile that shows in a `w`×`h` box.
    pub fn corners(&self, w: f32, h: f32) -> Vec<[f32; 2]> {
        let [x, y, tw, th] = self.rect;
        let axis = |start: f32, step: f32, whole: f32, repeat: bool| -> Vec<f32> {
            if !repeat {
                return vec![start];
            }
            if step < 0.5 {
                return Vec::new();
            }
            let mut at = start.rem_euclid(step);
            if at > 0.01 {
                at -= step;
            }
            let count = ((whole - at) / step - 0.001).ceil().max(0.0) as usize;
            (0..count.min(MAX_TILES)).map(|k| at + step * k as f32).collect()
        };
        let (across, down) = self.repeat.tiles();
        let columns = axis(x, tw, w, across);
        axis(y, th, h, down).into_iter().flat_map(|y| columns.iter().map(move |&x| [x, y])).collect()
    }
}

/// How long the dashes and gaps of a border are, as Chromium draws them.
pub(super) fn dash(border: &Border) -> Option<[f32; 2]> {
    let width = border.width.max(1.0);
    match border.style {
        BorderStyle::Dashed if width >= 3.0 => Some([width * 2.0, width]),
        BorderStyle::Dashed => Some([width * 3.0, width * 2.0]),
        BorderStyle::Dotted => Some([width; 2]),
        _ => None,
    }
}

/// Whether the sides need drawing one by one: colors or styles differ, or a line is doubled.
pub(super) fn split_border(sides: &[Border; 4]) -> bool {
    let mut seen = sides.iter().filter(|side| side.used_width() > 0.0 && side.color.is_visible());
    let Some(first) = seen.next() else { return false };
    let uneven = sides.iter().any(|side| side.used_width() != first.used_width());
    first.style == BorderStyle::Double || (uneven && dash(first).is_some())
        || seen.any(|side| side.color != first.color || side.style != first.style)
}

/// A border whose sides differ, over a `w`×`h` box.
pub(super) fn border_layers(sides: &[Border; 4], radii: [f32; 4], w: f32, h: f32) -> Vec<El> {
    let widths = sides.map(|side| side.used_width());
    let first = sides[0];
    if first.style == BorderStyle::Double && sides.iter().all(|side| *side == first) {
        let line = (first.width / 3.0).ceil();
        let inset = first.width - line;
        let inner = el().absolute(inset, inset).size((w - inset * 2.0).max(0.0), (h - inset * 2.0).max(0.0));
        return vec![
            el().absolute(0.0, 0.0).size(w, h).corners(radii).border(line, color(first.color)),
            inner.corners(radii.map(|r| (r - inset).max(0.0))).border(line, color(first.color)),
        ];
    }
    let rounded = radii.iter().any(|r| *r > 0.0);
    let [top, right, bottom, left] = widths;
    (0..4).filter(|&i| widths[i] > 0.0 && sides[i].color.is_visible()).map(|i| {
        let ink = color(sides[i].color);
        let base = el().absolute(0.0, 0.0).size(w, h);
        if rounded {
            let d = RoundSide::new(i, widths, radii, w, h).path(&sides[i]);
            return base.shape(Shape::new().view_box(w.max(1.0), h.max(1.0)).fill_svg(&d, ink));
        }
        // Across the side from its outer to its inner edge, meeting its neighbors on a diagonal.
        let point = |along: f32, depth: f32| match i {
            0 => [along, depth],
            1 => [w - depth, along],
            2 => [along, h - depth],
            _ => [depth, along],
        };
        let length = if i % 2 == 0 { w } else { h };
        let (before, after) = if i % 2 == 0 { (left, right) } else { (top, bottom) };
        let width = widths[i];
        let mut d = String::new();
        let mut quad = |points: [[f32; 2]; 4]| {
            for (k, [x, y]) in points.into_iter().enumerate() {
                d.push_str(&format!("{}{x} {y}", if k == 0 { "M" } else { "L" }));
            }
            d.push('Z');
        };
        match dash(&sides[i]) {
            Some([dash, gap]) => dashes(length, dash, gap, |from, to| {
                quad([point(from, 0.0), point(to, 0.0), point(to, width), point(from, width)]);
            }),
            None => {
                let mut band = |from: f32, to: f32| {
                    let edge = |depth: f32| (before * depth / width, length - after * depth / width);
                    let ((a, b), (c, e)) = (edge(from), edge(to));
                    quad([point(a, from), point(b, from), point(e, to), point(c, to)]);
                };
                if sides[i].style == BorderStyle::Double && width >= 3.0 {
                    band(0.0, width / 3.0);
                    band(width * 2.0 / 3.0, width);
                } else {
                    band(0.0, width);
                }
            }
        }
        base.shape(Shape::new().view_box(w.max(1.0), h.max(1.0)).fill_svg(&d, ink))
    }).collect()
}

/// One side of a rounded border, from the middle of one corner to the middle of the next.
struct RoundSide {
    /// Points on the outer and inner edge, and how far along the middle of the line they are.
    points: Vec<([f32; 2], [f32; 2], f32)>,
}

impl RoundSide {
    /// Side `i` of a `w`×`h` box: the top, right, bottom or left.
    fn new(i: usize, widths: [f32; 4], radii: [f32; 4], w: f32, h: f32) -> Self {
        /// How many straight pieces half a corner is drawn with.
        const PIECES: usize = 12;
        let width = widths[i];
        // The corners it runs between, going right or down, and the sides it meets there.
        let ([from, to], [before, after]) = [([0, 1], [3, 1]), ([1, 2], [0, 2]), ([3, 2], [3, 1]), ([0, 3], [0, 2])][i];
        let length = if i % 2 == 0 { w } else { h };
        let place = |[along, depth]: [f32; 2]| match i {
            0 => [along, depth],
            1 => [w - depth, along],
            2 => [along, h - depth],
            _ => [depth, along],
        };
        // Half a corner at the start of the side, from its middle to where the side is straight.
        let corner = |radius: f32, next: f32| {
            let inner = [radius - next, radius - width];
            let inner = if inner[0] > 0.0 && inner[1] > 0.0 { inner } else { [0.0; 2] };
            // Both edges are straight from here on, so what crosses the line stays square to it.
            let straight = radius.max(next + inner[0]).min(length / 2.0);
            let turn = (0..=PIECES).map(move |k| {
                let (sin, cos) = (std::f32::consts::FRAC_PI_4 * (1.0 - k as f32 / PIECES as f32)).sin_cos();
                (
                    [radius * (1.0 - sin), radius * (1.0 - cos)],
                    [next + inner[0] * (1.0 - sin), width + inner[1] * (1.0 - cos)],
                )
            });
            turn.chain([([straight, 0.0], [straight, width])])
        };
        let flip = |[along, depth]: [f32; 2]| [length - along, depth];
        let edges = corner(radii[from], widths[before]).chain(corner(radii[to], widths[after]).rev().map(|(outer, inner)| (flip(outer), flip(inner))));
        let mut points: Vec<([f32; 2], [f32; 2], f32)> = Vec::with_capacity(PIECES * 2 + 4);
        for (outer, inner) in edges {
            let middle = |(a, b): ([f32; 2], [f32; 2])| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            let (outer, inner) = (place(outer), place(inner));
            let at = points.last().map_or(0.0, |&(a, b, at)| {
                let ([x0, y0], [x1, y1]) = (middle((a, b)), middle((outer, inner)));
                at + (x1 - x0).hypot(y1 - y0)
            });
            points.push((outer, inner, at));
        }
        Self { points }
    }

    /// The part between two distances along the side and two depths, from 0 outside to 1 inside.
    fn strip(&self, [start, end]: [f32; 2], [top, bottom]: [f32; 2], d: &mut String) {
        use std::fmt::Write;
        let mix = |a: [f32; 2], b: [f32; 2], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        let cut = |at: f32| self.points.windows(2).find(|pair| at <= pair[1].2).or(self.points.windows(2).last()).map(|pair| {
            let ((a, b, from), (c, e, to)) = (pair[0], pair[1]);
            let t = ((at - from) / (to - from).max(f32::EPSILON)).clamp(0.0, 1.0);
            (mix(a, c, t), mix(b, e, t))
        });
        let between = self.points.iter().filter(|(.., at)| *at > start && *at < end).map(|&(outer, inner, _)| (outer, inner));
        let edges: Vec<_> = cut(start).into_iter().chain(between).chain(cut(end)).collect();
        let outline = edges.iter().map(|&(outer, inner)| mix(outer, inner, top)).chain(edges.iter().rev().map(|&(outer, inner)| mix(outer, inner, bottom)));
        for (k, [x, y]) in outline.enumerate() {
            let _ = write!(d, "{}{x} {y}", if k == 0 { "M" } else { "L" });
        }
        d.push('Z');
    }

    fn path(&self, side: &Border) -> String {
        let length = self.points.last().map_or(0.0, |(.., at)| *at);
        let mut d = String::new();
        match dash(side) {
            Some([dash, gap]) => dashes(length, dash, gap, |from, to| self.strip([from, to], [0.0, 1.0], &mut d)),
            None if side.style == BorderStyle::Double && side.width >= 3.0 => {
                self.strip([0.0, length], [0.0, 1.0 / 3.0], &mut d);
                self.strip([0.0, length], [2.0 / 3.0, 1.0], &mut d);
            }
            None => self.strip([0.0, length], [0.0, 1.0], &mut d),
        }
        d
    }
}

/// Where the dashes of a line go: a whole number of them, starting and ending with one.
fn dashes(length: f32, dash: f32, gap: f32, mut draw: impl FnMut(f32, f32)) {
    let count = ((length + gap) / (dash + gap)).round().max(1.0);
    let gap = if count > 1.0 { (length - dash * count) / (count - 1.0) } else { 0.0 };
    for k in 0..count.min(4_000.0) as usize {
        let at = k as f32 * (dash + gap);
        draw(at, at + dash);
    }
}

/// The outline as a ring outside the box: `Err` for one Rune draws itself.
pub(super) fn outline(fx: &EffectsStyle, radii: [f32; 4], w: f32, h: f32) -> Option<Result<El, (f32, f32, Color)>> {
    let line = fx.outline;
    if line.used_width() <= 0.0 || !line.color.is_visible() {
        return None;
    }
    let ink = color(line.color);
    if matches!(line.style, BorderStyle::Solid) {
        return Some(Err((line.width, fx.outline_offset, ink)));
    }
    let out = fx.outline_offset + line.width;
    let radii = radii.map(|r| if r > 0.0 { (r + out).max(0.0) } else { 0.0 });
    let ring = el().absolute(-out, -out).size((w + out * 2.0).max(0.0), (h + out * 2.0).max(0.0));
    Some(Ok(match dash(&line) {
        Some([on, off]) => ring.corners(radii).border(line.width, ink).border_dash(on, off),
        None => {
            let ring_size = [w + out * 2.0, h + out * 2.0];
            border_layers(&[line; 4], radii, ring_size[0], ring_size[1]).into_iter().fold(ring, El::child)
        }
    }))
}

pub(super) fn blend_mode(blend: Blend) -> BlendMode {
    match blend {
        // Its parent mixes it with what is behind it.
        Blend::Normal | Blend::Mixed(_) => BlendMode::Normal,
        Blend::Multiply => BlendMode::Multiply,
        Blend::Screen => BlendMode::Screen,
        Blend::PlusLighter => BlendMode::PlusLighter,
    }
}

/// The right half of a subtree, mixed with its left half by the CSS compositing formulas.
const MIX: &str = r#"
fn lum(c: vec3<f32>) -> f32 { return dot(c, vec3<f32>(0.3, 0.59, 0.11)); }
fn sat(c: vec3<f32>) -> f32 { return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b)); }
fn set_lum(c: vec3<f32>, l: f32) -> vec3<f32> {
    var v = c + vec3<f32>(l - lum(c));
    let low = min(v.r, min(v.g, v.b));
    let high = max(v.r, max(v.g, v.b));
    if (low < 0.0) { v = vec3<f32>(l) + (v - vec3<f32>(l)) * l / (l - low); }
    if (high > 1.0) { v = vec3<f32>(l) + (v - vec3<f32>(l)) * (1.0 - l) / (high - l); }
    return v;
}
fn set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let low = min(c.r, min(c.g, c.b));
    return (c - vec3<f32>(low)) * s / max(sat(c), 0.00001);
}
fn hard(b: f32, s: f32) -> f32 {
    if (s <= 0.5) { return b * 2.0 * s; }
    return b + (2.0 * s - 1.0) - b * (2.0 * s - 1.0);
}
fn soft(b: f32, s: f32) -> f32 {
    if (s <= 0.5) { return b - (1.0 - 2.0 * s) * b * (1.0 - b); }
    var d = sqrt(b);
    if (b <= 0.25) { d = ((16.0 * b - 12.0) * b + 4.0) * b; }
    return b + (2.0 * s - 1.0) * (d - b);
}
fn dodge(b: f32, s: f32) -> f32 {
    if (b <= 0.0) { return 0.0; }
    if (s >= 1.0) { return 1.0; }
    return min(1.0, b / (1.0 - s));
}
fn burn(b: f32, s: f32) -> f32 {
    if (b >= 1.0) { return 1.0; }
    if (s <= 0.0) { return 0.0; }
    return 1.0 - min(1.0, (1.0 - b) / s);
}
fn mixed(mode: i32, b: vec3<f32>, s: vec3<f32>) -> vec3<f32> {
    switch (mode) {
        case 0: { return vec3<f32>(hard(s.r, b.r), hard(s.g, b.g), hard(s.b, b.b)); }
        case 1: { return vec3<f32>(dodge(b.r, s.r), dodge(b.g, s.g), dodge(b.b, s.b)); }
        case 2: { return vec3<f32>(burn(b.r, s.r), burn(b.g, s.g), burn(b.b, s.b)); }
        case 3: { return vec3<f32>(hard(b.r, s.r), hard(b.g, s.g), hard(b.b, s.b)); }
        case 4: { return vec3<f32>(soft(b.r, s.r), soft(b.g, s.g), soft(b.b, s.b)); }
        case 5: { return abs(b - s); }
        case 6: { return b + s - 2.0 * b * s; }
        case 7: { return set_lum(set_sat(s, sat(b)), lum(b)); }
        case 8: { return set_lum(set_sat(b, sat(s)), lum(b)); }
        case 9: { return set_lum(s, lum(b)); }
        case 10: { return set_lum(b, lum(s)); }
        case 11: { return min(b, s); }
        default: { return max(b, s); }
    }
}
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    // The room around the layer only holds the soft edges of what is behind it.
    let room = u_rune.params[1].yz;
    if (any(in.uv < room) || any(in.uv > vec2<f32>(1.0) - room)) { return vec4<f32>(0.0); }
    let behind = rune_sample_srgb(vec2<f32>(in.uv.x * 0.5, in.uv.y));
    let layer = rune_sample_srgb(vec2<f32>(in.uv.x * 0.5 + 0.5, in.uv.y));
    let ground = u_rune.params[0];
    let depth = behind.a + ground.a * (1.0 - behind.a);
    let base = (behind.rgb * behind.a + ground.rgb * ground.a * (1.0 - behind.a)) / max(depth, 0.00001);
    let mode = i32(u_rune.params[1].x + 0.5);
    return rune_from_srgb(vec4<f32>(mix(layer.rgb, mixed(mode, base, layer.rgb), depth), layer.a));
}
"#;

/// Flattens a subtree onto a color and maps every channel of the result.
const REMAP: &str = r#"
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let top = rune_sample_srgb(in.uv);
    let c = mix(u_rune.params[0].rgb, top.rgb, top.a);
    let mode = i32(u_rune.params[1].x + 0.5);
    var out = c;
    switch (mode) {
        case 1: { out = vec3<f32>(1.0) - c; }
        case 2: { out = 2.0 * c; }
        case 3: { out = 2.0 * c - vec3<f32>(1.0); }
        case 4: { out = vec3<f32>(1.0) - 2.0 * c; }
        case 5: {
            let low = ((16.0 * c - vec3<f32>(12.0)) * c + vec3<f32>(4.0)) * c;
            out = select(sqrt(c), low, c <= vec3<f32>(0.25)) - c;
        }
        case 6: { out = top.rgb; }
        case 7: { out = vec3<f32>(top.a); }
        case 8: { out = vec3<f32>(1.0 - top.a); }
        default: {}
    }
    return rune_from_srgb(vec4<f32>(clamp(out, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0));
}
"#;

/// The channel functions of [`REMAP`].
#[derive(Clone, Copy)]
enum Map {
    Same,
    Invert,
    /// 2c, and what is left of it above 1.
    Double,
    Rest,
    /// 1 - 2c.
    Under,
    /// How much brighter `soft-light` can make c.
    Lift,
    /// The subtree's own color, how much of a point it covers, and how much it leaves clear.
    Ink,
    Cover,
    Clear,
}

/// A layer that mixes with what its parent drew before it in a way the GPU has no blend state for.
pub(super) struct Mixed {
    pub mix: Mix,
    /// Everything the parent drew so far, in its own coordinates.
    pub behind: Vec<El>,
    pub layer: El,
    /// The color under all that.
    pub ground: sheet_css::Rgba,
    /// Where the layer is.
    pub area: [f32; 4],
}

impl Mixed {
    fn part(&self, content: Vec<El>, ground: [f32; 3], map: Map) -> El {
        thread_local! {
            static SPEC: ShaderSpec = ShaderSpec::new(REMAP);
        }
        let [x, y, w, h] = self.area;
        el().absolute(0.0, 0.0).size(w, h).clip_corners([0.0; 4]).child(el().absolute(-x, -y).size(w, h).children(content))
            .shader(ElementShader::new(&SPEC.with(ShaderSpec::clone))
                .uniform_vec4([ground[0], ground[1], ground[2], 1.0])
                .uniform_vec4([map as u8 as f32, 0.0, 0.0, 0.0]))
    }

    /// Mixes with blend states the GPU has. This needs an opaque ground, since what is behind
    /// the layer is drawn again.
    pub fn exact(&self) -> Option<El> {
        let [x, y, w, h] = self.area;
        let group = |parts: Vec<El>| el().absolute(0.0, 0.0).size(w, h).blend_mode(BlendMode::Normal).layer_opacity(0.9999).children(parts);
        let behind = |map| self.part(self.behind.clone(), [self.ground.r, self.ground.g, self.ground.b], map);
        // A layer over the color that changes nothing: its opacity then mixes by itself.
        let layer = |neutral: f32, map| self.part(vec![self.layer.clone()], [neutral; 3], map);
        let invert = |parts: Vec<El>| self.shifted(parts, Map::Invert);
        let times = |e: El| e.blend_mode(BlendMode::Multiply);
        let plus = |e: El| e.blend_mode(BlendMode::PlusLighter);
        // The GPU compares whole colors here, so both must be opaque.
        let darker = || vec![behind(Map::Same), layer(0.0, Map::Ink).blend_mode(BlendMode::Darken)];
        let lighter = || vec![behind(Map::Same), layer(0.0, Map::Ink).blend_mode(BlendMode::Lighten)];
        // A mix shows as far as the layer covers.
        let covered = |mut mix: Vec<El>| {
            mix.push(times(layer(0.0, Map::Cover)));
            vec![group(vec![behind(Map::Same), times(layer(0.0, Map::Clear))]), plus(group(mix))]
        };
        let parts = match self.mix {
            // 2b·s, and the rest of 2b · (1 - s).
            Mix::Overlay => vec![
                group(vec![behind(Map::Rest), times(layer(0.5, Map::Invert))]),
                plus(group(vec![behind(Map::Double), times(layer(0.5, Map::Same))])),
            ],
            Mix::HardLight => vec![
                behind(Map::Same), times(layer(0.5, Map::Double)), layer(0.5, Map::Rest).blend_mode(BlendMode::Screen),
            ],
            // b · (1 - (1 - 2s)(1 - b)), and (2s - 1) · how much b can lift.
            Mix::SoftLight => vec![
                group(vec![behind(Map::Same), times(invert(vec![behind(Map::Invert), times(layer(0.5, Map::Under))]))]),
                plus(group(vec![behind(Map::Lift), times(layer(0.5, Map::Rest))])),
            ],
            Mix::Darken => covered(darker()),
            Mix::Lighten => covered(lighter()),
            // The larger less the smaller.
            Mix::Difference => covered(vec![invert(vec![invert(lighter()), plus(group(darker()))])]),
            Mix::Exclusion => vec![
                group(vec![behind(Map::Same), times(layer(0.0, Map::Invert))]),
                plus(group(vec![behind(Map::Invert), times(layer(0.0, Map::Same))])),
            ],
            _ => return None,
        };
        Some(el().absolute(x, y).size(w, h).clip_corners([0.0; 4]).layer_opacity(0.9999).children(parts))
    }

    fn shifted(&self, parts: Vec<El>, map: Map) -> El {
        let [_, _, w, h] = self.area;
        Mixed { mix: self.mix, behind: Vec::new(), layer: el(), ground: self.ground, area: [0.0, 0.0, w, h] }.part(parts, [0.0; 3], map)
    }

    /// Mixes in one shader. It sees nothing outside its own subtree, so what is behind the
    /// layer and the layer itself share it, each at half its width.
    pub fn packed(self) -> El {
        thread_local! {
            static SPEC: ShaderSpec = ShaderSpec::new(MIX);
        }
        // A little more of what is behind, so its soft edges fall outside the layer.
        const ROOM: f32 = 2.0;
        let [x, y, w, h] = self.area;
        let [x, y, w, h] = [x - ROOM, y - ROOM, w + ROOM * 2.0, h + ROOM * 2.0];
        let half = |left: f32, content: Vec<El>| {
            let whole = el().absolute(left - w / 4.0, 0.0).size(w, h).clip_corners([0.0; 4]);
            whole.child(el().absolute(-x, -y).size(w, h).children(content)).transform_matrix([0.5, 0.0, 0.0, 1.0, 0.0, 0.0])
        };
        let ground = self.ground;
        el().absolute(x, y).size(w, h).child(half(0.0, self.behind)).child(half(w / 2.0, vec![self.layer]))
            .shader(ElementShader::new(&SPEC.with(ShaderSpec::clone))
                .uniform_vec4([ground.r, ground.g, ground.b, ground.a])
                .uniform_vec4([self.mix as u8 as f32, ROOM / w, ROOM / h, 0.0]))
    }
}

/// The most color steps the shader takes, three rows each.
const MOST_STEPS: usize = 5;

/// The color filters as matrices to apply in turn. CSS clamps the colors after each filter, so
/// two become one only when the first can't leave the range.
fn color_steps(filters: &[ColorFilter]) -> Vec<ColorMatrix> {
    let clamps = |m: &ColorMatrix| m.to_rows()[..3].iter().any(|[r, g, b, _, offset]| {
        let sum = |pick: fn(f32, f32) -> f32| offset + pick(*r, 0.0) + pick(*g, 0.0) + pick(*b, 0.0);
        sum(f32::min) < -1e-4 || sum(f32::max) > 1.0 + 1e-4
    });
    let mut steps: Vec<ColorMatrix> = Vec::new();
    for filter in filters {
        let next = match *filter {
            ColorFilter::Brightness(v) => ColorMatrix::brightness(v),
            ColorFilter::Contrast(v) => ColorMatrix::contrast(v),
            ColorFilter::Saturate(v) => ColorMatrix::saturate(v),
            ColorFilter::Grayscale(v) => ColorMatrix::grayscale(v),
            ColorFilter::Sepia(v) => ColorMatrix::sepia(v),
            ColorFilter::Invert(v) => ColorMatrix::invert(v),
            ColorFilter::Opacity(v) => ColorMatrix::opacity(v),
            ColorFilter::HueRotate(v) => ColorMatrix::hue_rotate(v),
        };
        let full = steps.len() == MOST_STEPS;
        match steps.last_mut() {
            Some(last) if full || !clamps(last) => *last = last.then(next),
            _ => steps.push(next),
        }
    }
    steps
}

/// Recolors a finished subtree, then keeps what the mask covers. Rune's own color filter leaves
/// pictures alone, so this runs on the drawn pixels.
const SUBTREE: &str = r#"
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let from = rune_sample_srgb(in.uv);
    let settings = u_rune.params[0];
    var c = from.rgb;
    let steps = i32(settings.y + 0.5);
    for (var i = 0; i < steps; i++) {
        let v = vec4<f32>(c, 1.0);
        let at = 1 + i * 3;
        c = clamp(vec3<f32>(
            dot(u_rune.params[at], v),
            dot(u_rune.params[at + 1], v),
            dot(u_rune.params[at + 2], v),
        ), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    var keep = settings.z;
    if (settings.x > 0.5) {
        keep *= rune_tex0(in.uv).a;
    }
    return rune_from_srgb(vec4<f32>(c, from.a * keep));
}
"#;

/// Applies `mix-blend-mode`, `clip-path`, `mask` and color filters to a drawn box.
pub(super) fn apply(e: El, s: &ComputedStyle, w: f32, h: f32, images: &crate::Images) -> El {
    let Some(fx) = s.effects.as_deref() else { return e };
    let e = e.blend_mode(blend_mode(fx.blend));
    let masked = fx.clip.is_some() || !fx.mask_images.is_empty();
    if !masked && fx.color_filters.is_empty() {
        return e;
    }
    thread_local! {
        static SPEC: ShaderSpec = ShaderSpec::new(SUBTREE);
    }
    let mask = if masked { mask(s, fx, w, h, images) } else { None };
    let steps = color_steps(&fx.color_filters);
    // Opacity is the one filter that changes alpha, and it changes nothing else.
    let alpha = steps.iter().map(|step| step.to_rows()[3][3]).product::<f32>();
    let mut shader = ElementShader::new(&SPEC.with(ShaderSpec::clone))
        .uniform_vec4([if mask.is_some() { 1.0 } else { 0.0 }, steps.len() as f32, alpha, 0.0]);
    for [r, g, b, _, offset] in steps.iter().flat_map(|step| step.to_rows().into_iter().take(3)) {
        shader = shader.uniform_vec4([r, g, b, offset]);
    }
    if let Some(mask) = &mask {
        shader = shader.texture(mask);
    }
    e.shader(shader)
}

/// The path data of a clip shape in a `w`×`h` box.
pub(crate) fn clip_path(shape: &ClipShape, w: f32, h: f32) -> (String, bool) {
    let point = |[x, y]: [Length; 2]| [x.resolve(w).unwrap_or(0.0), y.resolve(h).unwrap_or(0.0)];
    match shape {
        ClipShape::Inset([t, r, b, l], radii) => {
            let (top, bottom) = (t.resolve(h).unwrap_or(0.0), b.resolve(h).unwrap_or(0.0));
            let (left, right) = (l.resolve(w).unwrap_or(0.0), r.resolve(w).unwrap_or(0.0));
            let (iw, ih) = ((w - left - right).max(0.0), (h - top - bottom).max(0.0));
            let radii = radii.map(|r| r.resolve(w).unwrap_or(0.0).max(0.0).min(iw.min(ih) / 2.0));
            (crate::vector::rounded_path([left, top, iw, ih], radii), false)
        }
        ClipShape::Ellipse { circle, radii, center } => {
            let [cx, cy] = point(*center);
            let near = [cx.abs().min((w - cx).abs()), cy.abs().min((h - cy).abs())];
            let far = [cx.abs().max((w - cx).abs()), cy.abs().max((h - cy).abs())];
            let radius = |axis: usize| match radii[axis] {
                ClipRadius::ClosestSide if *circle => near[0].min(near[1]),
                ClipRadius::ClosestSide => near[axis],
                ClipRadius::FarthestSide if *circle => far[0].max(far[1]),
                ClipRadius::FarthestSide => far[axis],
                ClipRadius::Length(r) => r.resolve(if *circle { w.hypot(h) / std::f32::consts::SQRT_2 } else { [w, h][axis] }).unwrap_or(0.0),
            }.max(0.0);
            let (rx, ry) = (radius(0), radius(1));
            (format!("M{} {cy}a{rx} {ry} 0 1 0 {} 0a{rx} {ry} 0 1 0 {} 0Z", cx - rx, rx * 2.0, -rx * 2.0), false)
        }
        ClipShape::Polygon { points, even_odd } => {
            let mut d = String::new();
            for (i, p) in points.iter().enumerate() {
                let [x, y] = point(*p);
                d.push_str(&format!("{}{x} {y}", if i == 0 { "M" } else { "L" }));
            }
            d.push('Z');
            (d, *even_odd)
        }
        ClipShape::Path { data, even_odd } => (data.clone(), *even_odd),
    }
}

/// What shows of a box, as the alpha of a picture stretched over it. `None` for a
/// box with no size.
fn mask(s: &ComputedStyle, fx: &EffectsStyle, w: f32, h: f32, images: &crate::Images) -> Option<rune::Pixels> {
    let pictures = pictures(&fx.mask_images, images);
    let key = format!("{w} {h} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}", drawn_from(&pictures), fx.clip, fx.mask_images, fx.mask_layers, fx.mask_size, fx.mask_position, fx.mask_repeat, s.color);
    kept(key, || draw_mask(s, fx, w, h, &pictures))
}

type Picture = Option<(rune::Pixels, (f32, f32))>;

/// The pictures among `layers`. One that is loading or missing is a clear layer, as in CSS.
fn pictures(layers: &[Image], images: &crate::Images) -> Vec<Picture> {
    layers.iter().map(|image| match image {
        Image::Url(src) => images.get(src),
        _ => None,
    }).collect()
}

/// Tells pictures apart that came from the same address at different times.
fn drawn_from(pictures: &[Picture]) -> Vec<Option<(u64, u64)>> {
    pictures.iter().map(|picture| picture.as_ref().map(|(pixels, _)| pixels.signature())).collect()
}

/// The picture last drawn for `key`, or a new one.
pub(super) fn kept(key: String, draw: impl FnOnce() -> Option<rune::Pixels>) -> Option<rune::Pixels> {
    const KEPT: usize = 32;
    thread_local! {
        static DRAWN: RefCell<Vec<(String, rune::Pixels)>> = const { RefCell::new(Vec::new()) };
    }
    let found = DRAWN.with_borrow_mut(|drawn| {
        let at = drawn.iter().position(|(k, _)| *k == key)?;
        let entry = drawn.remove(at);
        let pixels = entry.1.clone();
        drawn.push(entry);
        Some(pixels)
    });
    if found.is_some() {
        return found;
    }
    let pixels = draw()?;
    DRAWN.with_borrow_mut(|drawn| {
        if drawn.len() >= KEPT {
            drawn.remove(0);
        }
        drawn.push((key, pixels.clone()));
    });
    Some(pixels)
}

/// The shape of `picture` in one color, for the shadow it drops.
pub(super) fn silhouette(picture: &rune::Pixels, ink: sheet_css::Rgba) -> Option<rune::Pixels> {
    let [r, g, b] = [ink.r, ink.g, ink.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    kept(format!("silhouette {:?} {r} {g} {b}", picture.signature()), || {
        let (w, h, mut rgba) = picture.to_rgba()?;
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[..3].copy_from_slice(&[r, g, b]);
        }
        Some(rune::Pixels::from_rgba(w, h, rgba))
    })
}

/// Letters filled with a picture of the background behind them.
const FILL: &str = r#"
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    return rune_tex0(in.uv) * rune_sample(in.uv).a;
}
"#;

/// A line along the edge of the letters, half of it inside them, as `-webkit-text-stroke` draws.
const STROKE: &str = r#"
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let reach = u_rune.params[1].xy;
    var most = rune_sample(in.uv).a;
    var least = most;
    for (var i = 0; i < 32; i++) {
        let turn = f32(i) * 0.19634954;
        let a = rune_sample(in.uv + vec2<f32>(cos(turn), sin(turn)) * reach).a;
        most = max(most, a);
        least = min(least, a);
    }
    let ink = u_rune.params[0];
    return rune_from_srgb(vec4<f32>(ink.rgb, ink.a * clamp(most - least, 0.0, 1.0)));
}
"#;

/// Fills the letters drawn in a `w`×`h` box with the box's background.
pub(super) fn fill_text(e: El, s: &ComputedStyle, w: f32, h: f32, images: &crate::Images) -> Option<El> {
    thread_local! {
        static SPEC: ShaderSpec = ShaderSpec::new(FILL);
    }
    let fx = s.effects.as_deref()?;
    let pictures = pictures(&fx.background_images, images);
    let fill = backgrounds(s, fx, w, h, 1_024.0, &pictures)?;
    Some(e.shader(ElementShader::new(&SPEC.with(ShaderSpec::clone)).texture(&fill)))
}

/// A box's backgrounds and their color mixed by `background-blend-mode`, as one picture.
pub(super) fn blended(s: &ComputedStyle, w: f32, h: f32, images: &crate::Images) -> Option<rune::Pixels> {
    let fx = s.effects.as_deref()?;
    let pictures = pictures(&fx.background_images, images);
    let most = if pictures.iter().any(Option::is_some) { MASK_SIDE } else { 1_024.0 };
    backgrounds(s, fx, w, h, most, &pictures)
}

fn backgrounds(s: &ComputedStyle, fx: &EffectsStyle, w: f32, h: f32, most: f32, pictures: &[Picture]) -> Option<rune::Pixels> {
    let key = format!("backgrounds {w} {h} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}", drawn_from(pictures), fx.background_images, fx.background_layers, fx.background_size, fx.background_position, fx.background_repeat, fx.background_blend, s.background_color, s.color);
    kept(key, || {
        let (pw, ph) = raster(w, h, (w.max(h) * 2.0).clamp(64.0, most))?;
        let under = premultiplied(s.background_color);
        let rgba = compose(&fx.background_images, &Placement::background(fx), &fx.background_blend, under, s, [w, h], (pw, ph), pictures).into_iter().flat_map(|[r, g, b, a]| {
            [r / a.max(1e-6), g / a.max(1e-6), b / a.max(1e-6), a].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        }).collect();
        Some(rune::Pixels::from_rgba(pw, ph, rgba))
    })
}

/// Outlines the letters drawn in a `w`×`h` box.
pub(super) fn stroke_text(e: El, width: f32, ink: sheet_css::Rgba, w: f32, h: f32) -> El {
    thread_local! {
        static SPEC: ShaderSpec = ShaderSpec::new(STROKE);
    }
    let reach = width / 2.0;
    e.shader(ElementShader::new(&SPEC.with(ShaderSpec::clone))
        .uniform_vec4([ink.r, ink.g, ink.b, ink.a])
        .uniform_vec4([reach / w.max(1.0), reach / h.max(1.0), 0.0, 0.0]))
}

/// How many pixels a `w`×`h` box takes when its longer side has `side` of them.
fn raster(w: f32, h: f32, side: f32) -> Option<(u32, u32)> {
    let scale = side / w.max(h);
    (w > 0.0 && h > 0.0).then(|| ((w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32))
}

fn premultiplied(c: sheet_css::Rgba) -> [f32; 4] {
    [c.r * c.a, c.g * c.a, c.b * c.a, c.a]
}

/// `source` over `behind`, both premultiplied, mixed as CSS blend modes are.
fn blend_over(blend: Blend, behind: [f32; 4], source: [f32; 4]) -> [f32; 4] {
    let (ab, a) = (behind[3], source[3]);
    let plain = |v: [f32; 4]| -> [f32; 3] { std::array::from_fn(|i| v[i] / v[3].max(1e-6)) };
    let mixed = if blend == Blend::Normal || ab <= 0.0 || a <= 0.0 { None } else { Some(blend_colors(blend, plain(behind), plain(source))) };
    std::array::from_fn(|i| match mixed {
        Some(mixed) if i < 3 => source[i] * (1.0 - ab) + a * ab * mixed[i] + behind[i] * (1.0 - a),
        _ => source[i] + behind[i] * (1.0 - a),
    })
}

/// The same formulas as [`MIX`].
fn blend_colors(blend: Blend, b: [f32; 3], s: [f32; 3]) -> [f32; 3] {
    let each = |f: fn(f32, f32) -> f32| std::array::from_fn(|i| f(b[i], s[i]));
    let hard = |b: f32, s: f32| if s <= 0.5 { b * 2.0 * s } else { b + (2.0 * s - 1.0) - b * (2.0 * s - 1.0) };
    let lum = |c: [f32; 3]| c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
    let low = |c: [f32; 3]| c[0].min(c[1]).min(c[2]);
    let high = |c: [f32; 3]| c[0].max(c[1]).max(c[2]);
    let set_sat = |c: [f32; 3], to: f32| c.map(|v| (v - low(c)) * to / (high(c) - low(c)).max(1e-5));
    let set_lum = |c: [f32; 3], l: f32| {
        let c = c.map(|v| v + l - lum(c));
        let (least, most) = (low(c), high(c));
        let c = if least < 0.0 { c.map(|v| l + (v - l) * l / (l - least)) } else { c };
        if most > 1.0 { c.map(|v| l + (v - l) * (1.0 - l) / (most - l)) } else { c }
    };
    match blend {
        Blend::Normal => s,
        Blend::Multiply => each(|b, s| b * s),
        Blend::Screen => each(|b, s| b + s - b * s),
        Blend::PlusLighter => each(|b, s| (b + s).min(1.0)),
        Blend::Mixed(mix) => match mix {
            Mix::Darken => each(f32::min),
            Mix::Lighten => each(f32::max),
            Mix::Overlay => std::array::from_fn(|i| hard(s[i], b[i])),
            Mix::HardLight => std::array::from_fn(|i| hard(b[i], s[i])),
            Mix::ColorDodge => each(|b, s| if b <= 0.0 { 0.0 } else if s >= 1.0 { 1.0 } else { (b / (1.0 - s)).min(1.0) }),
            Mix::ColorBurn => each(|b, s| if b >= 1.0 { 1.0 } else if s <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / s).min(1.0) }),
            Mix::SoftLight => each(|b, s| {
                let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                if s <= 0.5 { b - (1.0 - 2.0 * s) * b * (1.0 - b) } else { b + (2.0 * s - 1.0) * (d - b) }
            }),
            Mix::Difference => each(|b, s| (b - s).abs()),
            Mix::Exclusion => each(|b, s| b + s - 2.0 * b * s),
            Mix::Hue => set_lum(set_sat(s, high(b) - low(b)), lum(b)),
            Mix::Saturation => set_lum(set_sat(b, high(s) - low(s)), lum(b)),
            Mix::Color => set_lum(s, lum(b)),
            Mix::Luminosity => set_lum(b, lum(s)),
        },
    }
}

/// Layers painted over each other and over `under`, the first on top, as premultiplied pixels.
#[allow(clippy::too_many_arguments)]
fn compose(layers: &[Image], placement: &Placement, blends: &[Blend], under: [f32; 4], s: &ComputedStyle, [w, h]: [f32; 2], size: (u32, u32), pictures: &[Picture]) -> Vec<[f32; 4]> {
    let mut out = vec![under; (size.0 * size.1) as usize];
    let (sx, sy) = (w / size.0 as f32, h / size.1 as f32);
    for (k, image) in layers.iter().enumerate().rev() {
        let blend = if blends.is_empty() { Blend::Normal } else { blends[placement.layer(k) % blends.len()] };
        let picture = pictures.get(k).and_then(Option::as_ref);
        let tiles = placement.tiles(k, w, h, picture.map(|(_, natural)| *natural));
        let [tx, ty, tw, th] = tiles.rect;
        let (across, down) = tiles.repeat.tiles();
        if tw <= 0.0 || th <= 0.0 {
            continue;
        }
        let sample = sampler(image, picture, s, tw, th);
        for (i, out) in out.iter_mut().enumerate() {
            let (px, py) = (i as u32 % size.0, i as u32 / size.0);
            let (mut x, mut y) = ((px as f32 + 0.5) * sx - tx, (py as f32 + 0.5) * sy - ty);
            if across { x = x.rem_euclid(tw) }
            if down { y = y.rem_euclid(th) }
            if x >= 0.0 && y >= 0.0 && x <= tw && y <= th {
                *out = blend_over(blend, *out, sample(x, y));
            }
        }
    }
    out
}

fn draw_mask(s: &ComputedStyle, fx: &EffectsStyle, w: f32, h: f32, pictures: &[Picture]) -> Option<rune::Pixels> {
    let side = w.max(h);
    // Shapes stay sharp when zoomed in; a soft mask doesn't need it.
    let scale = if fx.clip.is_some() { (side * 4.0).clamp(256.0, MASK_SIDE) } else { side.clamp(64.0, 1_024.0) };
    let mut size = raster(w, h, scale)?;
    let mut alpha: Option<Vec<f32>> = None;
    if let Some(clip) = &fx.clip {
        let (d, even_odd) = clip_path(clip, w, h);
        let rule = if even_odd { "evenodd" } else { "nonzero" };
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" preserveAspectRatio="none"><path d="{d}" fill-rule="{rule}"/></svg>"#);
        let (pw, ph, rgba) = rune::svg_rgba_with_options(svg.as_bytes(), &rune::SvgRasterOptions::new(size.0.max(size.1))).ok()?;
        size = (pw, ph);
        alpha = Some(rgba.chunks_exact(4).map(|p| f32::from(p[3]) / 255.0).collect());
    }
    if !fx.mask_images.is_empty() {
        let layers: Vec<f32> = compose(&fx.mask_images, &Placement::mask(fx), &[], [0.0; 4], s, [w, h], size, pictures).into_iter().map(|c| c[3]).collect();
        alpha = Some(match alpha {
            Some(shape) => shape.iter().zip(&layers).map(|(a, b)| a * b).collect(),
            None => layers,
        });
    }
    let rgba = alpha?.iter().flat_map(|a| [255, 255, 255, (a.clamp(0.0, 1.0) * 255.0).round() as u8]).collect();
    Some(rune::Pixels::from_rgba(size.0, size.1, rgba))
}

/// The premultiplied color of a layer at a point of its `w`×`h` tile.
fn sampler(image: &Image, picture: Option<&(rune::Pixels, (f32, f32))>, s: &ComputedStyle, w: f32, h: f32) -> Box<dyn Fn(f32, f32) -> [f32; 4]> {
    // A repeating gradient goes on with its pattern on both sides of its stops.
    let ramp = |stops: &Stops, line: f32, repeating: bool| {
        if repeating { authored_stops(stops, s.color, line, MAX_STOPS) } else { gradient_stops(stops, s.color, line) }
    };
    let along = |stops: Vec<(f32, sheet_css::Rgba)>, repeating: bool| move |t: f32| {
        let t = match (stops.first(), stops.last()) {
            (Some((first, _)), Some((last, _))) if repeating && last - first > 1e-6 => first + (t - first).rem_euclid(last - first),
            _ => t,
        };
        let next = stops.iter().position(|(at, _)| *at > t);
        match next {
            Some(0) => premultiplied(stops[0].1),
            Some(i) => {
                let ((a, from), (b, to)) = (stops[i - 1], stops[i]);
                let (from, to, t) = (premultiplied(from), premultiplied(to), (t - a) / (b - a).max(f32::EPSILON));
                std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t)
            }
            None => stops.last().map_or([0.0; 4], |(_, c)| premultiplied(*c)),
        }
    };
    match image {
        Image::Linear { angle, stops, repeating } => {
            let (dx, dy) = (angle.sin(), -angle.cos());
            let line = (w * dx).abs() + (h * dy).abs();
            let at = along(ramp(stops, line, *repeating), *repeating);
            Box::new(move |x, y| at(((x - w / 2.0) * dx + (y - h / 2.0) * dy) / line.max(f32::EPSILON) + 0.5))
        }
        Image::Radial { center: [cx, cy], circle, reach, stops, repeating } => {
            let [rx, ry] = reach.radii([*cx, *cy], *circle, w, h);
            let (cx, cy) = (cx * w, cy * h);
            let at = along(ramp(stops, rx, *repeating), *repeating);
            Box::new(move |x, y| at(((x - cx) / rx.max(0.01)).hypot((y - cy) / ry.max(0.01))))
        }
        Image::Conic { from, center: [cx, cy], stops } => {
            let (from, cx, cy) = (*from, cx * w, cy * h);
            let at = along(ramp(stops, 0.0, false), false);
            Box::new(move |x, y| at(((x - cx).atan2(cy - y) - from).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU))
        }
        Image::Url(_) => {
            let Some((pw, ph, rgba)) = picture.and_then(|(pixels, _)| pixels.to_rgba()) else { return Box::new(|_, _| [0.0; 4]) };
            Box::new(move |x, y| {
                let px = ((x / w * pw as f32) as usize).min(pw as usize - 1);
                let py = ((y / h * ph as f32) as usize).min(ph as usize - 1);
                let at = (py * pw as usize + px) * 4;
                let Some(&[r, g, b, a]) = rgba.get(at..at + 4).and_then(|c| c.first_chunk::<4>()) else { return [0.0; 4] };
                let a = f32::from(a) / 255.0;
                [f32::from(r) / 255.0 * a, f32::from(g) / 255.0 * a, f32::from(b) / 255.0 * a, a]
            })
        }
    }
}
