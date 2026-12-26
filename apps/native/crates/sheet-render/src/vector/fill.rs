//! Paints: colors, gradients, and the layers of a background or a mask.

use sheet_css::Rgba;
use sheet_css::paint::{BoxArea, Image, Stops};
use sheet_css::style::{ComputedStyle, EffectsStyle};

use super::Writer;
use super::space::shape;
use super::xml::{Element, num, nums};
use crate::css_geom::{Radii, Ramp, cut_stops, gradient_stops_exact, line_around_stops, linear_gradient_line};
use crate::paint::box_images;
use crate::paint::effect::{self, Placement, Tiles};

/// The most copies of one tile to draw. A larger field is one picture.
const MOST_TILES: usize = 256;
/// The most periods a repeating gradient is written out for, as on the canvas.
const MOST_PERIODS: f64 = 8_000.0;

/// What a shape or a line of text is filled with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Paint {
    Color(Rgba),
    /// The id of a gradient.
    Server(String),
}

fn hex(c: Rgba) -> String {
    Rgba { a: 1.0, ..c }.to_hex()
}

/// Sets a color as SVG 1.1 has it: opaque, with its opacity apart.
fn colored(mut e: Element, c: Rgba, name: &'static str, opacity: &'static str) -> Element {
    e.set(name, hex(c));
    if c.a < 0.999 {
        e.set(opacity, c.a.max(0.0));
    }
    e
}

/// Fills `e`. SVG fills with black what says nothing.
pub(super) fn painted(e: Element, fill: Option<&Paint>) -> Element {
    match fill {
        Some(Paint::Color(c)) if c.is_visible() => colored(e, *c, "fill", "fill-opacity"),
        Some(Paint::Server(id)) => e.with("fill", format!("url(#{id})")),
        _ => e.with("fill", "none"),
    }
}

pub(super) fn stroked(e: Element, c: Rgba, width: f32) -> Element {
    colored(e, c, "stroke", "stroke-opacity").with("stroke-width", width)
}

pub(super) fn stop(at: f32, c: Rgba) -> Element {
    colored(Element::new("stop").with("offset", at.clamp(0.0, 1.0)), c, "stop-color", "stop-opacity")
}

/// The part of a box a layer shows in.
#[derive(Clone, Copy)]
pub(super) struct Area {
    pub rect: [f32; 4],
    pub radii: Radii,
    /// The part of `rect` that nothing covers. What a layer does outside it is never seen.
    pub seen: [f32; 4],
}

impl Area {
    fn square(&self) -> bool {
        self.radii == [[0.0; 2]; 4]
    }

    pub fn shape(&self) -> Element {
        shape(self.rect, self.radii)
    }
}

/// Whether `a` reaches as far as `b` on every side.
fn covers(a: [f32; 4], b: [f32; 4]) -> bool {
    const NEAR: f32 = 0.01;
    a[0] <= b[0] + NEAR && a[1] <= b[1] + NEAR && a[0] + a[2] >= b[0] + b[2] - NEAR && a[1] + a[3] >= b[1] + b[3] - NEAR
}

pub(super) fn overlap(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (x, y) = (a[0].max(b[0]), a[1].max(b[1]));
    [x, y, ((a[0] + a[2]).min(b[0] + b[2]) - x).max(0.0), ((a[1] + a[3]).min(b[1] + b[3]) - y).max(0.0)]
}

/// The layers of one property, over a box.
pub(super) struct Layers<'a> {
    pub placement: Placement<'a>,
    pub s: &'a ComputedStyle,
    /// The box, which the placement measures from.
    pub rect: [f32; 4],
    /// A mask only has opacity. SVG masks take that from white.
    pub white: bool,
}

