//! Laid-out boxes → Rune elements: the design drawn the way a browser draws its HTML and CSS.

use std::borrow::Cow;

use rune::shape::{DEFAULT_MITER_LIMIT, MAX_STROKE_SPAN, MAX_STROKE_WIDTH, Subpath, expand_stroke};
use rune::{Color, El, LineCap, LineJoin, Path, Shadow, Shape, StrokeStyle, el, rich};
use sheet_css::cascade::{Styled, StyledTree};
use sheet_css::color::{ColorValue, parse_color};
use sheet_css::length::Length;
use sheet_css::paint::{BackgroundClip, Blend, BoxArea, Image, Mix, Stops, TileSize, Transform};
use sheet_css::style::{BackgroundRepeat, Border, BorderStyle, ComputedStyle, EffectsStyle, Position, TextAlign, Writing};
use sheet_layout::{Content, LaidBox, Layout, TextRun};
use sheet_model::Document;

use crate::css_geom::{
    Radii, Ramp, area_box, area_insets, area_shape, border_widths, box_shadow_sigma, chrome_dash_pattern, circular, content_insets, corners_elliptical,
    cut_stops, dash_lengths, drop_shadow_sigma, filter_blur_sigma, fit_radii, gradient_stops_exact, inner_radii, inset,
    line_around_stops, linear_gradient_angle, linear_gradient_line, object_fit_rect, padding_box, plain_corners, resolve_radii,
    rounded_rect_path, shadow_spread_radii, stops_within_line, text_shadow_sigma,
};
use crate::text_host::{color, span_boxes, spans, style};

pub(crate) mod effect;
mod overview;
pub(crate) mod picture;
pub use picture::svg_thumbnail;
pub(crate) mod record;
pub use record::DisplayLists;
use effect::{Placement, Tiles};
pub(crate) use record::Layer;
use record::{Chip, Fill, Frame, Leaf, Op, Text};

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
                Transform::Translate(ref tx, ref ty) => [1.0, 0.0, 0.0, 1.0, tx.resolve(w).unwrap_or(0.0), ty.resolve(h).unwrap_or(0.0)],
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

    /// The same transform for a target whose pivot is fixed, e.g. the centre
    /// of a React Native view. Only the translation changes with the pivot.
    pub fn matrix_about(&self, [x, y]: [f32; 2]) -> [f32; 6] {
        let [a, b, c, d, ..] = self.matrix;
        let [tx, ty] = self.project([x, y]);
        [a, b, c, d, tx - x, ty - y]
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
    /// Whether Rune emits ordinary backdrop blurs on the current renderer.
    pub blur_allowed: bool,
    pub layout: &'a Layout,
    pub styled: &'a StyledTree,
    pub doc: &'a Document,
    pub scale: f32,
    /// Live frames for shaders and Three.js layers, by node ID.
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

    /// Native input tracking during a captured drag.
    /// Captures and exports always paint the stored checked state.
    fn tracking(&self, _node: &str) -> Option<&crate::form::Tracking> { None }

    /// Whether a frame returned by [`frame`](Self::frame) is a shader fill rather than scene media.
    fn is_shader(&self, _node: &str) -> bool {
        true
    }

    /// Captures can cull and budget a still before it is built.
    fn three_still(&self, _node: &str, images: &crate::Images, data: &str, size: [u32; 2]) -> Result<Option<rune::Pixels>, &'static str> {
        images.three.get_or_init(Default::default).get(data, size).map(Some)
    }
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

/// Rune draws at most this many stops, mixing between them in sRGB.
const MAX_STOPS: usize = 16;

/// The stops of a gradient whose line is `line` points long, cut to the part of it Rune draws.
pub fn gradient_stops(stops: &Stops, current: sheet_css::Rgba, line: f32) -> Ramp {
    let mut ramp = stops_within_line(gradient_stops_exact(stops, current, line, false, Some(MAX_STOPS)));
    ramp.truncate(MAX_STOPS);
    ramp
}

fn paints(ramp: impl IntoIterator<Item = (f32, sheet_css::Rgba)>) -> Vec<(f32, Color)> {
    ramp.into_iter().map(|(at, rgba)| (at, color(rgba))).collect()
}

/// The stops of a radial gradient `r` points across, and how much further out its last one is. A
/// smaller reach than the box leaves the part past it in sight.
fn radial_stops(stops: &Stops, current: sheet_css::Rgba, r: f32) -> (f32, Vec<(f32, Color)>) {
    let ramp = gradient_stops_exact(stops, current, r, false, Some(MAX_STOPS));
    let mut ramp = if ramp.first().is_some_and(|first| first.0 < 0.0) { cut_stops(&ramp, 0.0, f32::INFINITY) } else { ramp };
    ramp.truncate(MAX_STOPS);
    let (_, reach, ramp) = line_around_stops(&ramp);
    (reach, paints(ramp))
}

/// One tile of a layer under `background-size`, or `None` when neither side is given. An `auto`
/// side keeps an image's proportions; a gradient has none, so it takes the box's side.
pub(crate) fn tile_size(size: &TileSize, w: f32, h: f32, natural: Option<(f32, f32)>) -> Option<(f32, f32)> {
    let TileSize::Sides([x, y]) = size else { return None };
    // Math that comes out below zero leaves the tile no room.
    let side = |side: &Option<Length>, full: f32| side.as_ref()?.resolve(full).filter(|px| px.is_finite()).map(|px| px.max(0.0));
    let ratio = natural.filter(|(nw, nh)| *nw > 0.0 && *nh > 0.0).map(|(nw, nh)| nw / nh);
    match (side(x, w), side(y, h)) {
        (Some(tw), Some(th)) => Some((tw, th)),
        (Some(tw), None) => Some((tw, ratio.map_or(h, |r| tw / r))),
        (None, Some(th)) => Some((ratio.map_or(w, |r| th * r), th)),
        (None, None) => None,
    }
}

/// Whether the background color of a box with `padding` leaves nothing of the box clear, up to its
/// corners. It doesn't where `background-clip` ends it inside the box or keeps it to the letters.
pub fn color_fills_box(s: &ComputedStyle, padding: [f32; 4]) -> bool {
    match s.color_clip() {
        BackgroundClip::Box(area) => !cuts(area, s, padding),
        BackgroundClip::Text => false,
    }
}

/// Whether the background color of box `b` lies under all of `[left, top, right, bottom]`, though
/// it may end inside the box.
fn color_lies_under(s: &ComputedStyle, b: &LaidBox, [left, top, right, bottom]: [f32; 4]) -> bool {
    let BackgroundClip::Box(area) = s.color_clip() else { return false };
    let [x, y, w, h] = area_box(area, b.rect, s, b.padding);
    left >= x && top >= y && right <= x + w && bottom <= y + h
}

/// The color drawn as the box's own fill, unless its backgrounds need it.
pub(crate) fn own_fill(s: &ComputedStyle, padding: [f32; 4]) -> Option<sheet_css::Rgba> {
    s.box_color().filter(|_| color_fills_box(s, padding) && !s.effects.as_deref().is_some_and(blends))
}

/// The background images that show in the box around its letters, each with the box it ends at.
pub(crate) fn box_images(fx: &EffectsStyle) -> impl DoubleEndedIterator<Item = (usize, &Image, BoxArea)> {
    fx.background_images.iter().enumerate().filter_map(|(k, image)| match fx.image_clip(k) {
        BackgroundClip::Box(area) => Some((k, image, area)),
        BackgroundClip::Text => None,
    })
}

pub(crate) fn blends(fx: &EffectsStyle) -> bool {
    !fx.background_blend.is_empty() && fx.has_box_image()
}

/// Whether nothing under the border of a box shows through it.
pub(crate) fn border_hides(s: &ComputedStyle) -> bool {
    [s.border.top, s.border.right, s.border.bottom, s.border.left].iter()
        .all(|side| side.used_width() <= 0.0 || side.style == BorderStyle::Solid && side.color.a >= 1.0)
}

/// Whether a background that ends at `area` looks different from one that fills the box.
fn cuts(area: BoxArea, s: &ComputedStyle, padding: [f32; 4]) -> bool {
    area_insets(area, s, padding) != [0.0; 4] && !(area == BoxArea::Padding && border_hides(s))
}

/// Whether a box paints backgrounds beyond its own fill.
pub(crate) fn has_layers(s: &ComputedStyle, padding: [f32; 4]) -> bool {
    s.effects.as_deref().is_some_and(EffectsStyle::has_box_image) || s.box_color().is_some() && !color_fills_box(s, padding)
}

/// The backgrounds of a `w`×`h` box, the lowest first. Those in its letters come with the text.
fn background_layers(s: &ComputedStyle, w: f32, h: f32, padding: [f32; 4], fx: &EffectsStyle) -> Vec<Layer> {
    if blends(fx) {
        return vec![Layer::Blended];
    }
    let within = |area: BoxArea, layer: Layer| if cuts(area, s, padding) { Layer::Within(area, Box::new(layer)) } else { layer };
    let ground = match fx.color_clip() {
        BackgroundClip::Box(area) if s.box_color().is_some() && cuts(area, s, padding) => Some(within(area, Layer::Fill)),
        _ => None,
    };
    let images = box_images(fx).rev().flat_map(|(k, img, area)| {
        background_layer(img, s, w, h, padding, fx, k).into_iter().map(move |layer| within(area, layer))
    });
    ground.into_iter().chain(images).collect()
}

/// The period, along a gradient line `natural` points long, that a `repeating-*` gradient's stops
/// repeat over.
pub(crate) fn period(list: &Stops, current: sheet_css::Rgba, natural: f32) -> Option<f32> {
    let base = gradient_stops_exact(list, current, natural, false, Some(MAX_PERIOD));
    let (first, last) = (base.first()?, base.last()?);
    let period = (last.0 - first.0) * natural;
    (period.is_finite() && period > 0.01).then_some(period)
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
    let base = gradient_stops_exact(list, current, natural, false, Some(MAX_PERIOD));
    let ramp: Vec<_> = base.iter().map(|&(at, rgba)| (at * natural - from, rgba)).collect();
    let start = ramp[0].0;
    let mut out = Vec::new();
    let mut copy = (-start / period).floor() as i32;
    while start + copy as f32 * period < line - 0.001 {
        let offset = copy as f32 * period;
        let (lo, hi) = ((start + offset).max(0.0), (start + offset + period).min(line));
        if hi - lo > 0.001 {
            out.extend(cut_stops(&ramp, lo - offset, hi - offset).into_iter().map(|(x, rgba)| ((x + offset) / line, rgba)));
        }
        copy += 1;
    }
    if out.is_empty() { gradient_stops(list, current, natural) } else { out }
}

fn repeated_stops(list: &Stops, current: sheet_css::Rgba, natural: f32, from: f32, line: f32) -> Vec<(f32, Color)> {
    paints(repeated(list, current, natural, from, line).into_iter().take(16))
}

