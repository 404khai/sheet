//! Laid-out boxes → Rune elements: the design drawn the way a browser draws its HTML and CSS.

use std::borrow::Cow;

use rune::{Color, El, LineCap, Path, Shadow, Shape, StrokeStyle, el, rich};
use sheet_css::cascade::StyledTree;
use sheet_css::color::{ColorValue, parse_color};
use sheet_css::length::{Length, Units, parse_length};
use sheet_css::paint::{Blend, Image, Mix, Space, Stops, Transform};
use sheet_css::style::{BackgroundRepeat, BorderStyle, ComputedStyle, EffectsStyle, Position, TextAlign, Writing};
use sheet_layout::{Content, LaidBox, Layout, TextRun};
use sheet_model::Document;

use crate::text_host::{color, span_boxes, spans, style};

pub(crate) mod effect;
mod picture;
mod record;
pub use record::DisplayLists;
use effect::{Placement, Tiles};
pub(crate) use record::Layer;
use record::{Frame, Leaf, Op, Text};

/// The transform the canvas painter applies to a laid-out box and its subtree: the CSS
/// `transform` list composed into one 2×3 matrix about `transform-origin`.
pub struct BoxTransform {
    pub(crate) pivot: [f32; 2],
    /// The resolved origin as fractions of the box, for Rune's `origin`.
    pub(crate) origin: [f32; 2],
    /// The part of the origin, in pixels, that no fraction of an empty side can express.
    pub(crate) beyond: [f32; 2],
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