impl Layers<'_> {
    /// The stops of a gradient whose line is `line` long, along the part of it from `lo` to `hi`.
    fn ramp(&self, stops: &Stops, line: f32, repeating: bool, [lo, hi]: [f32; 2]) -> Ramp {
        let mut ramp = gradient_stops_exact(stops, self.s.color, line, true, None);
        if self.white {
            ramp.iter_mut().for_each(|(_, c)| *c = Rgba { a: c.a, ..Rgba::WHITE });
        }
        if repeating { unrolled(&ramp, [lo, hi]) } else { ramp }
    }
}

/// The ramp over and over from `lo` to `hi`. One too short to repeat is left as it is.
fn unrolled(ramp: &Ramp, [lo, hi]: [f32; 2]) -> Ramp {
    let (Some(first), Some(last)) = (ramp.first(), ramp.last()) else { return Vec::new() };
    let (start, period) = (f64::from(first.0), f64::from(last.0) - f64::from(first.0));
    let (from, to) = (f64::from(lo), f64::from(hi));
    if period <= 1e-6 || (to - from) / period > MOST_PERIODS {
        return ramp.clone();
    }
    let mut out = Ramp::new();
    let mut copy = ((from - start) / period).floor();
    while start + copy * period < to - 1e-6 {
        let shift = copy * period;
        let part = cut_stops(ramp, (from - shift).max(start) as f32, (to - shift).min(start + period) as f32);
        for (at, color) in part {
            let stop = ((f64::from(at) + shift) as f32, color);
            if out.last() != Some(&stop) {
                out.push(stop);
            }
        }
        copy += 1.0;
    }
    if out.is_empty() { ramp.clone() } else { out }
}

/// How far along a line in direction `d` from `start` each corner of a box is: the least and the
/// most.
fn along([x, y, w, h]: [f32; 4], start: [f32; 2], d: [f32; 2]) -> [f32; 2] {
    let at = [[x, y], [x + w, y], [x, y + h], [x + w, y + h]].map(|[x, y]| (x - start[0]) * d[0] + (y - start[1]) * d[1]);
    [at.into_iter().fold(f32::INFINITY, f32::min), at.into_iter().fold(f32::NEG_INFINITY, f32::max)]
}