/// A repeating linear gradient over `tile`, or the whole box: one layer while its stops fit in one
/// Rune gradient, else one per stretch of the line, each transparent outside its own.
fn linear_segments(angle: f32, ramp: &[(f32, sheet_css::Rgba)], tile: Option<(f32, f32)>, spot: Spot, most: usize) -> Vec<Layer> {
    let paint = |st: &[(f32, sheet_css::Rgba)]| paints(st.iter().copied());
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
fn pattern_tile((dx, dy, line): (f32, f32, f32), list: &Stops, current: sheet_css::Rgba, w: f32, h: f32) -> Option<(f32, f32)> {
    let (sin, cos) = (dx.abs(), dy.abs());
    let period = period(list, current, line)?;
    let each = gradient_stops_exact(list, current, line, false, Some(MAX_PERIOD)).len();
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
    let ramp: Vec<_> = gradient_stops_exact(list, current, r[0], false, Some(MAX_PERIOD)).into_iter().map(|(at, rgba)| (at * r[0], rgba)).collect();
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
            let band = cut_stops(&ramp, lo - offset, hi - offset);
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

/// Where the line of a gradient over the box `[x, y, w, h]` starts, as a distance along `dx, dy`.
fn line_start([x, y, w, h]: [f32; 4], dx: f32, dy: f32) -> f32 {
    x * dx + y * dy + (w * dx).min(0.0) + (h * dy).min(0.0)
}

pub(crate) fn background_layer(img: &Image, s: &ComputedStyle, w: f32, h: f32, padding: [f32; 4], fx: &EffectsStyle, index: usize) -> Vec<Layer> {
    let placement = Placement::background(s, fx, padding);
    // A layer tiled by `background-size` (grid paper, dots) repeats its first tile on the axes
    // `background-repeat` names; `no-repeat` paints that one tile at its position in the box.
    let Tiles { rect: [x, y, ..], repeat } = placement.tiles(index, w, h, None);
    let origin @ [ox, oy, ow, oh] = placement.origin(index, w, h);
    let moved = (x - ox).abs() > 0.01 || (y - oy).abs() > 0.01;
    // CSS sizes a layer to the box inside the border and repeats it under the border. A border
    // that hides that lets one gradient run on beneath it, which leaves no seam along its edge.
    let small = origin != [0.0, 0.0, w, h] && !(origin == padding_box([0.0, 0.0, w, h], s) && border_hides(s));
    let tile = fx.background_size_for(index).and_then(|size| tile_size(size, ow, oh, None)).or_else(|| (moved || small).then_some((ow, oh)));
    if tile.is_some_and(|(tw, th)| tw <= 0.0 || th <= 0.0) {
        // CSS shows nothing of a picture that has no width or no height.
        return Vec::new();
    }
    let spot = ([x, y], repeat);
    // Only an axis that tiles needs a tile wide enough to repeat: a `no-repeat` rule can be 1px.
    let (across, down) = repeat.tiles();
    let sized = tile.filter(|&(tw, th)| {
        tw >= if across { 1.0 } else { 0.0 } && th >= if down { 1.0 } else { 0.0 } && tile_total(repeat, w, h, tw, th) <= MAX_TILES
    });
    // The box each gradient belongs to, and the size of the element that draws it.
    let own @ [gx, gy, gw, gh] = sized.map_or(origin, |(tw, th)| [0.0, 0.0, tw, th]);
    let (ew, eh) = sized.unwrap_or((w, h));
    let centered = |center: [f32; 2]| match own == [0.0, 0.0, ew, eh] {
        true => center,
        false => [(gx + center[0] * gw) / ew.max(f32::EPSILON), (gy + center[1] * gh) / eh.max(f32::EPSILON)],
    };
    match img {
        Image::Linear { direction, stops: st, repeating } => {
            let angle = linear_gradient_angle(*direction, gw, gh);
            let (dx, dy, line) = linear_gradient_line(*direction, gw, gh);
            let along = |w: f32, h: f32| (w * dx).abs() + (h * dy).abs();
            if !*repeating {
                let mut ramp = gradient_stops(st, s.color, line);
                if own != [0.0, 0.0, ew, eh] {
                    let (from, whole) = (line_start(own, dx, dy) - line_start([0.0, 0.0, ew, eh], dx, dy), along(ew, eh));
                    ramp.iter_mut().for_each(|(at, _)| *at = (from + *at * line) / whole.max(f32::EPSILON));
                }
                return if ramp.is_empty() { Vec::new() } else { vec![Layer::Linear(angle, paints(ramp), sized, spot)] };
            }
            // A repeating gradient without a size of its own tiles its pattern. Its line starts at
            // the box's corner the angle points away from, while the tiles start at the top left:
            // `from` is how far along the line the first tile begins. Those tiles are the painter's
            // own, so they cover the box whatever `background-repeat` says.
            let (tile, spot) = match tile {
                Some(_) => (sized, spot),
                None => (pattern_tile((dx, dy, line), st, s.color, w, h), ([0.0; 2], BackgroundRepeat::Repeat)),
            };
            let (tw, th) = tile.unwrap_or((w, h));
            let from = line_start([0.0, 0.0, tw, th], dx, dy) - line_start(own, dx, dy);
            let ramp = repeated(st, s.color, line, from, along(tw, th));
            linear_segments(angle, &ramp, tile, spot, MAX_TILES / tile_total(spot.1, w, h, tw, th).max(1))
        }
        Image::Radial { center, circle, reach, stops: st, repeating } => {
            // `background-size` shrinks the gradient to its tile, which then repeats (dot grids).
            let r = reach.radii(*center, *circle, gw, gh);
            if *repeating {
                return radial_rings(centered(*center), r, st, s.color, sized, spot, w, h);
            }
            let (out, st) = radial_stops(st, s.color, r[0]);
            if st.is_empty() {
                return Vec::new();
            }
            vec![Layer::Radial(centered(*center), r.map(|r| r * out), st, sized, spot)]
        }
        Image::Conic { from, center, stops: st } => {
            let st = paints(gradient_stops(st, s.color, 0.0));
            if st.is_empty() { Vec::new() } else { vec![Layer::Conic(centered(*center), *from, st, sized, spot)] }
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

fn draw_layer(layer: Layer, s: &ComputedStyle, w: f32, h: f32, padding: [f32; 4], radii: [f32; 4], images: &crate::Images) -> Option<El> {
    let base = el().absolute(0.0, 0.0).size(w, h);
    match layer {
        Layer::Within(area, layer) => {
            let ([x, y, cw, ch], inner) = area_shape(area, [0.0, 0.0, w, h], s, padding);
            let layer = draw_layer(*layer, s, w, h, padding, [0.0; 4], images)?;
            Some(clipped(el().absolute(x, y).size(cw, ch).child(layer.absolute(-x, -y)), &inner, cw, ch))
        }
        Layer::Fill => Some(base.corners(radii).fill(color(s.box_color()?))),
        Layer::Blended => effect::blended(s, w, h, padding, images).map(|mixed| base.corners(radii).pixels(&mixed)),
        Layer::Linear(angle, st, tile, spot) => Some(tiled(base, tile, spot, w, h, radii, |e| e.linear_gradient(angle, &st))),
        Layer::Radial(center, r, st, tile, spot) => Some(tiled(base, tile, spot, w, h, radii, |e| e.radial_gradient(center, r, &st))),
        Layer::Conic(center, from, st, tile, spot) => Some(tiled(base, tile, spot, w, h, radii, |e| e.conic_gradient(center, from, &st))),
        Layer::Image(index) => {
            let fx = s.effects.as_deref()?;
            let Image::Url(src) = fx.background_images.get(index)? else { return None };
            let (px, natural) = images.get(src)?;
            let tiles = Placement::background(s, fx, padding).tiles(index, w, h, Some(natural));
            let Tiles { rect: [x, y, tw, th], repeat } = tiles;
            let layer = base.clip_corners(radii);
            // A picture that fills what shows of the box has no neighbors to blend its edges with.
            let hidden = border_hides(s);
            let [left, top, across, down] = if hidden { padding_box([0.0, 0.0, w, h], s) } else { [0.0, 0.0, w, h] };
            let fills = x <= left + 0.01 && y <= top + 0.01 && x + tw >= left + across - 0.01 && y + th >= top + down - 0.01;
            if fills && (repeat == BackgroundRepeat::Repeat || hidden && [across, down] != [w, h]) {
                return Some(layer.pixels_wrap(&px, [x, y, tw, th], rune::PixelsWrap::Extend));
            }
            if repeat == BackgroundRepeat::Repeat {
                return Some(layer.pixels_wrap(&px, [x, y, tw, th], rune::PixelsWrap::Repeat));
            }
            Some(layer.children(tiles.corners(w, h).into_iter().map(|[x, y]| el().absolute(x, y).size(tw, th).pixels(&px))))
        }
    }
}

#[derive(Clone, Copy)]
enum SvgPaint {
    None,
    Solid(ColorValue),
    PaintServer(Option<ColorValue>),
}

impl SvgPaint {
    fn from_value(value: Option<&String>, inherited: Self, gradients: &std::collections::HashMap<&str, sheet_css::Rgba>) -> Self {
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

fn svg_alpha(value: Option<&str>) -> Option<f32> {
    let value = value?.trim();
    let (value, scale) = value.strip_suffix('%').map_or((value, 1.0), |v| (v, 100.0));
    value.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| (v / scale).clamp(0.0, 1.0))
}

fn num(v: Option<&String>) -> f32 {
    v.and_then(|x| x.trim().trim_end_matches("px").parse().ok()).unwrap_or(0.0)
}

/// The number at `i` in path data or a list of numbers, past what separates it from the one before.
/// A sign or a second decimal point starts another number without any of that: `50-20`, `.5.5`.
fn svg_number(s: &str, i: &mut usize) -> Option<f32> {
    let bytes = s.as_bytes();
    while *i < bytes.len() && (bytes[*i].is_ascii_whitespace() || bytes[*i] == b',') { *i += 1; }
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
    s[start..*i].parse().ok()
}

/// The numbers a list starts with, and whether there is nothing else in it.
fn svg_numbers(list: &str) -> (Vec<f32>, bool) {
    let mut i = 0;
    let numbers = std::iter::from_fn(|| svg_number(list, &mut i)).collect();
    (numbers, list[i..].trim_start_matches(|c: char| c == ',' || c.is_ascii_whitespace()).is_empty())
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

pub(crate) fn parse_svg_transform(raw: Option<&String>) -> [f32; 6] {
    let Some(mut s) = raw.map(|v| v.as_str()) else { return IDENTITY_MATRIX };
    let mut m = IDENTITY_MATRIX;
    while let Some(open) = s.find('(') {
        let name = s[..open].trim().trim_start_matches(|c: char| c == ',' || c.is_whitespace());
        let Some(close) = s[open + 1..].find(')') else { break };
        let (args, whole) = svg_numbers(&s[open + 1..open + 1 + close]);
        s = &s[open + 1 + close + 1..];
        if !whole {
            continue;
        }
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
            "skewX" if !args.is_empty() => [1.0, 0.0, args[0].to_radians().tan(), 1.0, 0.0, 0.0],
            "skewY" if !args.is_empty() => [1.0, args[0].to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            "matrix" if args.len() >= 6 => [args[0], args[1], args[2], args[3], args[4], args[5]],
            _ => continue,
        };
        m = mat_mul(m, step);
    }
    m
}

/// The radii of an ellipse seen through `m`, and how many degrees it is turned.
fn ellipse_through(m: [f32; 6], rx: f32, ry: f32, degrees: f32) -> [f32; 3] {
    let [a, b, c, d] = [m[0], m[1], m[2], m[3]].map(f64::from);
    let (sin, cos) = f64::from(degrees).to_radians().sin_cos();
    // Where its two axes go. They only stay its axes while they are square to each other.
    let [ux, uy] = [a * cos + c * sin, b * cos + d * sin].map(|v| v * f64::from(rx));
    let [vx, vy] = [c * cos - a * sin, d * cos - b * sin].map(|v| v * f64::from(ry));
    let (u, v) = (ux.hypot(uy), vx.hypot(vy));
    let [long, short, turn] = if (ux * vx + uy * vy).abs() <= 1e-6 * u * v {
        [u, v, uy.atan2(ux)]
    } else {
        let (xx, xy, yy) = (ux * ux + vx * vx, ux * uy + vx * vy, uy * uy + vy * vy);
        let half = (xx - yy) / 2.0;
        let long = ((xx + yy) / 2.0 + half.hypot(xy)).sqrt();
        [long, (ux * vy - uy * vx).abs() / long, xy.atan2(half) / 2.0]
    };
    // Adding zero drops the sign of a negative one.
    [long, short, turn.to_degrees()].map(|v| v as f32 + 0.0)
}

/// Path data moved by `[x, y]`.
pub(crate) fn moved_path(d: &str, [x, y]: [f32; 2]) -> String {
    transform_svg_path(d, [1.0, 0.0, 0.0, 1.0, x, y])
}

pub(crate) fn transform_svg_path(d: &str, m: [f32; 6]) -> String {
    use std::fmt::Write;
    let bytes = d.as_bytes();
    let mut i = 0;
    let skip_ws = |i: &mut usize| {
        while *i < bytes.len() && (bytes[*i].is_ascii_whitespace() || bytes[*i] == b',') {
            *i += 1;
        }
    };
    let read_num = |i: &mut usize| svg_number(d, i);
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
    // Adding zero drops the sign of a negative one.
    let pt = |x: f32, y: f32| (m[0] * x + m[2] * y + m[4] + 0.0, m[1] * x + m[3] * y + m[5] + 0.0);
    let flip = (m[0] * m[3] - m[1] * m[2]) < 0.0;

    let mut out = String::with_capacity(d.len() + 32);
    let (mut cx, mut cy, mut sx0, mut sy0) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut cmd = b'\0';
    loop {
        skip_ws(&mut i);
        if i >= bytes.len() { break; }
        if bytes[i].is_ascii_alphabetic() {
            cmd = bytes[i];
            i += 1;
        } else if cmd == b'\0' {
            break;
        }
        match cmd {
            b'Z' | b'z' => {
                out.push('Z');
                cx = sx0; cy = sy0;
                cmd = b'\0';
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
                let [rx, ry, xrot] = ellipse_through(m, rx, ry, xrot);
                let _ = write!(out, "A{rx} {ry} {xrot} {la} {nsw} {tx} {ty}");
                cx = ax; cy = ay;
            }
            _ => break,
        }
    }
    out
}

fn collect_svg_gradients(styled: &StyledTree, root: usize) -> std::collections::HashMap<&str, sheet_css::Rgba> {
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
    fn walk<'a>(
        styled: &'a StyledTree,
        i: usize,
        colors: &mut std::collections::HashMap<&'a str, sheet_css::Rgba>,
        hrefs: &mut std::collections::HashMap<&'a str, &'a str>,
    ) {
        let node = &styled.nodes[i];
        if let Some(tag) = node.tag() {
            if tag.eq_ignore_ascii_case("lineargradient") || tag.eq_ignore_ascii_case("radialgradient") {
                if let Some(id) = node.attributes.get("id").filter(|s| !s.is_empty()) {
                    let [mut r, mut g, mut b, mut a] = [0.0; 4];
                    let mut stops = 0;
                    for &c in &node.children {
                        let cn = &styled.nodes[c];
                        if cn.tag().is_some_and(|t| t.eq_ignore_ascii_case("stop")) {
                            let color = stop_attr(styled, c, "stop-color")
                                .and_then(parse_color)
                                .map(|cv| cv.resolve(cn.style.color))
                                .unwrap_or(sheet_css::Rgba::BLACK);
                            let alpha = svg_alpha(stop_attr(styled, c, "stop-opacity")).unwrap_or(1.0);
                            r += color.r;
                            g += color.g;
                            b += color.b;
                            a += color.a * alpha;
                            stops += 1;
                        }
                    }
                    if stops > 0 {
                        let mean = |v: f32| (v / stops as f32).clamp(0.0, 1.0);
                        colors.insert(id, sheet_css::Rgba { r: mean(r), g: mean(g), b: mean(b), a: mean(a) });
                    } else if let Some(h) = node.attributes.get("href").or_else(|| node.attributes.get("xlink:href"))
                        && let Some(target) = h.trim().strip_prefix('#')
                    {
                        hrefs.insert(id, target);
                    }
                }
                return;
            }
        }
        for &child in &node.children {
            walk(styled, child, colors, hrefs);
        }
    }
    let mut colors = std::collections::HashMap::new();
    let mut hrefs = std::collections::HashMap::new();
    walk(styled, root, &mut colors, &mut hrefs);
    // Imported artwork often shares one set of stops across many gradients. Consume each
    // link once, so chains reuse the same color and cycles terminate without recursion.
    let mut chain = Vec::new();
    for mut id in hrefs.keys().copied().collect::<Vec<_>>() {
        while let Some(next) = hrefs.remove(id) {
            chain.push(id);
            id = next;
        }
        if let Some(color) = colors.get(id).copied() {
            colors.extend(chain.iter().map(|&name| (name, color)));
        }
        chain.clear();
    }
    colors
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
    join: LineJoin,
    miter_limit: f32,
    matrix: [f32; 6],
    dashes: Option<&'a str>,
    dash_offset: f32,
}

/// A finite SVG length in user units, its `px` optional and in any case.
pub(crate) fn svg_length(value: &str) -> Option<f32> {
    let value = value.trim().to_ascii_lowercase();
    value.strip_suffix("px").unwrap_or(&value).parse().ok().filter(|v: &f32| v.is_finite())
}

/// The value an element of an SVG sets an inherited attribute to.
fn svg_own<'a>(node: &'a Styled, name: &str) -> Option<&'a str> {
    node.attributes.get(name).map(|v| v.trim()).filter(|v| !v.eq_ignore_ascii_case("inherit") && !v.eq_ignore_ascii_case("unset"))
}

/// The value element `i` of an SVG has for an inherited attribute, its own or that of the closest
/// element around it.
pub(crate) fn svg_inherited<'a>(styled: &'a StyledTree, i: usize, name: &str) -> Option<&'a str> {
    std::iter::successors(Some(i), |&at| styled.nodes[at].parent).find_map(|at| svg_own(&styled.nodes[at], name))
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

/// The `stroke-linejoin` an element draws with. What isn't one takes the parent's.
fn inherit_join(own: Option<&str>, parent: LineJoin) -> LineJoin {
    match own.map(str::to_ascii_lowercase).as_deref() {
        Some("miter" | "miter-clip" | "arcs" | "initial") => LineJoin::Miter,
        Some("round") => LineJoin::Round,
        Some("bevel") => LineJoin::Bevel,
        _ => parent,
    }
}

/// The `stroke-miterlimit` an element draws with. What isn't one takes the parent's.
fn inherit_miter_limit(own: Option<&str>, parent: f32) -> f32 {
    match own {
        Some(v) if v.eq_ignore_ascii_case("initial") => DEFAULT_MITER_LIMIT,
        own => own.and_then(|v| v.parse().ok()).filter(|v: &f32| v.is_finite() && *v >= 1.0).unwrap_or(parent),
    }
}

/// Path data cut into lines. A closed one that comes back to where it started, but for rounding or
/// for less than `near`, ends before that: the edge left over has no direction to join in.
fn flattened(d: &str, near: f32) -> Path {
    let mut path = Path::from_svg(d);
    for line in path.subpaths.iter_mut().filter(|line| line.closed) {
        let far = line.points.iter().fold([0.0f32; 2], |far, p| [0, 1].map(|k| far[k].max(p[k].abs())));
        while let [first, _, .., last] = line.points[..] && [0, 1].iter().all(|&k| (last[k] - first[k]).abs() <= near.max(far[k] * 1e-5)) {
            line.points.pop();
        }
    }
    path
}

/// The length an author gave a shape with `pathLength`.
pub(crate) fn declared_length(node: &Styled) -> Option<f32> {
    node.attributes.get("pathLength").and_then(|v| v.trim().parse().ok()).filter(|v: &f32| v.is_finite() && *v >= 0.0)
}

/// Bounding box of an SVG path's unflattened vertices, control points, and arc radii.
fn svg_path_bounds(d: &str) -> Option<[f32; 4]> {
    let bytes = d.as_bytes();
    let mut i = 0;
    let skip_ws = |i: &mut usize| {
        while *i < bytes.len() && (bytes[*i].is_ascii_whitespace() || bytes[*i] == b',') {
            *i += 1;
        }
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
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut cover = |x: f32, y: f32| {
        if x.is_finite() && y.is_finite() {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    };
    let (mut cx, mut cy, mut sx0, mut sy0) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut pending: Option<(f32, f32)> = None;
    let (mut prev_q, mut prev_c) = (None::<(f32, f32)>, None::<(f32, f32)>);
    let mut cmd = b'\0';
    loop {
        skip_ws(&mut i);
        if i >= bytes.len() { break; }
        if bytes[i].is_ascii_alphabetic() {
            cmd = bytes[i];
            i += 1;
        } else if cmd == b'\0' {
            break;
        }
        match cmd {
            b'Z' | b'z' => { cx = sx0; cy = sy0; prev_q = None; prev_c = None; cmd = b'\0'; }
            b'M' | b'm' => {
                let (Some(x), Some(y)) = (svg_number(d, &mut i), svg_number(d, &mut i)) else { break };
                let (nx, ny) = if cmd == b'm' { (cx + x, cy + y) } else { (x, y) };
                pending = Some((nx, ny));
                cx = nx; cy = ny; sx0 = nx; sy0 = ny; prev_q = None; prev_c = None;
                cmd = if cmd == b'm' { b'l' } else { b'L' };
            }
            b'L' | b'l' => {
                let (Some(x), Some(y)) = (svg_number(d, &mut i), svg_number(d, &mut i)) else { break };
                let (nx, ny) = if cmd == b'l' { (cx + x, cy + y) } else { (x, y) };
                if let Some((px, py)) = pending.take() { cover(px, py); }
                cover(nx, ny);
                cx = nx; cy = ny; prev_q = None; prev_c = None;
            }
            b'H' | b'h' => {
                let Some(x) = svg_number(d, &mut i) else { break };
                cx = if cmd == b'h' { cx + x } else { x };
                if let Some((px, py)) = pending.take() { cover(px, py); }
                cover(cx, cy);
                prev_q = None; prev_c = None;
            }
            b'V' | b'v' => {
                let Some(y) = svg_number(d, &mut i) else { break };
                cy = if cmd == b'v' { cy + y } else { y };
                if let Some((px, py)) = pending.take() { cover(px, py); }
                cover(cx, cy);
                prev_q = None; prev_c = None;
            }
            b'C' | b'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    svg_number(d, &mut i), svg_number(d, &mut i), svg_number(d, &mut i),
                    svg_number(d, &mut i), svg_number(d, &mut i), svg_number(d, &mut i),
                ) else { break };
                let (ax1, ay1, ax2, ay2, ax, ay) = if cmd == b'c' {
                    (cx + x1, cy + y1, cx + x2, cy + y2, cx + x, cy + y)
                } else { (x1, y1, x2, y2, x, y) };
                if let Some((px, py)) = pending.take() { cover(px, py); }
                cover(ax1, ay1); cover(ax2, ay2); cover(ax, ay);
                cx = ax; cy = ay; prev_c = Some((ax2, ay2)); prev_q = None;
            }
            b'S' | b's' => {
                let (Some(x2), Some(y2), Some(x), Some(y)) = (
                    svg_number(d, &mut i), svg_number(d, &mut i), svg_number(d, &mut i), svg_number(d, &mut i),
                ) else { break };
                let (rx, ry) = prev_c.map_or((cx, cy), |(px, py)| (2.0 * cx - px, 2.0 * cy - py));
                let (ax2, ay2, ax, ay) = if cmd == b's' { (cx + x2, cy + y2, cx + x, cy + y) } else { (x2, y2, x, y) };
                if let Some((px, py)) = pending.take() { cover(px, py); }
                cover(rx, ry); cover(ax2, ay2); cover(ax, ay);
                cx = ax; cy = ay; prev_c = Some((ax2, ay2)); prev_q = None;
            }
            b'Q' | b'q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    svg_number(d, &mut i), svg_number(d, &mut i), svg_number(d, &mut i), svg_number(d, &mut i),
                ) else { break };
                let (ax1, ay1, ax, ay) = if cmd == b'q' { (cx + x1, cy + y1, cx + x, cy + y) } else { (x1, y1, x, y) };
                if let Some((px, py)) = pending.take() { cover(px, py); }
                cover(ax1, ay1); cover(ax, ay);
                cx = ax; cy = ay; prev_q = Some((ax1, ay1)); prev_c = None;
            }
            b'T' | b't' => {
                let (Some(x), Some(y)) = (svg_number(d, &mut i), svg_number(d, &mut i)) else { break };
                let (rx, ry) = prev_q.map_or((cx, cy), |(px, py)| (2.0 * cx - px, 2.0 * cy - py));
                let (ax, ay) = if cmd == b't' { (cx + x, cy + y) } else { (x, y) };
                if let Some((px, py)) = pending.take() { cover(px, py); }
                cover(rx, ry); cover(ax, ay);
                cx = ax; cy = ay; prev_q = Some((rx, ry)); prev_c = None;
            }
            b'A' | b'a' => {
                let (Some(rx), Some(ry), Some(_), Some(_), Some(_), Some(x), Some(y)) = (
                    svg_number(d, &mut i), svg_number(d, &mut i), svg_number(d, &mut i),
                    read_flag(&mut i), read_flag(&mut i), svg_number(d, &mut i), svg_number(d, &mut i),
                ) else { break };
                let (ax, ay) = if cmd == b'a' { (cx + x, cy + y) } else { (x, y) };
                if let Some((px, py)) = pending.take() { cover(px, py); }
                if rx != 0.0 && ry != 0.0 && (ax != cx || ay != cy) {
                    let r = rx.abs().max(ry.abs());
                    cover(cx - r, cy - r); cover(cx + r, cy + r);
                }
                cover(ax, ay);
                cx = ax; cy = ay; prev_q = None; prev_c = None;
            }
            _ => break,
        }
    }
    min_x.is_finite().then_some([min_x, min_y, max_x - min_x, max_y - min_y])
}

/// How long path data is, in its own units.
pub(crate) fn path_length(d: &str) -> f32 {
    // Curves are cut into lines that are right to a part of a unit, so this measures the path when it is
    // thousands of units large.
    let Some([bx, by, w, h]) = svg_path_bounds(d) else { return 0.0 };
    let size = w.max(h);
    if size <= 0.0 || !size.is_finite() {
        return 0.0;
    }
    let large = 4096.0 / size;
    let [tx, ty] = [-bx * large, -by * large];
    if !large.is_finite() || !tx.is_finite() || !ty.is_finite() {
        return Path::from_svg(d).length();
    }
    Path::from_svg(&transform_svg_path(d, [large, 0.0, 0.0, large, tx, ty])).length() / large
}

/// How long a unit of the dashes of a shape is, which is path data `d`. With a `pathLength` they are
/// measured against that. As in browsers no transform changes this, even for a line that stays as wide.
pub(crate) fn dash_unit(node: &Styled, d: &str) -> f32 {
    declared_length(node).map_or(1.0, |declared| {
        let length = path_length(d);
        if length > 0.0 { length / declared } else { 0.0 }
    })
}

/// How much finer than the drawing curves are cut into lines, so that they stay smooth when zoomed in.
const SVG_SHARPNESS: f32 = 4.0;
/// The most pixels a point gets, zoomed in all the way.
const MOST_PIXELS: f32 = 32.0;

/// The most points of a line that Rune joins at once, and how many corners of a longer one it does. Where a
/// line crosses itself, as one through thousands of samples does all the time, five times the points take it
/// about thirty times as long.
const MOST_POINTS: usize = 512;
const CORNERS_AT_ONCE: usize = 8;

/// What a line is drawn as: itself, or runs of it when it is long. Each corner is in one of them, and each
/// run starts as far back on its first edge as the line is wide, so that there is no gap. That would show
/// on a line that isn't `opaque`, and dashes start where the line does.
fn runs(line: &Subpath, width: f32, style: &StrokeStyle, opaque: bool) -> Vec<(Vec<[f32; 2]>, bool, StrokeStyle)> {
    let mut points = line.points.clone();
    if points.len() <= MOST_POINTS || style.is_dashed() || !opaque {
        return vec![(points, line.closed, style.clone())];
    }
    if line.closed {
        points.extend_from_within(..2);
    }
    // A run may only end round where the corner there is round too. The ends of the line get dots.
    let dots = style.cap() == LineCap::Round && style.join() != LineJoin::Round;
    let flat = if dots { style.clone().with_cap(LineCap::Butt) } else { style.clone() };
    let mut runs: Vec<_> = (0..points.len() - 2).step_by(CORNERS_AT_ONCE).map(|at| {
        let mut run = points[at..points.len().min(at + CORNERS_AT_ONCE + 2)].to_vec();
        if at > 0 {
            let ([ax, ay], [bx, by]) = (run[0], run[1]);
            let back = (width / (ax - bx).hypot(ay - by)).min(1.0);
            run[0] = [bx + (ax - bx) * back, by + (ay - by) * back];
        }
        (run, false, flat.clone())
    }).collect();
    if dots && !line.closed {
        runs.extend([points[0], points[points.len() - 1]].map(|end| (vec![end; 2], false, style.clone())));
    }
    runs
}

/// Strokes `path`, which is `line` where a point of the box is `fine` units and `to_box` leads from
/// the shape's own units to those points.
///
/// The pen is round in the shape's own units, or in points for a line that stays as wide. Its width
/// and dashes are measured in the same.
fn stroke_svg_path(shape: Shape, path: &SvgPath, line: &Path, to_box: [f32; 6], fine: f32, ink: Color) -> Shape {
    let finer = [fine, 0.0, 0.0, fine, 0.0, 0.0];
    let (to_pen, pen) = if path.steady { (to_box, finer) } else { (IDENTITY_MATRIX, mat_mul(finer, to_box)) };
    // For a line that has `scale` units to one of the pen.
    let style = |scale: f32| {
        let unit = path.dash_unit * scale;
        let dashes: Vec<f32> = path.dashes.map(svg_dashes).unwrap_or_default().into_iter().map(|v| v * unit).collect();
        StrokeStyle::new().with_cap(if path.round { LineCap::Round } else { LineCap::Butt }).with_join(path.join)
            .with_miter_limit(path.miter_limit).with_dash_array(dashes).with_dash_offset(path.dash_offset * unit)
    };
    let [u, v, _] = ellipse_through(pen, 1.0, 1.0, 0.0);
    let (long, short) = (u.max(v), u.min(v));
    // Rune leaves out a line with corners or dashes that is longer or wider than this in pixels.
    let straight = path.dashes.is_none() && line.subpaths.iter().all(|line| line.points.len() < 3 && !line.closed);
    let pixels = |length: f32| length / fine * MOST_PIXELS;
    let fits = straight || pixels(path.width * long) <= MAX_STROKE_WIDTH && line.bounds().is_none_or(|[_, _, w, h]| pixels(w.max(h)) <= MAX_STROKE_SPAN);
    if fits && long - short <= long * 1e-3 {
        let (width, style) = (path.width * long / fine, style(long / fine));
        return line.subpaths.iter().flat_map(|line| runs(line, width * fine, &style, ink.a >= 1.0))
            .fold(shape, |shape, (points, closed, style)| shape.stroke_styled(points, closed, width, style, ink));
    }
    // Rune's own pen is round on the screen. So this outlines the line where the pen is round, `k` units
    // to one of the pen, and takes the outline from there. A line much longer or wider than it is drawn
    // gets less, since Rune outlines none past its limits.
    let Some([bx, by, w, h]) = Path::from_svg(&transform_svg_path(&path.data, to_pen)).bounds() else { return shape };
    let k = long.min(MAX_STROKE_SPAN / 2.0 / w.max(h)).min(MAX_STROKE_WIDTH / 2.0 / path.width);
    let line = flattened(&transform_svg_path(&path.data, mat_mul([k, 0.0, 0.0, k, -bx * k, -by * k], to_pen)), 0.0);
    let Some([x, y, ..]) = line.bounds() else { return shape };
    let style = style(k);
    let [a, b, c, d, left, top] = mat_mul(pen, [1.0 / k, 0.0, 0.0, 1.0 / k, bx + x / k, by + y / k]);
    line.subpaths.iter().flat_map(|line| runs(line, path.width * k, &style, ink.a >= 1.0)).fold(shape, |shape, (mut points, closed, style)| {
        for p in &mut points {
            *p = [p[0] - x, p[1] - y];
        }
        let (corners, triangles) = expand_stroke(&points, closed, path.width * k, &style);
        let outline = triangles.into_iter().flat_map(|(triangle, _)| triangle).map(|i| {
            let [x, y] = corners[i];
            [a * x + c * y + left, b * x + d * y + top]
        });
        shape.triangles(outline.collect::<Vec<_>>(), [ink])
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
            let mut d = String::new();
            for (k, [x, y]) in svg_numbers(pts).0.as_chunks::<2>().0.iter().enumerate() {
                d.push_str(&format!("{}{x} {y}", if k == 0 { "M" } else { "L" }));
            }
            if tag == "polygon" {
                d.push('z');
            }
            d
        }),
        _ => None,
    }
}