    pub(crate) fn of(rect: [f32; 4], transforms: &[Transform], origin: [Length; 2]) -> Self {
        let [x, y, w, h] = rect;
        let resolved = [origin[0].resolve(w).unwrap_or(w * 0.5), origin[1].resolve(h).unwrap_or(h * 0.5)];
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
            pivot: [x + resolved[0], y + resolved[1]],
            origin: [if w != 0.0 { resolved[0] / w } else { 0.5 }, if h != 0.0 { resolved[1] / h } else { 0.5 }],
            beyond: [if w != 0.0 { 0.0 } else { resolved[0] }, if h != 0.0 { 0.0 } else { resolved[1] }],
            matrix: if matrix.iter().all(|v| v.is_finite()) { matrix } else { Self::IDENTITY },
        }
    }

    /// The transform as translate, rotate and uniform scale, when it is exactly that. Rune
    /// draws these crisply without an offscreen layer.
    pub(crate) fn similarity([a, b, c, d, e, f]: [f32; 6]) -> Option<Similarity> {
        let scale = a.hypot(b);
        let close = |p: f32, q: f32| (p - q).abs() <= 1e-5 * scale.max(1.0);
        (scale > 1e-6 && close(a, d) && close(b, -c)).then(|| Similarity { offset: [e, f], scale, rotation: b.atan2(a) })
    }

    /// Applies this transform to a rune element.
    pub(crate) fn apply(&self, e: El) -> El {
        let [a, b, c, d, tx, ty] = self.matrix;
        let [x, y] = self.beyond;
        let matrix = [a, b, c, d, tx + x - a * x - c * y, ty + y - b * x - d * y];
        let e = match Self::similarity(matrix) {
            Some(s) => e.scale(s.scale).rotate(s.rotation).offset(s.offset[0], s.offset[1]),
            None => e.transform_matrix(matrix),
        };
        e.origin(self.origin[0], self.origin[1])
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
    pub scale: f32,
    /// Pixels for shaders, by node ID.
    pub media: &'a dyn Media,
    pub images: &'a crate::Images,
    /// What the editor draws itself, over the page.
    pub skip: Option<Skip<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip<'a> {
    /// A layer and everything in it, while it is dragged.
    Layer(&'a str),
    /// The text of these laid-out boxes, while it is edited in place.
    Text(&'a [usize]),
}

/// The current frame of a box with dedicated rendering.
pub trait Media {
    fn frame(&self, node: &str) -> Option<MediaFrame>;
}

/// What a box with dedicated rendering shows.
pub enum MediaFrame {
    /// A frame drawn elsewhere.
    Pixels(rune::Pixels),
    /// A shader Rune runs in its own pass, so nothing is read back.
    Shader(rune::ElementShader),
}

impl Media for sheet_shaders::Frames {
    fn frame(&self, node: &str) -> Option<MediaFrame> {
        #[cfg(not(target_arch = "wasm32"))]
        return self.nodes.get(node).cloned().map(MediaFrame::Pixels);
        #[cfg(target_arch = "wasm32")]
        self.nodes.get(node).cloned().map(MediaFrame::Shader)
    }
}

/// No media: shader boxes draw as their CSS alone.
pub struct NoMedia;

impl Media for NoMedia {
    fn frame(&self, _: &str) -> Option<MediaFrame> {
        None
    }
}

fn radius(l: Length, w: f32, h: f32) -> f32 {
    l.resolve(w.min(h)).unwrap_or(0.0).max(0.0).min(w.min(h) / 2.0)
}

pub(crate) fn corners(s: &ComputedStyle, w: f32, h: f32) -> [f32; 4] {
    s.radius.map(|r| radius(r, w, h))
}

/// Rune draws at most this many stops, mixing between them in sRGB.
const MAX_STOPS: usize = 16;

/// Stops resolved to 0..=1 along a gradient line `line` points long.
pub(crate) fn gradient_stops(stops: &Stops, current: sheet_css::Rgba, line: f32) -> Vec<(f32, sheet_css::Rgba)> {
    let mut out = authored_stops(stops, current, line, MAX_STOPS);
    out.truncate(MAX_STOPS);
    let (Some(&first), Some(&last)) = (out.first(), out.last()) else { return out };
    // The part of the line inside the box, keeping the colors where it is cut.
    let cut = |edge: f32| {
        let i = out.iter().rposition(|(t, _)| *t <= edge)?;
        let (&(t0, a), &(t1, b)) = (&out[i], out.get(i + 1)?);
        Some((edge, a.mix(b, (edge - t0) / (t1 - t0).max(f32::EPSILON), false)))
    };
    let start = (first.0 < 0.0).then(|| cut(0.0).unwrap_or((0.0, last.1)));
    let end = (last.0 > 1.0).then(|| cut(1.0).unwrap_or((1.0, first.1)));
    let inside = out.iter().copied().filter(|(t, _)| (0.0..=1.0).contains(t));
    let mut cut: Vec<_> = start.into_iter().chain(inside).chain(end).collect();
    cut.truncate(MAX_STOPS);
    cut
}

/// Every stop at the fraction of `line` it was authored at, which can lie outside 0 to 1. Colors
/// mixed in a space Rune doesn't draw, and uneven halfway points, are followed with stops in
/// between, up to `most` in all.
pub(crate) fn authored_stops(stops: &Stops, current: sheet_css::Rgba, line: f32, most: usize) -> Vec<(f32, sheet_css::Rgba)> {
    let list = &stops.list;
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
    let mut last = f32::NEG_INFINITY;
    let at: Vec<f32> = at.into_iter().map(|t| {
        last = t.unwrap_or(0.0).max(last);
        last
    }).collect();
    let colors: Vec<sheet_css::Rgba> = list.iter().map(|s| s.color.resolve(current)).collect();
    // The color between stops `i` and `i + 1` at `t`.
    let between = |i: usize, t: f32| {
        let span = at[i + 1] - at[i];
        let mut k = if span > 0.0 { ((t - at[i]) / span).clamp(0.0, 1.0) } else { 1.0 };
        if let Some(hint) = list[i].hint {
            let half = ((hint.resolve(line) - at[i]) / span.max(f32::EPSILON)).clamp(0.0, 1.0);
            k = if half <= 0.0 { 1.0 } else if half >= 1.0 { 0.0 } else { k.powf(0.5f32.ln() / half.ln()) };
        }
        stops.space.mix(colors[i], colors[i + 1], k)
    };
    let curved = |i: usize| at[i + 1] > at[i] && colors[i] != colors[i + 1] && (stops.space != Space::Srgb || list[i].hint.is_some());
    let bends = (0..n - 1).filter(|&i| curved(i)).count();
    let extra = if bends == 0 { 0 } else { most.saturating_sub(n) / bends };
    let mut out = Vec::with_capacity(n.max(most));
    for i in 0..n {
        out.push((at[i], colors[i]));
        if i + 1 < n && curved(i) {
            for k in 1..=extra {
                let t = at[i] + (at[i + 1] - at[i]) * k as f32 / (extra + 1) as f32;
                out.push((t, between(i, t)));
            }
        }
    }
    out
}

fn stops(list: &Stops, current: sheet_css::Rgba, line: f32) -> Vec<(f32, Color)> {
    gradient_stops(list, current, line).into_iter().map(|(at, rgba)| (at, color(rgba))).collect()
}

/// One tile of a layer under `background-size`, or `None` when it names no size the painter
/// resolves. Percentages are of the box. An `auto` side keeps an image's proportions; a gradient
/// has none, so it takes the box's side.
fn tile_size(size: &str, w: f32, h: f32, natural: Option<(f32, f32)>) -> Option<(f32, f32)> {
    let side = |v: &str, full: f32| -> Option<Option<f32>> {
        if v.eq_ignore_ascii_case("auto") {
            return Some(None);
        }
        let px = parse_length(v, &Units { em: 16.0, rem: 16.0, vw: 0.0, vh: 0.0 })?.resolve(full)?;
        (px.is_finite() && px >= 0.0).then_some(Some(px))
    };
    let mut parts = size.split_whitespace();
    let (x, y) = (parts.next()?, parts.next().unwrap_or("auto"));
    if parts.next().is_some() {
        return None;
    }
    let ratio = natural.filter(|(nw, nh)| *nw > 0.0 && *nh > 0.0).map(|(nw, nh)| nw / nh);
    match (side(x, w)?, side(y, h)?) {
        (Some(tw), Some(th)) => Some((tw, th)),
        (Some(tw), None) => Some((tw, ratio.map_or(h, |r| tw / r))),
        (None, Some(th)) => Some((ratio.map_or(w, |r| th * r), th)),
        (None, None) => None,
    }
}

/// The color drawn as the box's own fill, unless its backgrounds need it.
fn own_fill(s: &ComputedStyle) -> Option<sheet_css::Rgba> {
    let blended = s.effects.as_deref().is_some_and(blends);
    (!s.clips_to_text() && !blended && s.background_color.is_visible()).then_some(s.background_color)
}

fn blends(fx: &EffectsStyle) -> bool {
    !fx.background_blend.is_empty() && !fx.background_images.is_empty()
}

/// The backgrounds of a `w`×`h` box, the lowest first.
fn background_layers(s: &ComputedStyle, w: f32, h: f32, fx: &EffectsStyle) -> Vec<Layer> {
    if blends(fx) {
        return vec![Layer::Blended];
    }
    fx.background_images.iter().enumerate().rev().flat_map(|(k, img)| background_layer(img, s, w, h, fx, k)).collect()
}

/// The period, along a gradient line `natural` points long, that a `repeating-*` gradient's stops
/// repeat over.
pub(crate) fn period(list: &Stops, current: sheet_css::Rgba, natural: f32) -> Option<f32> {
    let base = authored_stops(list, current, natural, MAX_PERIOD);
    let (first, last) = (base.first()?, base.last()?);
    let period = (last.0 - first.0) * natural;
    (period.is_finite() && period > 0.01).then_some(period)
}

/// The part of a ramp `base` (positions in points) between `lo` and `hi`: the stops inside it and
/// the colours the ramp has at the two edges, so a cut gradient keeps its slope.
fn cut(base: &[(f32, sheet_css::Rgba)], lo: f32, hi: f32) -> Vec<(f32, sheet_css::Rgba)> {
    let between = |a: &(f32, sheet_css::Rgba), b: &(f32, sheet_css::Rgba), x: f32| {
        let t = ((x - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
        // CSS mixes premultiplied colours: a transparent stop adds none of its own.
        let alpha = a.1.a + (b.1.a - a.1.a) * t;
        if alpha <= 0.0 {
            return sheet_css::Rgba { a: 0.0, ..if t < 0.5 { a.1 } else { b.1 } };
        }
        let mix = |x: f32, y: f32| (x * a.1.a * (1.0 - t) + y * b.1.a * t) / alpha;
        sheet_css::Rgba { r: mix(a.1.r, b.1.r), g: mix(a.1.g, b.1.g), b: mix(a.1.b, b.1.b), a: alpha }
    };
    // At a hard stop the first edge takes the colour after it and the last edge the one before.
    let first = base.windows(2).find(|p| p[0].0 <= lo && lo < p[1].0).map(|p| between(&p[0], &p[1], lo));
    let last = base.windows(2).rev().find(|p| p[0].0 < hi && hi <= p[1].0).map(|p| between(&p[0], &p[1], hi));
    let mut out = Vec::with_capacity(base.len() + 2);
    out.extend(first.map(|c| (lo, c)));
    out.extend(base.iter().copied().filter(|(x, _)| *x > lo && *x < hi));
    out.extend(last.map(|c| (hi, c)));
    out
}

/// The most periods of a pattern one gradient line repeats.
const MAX_COPIES: f32 = 8_000.0;

/// The most elements the tiles of one background image paint.
const MAX_TILES: usize = 4_000;

/// The most stops one period of a repeating gradient grows to: a ring adds up to three of its
/// own, and Rune keeps 16.
const MAX_PERIOD: usize = 13;

/// The stops of one linear segment, leaving room in Rune's 16 for the edges that hide the rest.
const SEGMENT: usize = 12;

/// The tiles of `tw`×`th` that cover a `w`×`h` box.
fn tile_count(w: f32, h: f32, tw: f32, th: f32) -> usize {
    ((w / tw).ceil().max(1.0) as usize).saturating_mul((h / th).ceil().max(1.0) as usize)
}

/// The elements one layer of `tw`×`th` tiles paints in a `w`×`h` box, counting only the axes
/// `repeat` tiles. Layers that share an image's tile share this budget.
fn tile_total(repeat: BackgroundRepeat, w: f32, h: f32, tw: f32, th: f32) -> usize {
    let (x, y) = repeat.tiles();
    let count = |on: bool, side: f32, tile: f32| {
        if !on || tile < 1.0 { 1 } else { (side / tile).ceil().max(1.0) as usize }
    };
    count(x, w, tw).saturating_mul(count(y, h, th))
}

/// `repeating-*` gradients continue their stop pattern instead of clamping the last colour: this
/// lays the copies one period apart, from `from` to `from + line`, off a ramp resolved over
/// `natural`.
pub(crate) fn repeated(list: &Stops, current: sheet_css::Rgba, natural: f32, from: f32, line: f32) -> Vec<(f32, sheet_css::Rgba)> {
    // A pattern too fine to see repeated keeps its plain ramp.
    let fits = |period: &f32| line.is_finite() && line > 0.0 && line / period <= MAX_COPIES;
    let Some(period) = period(list, current, natural).filter(fits) else { return gradient_stops(list, current, natural) };
    let base = authored_stops(list, current, natural, MAX_PERIOD);
    let ramp: Vec<_> = base.iter().map(|&(at, rgba)| (at * natural - from, rgba)).collect();
    let start = ramp[0].0;
    let mut out = Vec::new();
    let mut copy = (-start / period).floor() as i32;
    while start + copy as f32 * period < line - 0.001 {
        let offset = copy as f32 * period;
        let (lo, hi) = ((start + offset).max(0.0), (start + offset + period).min(line));
        if hi - lo > 0.001 {
            out.extend(cut(&ramp, lo - offset, hi - offset).into_iter().map(|(x, rgba)| ((x + offset) / line, rgba)));
        }
        copy += 1;
    }
    if out.is_empty() { gradient_stops(list, current, natural) } else { out }
}

fn repeated_stops(list: &Stops, current: sheet_css::Rgba, natural: f32, from: f32, line: f32) -> Vec<(f32, Color)> {
    repeated(list, current, natural, from, line).into_iter().take(16).map(|(at, rgba)| (at, color(rgba))).collect()
}

/// A repeating linear gradient over `tile`, or the whole box: one layer while its stops fit in one
/// Rune gradient, else one per stretch of the line, each transparent outside its own.
fn linear_segments(angle: f32, ramp: &[(f32, sheet_css::Rgba)], tile: Option<(f32, f32)>, spot: Spot, most: usize) -> Vec<Layer> {
    let paint = |st: &[(f32, sheet_css::Rgba)]| st.iter().map(|&(at, rgba)| (at, color(rgba))).collect::<Vec<_>>();
    if ramp.len() <= 16 || ramp.len().div_ceil(SEGMENT - 1) > most {
        return if ramp.is_empty() { Vec::new() } else { vec![Layer::Linear(angle, paint(&ramp[..ramp.len().min(16)]), tile, spot)] };
    }
    let translucent = ramp.iter().any(|(_, rgba)| rgba.a < 1.0);
    let mut out = Vec::new();
    let mut at = 0;
    while at + 1 < ramp.len() {
        // A segment opens on the stop the one before it ended on, so the ramp between them stays.
        let end = (at + SEGMENT).min(ramp.len());
        let (first, last) = (ramp[at], ramp[end - 1]);
        let mut st = Vec::with_capacity(SEGMENT + 3);
        if at > 0 {
            st.push((0.0, color(first.1).alpha(0.0)));
            st.push((first.0, color(first.1).alpha(0.0)));
        }
        st.extend(paint(&ramp[at..end]));
        if translucent && end < ramp.len() {
            st.push((last.0, color(last.1).alpha(0.0)));
        }
        out.push(Layer::Linear(angle, st, tile, spot));
        at = end - 1;
    }
    out
}

/// The tile a `repeating-*` gradient paints when `background-size` leaves it `auto`: whole periods
/// of its pattern along the gradient line, grown to the box's edges so the tiles join seamlessly.
/// One period, or as many as keep a fine pattern's tiles few enough to paint.
fn pattern_tile(angle: f32, list: &Stops, current: sheet_css::Rgba, w: f32, h: f32) -> Option<(f32, f32)> {
    let (sin, cos) = (angle.sin().abs(), angle.cos().abs());
    let period = period(list, current, w * sin + h * cos)?;
    let each = authored_stops(list, current, w * sin + h * cos, MAX_PERIOD).len();
    let mut periods = 1.0;
    loop {
        let tw = if sin > 0.001 { (periods * period / sin).min(w) } else { w };
        let th = if cos > 0.001 { (periods * period / cos).min(h) } else { h };
        let stops = ((tw * sin + th * cos) / period).ceil() as usize * (each + 1);
        let segments = if stops <= 16 { 1 } else { stops.div_ceil(SEGMENT - 1) };
        if tw >= 2.0 && th >= 2.0 && tile_count(w, h, tw, th).saturating_mul(segments) <= MAX_TILES {
            return Some((tw, th));
        }
        if tw >= w && th >= h {
            return None;
        }
        periods *= 2.0;
    }
}

/// `repeating-radial-gradient` rings: a gradient carries at most 16 stops, so each period paints as
/// its own radial layer, transparent inside the ring it covers.
fn radial_rings(center: [f32; 2], r: [f32; 2], list: &Stops, current: sheet_css::Rgba, tile: Option<(f32, f32)>, spot: Spot, w: f32, h: f32) -> Vec<Layer> {
    let ramp: Vec<_> = authored_stops(list, current, r[0], MAX_PERIOD).into_iter().map(|(at, rgba)| (at * r[0], rgba)).collect();
    let single = || {
        let st = repeated_stops(list, current, r[0], 0.0, r[0]);
        if st.is_empty() { Vec::new() } else { vec![Layer::Radial(center, r, st, tile, spot)] }
    };
    let Some(period) = period(list, current, r[0]) else { return single() };
    let start = ramp[0].0;
    // The pattern repeats both ways from its first stop, so the ring at the centre can be partial.
    let first = -(start / period).ceil() as i32;
    let rings = ((r[0] - start) / period).ceil() as i32 - first;
    // Every ring layer draws the image's whole tile grid, so the rings and the tiles share one
    // element budget; past it the pattern falls back to a single repeated ramp.
    let tiles = tile.map_or(1, |(tw, th)| tile_total(spot.1, w, h, tw, th));
    // A ring adds up to three stops of its own to the pattern's, and Rune keeps 16.
    if !(1..=64).contains(&rings) || rings as usize * tiles > MAX_TILES || ramp.len() > MAX_PERIOD {
        return single();
    }
    // An opaque ring is covered by the next one; a translucent one has to end where that begins.
    let translucent = ramp.iter().any(|(_, rgba)| rgba.a < 1.0);
    (first..first + rings)
        .filter_map(|ring| {
            let offset = ring as f32 * period;
            let (lo, hi) = ((start + offset).max(0.0), (start + offset + period).min(r[0]));
            if hi - lo <= 0.001 {
                return None;
            }
            let band = cut(&ramp, lo - offset, hi - offset);
            let (inner, outer) = (band.first()?.1, band.last()?.1);
            let mut st = Vec::with_capacity(band.len() + 3);
            if lo > 0.0 {
                st.push((0.0, color(inner).alpha(0.0)));
                st.push((lo / hi, color(inner).alpha(0.0)));
            }
            st.extend(band.into_iter().map(|(x, rgba)| ((x + offset) / hi, color(rgba))));
            if hi >= r[0] {
                // The last ring reaches the corner; past it the pattern's own last colour holds.
                st.push((1.0, color(ramp[ramp.len() - 1].1)));
            } else if translucent {
                st.push((1.0, color(outer).alpha(0.0)));
            }
            Some(Layer::Radial(center, [hi, r[1] * hi / r[0]], st, tile, spot))
        })
        .collect()
}

/// Where a tiled layer starts in its box, and the axes it repeats on.
pub(crate) type Spot = ([f32; 2], BackgroundRepeat);

pub(crate) fn background_layer(img: &Image, s: &ComputedStyle, w: f32, h: f32, fx: &EffectsStyle, index: usize) -> Vec<Layer> {
    // A layer tiled by `background-size` (grid paper, dots) repeats its first tile on the axes
    // `background-repeat` names; `no-repeat` paints that one tile at its position in the box.
    let Tiles { rect: [x, y, ..], repeat } = Placement::background(fx).tiles(index, w, h, None);
    let moved = x.abs() > 0.01 || y.abs() > 0.01;
    let tile = fx.background_size_for(index).and_then(|size| tile_size(size, w, h, None)).or_else(|| moved.then_some((w, h)));
    let spot = ([x, y], repeat);
    // Only an axis that tiles needs a tile wide enough to repeat: a `no-repeat` rule can be 1px.
    let (across, down) = repeat.tiles();
    let sized = tile.filter(|&(tw, th)| {
        tw >= if across { 1.0 } else { 0.0 } && th >= if down { 1.0 } else { 0.0 } && tile_total(repeat, w, h, tw, th) <= MAX_TILES
    });
    match img {
        Image::Linear { angle, stops: st, repeating } => {
            // The gradient line: as long as the box's projection onto the angle.
            let line = |(bw, bh): (f32, f32)| (bw * angle.sin()).abs() + (bh * angle.cos()).abs();
            if !*repeating {
                let st = stops(st, s.color, line(sized.unwrap_or((w, h))));
                return if st.is_empty() { Vec::new() } else { vec![Layer::Linear(*angle, st, sized, spot)] };
            }
            // A repeating gradient without a size of its own tiles its pattern. Its line starts at
            // the box's corner the angle points away from, while the tiles start at the top left:
            // `from` is how far along the line the first tile begins. Those tiles are the painter's
            // own, so they cover the box whatever `background-repeat` says.
            let (tile, natural, from, spot) = match tile {
                Some(_) => (sized, line(sized.unwrap_or((w, h))), 0.0, spot),
                None => {
                    let tile = pattern_tile(*angle, st, s.color, w, h);
                    let from = tile.map_or(0.0, |(tw, th)| (w - tw) * (-angle.sin()).max(0.0) + (h - th) * angle.cos().max(0.0));
                    (tile, line((w, h)), from, ([0.0; 2], BackgroundRepeat::Repeat))
                }
            };
            let (tw, th) = tile.unwrap_or((w, h));
            let ramp = repeated(st, s.color, natural, from, line((tw, th)));
            linear_segments(*angle, &ramp, tile, spot, MAX_TILES / tile_total(spot.1, w, h, tw, th).max(1))
        }
        Image::Radial { center, circle, reach, stops: st, repeating } => {
            // `background-size` shrinks the gradient to its tile, which then repeats (dot grids).
            let (bw, bh) = sized.unwrap_or((w, h));
            let r = reach.radii(*center, *circle, bw, bh);
            if *repeating {
                return radial_rings(*center, r, st, s.color, sized, spot, w, h);
            }
            let st = stops(st, s.color, r[0]);
            if st.is_empty() {
                return Vec::new();
            }
            vec![Layer::Radial(*center, r, st, sized, spot)]
        }
        Image::Conic { from, center, stops: st } => {
            let st = stops(st, s.color, 0.0);
            if st.is_empty() { Vec::new() } else { vec![Layer::Conic(*center, *from, st, sized, spot)] }
        }
        Image::Url(_) => vec![Layer::Image(index)],
    }
}

/// `paint` over the whole box, or over each `tile` that shows in it.
fn tiled(base: El, tile: Option<(f32, f32)>, (at, repeat): Spot, w: f32, h: f32, radii: [f32; 4], paint: impl Fn(El) -> El) -> El {
    let Some((tw, th)) = tile else { return paint(base.corners(radii)) };
    let tiles = Tiles { rect: [at[0], at[1], tw, th], repeat };
    base.clip_corners(radii).children(tiles.corners(w, h).into_iter().map(|[x, y]| paint(el().absolute(x, y).size(tw, th))))
}

fn draw_layer(layer: Layer, s: &ComputedStyle, w: f32, h: f32, radii: [f32; 4], images: &crate::Images) -> Option<El> {
    let base = el().absolute(0.0, 0.0).size(w, h);
    match layer {
        Layer::Blended => {
            let base = base.corners(radii);
            match effect::blended(s, w, h, images) {
                Some(mixed) => Some(base.pixels(&mixed)),
                // A picture is missing: the color below still shows.
                None => s.background_color.is_visible().then(|| base.fill(color(s.background_color))),
            }
        }
        Layer::Linear(angle, st, tile, spot) => Some(tiled(base, tile, spot, w, h, radii, |e| e.linear_gradient(angle, &st))),
        Layer::Radial(center, r, st, tile, spot) => Some(tiled(base, tile, spot, w, h, radii, |e| e.radial_gradient(center, r, &st))),
        Layer::Conic(center, from, st, tile, spot) => Some(tiled(base, tile, spot, w, h, radii, |e| e.conic_gradient(center, from, &st))),
        Layer::Image(index) => {
            let fx = s.effects.as_deref()?;
            let Image::Url(src) = fx.background_images.get(index)? else { return None };
            let (px, natural) = images.get(src)?;
            let tiles = Placement::background(fx).tiles(index, w, h, Some(natural));
            let Tiles { rect: [x, y, tw, th], repeat } = tiles;
            let layer = base.clip_corners(radii);
            if repeat == BackgroundRepeat::Repeat {
                return Some(layer.pixels_wrap(&px, [x, y, tw, th], rune::PixelsWrap::Repeat));
            }
            Some(layer.children(tiles.corners(w, h).into_iter().map(|[x, y]| el().absolute(x, y).size(tw, th).pixels(&px))))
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
    fn from_value(value: Option<&String>, inherited: Self, gradients: &std::collections::HashMap<String, sheet_css::Rgba>) -> Self {
        match value.map(|v| v.trim()) {
            None | Some("inherit" | "unset" | "revert") => inherited,
            Some("none") => Self::None,
            Some(v) if v.starts_with("url(") => {
                let resolved = v.strip_prefix("url(")
                    .and_then(|rest| rest.split_once(')'))
                    .map(|(inside, _)| inside.trim().trim_matches(|c| c == '"' || c == '\''))
                    .and_then(|ref_str| ref_str.strip_prefix('#'))
                    .and_then(|id| gradients.get(id).copied())
                    .map(ColorValue::Rgba);
                let paint = resolved.or_else(|| {
                    let fallback = v.rsplit_once(')').map(|(_, fallback)| fallback.trim()).unwrap_or("");
                    if fallback.is_empty() { inherited.color() } else { parse_color(fallback) }
                });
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

const IDENTITY_MATRIX: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn mat_mul(p: [f32; 6], c: [f32; 6]) -> [f32; 6] {
    [
        p[0] * c[0] + p[2] * c[1],
        p[1] * c[0] + p[3] * c[1],
        p[0] * c[2] + p[2] * c[3],
        p[1] * c[2] + p[3] * c[3],
        p[0] * c[4] + p[2] * c[5] + p[4],
        p[1] * c[4] + p[3] * c[5] + p[5],
    ]
}

fn parse_svg_transform(raw: Option<&String>) -> [f32; 6] {
    let Some(mut s) = raw.map(|v| v.as_str()) else { return IDENTITY_MATRIX };
    let mut m = IDENTITY_MATRIX;
    while let Some(open) = s.find('(') {
        let name = s[..open].trim().trim_start_matches(|c: char| c == ',' || c.is_whitespace());
        let Some(close) = s[open + 1..].find(')') else { break };
        let args: Vec<f32> = s[open + 1..open + 1 + close]
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter_map(|t| t.parse::<f32>().ok())
            .collect();
        s = &s[open + 1 + close + 1..];
        let step = match name {
            "translate" if !args.is_empty() => [1.0, 0.0, 0.0, 1.0, args[0], *args.get(1).unwrap_or(&0.0)],
            "scale" if !args.is_empty() => [args[0], 0.0, 0.0, *args.get(1).unwrap_or(&args[0]), 0.0, 0.0],
            "rotate" if !args.is_empty() => {
                let rad = args[0].to_radians();
                let (sin, cos) = rad.sin_cos();
                let rot = [cos, sin, -sin, cos, 0.0, 0.0];
                if args.len() >= 3 {
                    let (cx, cy) = (args[1], args[2]);
                    mat_mul(mat_mul([1.0, 0.0, 0.0, 1.0, cx, cy], rot), [1.0, 0.0, 0.0, 1.0, -cx, -cy])
                } else {
                    rot
                }
            }
            "matrix" if args.len() >= 6 => [args[0], args[1], args[2], args[3], args[4], args[5]],
            _ => continue,
        };
        m = mat_mul(m, step);
    }
    m
}

fn transform_svg_path(d: &str, m: [f32; 6]) -> String {
    use std::fmt::Write;
    let bytes = d.as_bytes();
    let mut i = 0;
    let skip_ws = |i: &mut usize| {
        while *i < bytes.len() && (bytes[*i].is_ascii_whitespace() || bytes[*i] == b',') {
            *i += 1;
        }
    };
    let read_num = |i: &mut usize| -> Option<f32> {
        skip_ws(i);
        let start = *i;
        if *i < bytes.len() && matches!(bytes[*i], b'+' | b'-') { *i += 1; }
        let mut digits = false;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() { *i += 1; digits = true; }
        if *i < bytes.len() && bytes[*i] == b'.' {
            *i += 1;
            while *i < bytes.len() && bytes[*i].is_ascii_digit() { *i += 1; digits = true; }
        }
        if !digits { *i = start; return None; }
        if *i < bytes.len() && matches!(bytes[*i], b'e' | b'E') {
            let exp = *i;
            *i += 1;
            if *i < bytes.len() && matches!(bytes[*i], b'+' | b'-') { *i += 1; }
            let mut ed = false;
            while *i < bytes.len() && bytes[*i].is_ascii_digit() { *i += 1; ed = true; }
            if !ed { *i = exp; }
        }
        d[start..*i].parse().ok()
    };
    let read_flag = |i: &mut usize| -> Option<u8> {
        skip_ws(i);
        if *i < bytes.len() && matches!(bytes[*i], b'0' | b'1') {
            let v = bytes[*i] - b'0';
            *i += 1;
            Some(v)
        } else {
            None
        }
    };
    let pt = |x: f32, y: f32| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
    let sx = m[0].hypot(m[1]);
    let sy = m[2].hypot(m[3]);
    let rot = m[1].atan2(m[0]).to_degrees();
    let flip = (m[0] * m[3] - m[1] * m[2]) < 0.0;

    let mut out = String::with_capacity(d.len() + 32);
    let (mut cx, mut cy, mut sx0, mut sy0) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut cmd = b' ';
    loop {
        skip_ws(&mut i);
        if i >= bytes.len() { break; }
        if bytes[i].is_ascii_alphabetic() {
            cmd = bytes[i];
            i += 1;
        } else if cmd == b' ' {
            break;
        }
        match cmd {
            b'Z' | b'z' => {
                out.push('Z');
                cx = sx0; cy = sy0;
                cmd = b' ';
            }
            b'M' | b'm' => {
                let Some(x) = read_num(&mut i) else { break };
                let Some(y) = read_num(&mut i) else { break };
                let (nx, ny) = if cmd == b'm' { (cx + x, cy + y) } else { (x, y) };
                let (tx, ty) = pt(nx, ny);
                let _ = write!(out, "M{tx} {ty}");
                cx = nx; cy = ny; sx0 = nx; sy0 = ny;
                cmd = if cmd == b'm' { b'l' } else { b'L' };
            }
            b'L' | b'l' => {
                let Some(x) = read_num(&mut i) else { break };
                let Some(y) = read_num(&mut i) else { break };
                let (nx, ny) = if cmd == b'l' { (cx + x, cy + y) } else { (x, y) };
                let (tx, ty) = pt(nx, ny);
                let _ = write!(out, "L{tx} {ty}");
                cx = nx; cy = ny;
            }
            b'H' | b'h' => {
                let Some(x) = read_num(&mut i) else { break };
                let nx = if cmd == b'h' { cx + x } else { x };
                let (tx, ty) = pt(nx, cy);
                let _ = write!(out, "L{tx} {ty}");
                cx = nx;
            }
            b'V' | b'v' => {
                let Some(y) = read_num(&mut i) else { break };
                let ny = if cmd == b'v' { cy + y } else { y };
                let (tx, ty) = pt(cx, ny);
                let _ = write!(out, "L{tx} {ty}");
                cy = ny;
            }
            b'C' | b'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    read_num(&mut i), read_num(&mut i), read_num(&mut i), read_num(&mut i), read_num(&mut i), read_num(&mut i)
                ) else { break };
                let (ax1, ay1, ax2, ay2, ax, ay) = if cmd == b'c' {
                    (cx + x1, cy + y1, cx + x2, cy + y2, cx + x, cy + y)
                } else {
                    (x1, y1, x2, y2, x, y)
                };
                let ((t1x, t1y), (t2x, t2y), (tx, ty)) = (pt(ax1, ay1), pt(ax2, ay2), pt(ax, ay));
                let _ = write!(out, "C{t1x} {t1y} {t2x} {t2y} {tx} {ty}");
                cx = ax; cy = ay;
            }
            b'S' | b's' | b'Q' | b'q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    read_num(&mut i), read_num(&mut i), read_num(&mut i), read_num(&mut i)
                ) else { break };
                let rel = matches!(cmd, b's' | b'q');
                let (ax1, ay1, ax, ay) = if rel { (cx + x1, cy + y1, cx + x, cy + y) } else { (x1, y1, x, y) };
                let ((t1x, t1y), (tx, ty)) = (pt(ax1, ay1), pt(ax, ay));
                let op = if matches!(cmd, b'S' | b's') { 'S' } else { 'Q' };
                let _ = write!(out, "{op}{t1x} {t1y} {tx} {ty}");
                cx = ax; cy = ay;
            }
            b'T' | b't' => {
                let (Some(x), Some(y)) = (read_num(&mut i), read_num(&mut i)) else { break };
                let (ax, ay) = if cmd == b't' { (cx + x, cy + y) } else { (x, y) };
                let (tx, ty) = pt(ax, ay);
                let _ = write!(out, "T{tx} {ty}");
                cx = ax; cy = ay;
            }
            b'A' | b'a' => {
                let (Some(rx), Some(ry), Some(xrot), Some(la), Some(sw), Some(x), Some(y)) = (
                    read_num(&mut i), read_num(&mut i), read_num(&mut i), read_flag(&mut i), read_flag(&mut i), read_num(&mut i), read_num(&mut i)
                ) else { break };
                let (ax, ay) = if cmd == b'a' { (cx + x, cy + y) } else { (x, y) };
                let (tx, ty) = pt(ax, ay);
                let nsw = if flip { 1 - sw } else { sw };
                let _ = write!(out, "A{} {} {} {la} {nsw} {tx} {ty}", rx * sx, ry * sy, xrot + rot);
                cx = ax; cy = ay;
            }
            _ => break,
        }
    }
    out
}

fn collect_svg_gradients(styled: &StyledTree, root: usize) -> std::collections::HashMap<String, sheet_css::Rgba> {
    let mut raw_stops: std::collections::HashMap<String, Vec<sheet_css::Rgba>> = std::collections::HashMap::new();
    let mut hrefs: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    fn stop_attr<'a>(styled: &'a StyledTree, idx: usize, attr: &str) -> Option<&'a str> {
        let attrs = &styled.nodes[idx].attributes;
        if let Some(v) = attrs.get(attr) {
            return Some(v.as_str());
        }
        attrs.get("style").and_then(|s| {
            s.split(';').find_map(|decl| {
                let (k, v) = decl.split_once(':')?;
                (k.trim().eq_ignore_ascii_case(attr)).then_some(v.trim())
            })
        })
    }
    fn walk(
        styled: &StyledTree,
        i: usize,
        raw_stops: &mut std::collections::HashMap<String, Vec<sheet_css::Rgba>>,
        hrefs: &mut std::collections::HashMap<String, String>,
    ) {
        let node = &styled.nodes[i];
        if let Some(tag) = node.tag() {
            if tag.eq_ignore_ascii_case("lineargradient") || tag.eq_ignore_ascii_case("radialgradient") {
                if let Some(id) = node.attributes.get("id").filter(|s| !s.is_empty()) {
                    let mut stops = Vec::new();
                    for &c in &node.children {
                        let cn = &styled.nodes[c];
                        if cn.tag().is_some_and(|t| t.eq_ignore_ascii_case("stop")) {
                            let color = stop_attr(styled, c, "stop-color")
                                .and_then(parse_color)
                                .map(|cv| cv.resolve(cn.style.color))
                                .unwrap_or(sheet_css::Rgba::BLACK);
                            let alpha = stop_attr(styled, c, "stop-opacity")
                                .map(str::to_owned)
                                .as_ref()
                                .and_then(|s| svg_alpha(Some(s)))
                                .unwrap_or(1.0);
                            stops.push(color.with_alpha(color.a * alpha));
                        }
                    }
                    if !stops.is_empty() {
                        raw_stops.insert(id.clone(), stops);
                    } else if let Some(h) = node.attributes.get("href").or_else(|| node.attributes.get("xlink:href"))
                        && let Some(target) = h.trim().strip_prefix('#')
                    {
                        hrefs.insert(id.clone(), target.to_owned());
                    }
                }
                return;
            }
        }
        for &child in &node.children {
            walk(styled, child, raw_stops, hrefs);
        }
    }
    walk(styled, root, &mut raw_stops, &mut hrefs);
    let average = |stops: &[sheet_css::Rgba]| -> sheet_css::Rgba {
        let n = stops.len() as f32;
        let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for s in stops {
            r += s.r as f32;
            g += s.g as f32;
            b += s.b as f32;
            a += s.a;
        }
        sheet_css::Rgba {
            r: (r / n).clamp(0.0, 1.0),
            g: (g / n).clamp(0.0, 1.0),
            b: (b / n).clamp(0.0, 1.0),
            a: (a / n).clamp(0.0, 1.0),
        }
    };
    let mut out = std::collections::HashMap::new();
    for (id, stops) in &raw_stops {
        out.insert(id.clone(), average(stops));
    }
    for (id, target) in hrefs {
        for _ in 0..4 {
            if let Some(stops) = raw_stops.get(&target) {
                out.insert(id, average(stops));
                break;
            }
            match out.get(&target).copied() {
                Some(c) => { out.insert(id, c); break; }
                None => break,
            }
        }
    }
    out
}

#[derive(Clone, Copy)]
struct SvgInherit<'a> {
    fill: SvgPaint,
    stroke: SvgPaint,
    fill_alpha: f32,
    stroke_alpha: f32,
    width: f32,
    opacity: f32,
    round: bool,
    matrix: [f32; 6],
    dashes: Option<&'a str>,
    dash_offset: f32,
}

/// A finite SVG length in user units, its `px` optional and in any case.
fn svg_length(value: &str) -> Option<f32> {
    let value = value.trim().to_ascii_lowercase();
    value.strip_suffix("px").unwrap_or(&value).parse().ok().filter(|v: &f32| v.is_finite())
}

/// `stroke-dasharray` lengths. Empty (a solid line) for `none` and for lists that don't parse;
/// `StrokeStyle` draws the ones with a negative length solid.
pub(crate) fn svg_dashes(value: &str) -> Vec<f32> {
    if value.split(',').any(|part| part.trim().is_empty()) {
        return Vec::new();
    }
    let lengths = value.split(|c: char| c == ',' || c.is_whitespace()).filter(|v| !v.is_empty());
    lengths.map(svg_length).collect::<Option<_>>().unwrap_or_default()
}

/// The `stroke-dasharray` an element draws with, given its own value and its parent's.
fn inherit_dashes<'a>(own: Option<&'a String>, parent: Option<&'a str>) -> Option<&'a str> {
    match own.map(|v| v.trim()) {
        None => parent,
        Some(v) if v.eq_ignore_ascii_case("inherit") || v.eq_ignore_ascii_case("unset") => parent,
        Some(v) if v.eq_ignore_ascii_case("initial") => None,
        own => own,
    }
}

/// The `stroke-dashoffset` an element draws with. `inherit`, `unset` and values that don't parse
/// take the parent's.
fn inherit_dash_offset(own: Option<&String>, parent: f32) -> f32 {
    match own {
        Some(v) if v.trim().eq_ignore_ascii_case("initial") => 0.0,
        own => own.and_then(|v| svg_length(v)).unwrap_or(parent),
    }
}

/// Past this many dashes and gaps a line draws solid, as in `StrokeStyle` (2048 dashes).
const MAX_SVG_DASHES: f32 = 4096.0;

/// The drawn parts of a line dashed by `dash` (on, off, …), its edges measured by `length`.
/// `None` when it has too many dashes to draw, or no length that can be measured.
fn cut_dashes(points: &[[f32; 2]], closed: bool, dash: &[f32], offset: f32, length: &impl Fn([f32; 2], [f32; 2]) -> f32) -> Option<Path> {
    let edges = || points.iter().zip(points.iter().skip(1).chain(points.first().filter(|_| closed))).map(|(&a, &b)| (a, b, length(a, b)));
    let (total, period) = (edges().map(|(.., l)| l).sum::<f32>(), dash.iter().sum::<f32>());
    let count = total / period * dash.len() as f32;
    if !count.is_finite() || count > MAX_SVG_DASHES {
        return None;
    }
    let (mut k, mut phase) = (0, offset.rem_euclid(period));
    while phase > 0.0 && phase >= dash[k] {
        phase -= dash[k];
        k = (k + 1) % dash.len();
    }
    let mut left = dash[k] - phase;
    let starts_on = k % 2 == 0;
    let mut open = points.first().filter(|_| starts_on).map(|&p| vec![p]);
    let mut pieces: Vec<Vec<[f32; 2]>> = Vec::new();
    for (a, b, len) in edges() {
        let mut at = 0.0;
        while len - at > left {
            at += left;
            let t = at / len;
            let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            if let Some(mut piece) = open.take() {
                piece.push(p);
                pieces.push(piece);
            }
            k = (k + 1) % dash.len();
            left = dash[k];
            if k % 2 == 0 {
                open = Some(vec![p]);
            }
        }
        left -= len - at;
        if let Some(piece) = &mut open {
            piece.push(b);
        }
    }
    if let Some(mut last) = open {
        // A dash that crosses the start of a closed line is one piece, joined there.
        if closed && starts_on {
            if pieces.is_empty() {
                return Some(Path::new().polygon(points));
            }
            last.extend(pieces.remove(0).into_iter().skip(1));
        }
        pieces.push(last);
    }
    Some(pieces.into_iter().fold(Path::new(), |path, piece| {
        let mut points = piece.into_iter();
        let path = points.next().into_iter().fold(path, Path::move_to);
        points.fold(path, Path::line_to)
    }))
}

/// Strokes `path` with `dashes`, which measure it before its transforms, in `pathLength` units
/// when it has one.
fn stroke_dashed(shape: Shape, path: &SvgPath, dashes: &str, cap: LineCap, ink: Color) -> Shape {
    let line = Path::from_svg(&path.data);
    let [a, b, c, d, ..] = path.matrix;
    let det = a * d - b * c;
    // The length of a drawn edge before the transforms.
    let length = |p: [f32; 2], q: [f32; 2]| {
        let (x, y) = (q[0] - p[0], q[1] - p[1]);
        ((d * x - c * y) / det).hypot((a * y - b * x) / det)
    };
    let unit = path.path_length.map_or(1.0, |declared| {
        let edges = line.subpaths.iter().flat_map(|s| s.points.iter().zip(s.points.iter().skip(1).chain(s.points.first().filter(|_| s.closed))));
        edges.map(|(&p, &q)| length(p, q)).sum::<f32>() / declared
    });
    let style = |scale: f32| {
        let lengths: Vec<f32> = svg_dashes(dashes).into_iter().map(|v| v * scale).collect();
        StrokeStyle::new().with_cap(cap).with_dash_array(lengths).with_dash_offset(path.dash_offset * scale)
    };
    // Scaled alike in every direction, or flattened to nothing: the dashes scale with the line.
    let skew = (a * a + b * b - c * c - d * d).abs().max((a * c + b * d).abs());
    if det == 0.0 || skew <= det.abs() * 1e-3 {
        return shape.stroke_path_styled(&line, path.width, &style(unit * det.abs().sqrt()), ink);
    }
    let style = style(unit);
    let solid = StrokeStyle::new().with_cap(cap);
    if !style.is_dashed() {
        return shape.stroke_path_styled(&line, path.width, &solid, ink);
    }
    line.subpaths.iter().fold(shape, |shape, s| {
        match cut_dashes(&s.points, s.closed, style.dash_array(), style.dash_offset(), &length) {
            Some(dashed) => shape.stroke_path_styled(&dashed, path.width, &solid, ink),
            None => shape.stroke_styled(s.points.clone(), s.closed, path.width, solid.clone(), ink),
        }
    })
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
    dashes: Option<&'a str>,
    dash_offset: f32,
    /// The length its author gave it, which dashes are measured against.
    path_length: Option<f32>,
    /// The transforms `data` is drawn through.
    matrix: [f32; 6],
    opacity: f32,
    fill_alpha: f32,
    stroke_alpha: f32,
}

fn svg_paths<'a>(styled: &'a StyledTree, root: usize, visit: &mut impl FnMut(SvgPath<'a>)) {
    let gradients = collect_svg_gradients(styled, root);
    fn walk<'a>(
        styled: &'a StyledTree,
        i: usize,
        inh: SvgInherit<'a>,
        root: bool,
        gradients: &std::collections::HashMap<String, sheet_css::Rgba>,
        visit: &mut impl FnMut(SvgPath<'a>),
    ) {
        let node = &styled.nodes[i];
        let (Some(tag), Some(id)) = (node.tag(), node.node_id()) else { return };
        if matches!(tag, "defs" | "symbol" | "clippath" | "mask" | "pattern" | "marker" | "filter" | "lineargradient" | "radialgradient")
            || node.style.display == sheet_css::style::Display::None
        {
            return;
        }
        let a = |k: &str| node.attributes.get(k);
        let matrix = if root {
            IDENTITY_MATRIX
        } else {
            mat_mul(inh.matrix, parse_svg_transform(a("transform")))
        };
        let here = SvgInherit {
            fill: SvgPaint::from_value(a("fill"), inh.fill, gradients),
            stroke: SvgPaint::from_value(a("stroke"), inh.stroke, gradients),
            fill_alpha: svg_alpha(a("fill-opacity")).unwrap_or(inh.fill_alpha),
            stroke_alpha: svg_alpha(a("stroke-opacity")).unwrap_or(inh.stroke_alpha),
            width: a("stroke-width").and_then(|w| w.trim_end_matches("px").parse().ok()).unwrap_or(inh.width),
            // The outer layout box applies the SVG root opacity.
            opacity: if root { 1.0 } else { inh.opacity * node.style.opacity },
            round: a("stroke-linecap").map(|c| c == "round").unwrap_or(inh.round),
            matrix,
            dashes: inherit_dashes(a("stroke-dasharray"), inh.dashes),
            dash_offset: inherit_dash_offset(a("stroke-dashoffset"), inh.dash_offset),
        };
        if node.style.visible && let Some(raw_data) = shape_d(tag, &a) {
            let data = if here.matrix == IDENTITY_MATRIX {
                raw_data
            } else {
                transform_svg_path(&raw_data, here.matrix)
            };
            let can_fill = tag != "line";
            visit(SvgPath {
                id, data, width: here.width, round: here.round, opacity: here.opacity,
                dashes: here.dashes, dash_offset: here.dash_offset,
                path_length: a("pathLength").and_then(|v| v.trim().parse().ok()).filter(|v: &f32| v.is_finite() && *v >= 0.0),
                matrix: here.matrix,
                fill: here.fill.rgba(node.style.color).filter(|_| can_fill),
                stroke: here.stroke.rgba(node.style.color).filter(|_| here.width > 0.0),
                editable_fill: can_fill && !matches!(here.fill, SvgPaint::PaintServer(_)),
                editable_stroke: here.width > 0.0 && !matches!(here.stroke, SvgPaint::PaintServer(_)),
                fill_alpha: here.fill_alpha, stroke_alpha: here.stroke_alpha,
            });
        }
        for &child in &node.children {
            walk(styled, child, here, false, gradients, visit);
        }
    }
    walk(styled, root, SvgInherit {
        fill: SvgPaint::Solid(ColorValue::Rgba(sheet_css::Rgba::BLACK)), stroke: SvgPaint::None,
        fill_alpha: 1.0, stroke_alpha: 1.0, width: 1.0, opacity: 1.0, round: false,
        matrix: IDENTITY_MATRIX, dashes: None, dash_offset: 0.0,
    }, true, &gradients, visit);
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

fn svg(doc: &Document, styled: &StyledTree, b: &LaidBox) -> Leaf {
    if let Some(px) = picture::draw(doc, styled, b) {
        let s = &styled.nodes[b.styled].style;
        let shadows = s.drop_shadows().iter().rev().filter_map(|shadow| {
            let ink = shadow.color.resolve(s.color);
            Some((shadow.x, shadow.y, ink.a, shadow.blur, effect::silhouette(&px, ink)?))
        }).collect();
        return Leaf::Picture(px, shadows);
    }
    let node = &styled.nodes[b.styled];
    let (w, h) = (b.rect[2], b.rect[3]);
    let vb: Vec<f32> = node
        .attributes
        .get("viewBox")
        .map(|v| v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.parse().ok()).collect())
        .unwrap_or_default();
    let (vw, vh) = if vb.len() == 4 && vb[2] > 0.0 && vb[3] > 0.0 { (vb[2], vb[3]) } else { (w.max(1.0), h.max(1.0)) };
    let mut geometry = Vec::new();
    svg_paths(styled, b.styled, &mut |path| geometry.push(path));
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
                let ink = tint(stroke, path.stroke_alpha);
                shape = if let Some(dashes) = path.dashes {
                    stroke_dashed(shape, path, dashes, cap, ink)
                } else {
                    shape.stroke_svg(&path.data, path.width, cap, ink)
                };
            }
        }
        shape
    };
    let shadows = node.style.drop_shadows().iter().rev().map(|shadow| {
        let ink = color(shadow.color.resolve(node.style.color));
        (shadow.x, shadow.y, ink.a, shadow.blur, paths(Some(ink)))
    }).collect();
    Leaf::Svg(paths(None), shadows)
}