impl Writer<'_> {
    /// The paint of a linear gradient over `tile`, along the part of its line that `over` needs.
    /// With `again`, the tiles before and after it on the line follow with the same gradient.
    fn linear(&mut self, layers: &Layers, img: &Image, tile: [f32; 4], over: [f32; 4], again: bool) -> Option<Paint> {
        let Image::Linear { direction, stops, repeating } = img else { return None };
        let [x, y, w, h] = tile;
        let (dx, dy, line) = linear_gradient_line(*direction, w, h);
        let line = line.max(f32::EPSILON);
        let start = [x + w / 2.0 - dx * line / 2.0, y + h / 2.0 - dy * line / 2.0];
        let reach = along(over, start, [dx, dy]).map(|at| at / line);
        let ramp = if again {
            let own = layers.ramp(stops, line, *repeating, [0.0, 1.0]);
            unrolled(&whole(&own), reach)
        } else {
            layers.ramp(stops, line, *repeating, reach)
        };
        let (lo, hi, ramp) = line_around_stops(&ramp);
        let at = |t: f32| [start[0] + dx * line * t, start[1] + dy * line * t];
        let ([x1, y1], [x2, y2]) = (at(lo), at(hi));
        let e = Element::new("linearGradient").with("gradientUnits", "userSpaceOnUse")
            .with("x1", x1).with("y1", y1).with("x2", x2).with("y2", y2);
        self.server(e, ramp)
    }

    fn radial(&mut self, layers: &Layers, img: &Image, tile: [f32; 4], over: [f32; 4]) -> Option<Paint> {
        let Image::Radial { center, circle, reach, stops, repeating } = img else { return None };
        let [x, y, w, h] = tile;
        let (cx, cy) = (x + center[0] * w, y + center[1] * h);
        let [rx, ry] = reach.radii(*center, *circle, w, h).map(|r| r.max(0.01));
        let far = [[0.0, 0.0], [over[2], 0.0], [0.0, over[3]], [over[2], over[3]]].into_iter()
            .map(|[a, b]| ((over[0] + a - cx) / rx).hypot((over[1] + b - cy) / ry)).fold(0.0, f32::max);
        let mut ramp = layers.ramp(stops, rx, *repeating, [0.0, far.max(1e-3)]);
        // The middle is where the line starts, whatever comes before it.
        if ramp.first().is_some_and(|first| first.0 < 0.0) {
            ramp = cut_stops(&ramp, 0.0, f32::INFINITY);
        }
        let (_, hi, ramp) = line_around_stops(&ramp);
        let e = Element::new("radialGradient").with("gradientUnits", "userSpaceOnUse");
        let e = if (rx - ry).abs() < 1e-4 {
            e.with("cx", cx).with("cy", cy).with("r", rx * hi)
        } else {
            e.with("cx", 0.0).with("cy", 0.0).with("r", rx * hi).with("gradientTransform", format!("matrix({})", nums(&[1.0, 0.0, 0.0, ry / rx, cx, cy])))
        };
        self.server(e, ramp)
    }

    fn server(&mut self, e: Element, ramp: Ramp) -> Option<Paint> {
        let first = ramp.first()?.1;
        if ramp.iter().all(|(_, c)| *c == first) {
            return Some(Paint::Color(first));
        }
        Some(Paint::Server(self.define("gradient", e.children(ramp.into_iter().map(|(at, c)| stop(at, c))))))
    }

    /// The paint of a gradient that fills one `tile`, or `None` for a picture or a gradient SVG has
    /// no paint for.
    pub(super) fn gradient(&mut self, layers: &Layers, img: &Image, tile: [f32; 4], over: [f32; 4]) -> Option<Paint> {
        match img {
            Image::Linear { .. } => self.linear(layers, img, tile, over, false),
            Image::Radial { .. } => self.radial(layers, img, tile, over),
            Image::Conic { .. } | Image::Url(_) => None,
        }
    }

    /// Layer `k` where it shows in `area`.
    pub(super) fn layer(&mut self, layers: &Layers, img: &Image, k: usize, area: &Area) -> Vec<Element> {
        let [x, y, w, h] = layers.rect;
        let picture = match img {
            Image::Url(src) => match self.images.get(src) {
                Some((_, natural)) => Some((src, natural)),
                None => {
                    self.note("Images that were still loading or broken were left out.");
                    return Vec::new();
                }
            },
            _ => None,
        };
        let Tiles { rect: [tx, ty, tw, th], repeat } = layers.placement.tiles(k, w, h, picture.map(|(_, natural)| natural));
        if !(tw > 0.0 && th > 0.0) || area.seen[2] <= 0.0 || area.seen[3] <= 0.0 {
            return Vec::new();
        }
        let first = [x + tx, y + ty, tw, th];
        if covers(first, area.seen) {
            return self.tile(layers, img, first, area, area.rect);
        }
        let (across, down) = repeat.tiles();
        // A gradient that runs along one axis looks the same all across it. So its tiles are bands
        // of one longer gradient, however many there are and wherever they fall.
        if let Image::Linear { direction, .. } = img {
            let (dx, dy, _) = linear_gradient_line(*direction, tw, th);
            let flat = |v: f32| v.abs() < 1e-6;
            if flat(dx) || flat(dy) {
                let mut band = area.rect;
                for (axis, repeats) in [across, down].into_iter().enumerate() {
                    if !repeats {
                        let own = overlap(area.rect, first);
                        (band[axis], band[axis + 2]) = (own[axis], own[axis + 2]);
                    }
                }
                if band[2] <= 0.0 || band[3] <= 0.0 {
                    return Vec::new();
                }
                let again = if flat(dx) { down } else { across };
                let fill = self.linear(layers, img, first, band, again);
                return vec![self.band(area, band, fill.as_ref())];
            }
        }
        let seen = [area.seen[0] - x, area.seen[1] - y, area.seen[2], area.seen[3]];
        let field = Tiles { rect: [tx - seen[0], ty - seen[1], tw, th], repeat };
        // Counted by column and row, because a large box can have millions of small tiles.
        let shows = |axis: usize, at: f32| (at + first[axis + 2]).min(area.seen[axis] + area.seen[axis + 2]) - at.max(area.seen[axis]) > 0.01;
        let [mut columns, mut rows] = field.grid(seen[2], seen[3]);
        for (axis, line) in [&mut columns, &mut rows].into_iter().enumerate() {
            line.iter_mut().for_each(|at| *at += area.seen[axis]);
            line.retain(|at| shows(axis, *at));
        }
        if let ([a], [b]) = (&columns[..], &rows[..]) {
            return self.tile(layers, img, [*a, *b, tw, th], area, [*a, *b, tw, th]);
        }
        if columns.is_empty() || rows.is_empty() {
            return if tw < 0.5 || th < 0.5 { self.field(layers, img, k, area) } else { Vec::new() };
        }
        // Between two tiles that meet inside a pixel, what is behind them would shine through.
        let whole = |v: f32| (v - v.round()).abs() < 1e-3;
        let meets = |axis: usize, line: &[f32]| line.len() == 1 || whole(first[axis]) && whole(first[axis + 2]);
        if columns.len() * rows.len() > MOST_TILES || !meets(0, &columns) || !meets(1, &rows) {
            return self.field(layers, img, k, area);
        }
        let own = Area { rect: [0.0, 0.0, tw, th], radii: [[0.0; 2]; 4], seen: [0.0, 0.0, tw, th] };
        let mut tile = self.tile(layers, img, own.rect, &own, own.rect);
        let tile = match tile.len() {
            1 => tile.remove(0),
            _ => Element::new("g").children(tile),
        };
        let id = self.define("tile", tile);
        let at = rows.iter().flat_map(|b| columns.iter().map(move |a| (*a, *b)));
        let copies = at.map(|(a, b)| Element::new("use").with("x", a).with("y", b).with("xlink:href", format!("#{id}")));
        let clip = self.clip(area.rect, area.radii);
        vec![Element::new("g").with("clip-path", clip).children(copies)]
    }

    /// `band` of a layer, cut off along the corners of `area`.
    fn band(&mut self, area: &Area, band: [f32; 4], fill: Option<&Paint>) -> Element {
        if covers(band, area.rect) {
            return painted(area.shape(), fill);
        }
        let e = painted(shape(overlap(band, area.rect), [[0.0; 2]; 4]), fill);
        if area.square() { e } else { e.with("clip-path", self.clip(area.rect, area.radii)) }
    }

    /// One `tile` of a layer, in the part of it `over`.
    fn tile(&mut self, layers: &Layers, img: &Image, tile: [f32; 4], area: &Area, over: [f32; 4]) -> Vec<Element> {
        match img {
            Image::Linear { .. } | Image::Radial { .. } => {
                let fill = self.gradient(layers, img, tile, over);
                vec![self.band(area, over, fill.as_ref())]
            }
            Image::Conic { .. } => self.conic(layers, img, tile, area, over),
            Image::Url(src) => {
                let picture = if layers.white { self.stencil(src, tile) } else { self.picture(src, tile) };
                picture.map(|e| if area.square() && covers(area.rect, tile) { e } else { e.with("clip-path", self.clip(area.rect, area.radii)) }).into_iter().collect()
            }
        }
    }

    /// A conic gradient: wedges while its colors change all at once, else a picture.
    fn conic(&mut self, layers: &Layers, img: &Image, tile: [f32; 4], area: &Area, over: [f32; 4]) -> Vec<Element> {
        let Image::Conic { from, center, stops } = img else { return Vec::new() };
        let ramp = layers.ramp(stops, 0.0, false, [0.0, 1.0]);
        let Some(sectors) = sectors(&ramp) else {
            self.note("Smooth conic gradients were flattened to pictures: SVG 1.1 has no such paint.");
            return self.sampled(layers, img, tile, area, over);
        };
        if let [(_, color)] = sectors[..] {
            return vec![self.band(area, over, Some(&Paint::Color(color)))];
        }
        let middle = [tile[0] + center[0] * tile[2], tile[1] + center[1] * tile[3]];
        let over = overlap(over, area.rect);
        let mut wedges: Vec<Element> = Vec::new();
        for (i, &([start, end], color)) in sectors.iter().enumerate() {
            if !color.is_visible() {
                continue;
            }
            // Each runs on under the solid one drawn over it, or their shared edge would shine
            // through.
            let under = |k: usize| {
                let ([a, b], color) = sectors[k];
                if color.a >= 1.0 { (b - a).min(0.125) / 2.0 } else { 0.0 }
            };
            let last = sectors.len() - 1;
            let start = if i == 0 { start - under(last) } else { start };
            let end = if i == last { end } else { end + under(i + 1) };
            let d = wedge(middle, [start + from / std::f32::consts::TAU, end + from / std::f32::consts::TAU], over);
            wedges.extend(d.map(|d| painted(Element::new("path").with("d", d), Some(&Paint::Color(color)))));
        }
        if area.square() || wedges.is_empty() {
            return wedges;
        }
        let clip = self.clip(area.rect, area.radii);
        Element::new("g").with("clip-path", clip).children(wedges).flattened()
    }

    /// Every tile of a layer as one picture.
    fn field(&mut self, layers: &Layers, img: &Image, k: usize, area: &Area) -> Vec<Element> {
        self.note(match img {
            Image::Url(_) => "Repeating background images that don't fall on whole pixels, or repeat too often, were flattened to pictures.",
            _ => "Repeating background patterns that don't fall on whole pixels, or repeat too often, were flattened to pictures.",
        });
        let [x, y, w, h] = layers.rect;
        let tiles = layers.placement.tiles(k, w, h, match img {
            Image::Url(src) => self.images.get(src).map(|(_, natural)| natural),
            _ => None,
        });
        let [tx, ty, tw, th] = tiles.rect;
        self.pixels(layers, img, Tiles { rect: [x + tx, y + ty, tw, th], repeat: tiles.repeat }, area, area.seen)
    }

    /// One `tile` of a layer as a picture of the part `over`.
    fn sampled(&mut self, layers: &Layers, img: &Image, tile: [f32; 4], area: &Area, over: [f32; 4]) -> Vec<Element> {
        // The canvas goes on with the same gradient where the tile ends under a border.
        self.pixels(layers, img, Tiles { rect: tile, repeat: sheet_css::style::BackgroundRepeat::NoRepeat }, area, overlap(over, area.rect))
    }

    fn pixels(&mut self, layers: &Layers, img: &Image, tiles: Tiles, area: &Area, part: [f32; 4]) -> Vec<Element> {
        // The pixels line up with those of the whole picture, so none is blurred over two.
        let [x, y, w, h] = part;
        let ratio = (16_000_000.0 / (w * h).max(1.0)).sqrt().min(8_000.0 / w.max(h).max(1.0)).min(self.ratio);
        let (left, top) = ((x * ratio).floor() / ratio, (y * ratio).floor() / ratio);
        let size = [((x + w - left) * ratio).ceil().max(1.0) as u32, ((y + h - top) * ratio).ceil().max(1.0) as u32];
        let rgba = effect::layer_pixels(img, tiles, layers.s, self.images, [left, top], ratio, size, layers.white);
        let Some(data) = self.png(&rgba, size[0], size[1]) else { return Vec::new() };
        let to = [left, top, size[0] as f32 / ratio, size[1] as f32 / ratio];
        let e = super::media::image(to, data);
        vec![if area.square() && covers(area.rect, to) { e } else { e.with("clip-path", self.clip(area.rect, area.radii)) }]
    }

    /// The backgrounds of a box around its letters, the lowest first, each in its `area`.
    pub(super) fn backgrounds(&mut self, s: &ComputedStyle, fx: &EffectsStyle, rect: [f32; 4], padding: [f32; 4], area: impl Fn(BoxArea) -> Area) -> Vec<Element> {
        let layers = Layers { placement: Placement::background(s, fx, padding), s, rect, white: false };
        let mut out = Vec::new();
        for (k, img, clip) in box_images(fx).rev() {
            out.extend(self.layer(&layers, img, k, &area(clip)));
        }
        out
    }
}