/// An SVG basic shape as path data, resolving percentage geometry against `view` per SVG 1.1 §7.10.
pub(crate) fn shape_d_in(tag: &str, view: [f32; 2], attrs: &sheet_model::Props) -> Option<String> {
    let val = |name: &str, basis: f32| -> Option<f32> {
        let raw = attrs.get(name)?.trim();
        if let Some(pct) = raw.strip_suffix('%') {
            pct.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|p| p * basis / 100.0)
        } else {
            svg_length(raw)
        }
    };
    let len = |name: &str, basis: f32| val(name, basis).unwrap_or(0.0);
    match tag {
        "rect" => {
            let (x, y, w, h) = (len("x", view[0]), len("y", view[1]), len("width", view[0]), len("height", view[1]));
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            let (rx, ry) = match (val("rx", view[0]), val("ry", view[1])) {
                (Some(rx), Some(ry)) => (rx, ry),
                (Some(r), None) | (None, Some(r)) => (r, r),
                (None, None) => (0.0, 0.0),
            };
            let (rx, ry) = (rx.max(0.0).min(w / 2.0), ry.max(0.0).min(h / 2.0));
            if rx > 0.0 && ry > 0.0 {
                Some(format!(
                    "M{} {}h{}a{rx} {ry} 0 0 1 {rx} {ry}v{}a{rx} {ry} 0 0 1 -{rx} {ry}h-{}a{rx} {ry} 0 0 1 -{rx} -{ry}v-{}a{rx} {ry} 0 0 1 {rx} -{ry}z",
                    x + rx, y, w - 2.0 * rx, h - 2.0 * ry, w - 2.0 * rx, h - 2.0 * ry
                ))
            } else {
                Some(format!("M{x} {y}h{w}v{h}h-{w}z"))
            }
        }
        "circle" => {
            let (cx, cy) = (len("cx", view[0]), len("cy", view[1]));
            let r = len("r", view[0].hypot(view[1]) / std::f32::consts::SQRT_2);
            (r > 0.0).then(|| format!("M{} {cy}a{r} {r} 0 1 0 {} 0a{r} {r} 0 1 0 -{} 0z", cx - r, 2.0 * r, 2.0 * r))
        }
        "ellipse" => {
            let (cx, cy) = (len("cx", view[0]), len("cy", view[1]));
            let (rx, ry) = (len("rx", view[0]), len("ry", view[1]));
            (rx > 0.0 && ry > 0.0).then(|| format!("M{} {cy}a{rx} {ry} 0 1 0 {} 0a{rx} {ry} 0 1 0 -{} 0z", cx - rx, 2.0 * rx, 2.0 * rx))
        }
        "line" => Some(format!("M{} {}L{} {}", len("x1", view[0]), len("y1", view[1]), len("x2", view[0]), len("y2", view[1]))),
        _ => shape_d(tag, &|name| attrs.get(name)),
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

pub(crate) struct SvgPath<'a> {
    pub id: &'a str,
    /// In its own units, before `matrix`.
    data: String,
    pub fill: Option<sheet_css::Rgba>,
    /// What its line is painted with, even if that has no `width`.
    pub stroke: Option<sheet_css::Rgba>,
    editable_fill: bool,
    editable_stroke: bool,
    width: f32,
    /// Whether the line stays as wide however the shape is scaled.
    steady: bool,
    round: bool,
    join: LineJoin,
    miter_limit: f32,
    dashes: Option<&'a str>,
    dash_offset: f32,
    /// How long a unit of the dashes is.
    dash_unit: f32,
    /// The transforms of the shape and of what is around it in the SVG.
    pub matrix: [f32; 6],
    opacity: f32,
    fill_alpha: f32,
    stroke_alpha: f32,
}