thread_local! {
    /// Set while a layer's backdrop is drawn again.
    static BEHIND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Paint<'_> {
    /// How box `c` mixes with what its parent drew before it, when only a shader can.
    fn mix(&self, c: usize) -> Option<Mix> {
        let b = &self.layout.boxes[c];
        match self.styled.nodes[b.styled].style.effects.as_deref()?.blend {
            Blend::Mixed(mix) if !b.anonymous => Some(mix),
            _ => None,
        }
    }

    /// Whether what lies behind box `i` shows through it and mixes with its layers: it has no
    /// solid color, and no effect or place in the stack that makes a group of them.
    fn see_through(&self, i: usize) -> bool {
        let b = &self.layout.boxes[i];
        let s = &self.styled.nodes[b.styled].style;
        b.anonymous || s.background_color.a < 1.0 && s.opacity >= 1.0 && s.transforms().is_empty()
            && (s.position == Position::Static || s.z_index.is_none())
            && s.effects.as_deref().is_none_or(|fx| {
                fx.blend == Blend::Normal && fx.clip.is_none() && fx.mask_images.is_empty() && fx.color_filters.is_empty()
                    && fx.filter_blur == 0.0 && fx.backdrop_blur == 0.0 && fx.brightness == 1.0 && fx.drop_shadows.is_empty()
            })
    }

    /// Adds child `c` of box `i` to the children drawn before it.
    fn stack(&self, i: usize, c: usize, child: El, live: &dyn Fn(&str) -> Option<El>, drawn: &mut Vec<El>) {
        let Some(mix) = self.mix(c) else { return drawn.push(child) };
        let b = &self.layout.boxes[i];
        let s = &self.styled.nodes[b.styled].style;
        let [x, y, w, h] = b.rect;
        // Each such layer draws what is behind it again, so a deep stack would grow without end.
        const MOST: usize = 4;
        if b.children.iter().filter(|&&k| self.mix(k).is_some()).position(|&k| k == c).is_none_or(|n| n >= MOST) {
            return drawn.push(child);
        }
        let [x0, y0, x1, y1] = self.layout.boxes[c].paint_bounds;
        let inside = [x0.max(x), y0.max(y), x1.min(x + w), y1.min(y + h)];
        let whole = [x0, y0, x1, y1] == inside || s.overflow_x != sheet_css::style::Overflow::Visible;
        let area = if whole { inside } else { [x0, y0, x1, y1] };
        let [x0, y0, x1, y1] = area;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        // Through clear boxes the layer also mixes with what their parents drew before them.
        let mut under = vec![(i, c)];
        while let Some(&(at, _)) = under.last()
            && self.see_through(at)
            && !BEHIND.get()
            && let Some(parent) = self.layout.boxes.iter().position(|b| b.children.contains(&at)).filter(|&parent| parent != 0)
        {
            under.push((parent, at));
        }
        let lowest = under[under.len() - 1].0;
        let mut behind = Vec::new();
        for &(at, next) in under.iter().rev() {
            let b = &self.layout.boxes[at];
            let s = &self.styled.nodes[b.styled].style;
            let [bx, by, w, h] = b.rect;
            let mut parts = Vec::new();
            if !b.anonymous && at != lowest && let Some(fill) = own_fill(s) {
                parts.push(el().absolute(0.0, 0.0).size(w, h).corners(corners(s, w, h)).fill(color(fill)));
            }
            if let Some(fx) = s.effects.as_deref().filter(|fx| !b.anonymous && !fx.clip_text) {
                parts.extend(background_layers(s, w, h, fx).into_iter().filter_map(|layer| draw_layer(layer, s, w, h, corners(s, w, h), self.images)));
            }
            if at == i {
                parts.extend(drawn.iter().cloned());
                behind.append(&mut parts);
                continue;
            }
            // Drawing those again doesn't look further back, or a row of them would never end.
            BEHIND.set(true);
            for &k in in_paint_order(self.layout, self.styled, &b.children).iter().take_while(|&&k| k != next) {
                if !outside(&self.layout.boxes[k], area) && let Some(child) = self.boxed(k, [bx, by], live) {
                    self.stack(at, k, child, live, &mut parts);
                }
            }
            BEHIND.set(false);
            if !parts.is_empty() {
                behind.push(el().absolute(bx - x, by - y).size(w, h).children(parts));
            }
        }
        // The color all that stands on, through any clear boxes around it.
        let mut ground = sheet_css::Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
        for i in std::iter::successors(Some(self.layout.boxes[lowest].styled), |&i| self.styled.nodes[i].parent) {
            let under = self.styled.nodes[i].style.background_color;
            let a = ground.a + under.a * (1.0 - ground.a);
            if a > 0.0 {
                let over = |top: f32, below: f32| (top * ground.a + below * under.a * (1.0 - ground.a)) / a;
                ground = sheet_css::Rgba { r: over(ground.r, under.r), g: over(ground.g, under.g), b: over(ground.b, under.b), a };
            }
            if a >= 1.0 {
                break;
            }
        }
        let mixed = effect::Mixed { mix, behind, layer: child, ground, area: [x0 - x, y0 - y, x1 - x0, y1 - y0] };
        let own = !b.anonymous && s.background_color.a >= 1.0;
        drawn.push(match mixed.exact().filter(|_| own && whole) {
            Some(layer) => el().absolute(0.0, 0.0).size(w, h).clip_corners(corners(s, w, h)).child(layer),
            None => mixed.packed(),
        });
    }

    /// A paragraph as box `i` shows it: its text, the backgrounds that fill letters, and its outline.
    fn text(&self, text: Text, run: &TextRun, i: usize, w: f32, h: f32) -> El {
        if self.skips_text(i) {
            return el().size(w, h);
        }
        let cut = text.cut.clone();
        let whole = run;
        let run = cut.as_deref().unwrap_or(run);
        let strokes = record::strokes(run);
        if text.fills.is_empty() && !text.filled && strokes.is_empty() {
            return text_el(text, whole, w, h, self.scale);
        }
        let ink = || text_el(record::Text::plain(run), run, w, h, self.scale);
        let mut out = el().size(w, h);
        let outline = |stroke: &record::Stroke| {
            let pad = stroke.width.ceil() + 1.0;
            let (pw, ph) = (w + pad * 2.0, h + pad * 2.0);
            let ink = text_el(record::Text::part(run, &stroke.ranges), run, w, h, self.scale);
            let letters = el().absolute(-pad, -pad).size(pw, ph).child(ink.absolute(pad, pad));
            effect::stroke_text(letters, stroke.width, stroke.ink, pw, ph)
        };
        out = out.children(strokes.iter().filter(|s| s.under).map(outline));
        if text.filled {
            let b = &self.layout.boxes[i];
            let owner = &self.styled.nodes[b.styled];
            let rect = owner.node_id().and_then(|id| self.layout.by_node.get(id)).map_or(b.rect, |&o| self.layout.boxes[o].rect);
            let [x, y] = [rect[0] - b.rect[0], rect[1] - b.rect[1]];
            let letters = el().absolute(x, y).size(rect[2], rect[3]).child(ink().absolute(-x, -y));
            out = out.children(effect::fill_text(letters, &owner.style, rect[2], rect[3], self.images));
        }
        for &([x, y, fw, fh], node) in &text.fills {
            let letters = el().absolute(x, y).size(fw, fh).clip_corners([0.0; 4]).child(ink().absolute(-x, -y));
            out = out.children(effect::fill_text(letters, &self.styled.nodes[node].style, fw, fh, self.images));
        }
        out = out.child(text_el(text, whole, w, h, self.scale).absolute(0.0, 0.0));
        out.children(strokes.iter().filter(|s| !s.under).map(outline))
    }
}