/// A ramp from one end of its line to the other, holding its first and last colors to there.
fn whole(ramp: &Ramp) -> Ramp {
    let mut ramp = cut_stops(ramp, 0.0, 1.0);
    if let Some(&(at, c)) = ramp.first() && at > 0.0 {
        ramp.insert(0, (0.0, c));
    }
    if let Some(&(at, c)) = ramp.last() && at < 1.0 {
        ramp.push((1.0, c));
    }
    ramp
}

/// The parts of a turn a conic gradient fills with one color each. `None` when it fades from one to
/// the next.
fn sectors(ramp: &Ramp) -> Option<Vec<([f32; 2], Rgba)>> {
    let mut out: Vec<([f32; 2], Rgba)> = Vec::new();
    for pair in whole(ramp).windows(2) {
        let ((a, from), (b, to)) = (pair[0], pair[1]);
        if b - a <= 1e-5 {
            continue;
        }
        // Clear colors look alike whatever their channels are.
        if from != to && (from.a > 0.0 || to.a > 0.0) {
            return None;
        }
        match out.last_mut() {
            Some((part, color)) if *color == from => part[1] = b,
            _ => out.push(([a, b], from)),
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The part of a box between two angles seen from `middle`, in turns clockwise from the top.
fn wedge([cx, cy]: [f32; 2], [start, end]: [f32; 2], over: [f32; 4]) -> Option<String> {
    let [x, y, w, h] = over;
    if end <= start || w <= 0.0 || h <= 0.0 {
        return None;
    }
    // A fan that reaches past the box, cut to it side by side.
    let far = 3.0 * ((x - cx).abs().max((x + w - cx).abs()) + (y - cy).abs().max((y + h - cy).abs())) + 1.0;
    let steps = ((end - start) * 8.0).ceil().max(1.0) as usize;
    let mut points = vec![[cx, cy]];
    points.extend((0..=steps).map(|k| {
        let (sin, cos) = ((start + (end - start) * k as f32 / steps as f32) * std::f32::consts::TAU).sin_cos();
        [cx + far * sin, cy - far * cos]
    }));
    for (axis, edge, keep) in [(0, x, 1.0f32), (0, x + w, -1.0), (1, y, 1.0), (1, y + h, -1.0)] {
        let inside = |p: [f32; 2]| (p[axis] - edge) * keep;
        let mut cut = Vec::with_capacity(points.len() + 4);
        for (i, &p) in points.iter().enumerate() {
            let q = points[(i + 1) % points.len()];
            let (a, b) = (inside(p), inside(q));
            if a >= 0.0 {
                cut.push(p);
            }
            if (a > 0.0 && b < 0.0) || (a < 0.0 && b > 0.0) {
                let t = a / (a - b);
                let mut at = [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
                at[axis] = edge;
                cut.push(at);
            }
        }
        points = cut;
    }
    if points.len() < 3 {
        return None;
    }
    let mut d = String::new();
    for (i, [x, y]) in points.into_iter().enumerate() {
        d.push_str(&format!("{}{} {}", if i == 0 { "M" } else { "L" }, num(x), num(y)));
    }
    d.push('Z');
    Some(d)
}