pub(crate) fn svg_paths<'a>(styled: &'a StyledTree, root: usize, visit: &mut impl FnMut(SvgPath<'a>)) {
    let gradients = collect_svg_gradients(styled, root);
    fn walk<'a>(
        styled: &'a StyledTree,
        i: usize,
        inh: SvgInherit<'a>,
        root: bool,
        gradients: &std::collections::HashMap<&str, sheet_css::Rgba>,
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
            fill_alpha: svg_alpha(a("fill-opacity").map(String::as_str)).unwrap_or(inh.fill_alpha),
            stroke_alpha: svg_alpha(a("stroke-opacity").map(String::as_str)).unwrap_or(inh.stroke_alpha),
            width: a("stroke-width").and_then(|w| w.trim_end_matches("px").parse().ok()).unwrap_or(inh.width),
            // The outer layout box applies the SVG root opacity.
            opacity: if root { 1.0 } else { inh.opacity * node.style.opacity },
            round: a("stroke-linecap").map(|c| c == "round").unwrap_or(inh.round),
            join: inherit_join(svg_own(node, "stroke-linejoin"), inh.join),
            miter_limit: inherit_miter_limit(svg_own(node, "stroke-miterlimit"), inh.miter_limit),
            matrix,
            dashes: inherit_dashes(a("stroke-dasharray"), inh.dashes),
            dash_offset: inherit_dash_offset(a("stroke-dashoffset"), inh.dash_offset),
        };
        if node.style.visible && let Some(data) = shape_d(tag, &a) {
            let can_fill = tag != "line";
            let dash_unit = if here.dashes.is_some() { dash_unit(node, &data) } else { 1.0 };
            visit(SvgPath {
                id, data, width: here.width, opacity: here.opacity,
                steady: picture::is_steady(node), round: here.round, join: here.join, miter_limit: here.miter_limit,
                dashes: here.dashes, dash_offset: here.dash_offset, dash_unit,
                matrix: here.matrix,
                fill: here.fill.rgba(node.style.color).filter(|_| can_fill),
                stroke: here.stroke.rgba(node.style.color),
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
        join: LineJoin::Miter, miter_limit: DEFAULT_MITER_LIMIT,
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

/// The size of the view of an SVG with these attributes in a `w`×`h` box, and what fits that view to
/// the box.
pub(crate) fn svg_view(attributes: &sheet_model::Props, w: f32, h: f32) -> ([f32; 2], [f32; 6]) {
    let numbers: Vec<f32> = attributes.get("viewBox").map(|v| {
        v.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|n| n.parse().ok()).collect()
    }).unwrap_or_default();
    let [vx, vy, vw, vh] = match numbers[..] {
        [vx, vy, vw, vh] if vw > 0.0 && vh > 0.0 => [vx, vy, vw, vh],
        _ => return ([w, h], IDENTITY_MATRIX),
    };
    let aspect = attributes.get("preserveAspectRatio").map_or("", |v| v.trim());
    let scales = [w / vw, h / vh];
    let k = if aspect.contains("slice") { scales[0].max(scales[1]) } else { scales[0].min(scales[1]) };
    let [kx, ky] = if aspect.starts_with("none") { scales } else { [k; 2] };
    let spare = |low: &str, high: &str| if aspect.contains(low) { 0.0 } else if aspect.contains(high) { 1.0 } else { 0.5 };
    let (left, top) = ((w - vw * kx) * spare("xMin", "xMax"), (h - vh * ky) * spare("YMin", "YMax"));
    ([vw, vh], [kx, 0.0, 0.0, ky, left - vx * kx, top - vy * ky])
}

/// All of a `w`×`h` box, in the units of the view that an SVG with these attributes has there.
pub(crate) fn svg_box(attributes: &sheet_model::Props, w: f32, h: f32) -> [f32; 4] {
    let (_, [kx, _, _, ky, left, top]) = svg_view(attributes, w, h);
    [-left / kx, -top / ky, w / kx, h / ky]
}

fn svg(doc: &Document, styled: &StyledTree, b: &LaidBox) -> Leaf {
    if let Some(px) = picture::draw(doc, styled, b) {
        return Leaf::Picture(px);
    }
    let [_, _, w, h] = b.rect;
    if w <= 0.0 || h <= 0.0 {
        return Leaf::Svg(Shape::new());
    }
    let (_, fit) = svg_view(&styled.nodes[b.styled].attributes, w, h);
    // Rune cuts curves into lines that are right to a part of a unit. So they come in units that stay
    // small when zoomed in, and no larger than those of a view with many of them.
    let fine = (1.0 / fit[0].min(fit[3])).clamp(SVG_SHARPNESS, 16.0);
    let mut shape = Shape::new().view_box(w * fine, h * fine);
    svg_paths(styled, b.styled, &mut |path| {
        let to_box = mat_mul(fit, path.matrix);
        // Nothing is drawn through a transform that flattens it.
        if to_box[0] * to_box[3] == to_box[1] * to_box[2] {
            return;
        }
        let line = flattened(&transform_svg_path(&path.data, mat_mul([fine, 0.0, 0.0, fine, 0.0, 0.0], to_box)), 0.01 * fine);
        let tint = |paint: sheet_css::Rgba, alpha: f32| color(paint.with_alpha(paint.a * alpha * path.opacity));
        if let Some(fill) = path.fill {
            shape = std::mem::take(&mut shape).fill_path(&line, tint(fill, path.fill_alpha));
        }
        if let Some(stroke) = path.stroke.filter(|_| path.width > 0.0) {
            shape = stroke_svg_path(std::mem::take(&mut shape), &path, &line, to_box, fine, tint(stroke, path.stroke_alpha));
        }
    });
    Leaf::Svg(shape)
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

    /// Whether the color of box `i` hides everything behind the box, up to its corners.
    fn solid(&self, i: usize) -> bool {
        let b = &self.layout.boxes[i];
        let s = &self.styled.nodes[b.styled].style;
        !b.anonymous && s.visible && s.box_color().is_some_and(|ink| ink.a >= 1.0) && color_fills_box(s, b.padding)
    }

    /// Whether what lies behind box `i` shows through it and mixes with its layers: it has no
    /// solid color, and no effect or place in the stack that makes a group of them.
    fn see_through(&self, i: usize) -> bool {
        let b = &self.layout.boxes[i];
        let s = &self.styled.nodes[b.styled].style;
        b.anonymous || !self.solid(i) && s.opacity >= 1.0 && s.transforms().is_empty()
            && (s.position == Position::Static || s.z_index.is_none())
            && s.effects.as_deref().is_none_or(|fx| {
                fx.blend == Blend::Normal && fx.clip.is_none() && fx.mask_images.is_empty() && fx.filter.is_empty()
                    && fx.backdrop_filter.is_empty()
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
        // Ancestors from `lowest` up to the first full-box opaque color. Only ancestors below the
        // earliest spatially clipped fill flatten into uniform `ground`; that clipped fill and any
        // nearer visible ancestors paint in order into `behind` above `ground`.
        let mut chain = Vec::new();
        for idx in std::iter::successors(Some(self.layout.boxes[lowest].styled), |&i| self.styled.nodes[i].parent) {
            let node = &self.styled.nodes[idx];
            if !node.style.visible { continue; }
            let box_idx = node.node_id().and_then(|id| self.layout.by_node.get(id)).copied();
            let full_cover = match box_idx {
                Some(at) => {
                    let b = &self.layout.boxes[at];
                    color_fills_box(&node.style, b.padding) || (at != lowest && color_lies_under(&node.style, b, area))
                }
                None => true,
            };
            let opaque_cover = full_cover && node.style.box_color().is_some_and(|ink| ink.a >= 1.0);
            chain.push((idx, box_idx, full_cover));
            if opaque_cover {
                break;
            }
        }
        let earliest_clipped = chain.iter().rposition(|&(idx, box_idx, full_cover)| {
            !full_cover
                && box_idx.is_some_and(|at| at != lowest)
                && self.styled.nodes[idx].style.box_color().is_some()
        });
        let ground_start = earliest_clipped.map_or(0, |cut| cut + 1);
        let mut ground = sheet_css::Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
        for &(idx, _, full_cover) in &chain[ground_start..] {
            if !full_cover {
                continue;
            }
            let Some(under) = self.styled.nodes[idx].style.box_color() else { continue };
            let a = ground.a + under.a * (1.0 - ground.a);
            if a > 0.0 {
                let over = |top: f32, below: f32| (top * ground.a + below * under.a * (1.0 - ground.a)) / a;
                ground = sheet_css::Rgba { r: over(ground.r, under.r), g: over(ground.g, under.g), b: over(ground.b, under.b), a };
            }
            if a >= 1.0 {
                break;
            }
        }
        let mut behind = Vec::new();
        if let Some(cut) = earliest_clipped {
            for &(idx, box_idx, full_cover) in chain[..=cut].iter().rev() {
                let Some(at) = box_idx.filter(|&at| at != lowest) else { continue };
                let node = &self.styled.nodes[idx];
                if node.style.box_color().is_none() {
                    continue;
                }
                let b = &self.layout.boxes[at];
                let [bx, by, bw, bh] = b.rect;
                let fill = if full_cover { own_fill(&node.style, b.padding) } else { None };
                let parts = self.coat(fill, &node.style, bw, bh, b.padding);
                if !parts.is_empty() {
                    behind.push(el().absolute(bx - x, by - y).size(bw, bh).children(parts));
                }
            }
        }
        for &(at, next) in under.iter().rev() {
            let b = &self.layout.boxes[at];
            let s = &self.styled.nodes[b.styled].style;
            let [bx, by, w, h] = b.rect;
            // The lowest box's own fill is part of `ground` only when no clipped ancestor sits under it.
            let fill = own_fill(s, b.padding).filter(|_| at != lowest || earliest_clipped.is_some());
            let mut parts = if b.anonymous || !s.visible { Vec::new() } else { self.coat(fill, s, w, h, b.padding) };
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
        let mixed = effect::Mixed { mix, behind, layer: child, ground, area: [x0 - x, y0 - y, x1 - x0, y1 - y0] };
        drawn.push(match mixed.exact().filter(|_| self.solid(i) && whole) {
            Some(layer) => clipped(el().absolute(0.0, 0.0).size(w, h).child(layer), &corners_elliptical(s, w, h), w, h),
            None => mixed.packed(),
        });
    }

    /// A paragraph as box `i` shows it: its text, the backgrounds that fill letters, and its outline.
    fn text(&self, mut text: Text, run: &TextRun, i: usize, w: f32, h: f32) -> El {
        if self.skips_text(i) {
            return el().size(w, h);
        }
        let cut = text.cut.clone();
        let whole = run;
        let run = cut.as_deref().unwrap_or(run);
        let strokes = record::strokes(run);
        if text.apart.chips.is_empty() && text.apart.fills.is_empty() && !text.filled && strokes.is_empty() {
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
            let around = owner.node_id().and_then(|id| self.layout.by_node.get(id)).map_or(b, |&o| &self.layout.boxes[o]);
            let rect = around.rect;
            let [x, y] = [rect[0] - b.rect[0], rect[1] - b.rect[1]];
            let letters = el().absolute(x, y).size(rect[2], rect[3]).child(ink().absolute(-x, -y));
            out = out.children(effect::fill_text(letters, &owner.style, rect[2], rect[3], around.padding, self.images));
        }
        // The boxes of inline elements lie below the letters their backgrounds fill. CSS puts their
        // borders around the lines, so a box in another never covers the border of that.
        let record::Apart { chips, fills, .. } = std::mem::take(&mut text.apart);
        out = out.children(chips.iter().map(|chip| self.chip(chip))).children(chips.iter().filter_map(chip_border));
        for Fill { rect: [x, y, across, down], chip: Chip { rect: [left, top, w, h], padding, style }, .. } in &fills {
            let letters = el().absolute(x - left, y - top).size(*across, *down).clip_corners([0.0; 4]).child(ink().absolute(-x, -y));
            let letters = el().absolute(*left, *top).size(*w, *h).child(letters);
            out = out.children(effect::fill_text(letters, style, *w, *h, *padding, self.images));
        }
        out = out.child(text_el(text, whole, w, h, self.scale).absolute(0.0, 0.0));
        out.children(strokes.iter().filter(|s| !s.under).map(outline))
    }
}

/// The border of an inline element on one line, which has one color all around.
fn chip_border(Chip { rect: [x, y, w, h], style: s, .. }: &Chip) -> Option<El> {
    let (radii, widths, ink) = (corners_elliptical(s, *w, *h), border_widths(s), color(s.border.top.color));
    (widths != [0.0; 4]).then(|| match plain_corners(&radii, *w, *h) {
        Some(corners) => el().absolute(*x, *y).size(*w, *h).corners(corners).border_sides(widths, ink),
        None => el().absolute(*x, *y).size(*w, *h).child(effect::ring(widths, ink, &radii, *w, *h)),
    })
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
        for ([x, y, w, h], radius, ink, widths) in text.rings {
            painted = painted.child(el().absolute(x, y).size(w, h).corners(radius).border_sides(widths, ink));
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

fn outlined(e: El, s: &ComputedStyle, radii: &Radii, w: f32, h: f32) -> El {
    match s.effects.as_deref().and_then(|fx| effect::outline(fx, radii, w, h)) {
        Some(Ok(ring)) => e.child(ring),
        Some(Err((width, offset, ink))) => e.outline(width, offset, ink),
        None => e,
    }
}

/// Cuts a `w`×`h` element and everything in it off along `radii`.
fn clipped(e: El, radii: &Radii, w: f32, h: f32) -> El {
    match plain_corners(radii, w, h) {
        Some(radii) => e.clip_corners(radii),
        None => effect::cut_corners(e, radii, w, h, false),
    }
}

/// Fills a `w`×`h` element up to `radii`.
fn filled(e: El, radii: &Radii, w: f32, h: f32, ink: Color) -> El {
    match plain_corners(radii, w, h) {
        Some(radii) => e.corners(radii).fill(ink),
        None => effect::cut_corners(e.fill(ink), radii, w, h, false),
    }
}

/// An outer shadow of a `w`×`h` box, apart from the box. A see-through box needs a `hole` in it:
/// CSS draws no shadow under the box that casts it.
fn cast(shadow: &Shadow, radii: &Radii, w: f32, h: f32, hole: bool) -> Option<El> {
    let (grown, [gw, gh]) = (shadow.spread, [w, h].map(|side| side + shadow.spread * 2.0));
    if gw <= 0.0 || gh <= 0.0 {
        return None;
    }
    let shape = el().absolute(shadow.x - grown, shadow.y - grown).size(gw, gh);
    let corners = fit_radii(shadow_spread_radii(*radii, grown), gw, gh);
    let shape = match plain_corners(&corners, gw, gh) {
        // Rune blurs a shadow it draws itself without a layer. This one is already in its place.
        Some(corners) if shadow.blur > 0.0 => shape.corners(corners).box_shadow(Shadow { x: 0.0, y: 0.0, spread: 0.0, ..*shadow }),
        _ if shadow.blur > 0.0 => shape.child(filled(el().size(gw, gh), &corners, gw, gh, shadow.color)).blur(box_shadow_sigma(shadow.blur)),
        _ => filled(shape, &corners, gw, gh, shadow.color),
    };
    let layer = el().absolute(0.0, 0.0).size(w, h).child(shape);
    Some(if hole { effect::cut_corners(layer, radii, w, h, true) } else { layer })
}

/// An inner shadow of a box whose border ends at `[x, y, w, h]`, rounded by `radii`. It reaches
/// over that edge.
fn inner_shadow(shadow: &Shadow, [x, y, w, h]: [f32; 4], radii: &Radii) -> El {
    // The shadow of everything around a hole, far enough out that its other edge blurs unseen.
    let room = shadow.blur * 2.0 + shadow.x.abs() + shadow.y.abs() + shadow.spread.abs() + 1.0;
    let [hx, hy] = [shadow.x + shadow.spread, shadow.y + shadow.spread];
    let [hw, hh] = [w, h].map(|side| side - shadow.spread * 2.0);
    let solid = el().absolute(-room, -room).size(w + room * 2.0, h + room * 2.0).fill(shadow.color);
    let around = if hw > 0.0 && hh > 0.0 {
        let corners = fit_radii(shadow_spread_radii(*radii, -shadow.spread), hw, hh);
        effect::cut_corners(el().absolute(hx, hy).size(hw, hh).child(solid.absolute(-room - hx, -room - hy)), &corners, hw, hh, true)
    } else {
        solid
    };
    let around = el().absolute(x, y).size(w, h).child(around);
    if shadow.blur > 0.0 { around.blur(box_shadow_sigma(shadow.blur)) } else { around }
}

/// What a box draws around its content.
struct Shell {
    radii: Radii,
    fill: Option<Color>,
    /// The width of each side, the color, and the dashes.
    border: Option<([f32; 4], Color, Option<[f32; 2]>)>,
    /// The border's sides differ, so each is drawn on its own.
    sides: bool,
    shadows: Vec<Shadow>,
    layers: Vec<El>,
    clips: bool,
    /// The whole box is blurred, and nothing may be cut off along its edge after that.
    soft: bool,
}

impl Shell {
    /// Whether the box casts an outer shadow Rune gives other corners than CSS does: it adds the
    /// whole spread to each radius, and only draws plain corners.
    fn casts_apart(&self, w: f32, h: f32) -> bool {
        self.shadows.iter().filter(|shadow| !shadow.inset).any(|shadow| {
            plain_corners(&self.radii, w, h).is_none()
                || shadow_spread_radii(self.radii, shadow.spread).iter().zip(&self.radii).any(|(grown, r)| r[0] > 0.0 && (grown[0] - (r[0] + shadow.spread).max(0.0)).abs() > 0.05)
        })
    }

    /// Which elements around the box Rune may keep a blur of, by the shadows that reach out of it.
    fn keep(&self, w: f32, h: f32) -> effect::Keep {
        if self.casts_apart(w, h) {
            effect::Keep::Never
        } else if self.shadows.iter().any(|shadow| !shadow.inset) {
            effect::Keep::Itself
        } else {
            effect::Keep::Any
        }
    }

    /// Whether the box is drawn by several elements even without a border or content.
    fn layered(&self, w: f32, h: f32) -> bool {
        plain_corners(&self.radii, w, h).is_none() || self.casts_apart(w, h)
    }

    /// Draws the `w`×`h` box `e` with `content` in it. CSS stacks the color, the backgrounds, the
    /// inner shadows, the border and the content in this order.
    fn around(mut self, e: El, s: &ComputedStyle, w: f32, h: f32, content: Vec<El>) -> El {
        let over = || el().absolute(0.0, 0.0).size(w, h);
        let round = |e: El, radii: [f32; 4]| if radii.iter().any(|r| *r > 0.0) { e.corners(radii) } else { e };
        if self.casts_apart(w, h) {
            let hole = self.fill.is_none_or(|ink| ink.a < 1.0);
            let (inner, outer): (Vec<_>, Vec<_>) = std::mem::take(&mut self.shadows).into_iter().partition(|shadow| shadow.inset);
            self.shadows = inner;
            let e = round(e, circular(&self.radii)).children(outer.iter().filter_map(|shadow| cast(shadow, &self.radii, w, h, hole)));
            return e.child(self.around(over(), s, w, h, content));
        }
        let Self { radii, fill, border, sides, shadows, layers, clips, soft } = self;
        let all = [s.border.top, s.border.right, s.border.bottom, s.border.left];
        let inside @ [x, y, pw, ph] = padding_box([0.0, 0.0, w, h], s);
        let inner_radii = inner_radii(radii, border_widths(s));
        // The content cut off along the inside of the border.
        let within = |content: Vec<El>| clipped(el().absolute(x, y).size(pw, ph).child(over().absolute(-x, -y).children(content)), &inner_radii, pw, ph);
        // A hidden box keeps its padding edge even though no border ink is recorded.
        if !s.visible {
            return if clips { e.child(within(content)) } else { e.children(content) };
        }
        let Some(corners) = plain_corners(&radii, w, h) else {
            // Rune can't round this box, so its parts are cut off together. Cut one by one, each
            // would show a little of the one below along the edge.
            let within = |parts: Vec<El>| if parts.is_empty() || inside == [0.0, 0.0, w, h] { parts } else { vec![within(parts)] };
            let line = border.filter(|(.., dash)| dash.is_none());
            let mut coat = over().children(fill.map(|ink| over().fill(ink))).children(layers)
                .children(within(shadows.iter().map(|shadow| inner_shadow(shadow, inside, &inner_radii)).collect()))
                .children(line.map(|(widths, ink, _)| effect::around_hole(ink, widths, &inner_radii, w, h)));
            let mut beyond = Vec::new();
            if clips {
                coat = coat.children(within(content));
            } else {
                beyond = content;
            }
            let mut e = round(e, circular(&radii)).child(clipped(coat, &radii, w, h));
            if line.is_none() && (sides || border.is_some()) {
                e = e.children(effect::border_layers(&all, &radii, w, h));
            }
            return outlined(e, s, &radii, w, h).children(beyond);
        };
        let round = |e: El| round(e, corners);
        let (inner, outer): (Vec<_>, Vec<_>) = shadows.into_iter().partition(|shadow| shadow.inset);
        // Rune draws an element's own border and inner shadows below its children, so where the
        // backgrounds are children too, another element over them draws both. It also cuts the
        // content off after it blurs an element, and along a border only when that is its own.
        let above = !layers.is_empty() && (border.is_some() || !inner.is_empty());
        let front = above || clips && (soft || sides);
        let line = |mut e: El| {
            for shadow in &inner {
                e = e.shadow_outside().box_shadow(*shadow);
            }
            if let Some((widths, ink, dash)) = border {
                e = e.border_sides(widths, ink);
                if let Some([on, off]) = dash {
                    e = e.border_dash(on, off);
                }
            }
            e
        };
        let mut e = round(e);
        if let Some(ink) = fill {
            e = e.fill(ink);
        }
        for shadow in outer {
            e = e.shadow_outside().box_shadow(shadow);
        }
        if !front && !sides {
            e = line(e);
            if clips {
                e = e.clip_corners(corners);
            }
        }
        e = e.children(layers);
        if sides {
            if !inner.is_empty() && pw > 0.0 && ph > 0.0 {
                let inset_shadows = match plain_corners(&inner_radii, pw, ph) {
                    Some(ic) => {
                        let mut pad = el().absolute(x, y).size(pw, ph);
                        if ic.iter().any(|r| *r > 0.0) {
                            pad = pad.corners(ic);
                        }
                        for shadow in &inner {
                            pad = pad.shadow_outside().box_shadow(*shadow);
                        }
                        pad
                    }
                    None => within(inner.iter().map(|shadow| inner_shadow(shadow, inside, &inner_radii)).collect()),
                };
                e = e.child(inset_shadows);
            }
            e = e.children(effect::border_layers(&all, &radii, w, h));
        }
        e = outlined(e, s, &radii, w, h);
        match (front, sides, clips) {
            (true, false, true) => e.child(line(round(over())).clip_corners(corners).children(content)),
            (true, false, false) => e.child(line(round(over()))).children(content),
            (true, true, true) => e.child(within(content)),
            _ => e.children(content),
        }
    }
}

fn media_layer(node: &Styled, frame: MediaFrame, is_shader: bool, w: f32, h: f32, radii: &Radii) -> El {
    let layer = if is_shader { el().size(w, h).opacity(sheet_shaders::opacity(&node.attributes)) } else { el().size(w, h) };
    clipped(el().absolute(0.0, 0.0).size(w, h).child(match frame {
        MediaFrame::Pixels(px) => layer.pixels_fit(&px, rune::SurfaceFit::Fill),
        MediaFrame::Shader(shader) => layer.fill(Color::BLACK).shader(shader.hide_while_compiling()),
    }), radii, w, h)
}

/// Opacity acts on the whole group. Visibility is inherited, but a child can reset it,
/// including an inline child that layout folded into a paragraph.
pub(crate) fn visible_subtree(styled: &StyledTree, layout: &Layout, i: usize) -> bool {
    let b = &layout.boxes[i];
    let s = &styled.nodes[b.styled].style;
    if !b.anonymous && s.opacity <= 0.001 { return false; }
    if s.visible { return true; }
    if let Content::Text(run) | Content::Field(run) = &b.content {
        return run.base.visible || run.spans.iter().any(|s| s.visible == Some(true)) || run.boxes.iter().any(|b| b.visible);
    }
    b.children.iter().any(|&child| visible_subtree(styled, layout, child))
}

fn outside(b: &LaidBox, [left, top, right, bottom]: [f32; 4]) -> bool {
    let [x0, y0, x1, y1] = b.paint_bounds;
    !b.unclipped_svg && (x1 < left || y1 < top || x0 > right || y0 > bottom)
}

enum Children<'a> {
    All,
    Recorded(&'a mut Frame),
    Mounted(Vec<(usize, El)>),
}

impl Paint<'_> {
    fn media_frame(&self, id: &str, node: &Styled, w: f32, h: f32) -> Option<(MediaFrame, bool)> {
        if !node.style.visible { return None; }
        self.media.frame(id).map(|frame| (frame, self.media.is_shader(id))).or_else(|| {
            let data = node.attributes.get(sheet_model::three::ATTRIBUTE)?;
            // Supersample silhouettes on a 1x display. The still cache caps large layers.
            let size = crate::three::still_size(w, h, self.scale.max(2.));
            match self.media.three_still(id, self.images, data, size) {
                Ok(frame) => frame.map(|px| (MediaFrame::Pixels(px), false)),
                Err(reason) => {
                    crate::Images::rejected_layer(id, reason);
                    None
                }
            }
        })
    }

    /// The color and the backgrounds of an inline element on one line.
    fn chip(&self, Chip { rect: [x, y, w, h], padding, style: s }: &Chip) -> El {
        el().absolute(*x, *y).size(*w, *h).children(self.coat(own_fill(s, *padding), s, *w, *h, *padding))
    }

    /// What a box paints below its content: `fill`, then its backgrounds, up to its corners.
    fn coat(&self, fill: Option<sheet_css::Rgba>, s: &ComputedStyle, w: f32, h: f32, padding: [f32; 4]) -> Vec<El> {
        let radii = corners_elliptical(s, w, h);
        let corners = plain_corners(&radii, w, h);
        let over = || el().absolute(0.0, 0.0).size(w, h);
        let mut parts: Vec<_> = fill.map(|fill| over().corners(corners.unwrap_or_default()).fill(color(fill))).into_iter().collect();
        if let Some(fx) = s.effects.as_deref() {
            parts.extend(self.layers(background_layers(s, w, h, padding, fx), s, w, h, padding, &radii));
        }
        if corners.is_none() && !parts.is_empty() {
            parts = vec![clipped(over().children(parts), &radii, w, h)];
        }
        parts
    }

    /// The backgrounds of a box, up to its corners when Rune can round those.
    fn layers(&self, layers: Vec<Layer>, s: &ComputedStyle, w: f32, h: f32, padding: [f32; 4], radii: &Radii) -> Vec<El> {
        let corners = plain_corners(radii, w, h).unwrap_or_default();
        layers.into_iter().filter_map(|layer| draw_layer(layer, s, w, h, padding, corners, self.images)).collect()
    }

    /// The picture of an image element, inside its border and padding.
    fn picture(&self, src: &str, s: &ComputedStyle, w: f32, h: f32, padding: [f32; 4]) -> El {
        let [x, y, cw, ch] = area_box(BoxArea::Content, [0.0, 0.0, w, h], s, padding);
        let frame = el().absolute(x, y).size(cw, ch);
        let frame = match self.images.get(src) {
            Some((px, natural)) => {
                let [x, y, dw, dh] = object_fit_rect(s.object_fit, &s.object_position, natural, cw, ch);
                frame.child(el().absolute(x, y).size(dw, dh).pixels(&px))
            }
            // Loading, or broken: a quiet box the image's size, as a browser leaves.
            None => frame.fill(Color::BLACK.alpha(0.06)),
        };
        clipped(frame, &inner_radii(corners_elliptical(s, w, h), content_insets(s, padding)), cw, ch)
    }

    /// Whether box `i` or anything in it draws pixels, which Rune's own brightness leaves alone.
    fn holds_pictures(&self, i: usize) -> bool {
        let b = &self.layout.boxes[i];
        let node = &self.styled.nodes[b.styled];
        matches!(b.content, Content::Image { .. } | Content::Svg)
            || !b.anonymous && (node.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE)
                || node.attributes.contains_key(sheet_model::three::ATTRIBUTE)
                || node.style.background_images().iter().any(|image| matches!(image, Image::Url(_)))
                || node.style.effects.as_deref().is_some_and(blends)
                || node.node_id().is_some_and(|id| self.media.frame(id).is_some()))
            || b.children.iter().any(|&c| self.holds_pictures(c))
    }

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
        self.draw(i, parent, live, wrap, Children::All)
    }

    /// An added page or a single large group of free-positioned frames can
    /// keep its CSS box while the canvas mounts its children independently.
    /// A transform or filter on the group would invalidate their paint bounds.
    pub fn canvas_container(&self, parent: usize) -> Option<usize> {
        let &[i] = self.layout.boxes.get(parent)?.children.as_slice() else { return None };
        let b = &self.layout.boxes[i];
        let node = &self.styled.nodes[b.styled];
        if b.anonymous || b.children.is_empty()
            || matches!(b.children.as_slice(), [only] if self.layout.boxes[*only].anonymous)
            || !matches!(b.content, Content::Box) || !node.style.visible || node.style.opacity <= 0.001
            || node.style.effects.as_deref().is_some_and(|fx| !fx.transforms.is_empty() || !fx.filter.is_empty())
        {
            return None;
        }
        if self.doc.is_page_node(node.node_id()?) {
            return Some(i);
        }
        // Leave small groups, inline content and flow layouts on the normal
        // paint path. Only split a group with many independent frames.
        (b.children.len() >= 32 && b.children.iter().all(|&child| {
            let frame = &self.layout.boxes[child];
            !frame.anonymous && matches!(frame.content, Content::Box)
                && self.styled.nodes[frame.styled].style.position == Position::Absolute
        })).then_some(i)
    }

    /// Keep the container's background, clip, opacity and stacking around
    /// the mounted children. Their positions are relative to its border box.
    pub fn boxed_container(
        &self, i: usize, parent: [f32; 2], frames: Vec<(usize, El)>, live: &dyn Fn(&str) -> Option<El>,
        wrap: &impl Fn(&str, [f32; 4], bool, El) -> El,
    ) -> Option<El> {
        self.draw(i, parent, live, wrap, Children::Mounted(frames))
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
        if !visible_subtree(self.styled, self.layout, i) {
            return None;
        }
        let [x, y, w, h] = b.rect;
        let sw = w * lod;
        let sh = h * lod;
        if s.visible && depth > 0 && sw < 2.0 && sh < 2.0 {
            return None;
        }
        let rect = [x - parent[0], y - parent[1], w, h];
        if let Content::Text(run) = &b.content {
            if self.skips_text(i) {
                return None;
            }
            // A single hint would fill the gaps left by hidden spans. Keep shaping mixed runs.
            if run.base.size * lod < 3.5 && run.base.visible && run.spans.iter().all(|s| s.visible.is_none()) {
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
        let media = id.and_then(|id| self.media_frame(id, node, w, h));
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
            if s.visible && let Some(id) = id && media.is_none() && record::plain_label(self.doc, id, s, clips, widths) {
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
        let recurse = !s.visible || depth == 0 || text_wrapper || (sw.max(sh) >= 10.0 && sw.min(sh) >= 4.0);
        let own = s.visible && !b.anonymous;
        let fill = own_fill(s, b.padding).filter(|_| own).map(color);
        let border = own.then(|| {
            sides.iter().find(|side| side.used_width() > 0.0 && side.color.is_visible()).map(|side| (widths, color(side.color)))
        }).flatten();
        // A line that goes all around is drawn solid here, dashed or not, so only seams take it apart.
        let split = border.is_some() && effect::seams(&sides);
        let has_image = s.visible && matches!(b.content, Content::Image { .. });
        let has_svg = s.visible && matches!(b.content, Content::Svg);
        let has_bg_layers = own && has_layers(s, b.padding);
        let control = if s.visible && matches!(b.content, Content::Field(_)) { crate::form::control(node, w, h) } else { None };
        let has_visual = fill.is_some() || border.is_some() || media.is_some() || has_image || has_svg || has_bg_layers || control.is_some();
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
        if (depth > 0 || !s.visible) && !has_visual && children.is_empty() {
            return None;
        }
        let mut e = el().absolute(rect[0], rect[1]).size(w.max(0.0), h.max(0.0));
        if let Some(id) = id {
            e = e.key(id.to_owned());
        }
        let radii = corners_elliptical(s, w, h);
        let mut content = Vec::with_capacity(children.len() + 1);
        let shader_fill = match media {
            Some((px, true)) => Some(px),
            Some((px, false)) => {
                content.push(media_layer(node, px, false, w, h, &radii));
                None
            }
            None => None,
        };
        if let Some(control) = control {
            content.push(control.draw(w, h, id.and_then(|id| self.media.tracking(id))));
        } else if has_svg {
            let layer = el().absolute(0.0, 0.0).size(w, h);
            content.push(match svg(self.doc, self.styled, b) {
                Leaf::Svg(shape) => layer.shape(shape),
                Leaf::Picture(px) => layer.pixels_fit(&px, rune::SurfaceFit::Fill),
                Leaf::Field(..) => layer,
            });
        } else if s.visible && let Content::Image { src } = &b.content {
            content.push(self.picture(src, s, w, h, b.padding));
        }
        let holds = !children.is_empty();
        content.extend(children);
        // Separate near-black previews from the dark stage without tinting the artwork.
        if depth == 0 && sw.min(sh) >= 12. && border.is_none()
            && fill.is_some_and(|ink| ink.a > 0.95 && ink.luminance() < 0.025)
        {
            let (line, over) = (0.6 / lod, el().absolute(0., 0.).size(w, h));
            let ink = Color::WHITE.alpha(0.15);
            content.push(match plain_corners(&radii, w, h) {
                Some(radii) => over.corners(radii).border(line, ink),
                None => effect::ring([line; 4], ink, &radii, w, h),
            });
        }
        if b.anonymous {
            e = e.children(content);
        } else {
            let fx = s.effects.as_deref().filter(|_| s.visible);
            let mut shell = Shell {
                radii, fill, border: border.filter(|_| !split).map(|(widths, ink)| (widths, ink, None)), sides: split,
                shadows: fx.filter(|_| depth == 0 && lod > 0.15).map_or(Vec::new(), |fx| record::shadows(s, fx)),
                layers: self.layers(fx.filter(|_| has_bg_layers).map_or(Vec::new(), |fx| background_layers(s, w, h, b.padding, fx)), s, w, h, b.padding, &radii),
                clips: clips && holds, soft: false,
            };
            shell.layers.extend(shader_fill.map(|px| media_layer(node, px, true, w, h, &radii)));
            let effects = effect::Effects::new(s, true, effect::Keep::Never, || self.holds_pictures(i));
            let layered = holds || has_svg || has_bg_layers || shell.layered(w, h);
            e = effects.apply(shell.around(e, s, w, h, content), w, h, &effect::masks(self.doc, self.styled, b, self.images), layered, el);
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
        wrap: &impl Fn(&str, [f32; 4], bool, El) -> El, mut children: Children<'_>,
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
        let op = match &mut children {
            Children::Recorded(frame) => frame.next(i)?,
            _ => Op::new(self.doc, self.styled, self.layout, i),
        };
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
                    e = e.child(el().absolute(x, y).size(w, h).blur(text_shadow_sigma(blur)).child(shadow));
                }
                return Some(e.child(text.absolute(0.0, 0.0)));
            }
            Op::Label(text) => {
                let id = id?;
                let child = &self.layout.boxes[b.children[0]];
                let Content::Text(run) = &child.content else { return None };
                let [tx, ty, tw, th] = child.rect;
                let text = self.text(text, run, b.children[0], tw, th);
                let text = if let Some((px, is_shader)) = self.media_frame(id, node, w, h) {
                    base().child(media_layer(node, px, is_shader, w, h, &corners_elliptical(s, w, h))).child(text.absolute(tx - x, ty - y))
                } else if (tx - x).abs() > 0.01 || (ty - y).abs() > 0.01 {
                    base().child(text.absolute(tx - x, ty - y))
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
        let media = id.and_then(|id| self.media_frame(id, node, w, h));
        let radii = group.radii;
        let count = match &children {
            Children::Mounted(frames) => frames.len(),
            _ => b.children.len(),
        };
        let mut content = Vec::with_capacity(count + 1);
        let has_media = media.is_some();
        let shader_fill = match media {
            Some((px, true)) => Some(px),
            Some((px, false)) => {
                content.push(media_layer(node, px, false, w, h, &radii));
                None
            }
            None => None,
        };
        if s.visible {
            match group.leaf.map(|leaf| *leaf) {
                Some(Leaf::Svg(shape)) => content.push(el().absolute(0.0, 0.0).size(w, h).shape(shape)),
                Some(Leaf::Picture(px)) => content.push(el().absolute(0.0, 0.0).size(w, h).pixels_fit(&px, rune::SurfaceFit::Fill)),
                Some(Leaf::Field([left, top, inner, line], text)) => {
                    let Content::Field(run) = &b.content else { return None };
                    if let Some(control) = crate::form::control(node, w, h) {
                        content.push(control.draw(w, h, id.and_then(|id| self.media.tracking(id))));
                    } else {
                        content.push(self.text(text, run, i, inner, line).absolute(left, top));
                    }
                }
                None => if let Content::Image { src } = &b.content {
                    content.push(self.picture(src, s, w, h, b.padding));
                },
            }
        }
        let mut drawn = Vec::with_capacity(count);
        match children {
            Children::Recorded(frame) => {
                for _ in &b.children {
                    let c = frame.next_index()?;
                    if let Some(child) = self.draw(c, [x, y], live, wrap, Children::Recorded(frame)) {
                        self.stack(i, c, child, live, &mut drawn);
                    }
                }
            }
            Children::Mounted(frames) => {
                for (c, child) in frames {
                    self.stack(i, c, child, live, &mut drawn);
                }
            }
            Children::All => {
                for &c in in_paint_order(self.layout, self.styled, &b.children).iter() {
                    if let Some(child) = self.boxed_with(c, [x, y], live, wrap) {
                        self.stack(i, c, child, live, &mut drawn);
                    }
                }
            }
        }
        content.append(&mut drawn);
        let wrapper = id.and_then(live);
        let mut e = if b.anonymous {
            base().children(content)
        } else {
            let layered = !b.children.is_empty() || matches!(b.content, Content::Svg) || !group.layers.is_empty();
            let mut shell = Shell {
                radii, fill: group.fill, border: group.border, sides: group.sides, shadows: group.shadows,
                layers: self.layers(group.layers, s, w, h, b.padding, &radii), clips: group.clips, soft: false,
            };
            // Shader fills belong above the CSS background and below inset
            // shadows, borders and children. A moving fill cannot cache a blur.
            shell.layers.extend(shader_fill.map(|px| media_layer(node, px, true, w, h, &radii)));
            let still = !has_media && wrapper.is_none() && !b.unclipped_svg
                && s.effects.as_deref().is_some_and(|fx| fx.filter_blur() > 0.0 && fx.backdrop_filter.is_empty())
                && b.children.iter().all(|&child| {
                    let [left, top, right, bottom] = self.layout.boxes[child].paint_bounds;
                    left >= x && top >= y && right <= x + w && bottom <= y + h
                })
                && !self.holds_live(i, live);
            let keep = if still { shell.keep(w, h) } else { effect::Keep::Never };
            let effects = effect::Effects::new(s, false, keep, || self.holds_pictures(i));
            let nested = effects.nested();
            shell.soft = effects.soft();
            let own = if nested { el().absolute(0.0, 0.0).size(w.max(0.0), h.max(0.0)) } else { base() };
            let layered = layered || has_media || shell.layered(w, h);
            let e = effects.apply(shell.around(own, s, w, h, content), w, h, &effect::masks(self.doc, self.styled, b, self.images), layered, &base);
            effect::backdrop(e, s, &radii, [w, h], nested, self.blur_allowed, base)
        };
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
            id.and_then(live).is_some() || id.and_then(|id| self.media.frame(id)).is_some() || self.holds_live(child, live)
        })
    }

    /// The page's top-level boxes in paint order, for drawing each one on its own (and
    /// rebuilding only the ones that changed).
    pub fn roots(&self) -> Cow<'_, [usize]> {
        self.layout.boxes.first().map(|root| in_paint_order(self.layout, self.styled, &root.children)).unwrap_or_default()
    }

    /// The whole page as one element of the page's laid-out size.
    pub fn world(&self, background: Option<Color>, live: &dyn Fn(&str) -> Option<El>) -> El {
        self.world_in(background, live, None, &mut DisplayLists::default(), &|_, _, _, content| content)
    }

    /// An export sees the same paint order, including any overlapping frames.
    /// Skip only clipped roots which cannot contribute to the crop.
    pub(crate) fn world_in(&self, background: Option<Color>, live: &dyn Fn(&str) -> Option<El>, bounds: Option<[f32; 4]>, lists: &mut DisplayLists, wrap: &impl Fn(&str, [f32; 4], bool, El) -> El) -> El {
        let Some(root) = self.layout.boxes.first() else { return el() };
        let mut world = el().size(self.layout.size.0, self.layout.size.1);
        if let Some(bg) = background {
            world = world.fill(bg);
        }
        for &c in in_paint_order(self.layout, self.styled, &root.children).iter() {
            if bounds.is_some_and(|area| self.clipped_outside(c, area)) {
                continue;
            }
            let cropped = bounds.and_then(|area| self.cropped_container(c, area, live, wrap));
            if let Some(child) = cropped.or_else(|| lists.paint(self, c, [0.0, 0.0], live, wrap)) {
                world = world.child(child);
            }
        }
        world
    }

    /// An added page is one root, so the frames a crop leaves out are skipped inside it.
    fn cropped_container(&self, root: usize, area: [f32; 4], live: &dyn Fn(&str) -> Option<El>, wrap: &impl Fn(&str, [f32; 4], bool, El) -> El) -> Option<El> {
        let i = self.canvas_container(0).filter(|&i| i == root)?;
        let b = &self.layout.boxes[i];
        if !b.children.iter().any(|&c| self.clipped_outside(c, area)) { return None; }
        let origin = [b.rect[0], b.rect[1]];
        let frames = in_paint_order(self.layout, self.styled, &b.children).iter().copied()
            .filter(|&c| !self.clipped_outside(c, area))
            .filter_map(|c| Some((c, self.boxed_with(c, origin, live, wrap)?)))
            .collect();
        self.boxed_container(i, [0.0, 0.0], frames, live, wrap)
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