fn text_el(text: Text, run: &TextRun, w: f32, h: f32, scale: f32) -> El {
    if let Some(detail) = run.detail.as_deref().filter(|d| d.is_vertical()) {
        // Lay the lines out along the box's height, then turn them on their side.
        let turn = if detail.writing == Writing::SidewaysLr { -std::f32::consts::FRAC_PI_2 } else { std::f32::consts::FRAC_PI_2 };
        let slack = crate::text_host::slack(run, [w, h]);
        let line = flat_text_el(text, run, h, w, scale);
        return el().size(w, h).child(line.absolute((w - h) / 2.0 - slack, (h - w) / 2.0).rotate(turn));
    }
    flat_text_el(text, run, w, h, scale)
}

fn flat_text_el(text: Text, run: &TextRun, w: f32, h: f32, scale: f32) -> El {
    let whole = run;
    let run = text.cut.as_deref().unwrap_or(run);
    let width = if run.wrap { crate::text_host::paint_width(w, scale) } else { w };
    let mut t = rich(run.text.clone(), text.spans).font(text.font).color(text.ink).w(width).h(h)
        .span_styles(text.styles).span_boxes(text.boxes).text_decorations(text.lines);
    t = crate::text_host::paragraph(t, run, w, 1.0);
    if !run.wrap {
        t = if run.ellipsis { t.truncate() } else { t.nowrap() };
    } else if let Some(n) = run.line_clamp {
        t = t.max_lines(n as usize);
    }
    if text.cut.is_some() {
        // Screen readers still get the words the limit hides.
        t = t.label(whole.text.clone());
    }
    if !text.rings.is_empty() {
        let mut painted = el().size(w, h).child(t.absolute(0.0, 0.0));
        for ([x, y, w, h], radius, ink, stroke) in text.rings {
            painted = painted.child(el().absolute(x, y).size(w, h).corners(radius).border(stroke, ink));
        }
        return painted;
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

fn outlined(e: El, s: &ComputedStyle, radii: [f32; 4], w: f32, h: f32) -> El {
    match s.effects.as_deref().and_then(|fx| effect::outline(fx, radii, w, h)) {
        Some(Ok(ring)) => e.child(ring),
        Some(Err((width, offset, ink))) => e.outline(width, offset, ink),
        None => e,
    }
}

fn media_layer(frame: MediaFrame, w: f32, h: f32, radii: [f32; 4]) -> El {
    let layer = el().size(w, h);
    el().absolute(0.0, 0.0).size(w, h).clip_corners(radii).child(match frame {
        MediaFrame::Pixels(px) => layer.pixels_fit(&px, rune::SurfaceFit::Fill),
        MediaFrame::Shader(shader) => layer.fill(Color::BLACK).shader(shader.hide_while_compiling()),
    })
}

fn outside(b: &LaidBox, [left, top, right, bottom]: [f32; 4]) -> bool {
    let [x0, y0, x1, y1] = b.paint_bounds;
    !b.unclipped_svg && (x1 < left || y1 < top || x0 > right || y0 > bottom)
}

impl Paint<'_> {
    fn skips_text(&self, i: usize) -> bool {
        matches!(self.skip, Some(Skip::Text(boxes)) if boxes.contains(&i))
    }

    /// True when box `i` and its entire visual subtree (including overflow-visible
    /// children, shadows, blurs, transforms, and device bezels) lie outside the bounds.
    pub fn clipped_outside(&self, i: usize, bounds: [f32; 4]) -> bool {
        outside(&self.layout.boxes[i], bounds)
    }

    pub fn boxed(&self, i: usize, parent: [f32; 2], live: &dyn Fn(&str) -> Option<El>) -> Option<El> {
        self.boxed_with(i, parent, live, &|_, _, _, content| content)
    }

    /// Lets the editor wrap a painted design box before applying its transform and live offset.
    pub fn boxed_with(
        &self, i: usize, parent: [f32; 2], live: &dyn Fn(&str) -> Option<El>,
        wrap: &impl Fn(&str, [f32; 4], bool, El) -> El,
    ) -> Option<El> {
        self.draw(i, parent, live, wrap, None)
    }

    /// Zoomed-out level-of-detail paint: prunes sub-pixel boxes, illegible text runs, and
    /// offscreen-layer effects while keeping the frame's visual structure faithful at `lod`.
    pub fn boxed_lod(
        &self, i: usize, parent: [f32; 2], lod: f32, live: &dyn Fn(&str) -> Option<El>,
        wrap: &impl Fn(&str, [f32; 4], bool, El) -> El,
    ) -> Option<El> {
        self.draw_lod(i, parent, lod, 0, live, wrap)
    }

    fn draw_lod(
        &self, i: usize, parent: [f32; 2], lod: f32, depth: usize, live: &dyn Fn(&str) -> Option<El>,
        wrap: &impl Fn(&str, [f32; 4], bool, El) -> El,
    ) -> Option<El> {
        const MIN_TEXT_HINT: f32 = 1.5;
        let b = &self.layout.boxes[i];
        let node = &self.styled.nodes[b.styled];
        let id = node.node_id().filter(|_| !b.anonymous);
        if id.is_some_and(|id| self.skip == Some(Skip::Layer(id))) {
            return None;
        }
        let s = &node.style;
        if !b.anonymous && (!s.visible || s.opacity <= 0.001) {
            return None;
        }
        let [x, y, w, h] = b.rect;
        let sw = w * lod;
        let sh = h * lod;
        if depth > 0 && sw < 2.0 && sh < 2.0 {
            return None;
        }
        let rect = [x - parent[0], y - parent[1], w, h];
        if let Content::Text(run) = &b.content {
            if self.skips_text(i) {
                return None;
            }
            if run.base.size * lod < 3.5 {
                // Keep the rhythm and ink of small labels without shaping unreadable glyphs.
                // A block's line box can span the whole card, so estimate the ink width.
                if run.base.size * lod < MIN_TEXT_HINT || run.is_blank() || !run.base.color.is_visible() {
                    return None;
                }
                let width = w.min(run.text.chars().count() as f32 * run.base.size * 0.5);
                let height = h.min(run.base.size * 0.5);
                let offset = match run.logical_align() {
                    TextAlign::Center => (w - width) / 2.,
                    align if (align == TextAlign::End) != run.direction.is_rtl() => w - width,
                    _ => 0.,
                };
                let ink = color(run.base.color);
                return Some(el().absolute(rect[0] + offset, rect[1] + (h - height) / 2.)
                    .size(width, height).radius(height / 2.).fill(ink.alpha(ink.a * 0.45)));
            }
            let op = Op::new(self.doc, self.styled, self.layout, i);
            let Op::Text(text, _) = op else { return None };
            let text = self.text(text, run, i, w, h);
            return Some(match id {
                Some(id) if !b.anonymous => text.key(id.to_owned()).absolute(rect[0], rect[1]),
                _ => text.absolute(rect[0], rect[1]),
            });
        }
        if matches!(b.content, Content::Svg) && depth > 0 && (sw < 3.0 || sh < 3.0) {
            return None;
        }
        let media = id.and_then(|id| self.media.frame(id));
        let clips = s.overflow_x != sheet_css::style::Overflow::Visible
            || s.overflow_y != sheet_css::style::Overflow::Visible;
        let sides = [s.border.top, s.border.right, s.border.bottom, s.border.left];
        let widths = sides.map(|side| side.used_width());
        // A line of text can survive even in a box shorter than a control.
        let text_wrapper = if let [only] = b.children.as_slice()
            && !b.anonymous && matches!(b.content, Content::Box)
            && let child = &self.layout.boxes[*only]
            && child.anonymous && child.styled == b.styled
            && let Content::Text(run) = &child.content
        {
            if let Some(id) = id && media.is_none() && record::plain_label(self.doc, id, s, clips, widths) {
                let text = self.draw_lod(*only, parent, lod, depth + 1, live, wrap)?.key(id.to_owned());
                let text = wrap(id, rect, false, text);
                return Some(match live(id) {
                    Some(wrapper) => wrapper.child(text),
                    None => text,
                });
            }
            run.base.size * lod >= MIN_TEXT_HINT
        } else {
            false
        };
        // Short rows and narrow rails often contain the most distinctive controls.
        let recurse = depth == 0 || text_wrapper || (sw.max(sh) >= 10.0 && sw.min(sh) >= 4.0);
        let fills_text = s.clips_to_text();
        let fill = own_fill(s).filter(|_| !b.anonymous).map(color);
        let border = (!b.anonymous).then(|| {
            sides.iter().find(|side| side.used_width() > 0.0 && side.color.is_visible()).map(|side| (widths, color(side.color)))
        }).flatten();
        let has_image = matches!(b.content, Content::Image { .. });
        let has_svg = matches!(b.content, Content::Svg);
        let has_bg_layers = !b.anonymous && !fills_text && s.effects.as_deref().is_some_and(|fx| !fx.background_images.is_empty());
        let has_visual = fill.is_some() || border.is_some() || media.is_some() || has_image || has_svg || has_bg_layers;
        if depth > 0 && !recurse && !has_visual {
            return None;
        }
        let mut children = Vec::new();
        if recurse && !b.children.is_empty() {
            for &c in in_paint_order(self.layout, self.styled, &b.children).iter() {
                if let Some(child) = self.draw_lod(c, [x, y], lod, depth + 1, live, wrap) {
                    self.stack(i, c, child, live, &mut children);
                }
            }
        }
        if depth > 0 && !has_visual && children.is_empty() {
            return None;
        }
        let mut e = el().absolute(rect[0], rect[1]).size(w.max(0.0), h.max(0.0));
        if let Some(id) = id {
            e = e.key(id.to_owned());
        }
        let radii = corners(s, w, h);
        if !b.anonymous {
            if radii.iter().any(|r| *r > 0.0) {
                e = e.corners(radii);
            }
            if let Some(ink) = fill {
                e = e.fill(ink);
            }
            if let Some((widths, ink)) = border {
                e = e.border_sides(widths, ink);
            }
            if s.opacity < 0.999 {
                e = if children.is_empty() && !has_svg { e.opacity(s.opacity) } else { e.layer_opacity(s.opacity) };
            }
            if depth == 0 && lod > 0.15 && let Some(fx) = s.effects.as_deref() {
                // CSS puts the first shadow on top, Rune the last.
                for sh in fx.shadows.iter().rev() {
                    e = e.shadow_outside().box_shadow(Shadow {
                        x: sh.x, y: sh.y, blur: sh.blur, spread: sh.spread,
                        color: color(sh.color.resolve(s.color)), inset: sh.inset,
                    });
                }
            }
            e = outlined(effect::apply(e, s, w, h, self.images), s, radii, w, h);
            if clips && !children.is_empty() {
                e = e.clip_corners(radii);
            }
            if has_bg_layers && let Some(fx) = s.effects.as_deref() {
                e = e.children(background_layers(s, w, h, fx).into_iter().filter_map(|layer| draw_layer(layer, s, w, h, radii, self.images)));
            }
        }
        if let Some(px) = media {
            e = e.child(media_layer(px, w, h, radii));
        }
        if has_svg {
            let layer = el().absolute(0.0, 0.0).size(w, h);
            e = e.child(match svg(self.doc, self.styled, b) {
                Leaf::Svg(shape, _) => layer.shape(shape),
                Leaf::Picture(px, _) => layer.pixels_fit(&px, rune::SurfaceFit::Fill),
                Leaf::Field(..) => layer,
            });
        } else if let Content::Image { src } = &b.content {
            let frame = el().absolute(0.0, 0.0).size(w, h).clip_corners(radii);
            e = e.child(match self.images.get(src) {
                Some((px, natural)) => {
                    let [ix, iy, dw, dh] = fitted(s.object_fit, natural, w, h);
                    frame.child(el().absolute(ix, iy).size(dw, dh).pixels(&px))
                }
                None => frame.fill(Color::BLACK.alpha(0.06)),
            });
        }
        for child in children {
            e = e.child(child);
        }
        // Separate near-black previews from the dark stage without tinting the artwork.
        if depth == 0 && sw.min(sh) >= 12. && border.is_none()
            && fill.is_some_and(|ink| ink.a > 0.95 && ink.luminance() < 0.025)
        {
            e = e.child(el().absolute(0., 0.).size(w, h).corners(radii).border(0.6 / lod, Color::WHITE.alpha(0.15)));
        }
        if let Some(id) = id {
            e = wrap(id, rect, clips, e);
        }
        if !b.anonymous && !s.transforms().is_empty() {
            let transform = BoxTransform::new(b.rect, s);
            e = transform.apply(e);
        }
        if let Some(wrapper) = id.and_then(live) {
            e = wrapper.child(e);
        }
        Some(e)
    }

    fn draw(
        &self, i: usize, parent: [f32; 2], live: &dyn Fn(&str) -> Option<El>,
        wrap: &impl Fn(&str, [f32; 4], bool, El) -> El, mut frame: Option<&mut Frame>,
    ) -> Option<El> {
        let b = &self.layout.boxes[i];
        let node = &self.styled.nodes[b.styled];
        let id = node.node_id().filter(|_| !b.anonymous);
        if id.is_some_and(|id| self.skip == Some(Skip::Layer(id))) {
            return None;
        }
        let s = &node.style;
        let [x, y, w, h] = b.rect;
        let rect = [x - parent[0], y - parent[1], w, h];
        let op = match frame.as_deref_mut() {
            Some(frame) => frame.next(i)?,
            None => Op::new(self.doc, self.styled, self.layout, i),
        };
        let media = id.and_then(|id| self.media.frame(id));
        let base = || {
            let e = el().absolute(rect[0], rect[1]).size(w.max(0.0), h.max(0.0));
            match id {
                Some(id) => e.key(id.to_owned()),
                None => e,
            }
        };
        let group = match op {
            Op::Hidden => return None,
            Op::Text(text, shadows) => {
                let Content::Text(run) = &b.content else { return None };
                if self.skips_text(i) {
                    return None;
                }
                let text = self.text(text, run, i, w, h);
                if b.anonymous && shadows.is_empty() {
                    return Some(text.absolute(rect[0], rect[1]));
                }
                let mut e = base();
                for (x, y, blur, shadow) in shadows {
                    let shadow = text_el(shadow, run, w, h, self.scale);
                    e = e.child(el().absolute(x, y).size(w, h).blur(blur).child(shadow));
                }
                return Some(e.child(text.absolute(0.0, 0.0)));
            }
            Op::Label(text) => {
                let id = id?;
                let child = &self.layout.boxes[b.children[0]];
                let Content::Text(run) = &child.content else { return None };
                let [tx, ty, tw, th] = child.rect;
                let text = self.text(text, run, b.children[0], tw, th);
                let text = if let Some(px) = media {
                    let radii = corners(s, w, h);
                    let e = if radii.iter().any(|r| *r > 0.0) { base().corners(radii) } else { base() };
                    e.child(media_layer(px, w, h, radii)).child(text.absolute(tx - x, ty - y))
                } else {
                    text.key(id.to_owned()).absolute(tx - parent[0], ty - parent[1])
                };
                let text = wrap(id, rect, false, text);
                return Some(match live(id) {
                    Some(wrapper) => wrapper.child(text),
                    None => text,
                });
            }
            Op::Group(group) => group,
        };
        let mut e = base();
        let radii = group.radii;
        if !b.anonymous {
            if radii.iter().any(|r| *r > 0.0) {
                e = e.corners(radii);
            }
            if let Some(ink) = group.fill {
                e = e.fill(ink);
            }
            if let Some((widths, ink, dash)) = group.border {
                e = e.border_sides(widths, ink);
                if let Some([on, off]) = dash {
                    e = e.border_dash(on, off);
                }
            }
            for shadow in group.shadows {
                e = e.shadow_outside().box_shadow(shadow);
            }
            e = effect::apply(e, s, w, h, self.images);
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
            if group.clips {
                e = e.clip_corners(radii);
            }
            for layer in group.layers {
                if let Some(layer) = draw_layer(layer, s, w, h, radii, self.images) {
                    e = e.child(layer);
                }
            }
            if group.sides {
                e = effect::border_layers(&[s.border.top, s.border.right, s.border.bottom, s.border.left], radii, w, h).into_iter().fold(e, El::child);
            }
            e = outlined(e, s, radii, w, h);
        }
        if let Some(px) = media {
            e = e.child(media_layer(px, w, h, radii));
        }
        if let Some(leaf) = group.leaf {
            match *leaf {
                Leaf::Svg(shape, shadows) => {
                    let mut svg = el().size(w, h);
                    for (x, y, alpha, blur, path) in shadows {
                        svg = svg.child(el().absolute(x, y).size(w, h).shape(path).layer_opacity(alpha).blur(blur));
                    }
                    e = e.child(svg.child(el().absolute(0.0, 0.0).size(w, h).shape(shape)).absolute(0.0, 0.0));
                }
                Leaf::Picture(px, shadows) => {
                    for (x, y, alpha, blur, shape) in shadows {
                        e = e.child(el().absolute(x, y).size(w, h).pixels_fit(&shape, rune::SurfaceFit::Fill).layer_opacity(alpha).blur(blur));
                    }
                    e = e.child(el().absolute(0.0, 0.0).size(w, h).pixels_fit(&px, rune::SurfaceFit::Fill));
                }
                Leaf::Field([left, top, inner, line], text) => {
                    let Content::Field(run) = &b.content else { return None };
                    e = e.child(self.text(text, run, i, inner, line).absolute(left, top));
                }
            }
        } else if let Content::Image { src } = &b.content {
            let frame = el().absolute(0.0, 0.0).size(w, h).clip_corners(radii);
            e = e.child(match self.images.get(src) {
                Some((px, natural)) => {
                    let [x, y, dw, dh] = fitted(s.object_fit, natural, w, h);
                    frame.child(el().absolute(x, y).size(dw, dh).pixels(&px))
                }
                // Loading, or broken: a quiet box the image's size, as a browser leaves.
                None => frame.fill(Color::BLACK.alpha(0.06)),
            });
        }
        let mut drawn = Vec::with_capacity(b.children.len());
        if let Some(frame) = frame {
            for _ in &b.children {
                let c = frame.next_index()?;
                if let Some(child) = self.draw(c, [x, y], live, wrap, Some(frame)) {
                    self.stack(i, c, child, live, &mut drawn);
                }
            }
        } else {
            for &c in in_paint_order(self.layout, self.styled, &b.children).iter() {
                if let Some(child) = self.boxed_with(c, [x, y], live, wrap) {
                    self.stack(i, c, child, live, &mut drawn);
                }
            }
        }
        e = e.children(drawn);
        let wrapper = id.and_then(live);
        if !b.anonymous && wrapper.is_none() && !b.unclipped_svg
            && s.effects.as_deref().is_some_and(|fx| fx.filter_blur > 0.0 && fx.backdrop_blur <= 0.0)
            && b.children.iter().all(|&child| {
                let [left, top, right, bottom] = self.layout.boxes[child].paint_bounds;
                left >= x && top >= y && right <= x + w && bottom <= y + h
            })
            && !self.holds_live(i, live)
        {
            e = e.cache();
        }
        if let Some(id) = id {
            e = wrap(id, rect, group.clips, e);
        }
        if !b.anonymous && let Some(transform) = group.transform {
            e = transform.apply(e);
        }
        if let Some(wrapper) = wrapper {
            e = wrapper.child(e);
        }
        Some(e)
    }

    /// Whether a layer inside box `i` moves or fades on its own, which a texture would freeze.
    fn holds_live(&self, i: usize, live: &dyn Fn(&str) -> Option<El>) -> bool {
        self.layout.boxes[i].children.iter().any(|&child| {
            let id = self.styled.nodes[self.layout.boxes[child].styled].node_id();
            id.and_then(live).is_some() || self.holds_live(child, live)
        })
    }

    /// The page's top-level boxes in paint order, for drawing each one on its own (and
    /// rebuilding only the ones that changed).
    pub fn roots(&self) -> Cow<'_, [usize]> {
        self.layout.boxes.first().map(|root| in_paint_order(self.layout, self.styled, &root.children)).unwrap_or_default()
    }

    /// The whole page as one element of the page's laid-out size.
    pub fn world(&self, background: Option<Color>, live: &dyn Fn(&str) -> Option<El>) -> El {
        self.world_in(background, live, None, &mut DisplayLists::default())
    }

    /// An export sees the same paint order, including any overlapping frames.
    /// Skip only clipped roots which cannot contribute to the crop.
    pub(crate) fn world_in(&self, background: Option<Color>, live: &dyn Fn(&str) -> Option<El>, bounds: Option<[f32; 4]>, lists: &mut DisplayLists) -> El {
        let Some(root) = self.layout.boxes.first() else { return el() };
        let mut world = el().size(self.layout.size.0, self.layout.size.1);
        if let Some(bg) = background {
            world = world.fill(bg);
        }
        for &c in in_paint_order(self.layout, self.styled, &root.children).iter() {
            if bounds.is_some_and(|area| self.clipped_outside(c, area)) {
                continue;
            }
            if let Some(child) = lists.paint(self, c, [0.0, 0.0], live, &|_, _, _, content| content) {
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
pub fn icon_el(shapes: &[(String, sheet_model::Props)], size: f32, stroke: f32, ink: Color) -> El {
    icon_el_in(shapes, (24.0, 24.0), size, stroke, ink)
}

/// `icon_el` for shapes drawn in a `view_box` other than 24 × 24 (icons made from SVG).
pub fn icon_el_in(shapes: &[(String, sheet_model::Props)], view_box: (f32, f32), size: f32, stroke: f32, ink: Color) -> El {
    let mut shape = Shape::new().view_box(view_box.0.max(1.0), view_box.1.max(1.0));
    for (tag, attrs) in shapes {
        let Some(d) = shape_d(tag, &|k| attrs.get(k)) else { continue };
        let fill = attrs.get("fill").map(String::as_str);
        let ink = attrs.get("opacity").and_then(|o| o.parse().ok()).map_or(ink, |o: f32| ink.alpha(o));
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
