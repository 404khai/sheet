//! CSS effects drawn around a box: where background and mask layers land, borders whose sides
//! differ, outlines, and the clip shapes, masks and color filters applied to a whole subtree.

use std::cell::RefCell;

use rune::{BlendMode, ColorMatrix, ElementShader, ShaderSpec};
use sheet_css::paint::{Blend, ClipRadius, ClipShape, ColorFilter, FilterOp, Mix};
use sheet_css::style::{BackgroundRepeat, EffectsStyle};

use super::*;

/// The outer element sees the artwork behind the entire box, even when its
/// paint has been split into several layers for masks, borders or filters.
pub(super) fn backdrop(mut e: El, s: &ComputedStyle, radii: &Radii, [w, h]: [f32; 2], nested: bool, blur_allowed: bool, base: impl FnOnce() -> El) -> El {
    let Some(fx) = s.effects.as_deref().filter(|fx| s.visible && !fx.backdrop_filter.is_empty()) else { return e };
    if s.opacity <= 0.001 { return e.opacity(0.); }
    if nested { e = e.corners(circular(radii)); }
    // The lens shader has a single corner radius. Other outlines still get
    // the frosted body and rim, without a second, mismatched silhouette.
    let corners = plain_corners(radii, w, h);
    let lens = fx.material.filter(|m| m.kind.glass() && corners.is_some_and(|r| r == [r[0]; 4]));
    let mut before = Vec::new();
    let layer = || el().absolute(0., 0.).size(w, h).corners(circular(radii));
    let faded = s.opacity < 0.999;
    if faded {
        // Keep the content in a distinct opacity-only layer. Its last slot
        // identifies the foreground, even for a single child or a fill.
        e = layer().layer_opacity(s.opacity)
            .child(e.absolute(0., 0.).key("backdrop/content"))
            .child(el().absolute(0., 0.).size(w, h).effect(crate::glass::FOREGROUND));
    }
    // The lens samples the already filtered artwork. For a translucent lens,
    // bracket both operations with a single save and composite.
    let foreground = if faded && lens.is_some() {
        before.push(crate::glass::save(layer()));
        Some(std::mem::replace(&mut e, layer()))
    } else { None };
    let steps: Vec<_> = fx.backdrop_filter.iter().copied().filter(|op| match op {
        FilterOp::Blur(v) => *v > 0. && (blur_allowed || fx.material.is_some() && corners.is_some()),
        FilterOp::Color(color) => !color_matrix(*color).is_identity(),
        FilterOp::DropShadow(_) => false,
    }).collect();
    // Keep Rune's fast path for the one blur and optional trailing matrix it
    // can composite in a single draw. A multi-pass chain needs the unmodified
    // backdrop until its final blend, including when the box is translucent.
    let mut chain = steps.as_slice();
    if (!faded || lens.is_some())
        && let [FilterOp::Blur(v), tail @ ..] = chain && matches!(tail, [] | [FilterOp::Color(_)]) {
        if blur_allowed {
            let mut blur = rune::BackdropBlur::new(*v);
            if let [FilterOp::Color(color)] = tail { blur = blur.color_matrix(color_matrix(*color)); }
            e = e.backdrop_blur(blur);
            chain = &[];
        } else {
            before.push(crate::glass::frost(layer(), *v));
            chain = tail;
        }
    }
    // Slots preceding the last one carry parameters only. Expand the one
    // backdrop copy to cover every blur's sampling footprint.
    let bleed = chain.iter().filter_map(|op| match op {
        FilterOp::Blur(v) => Some((3. * v).ceil()),
        _ => None,
    }).sum::<f32>();
    for (index, &op) in chain.iter().enumerate() {
        let last = index + 1 == chain.len();
        if last && lens.is_none() { e = crate::glass::filter(e, op, index, true, bleed); }
        else { before.push(crate::glass::filter(layer(), op, index, last, bleed)); }
    }
    if let Some(m) = lens {
        e = crate::glass::design(e, m, w, h);
    }
    if let Some(face) = foreground {
        before.push(e);
        e = crate::glass::composite(face);
    }
    if before.is_empty() && !faded { return e; }
    base().children(before).child(e.absolute(0., 0.).key("backdrop/face"))
}

/// Clip shapes and masks are drawn at up to this many pixels a side.
const MASK_SIDE: f32 = 2_048.0;

/// How many pixels the longer side of a `w`×`h` box takes, for shapes that stay sharp when zoomed in.
pub(super) fn shape_side(w: f32, h: f32) -> f32 {
    (w.max(h) * 4.0).clamp(256.0, MASK_SIDE)
}

/// The first tile of a background or mask layer, and the axes it repeats on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tiles {
    pub rect: [f32; 4],
    pub repeat: BackgroundRepeat,
}

/// Which layers of a background to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    /// The ones that show in the box, around its letters and through them.
    Box,
    /// The ones that show only in the letters.
    Letters,
    /// All of them, as the letters show them.
    Both,
}

/// A rectangle and the radii of its corners.
type Clip = ([f32; 4], Radii);

/// How the layers of one property are sized, placed and repeated.
pub(crate) struct Placement<'a> {
    pub size: &'a [TileSize],
    pub position: &'a [[Length; 2]],
    pub repeat: &'a [BackgroundRepeat],
    /// Which CSS layer each picture is, where a `none` still counts as one.
    layers: &'a [usize],
    /// The box whose backgrounds these are, and its padding. Masks fill the whole box, border and
    /// all.
    owner: Option<(&'a ComputedStyle, &'a EffectsStyle, [f32; 4])>,
}

impl<'a> Placement<'a> {
    pub fn background(s: &'a ComputedStyle, fx: &'a EffectsStyle, padding: [f32; 4]) -> Self {
        Self { size: &fx.background_size, position: &fx.background_position, repeat: &fx.background_repeat, layers: &fx.background_layers, owner: Some((s, fx, padding)) }
    }

    pub fn mask(fx: &'a EffectsStyle) -> Self {
        Self { size: &fx.mask_size, position: &fx.mask_position, repeat: &fx.mask_repeat, layers: &fx.mask_layers, owner: None }
    }

    /// Which CSS layer picture `k` is.
    pub fn layer(&self, k: usize) -> usize {
        self.layers.get(k).copied().unwrap_or(k)
    }

    /// The part of a `w`×`h` box that picture `k` is sized and placed in.
    pub fn origin(&self, k: usize, w: f32, h: f32) -> [f32; 4] {
        let whole = [0.0, 0.0, w, h];
        self.owner.map_or(whole, |(s, fx, padding)| area_box(fx.background_origin_for(self.layer(k)), whole, s, padding))
    }

    /// Where picture `k` shows in a `w`×`h` box, or `None` for one that `part` leaves out.
    fn clip(&self, k: usize, part: Part, w: f32, h: f32) -> Option<Clip> {
        let clip = self.owner.map_or(BackgroundClip::Box(BoxArea::Border), |(_, fx, _)| fx.background_clip_for(self.layer(k)));
        self.clipped(clip, part, w, h)
    }

    /// Where a background clipped to `clip` shows. The corners of the box itself, and the letters,
    /// are cut out of the finished picture.
    fn clipped(&self, clip: BackgroundClip, part: Part, w: f32, h: f32) -> Option<Clip> {
        let whole = [0.0, 0.0, w, h];
        match (clip, self.owner) {
            (BackgroundClip::Text, _) if part == Part::Box => None,
            (BackgroundClip::Box(_), _) if part == Part::Letters => None,
            (BackgroundClip::Box(area), Some((s, _, padding))) if cuts(area, s, padding) => Some(area_shape(area, whole, s, padding)),
            _ => Some((whole, Radii::default())),
        }
    }

    /// The color below the pictures and where it shows.
    fn ground(&self, part: Part, w: f32, h: f32) -> Option<(sheet_css::Rgba, Clip)> {
        let (s, fx, _) = self.owner?;
        Some((s.box_color().unwrap_or(s.background_color), self.clipped(fx.color_clip(), part, w, h)?))
    }

    /// Where picture `k` lands in a `w`×`h` box. `natural` is a picture's own size.
    pub fn tiles(&self, k: usize, w: f32, h: f32, natural: Option<(f32, f32)>) -> Tiles {
        // CSS repeats a shorter list for the remaining layers.
        fn at<T>(list: &[T], k: usize) -> Option<&T> {
            if list.is_empty() { None } else { list.get(k % list.len()) }
        }
        let [ox, oy, w, h] = self.origin(k, w, h);
        let k = self.layer(k);
        let (tw, th) = match (at(self.size, k), natural) {
            (Some(fit @ (TileSize::Cover | TileSize::Contain)), Some((nw, nh))) => {
                let (x, y) = (w / nw.max(1.0), h / nh.max(1.0));
                let k = if *fit == TileSize::Cover { x.max(y) } else { x.min(y) };
                (nw * k, nh * k)
            }
            (Some(size), natural) => tile_size(size, w, h, natural).unwrap_or(natural.unwrap_or((w, h))),
            (None, natural) => natural.unwrap_or((w, h)),
        };
        let place = |axis: usize, room: f32| at(self.position, k).and_then(|p| p[axis].resolve(room)).unwrap_or(0.0);
        Tiles { rect: [ox + place(0, w - tw), oy + place(1, h - th), tw, th], repeat: at(self.repeat, k).copied().unwrap_or_default() }
    }
}

impl Tiles {
    /// Map a point in the box to the tile that covers it, if any.
    fn local(&self, (x, y): (f32, f32)) -> Option<(f32, f32)> {
        let [tx, ty, tw, th] = self.rect;
        if tw <= 0. || th <= 0. { return None; }
        let (across, down) = self.repeat.tiles();
        let (mut x, mut y) = (x - tx, y - ty);
        if across { x = x.rem_euclid(tw) }
        if down { y = y.rem_euclid(th) }
        (x >= 0. && y >= 0. && x <= tw && y <= th).then_some((x, y))
    }

    /// The corners of every tile that shows in a `w`×`h` box.
    pub fn corners(&self, w: f32, h: f32) -> Vec<[f32; 2]> {
        let [columns, rows] = self.grid(w, h);
        rows.into_iter().flat_map(|y| columns.iter().map(move |&x| [x, y])).collect()
    }

    /// The left edge of each column and the top of each row of tiles that shows in a `w`×`h` box. There
    /// is a tile where any two of them meet, which may be a lot more than anyone can draw.
    pub fn grid(&self, w: f32, h: f32) -> [Vec<f32>; 2] {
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
        [axis(x, tw, w, across), axis(y, th, h, down)]
    }
}

/// How long the dashes and gaps of a border are.
pub(super) fn dash(border: &Border) -> Option<[f32; 2]> {
    dash_lengths(border.width, border.style)
}

/// Whether sides of different colors or styles meet at a corner. A clear side counts too: it keeps
/// its half of the corner, and no other side may fill its place.
pub(crate) fn seams(sides: &[Border; 4]) -> bool {
    let mut drawn = sides.iter().filter(|side| side.used_width() > 0.0);
    drawn.next().is_some_and(|first| drawn.any(|side| side.color != first.color || side.style != first.style))
}

/// Whether the sides need drawing one by one: colors or styles differ, a line is doubled, or it is
/// dashed around square corners. Browsers start the dashes of each such side at its corner, where
/// Rune goes around the whole box, as they do too once a corner is round.
pub(super) fn split_border(sides: &[Border; 4], radii: &Radii) -> bool {
    let Some(first) = sides.iter().find(|side| side.used_width() > 0.0 && side.color.is_visible()) else { return false };
    let uneven = sides.iter().any(|side| side.used_width() != first.used_width());
    first.style == BorderStyle::Double || dash(first).is_some() && (uneven || *radii == [[0.0; 2]; 4])
        || seams(sides)
}

/// A border whose sides differ, over a `w`×`h` box.
pub(super) fn border_layers(sides: &[Border; 4], radii: &Radii, w: f32, h: f32) -> Vec<El> {
    let first = sides[0];
    if first.style == BorderStyle::Double && sides.iter().all(|side| *side == first)
        && let Some(radii) = plain_corners(radii, w, h)
    {
        let line = (first.width / 3.0).ceil();
        let inset = first.width - line;
        let inner = el().absolute(inset, inset).size((w - inset * 2.0).max(0.0), (h - inset * 2.0).max(0.0));
        return vec![
            el().absolute(0.0, 0.0).size(w, h).corners(radii).border(line, color(first.color)),
            inner.corners(radii.map(|r| (r - inset).max(0.0))).border(line, color(first.color)),
        ];
    }
    side_paths(sides, radii, w, h).into_iter().map(|(ink, d)| {
        el().absolute(0.0, 0.0).size(w, h).shape(Shape::new().view_box(w.max(1.0), h.max(1.0)).fill_svg(&d, color(ink)))
    }).collect()
}

/// The sides of a border over a `w`×`h` box as filled shapes, one for each color they have.
pub(crate) fn side_paths(sides: &[Border; 4], radii: &Radii, w: f32, h: f32) -> Vec<(sheet_css::Rgba, String)> {
    let widths = sides.map(|side| side.used_width());
    let rounded = radii.iter().flatten().any(|r| *r > 0.0);
    let [top, right, bottom, left] = widths;
    // Sides of one color share a path, so a see-through color is no darker where their dashes cross.
    let mut inks: Vec<(sheet_css::Rgba, String)> = Vec::new();
    for i in (0..4).filter(|&i| widths[i] > 0.0 && sides[i].color.is_visible()) {
        let ink = sides[i].color;
        let at = inks.iter().position(|(other, _)| *other == ink).unwrap_or_else(|| {
            inks.push((ink, String::new()));
            inks.len() - 1
        });
        let d = &mut inks[at].1;
        if rounded {
            d.push_str(&RoundSide::new(i, widths, radii, w, h).path(&sides[i]));
            continue;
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
        let quad = |d: &mut String, mut points: [[f32; 2]; 4]| {
            // Every piece turns the same way, or two crossing ones would cancel out.
            if i >= 2 {
                points.reverse();
            }
            for (k, [x, y]) in points.into_iter().enumerate() {
                d.push_str(&format!("{}{x} {y}", if k == 0 { "M" } else { "L" }));
            }
            d.push('Z');
        };
        match chrome_dash_pattern(length, width, sides[i].style) {
            Some(pattern) => for [from, to] in dashes(pattern) {
                if round_dots(&sides[i]) {
                    let ([x, y], r) = (point((from + to) / 2.0, width / 2.0), width / 2.0);
                    d.push_str(&format!("M{} {y}a{r} {r} 0 1 0 {width} 0a{r} {r} 0 1 0 {} 0Z", x - r, -width));
                } else {
                    quad(d, [point(from, 0.0), point(to, 0.0), point(to, width), point(from, width)]);
                }
            },
            None => {
                let mut band = |from: f32, to: f32| {
                    let edge = |depth: f32| (before * depth / width, length - after * depth / width);
                    let ((a, b), (c, e)) = (edge(from), edge(to));
                    quad(d, [point(a, from), point(b, from), point(e, to), point(c, to)]);
                };
                if sides[i].style == BorderStyle::Double && width >= 3.0 {
                    band(0.0, width / 3.0);
                    band(width * 2.0 / 3.0, width);
                } else {
                    band(0.0, width);
                }
            }
        }
    }
    inks
}

/// One side of a rounded border, from the middle of one corner to the middle of the next.
struct RoundSide {
    /// Points on the outer and inner edge, and how far along the middle of the line they are.
    points: Vec<([f32; 2], [f32; 2], f32)>,
    /// Whether its pieces turn the other way than those of the top and right sides.
    mirrored: bool,
}

impl RoundSide {
    /// Side `i` of a `w`×`h` box: the top, right, bottom or left.
    fn new(i: usize, widths: [f32; 4], radii: &Radii, w: f32, h: f32) -> Self {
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
        // `reach` and `drop` are its radii along the side and across it.
        let corner = |[reach, drop]: [f32; 2], next: f32| {
            let inner = [reach - next, drop - width];
            let inner = if inner[0] > 0.0 && inner[1] > 0.0 { inner } else { [0.0; 2] };
            // Both edges are straight from here on, so what crosses the line stays square to it.
            let straight = reach.max((next + inner[0]).min(length / 2.0));
            let turn = (0..=PIECES).map(move |k| {
                let (sin, cos) = (std::f32::consts::FRAC_PI_4 * (1.0 - k as f32 / PIECES as f32)).sin_cos();
                (
                    [reach * (1.0 - sin), drop * (1.0 - cos)],
                    [next + inner[0] * (1.0 - sin), width + inner[1] * (1.0 - cos)],
                )
            });
            turn.chain([([straight, 0.0], [straight, width])])
        };
        let flip = |[along, depth]: [f32; 2]| [length - along, depth];
        let radii = |k: usize| if i % 2 == 0 { radii[k] } else { [radii[k][1], radii[k][0]] };
        let edges = corner(radii(from), widths[before]).chain(corner(radii(to), widths[after]).rev().map(|(outer, inner)| (flip(outer), flip(inner))));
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
        Self { points, mirrored: i >= 2 }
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
        let mut outline: Vec<_> = edges.iter().map(|&(outer, inner)| mix(outer, inner, top)).chain(edges.iter().rev().map(|&(outer, inner)| mix(outer, inner, bottom))).collect();
        if self.mirrored {
            outline.reverse();
        }
        for (k, [x, y]) in outline.into_iter().enumerate() {
            let _ = write!(d, "{}{x} {y}", if k == 0 { "M" } else { "L" });
        }
        d.push('Z');
    }

    fn path(&self, side: &Border) -> String {
        let length = self.points.last().map_or(0.0, |(.., at)| *at);
        let mut d = String::new();
        match chrome_dash_pattern(length, side.width, side.style) {
            Some(pattern) => for dash in dashes(pattern) {
                self.strip(dash, [0.0, 1.0], &mut d);
            },
            None if side.style == BorderStyle::Double && side.width >= 3.0 => {
                self.strip([0.0, length], [0.0, 1.0 / 3.0], &mut d);
                self.strip([0.0, length], [2.0 / 3.0, 1.0], &mut d);
            }
            None => self.strip([0.0, length], [0.0, 1.0], &mut d),
        }
        d
    }
}

/// Whether the dots of a side are round: thinner ones are square.
fn round_dots(side: &Border) -> bool {
    side.style == BorderStyle::Dotted && side.width > 3.0
}

/// Where each dash of a pattern starts and ends.
fn dashes((dash, gap, count): (f32, f32, usize)) -> impl Iterator<Item = [f32; 2]> {
    (0..count.min(4_000)).map(move |k| k as f32 * (dash + gap)).map(move |at| [at, at + dash])
}

/// The outline as a ring outside the box: `Err` for one Rune draws itself.
pub(super) fn outline(fx: &EffectsStyle, radii: &Radii, w: f32, h: f32) -> Option<Result<El, (f32, f32, Color)>> {
    let line = fx.outline;
    if line.used_width() <= 0.0 || !line.color.is_visible() {
        return None;
    }
    let ink = color(line.color);
    if line.style == BorderStyle::Solid && plain_corners(radii, w, h).is_some() {
        return Some(Err((line.width, fx.outline_offset, ink)));
    }
    let out = fx.outline_offset + line.width;
    let [w, h] = [(w + out * 2.0).max(0.0), (h + out * 2.0).max(0.0)];
    let radii = fit_radii(shadow_spread_radii(*radii, out), w, h);
    let ring = el().absolute(-out, -out).size(w, h);
    Some(Ok(match (dash(&line), plain_corners(&radii, w, h)) {
        (Some([on, off]), Some(radii)) => ring.corners(radii).border(line.width, ink).border_dash(on, off),
        _ if line.style == BorderStyle::Solid => ring.child(self::ring([line.width; 4], ink, &radii, w, h)),
        _ => border_layers(&[line; 4], &radii, w, h).into_iter().fold(ring, El::child),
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

pub(crate) fn color_matrix(filter: ColorFilter) -> ColorMatrix {
    match filter {
        ColorFilter::Brightness(v) => ColorMatrix::brightness(v),
        ColorFilter::Contrast(v) => ColorMatrix::contrast(v),
        ColorFilter::Saturate(v) => ColorMatrix::saturate(v),
        ColorFilter::Grayscale(v) => ColorMatrix::grayscale(v),
        ColorFilter::Sepia(v) => ColorMatrix::sepia(v),
        ColorFilter::Invert(v) => ColorMatrix::invert(v),
        ColorFilter::Opacity(v) => ColorMatrix::opacity(v),
        ColorFilter::HueRotate(v) => ColorMatrix::hue_rotate(v),
    }
}

/// CSS clamps after every function. Combine adjacent matrices only if
/// the first maps the entire RGB cube into the unit range.
pub(crate) fn push_color(steps: &mut Vec<ColorMatrix>, filter: ColorFilter) {
    let next = color_matrix(filter);
    if let Some(last) = steps.last_mut() && !last.to_rows()[..3].iter().any(|[r, g, b, _, offset]| {
        let sum = |pick: fn(f32, f32) -> f32| offset + pick(*r, 0.0) + pick(*g, 0.0) + pick(*b, 0.0);
        sum(f32::min) < 0. || sum(f32::max) > 1.
    }) {
        *last = last.then(next);
    } else {
        steps.push(next);
    }
}

/// Recolors a finished subtree, then keeps what the mask covers. Rune's own color filter leaves
/// pictures alone, so this runs on the drawn pixels.
pub(crate) const SUBTREE: &str = r#"
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let sampled = rune_sample_srgb(in.uv);
    let settings = u_rune.params[0];
    var c = sampled.rgb;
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
    // A negative fourth component denotes noise. The grain is anchored
    // in local CSS pixels, stable across animation frames and captures.
    for (var i = 0; i < i32(settings.w); i++) {
        let layer = u_rune.params[1 + 3 * steps + i];
        if (layer.w < 0.0) {
            let xy = floor(in.uv * u_rune.pixel_size / (u_rune.scale * layer.y));
            var p = fract(vec3f(xy.xyx) * 0.1031);
            p += dot(p, p.yzx + 33.33);
            let n = fract((p.x + p.y) * p.z);
            c = mix(c, vec3f(n), layer.x);
        } else {
            c = mix(c, layer.rgb, layer.a);
        }
    }
    var keep = settings.z;
    if (settings.x > 0.5) {
        keep *= rune_tex0(in.uv).a;
    }
    return rune_from_srgb(vec4<f32>(c, sampled.a * keep));
}
"#;

/// What one element does to its finished subtree. Rune recolors it, then blurs that, then casts
/// the shadow of both, so a filter in another order takes an element for each part.
#[derive(Default)]
struct Pass {
    surface: Vec<[f32; 4]>,
    colors: Vec<ColorMatrix>,
    blur: f32,
    shadow: Option<sheet_css::paint::Shadow>,
}

/// Which element Rune may keep a finished blur of as a texture. Before it draws one, it looks for
/// the box and the shadows of that same element, not for what the elements in it cast.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Keep {
    /// None: something in the box moves, or it shows outside of that.
    Never,
    /// Only the box itself, which casts a shadow.
    Itself,
    /// The box, and any element that holds it.
    Any,
}

/// Sorts the steps of a `filter` into as few passes as keep them in order. A recolored element
/// can't be kept as a texture, so `apart` gives a blur after the colors its own.
fn passes<'a>(steps: impl Iterator<Item = &'a FilterOp>, apart: bool) -> Vec<Pass> {
    let mut passes = vec![Pass::default()];
    for step in steps {
        let last = passes.len() - 1;
        let pass = &mut passes[last];
        let after = match step {
            FilterOp::Color(_) => pass.blur > 0.0 || pass.shadow.is_some() || pass.colors.len() == MOST_STEPS,
            FilterOp::Blur(blur) if *blur <= 0.0 => continue,
            FilterOp::Blur(_) => pass.shadow.is_some() || apart && !pass.colors.is_empty(),
            FilterOp::DropShadow(_) => pass.shadow.is_some(),
        };
        if after {
            passes.push(Pass::default());
        }
        let last = passes.len() - 1;
        let pass = &mut passes[last];
        match *step {
            FilterOp::Color(step) => push_color(&mut pass.colors, step),
            FilterOp::Blur(blur) => pass.blur = pass.blur.hypot(filter_blur_sigma(blur)),
            FilterOp::DropShadow(shadow) => pass.shadow = Some(shadow),
        }
    }
    passes
}

/// The effects of a box, from the first step of its `filter` to its blend mode and opacity.
pub(super) struct Effects<'a> {
    s: &'a ComputedStyle,
    fx: Option<&'a EffectsStyle>,
    /// The first is the box itself. Each one after it holds the one before.
    passes: Vec<Pass>,
    /// The one color step is `brightness()`, which Rune applies to each paint as it draws it.
    brightness: Option<f32>,
    // Backdrop groups apply opacity after both the surface and its content.
    defer_opacity: bool,
    keep: Keep,
}

impl<'a> Effects<'a> {
    /// All the effects of `s`. The zoomed-out view leaves blurs and shadows out (`plain`).
    /// `pictures` tells that the box holds one, whose pixels `brightness()` has to change too.
    pub fn new(s: &'a ComputedStyle, plain: bool, keep: Keep, pictures: impl FnOnce() -> bool) -> Self {
        let Some(fx) = s.effects.as_deref() else { return Self { s, fx: None, passes: vec![Pass::default()], brightness: None, defer_opacity: false, keep } };
        let apart = keep == Keep::Any;
        let colors = |op: &&FilterOp| matches!(op, FilterOp::Color(_));
        // Rune's own brightness reaches everything one element draws, its shadow too. So it can
        // stand in for the filter's only where no shadow is cast after it, no blur precedes a
        // color step (brightness clamps before vs after blur), and one element does all the rest.
        let lit = fx.filter.iter().rev().find(|op| !matches!(op, FilterOp::Blur(_))).is_some_and(|op| colors(&op));
        let mut seen_blur = false;
        let blur_before_color = fx.filter.iter().any(|op| match op {
            FilterOp::Blur(r) if !plain && *r > 0.0 => {
                seen_blur = true;
                false
            }
            FilterOp::Color(_) => seen_blur,
            _ => false,
        });
        let rest = passes(fx.filter.iter().filter(|op| !plain && !colors(op)), apart);
        let brightness = Some(fx.brightness()).filter(|b| lit && !blur_before_color && rest.len() == 1 && (b - 1.0).abs() > 0.001 && !pictures());
        let mut passes = if brightness.is_some() { rest } else { passes(fx.filter.iter().filter(|op| !plain || colors(op)), apart) };
        // Surface effects share the existing straight-alpha recolour pass.
        // Leave enough uniform space for the settings and each colour matrix.
        for layer in fx.layers.iter().filter(|l| !l.hidden) {
            use sheet_css::effects::Kind;
            let data = match layer.kind {
                Kind::Noise => [layer.amount / 100., layer.size, 0., -1.],
                Kind::Overlay => [layer.color.r, layer.color.g, layer.color.b, layer.color.a],
                _ => continue,
            };
            let last = &passes[passes.len() - 1];
            if last.colors.len() * 3 + last.surface.len() >= 15 {
                passes.push(Pass::default());
            }
            if let Some(pass) = passes.last_mut() { pass.surface.push(data); }
        }
        // A clip and a mask cut what the filter drew, and a blend mode takes its shadow along.
        let masked = fx.clip.is_some() || !fx.mask_images.is_empty();
        let last = &passes[passes.len() - 1];
        if masked && (last.blur > 0.0 || last.shadow.is_some()) || blend_mode(fx.blend) != BlendMode::Normal && last.shadow.is_some() {
            passes.push(Pass::default());
        }
        Self { s, fx: Some(fx), passes, brightness, defer_opacity: !plain && s.visible && s.has_backdrop(), keep }
    }

    /// Whether the box is drawn inside other elements, which take its place.
    pub fn nested(&self) -> bool {
        self.passes.len() > 1
    }

    /// Whether the box's own edge is blurred, so that nothing may be cut off along it afterwards.
    pub fn soft(&self) -> bool {
        self.passes[0].blur > 0.0
    }

    /// Applies them to the drawn box `e`. `masks` is what [`masks`] finds for it. `outer` is the element
    /// that takes its place when it is nested. `layered` tells that the box draws more than one thing,
    /// which fade together.
    pub fn apply(self, mut e: El, w: f32, h: f32, masks: &[Option<Picture>], layered: bool, outer: impl FnOnce() -> El) -> El {
        let Self { s, fx, passes, brightness, defer_opacity, mut keep } = self;
        if let Some(brightness) = brightness {
            e = e.brightness(brightness);
        }
        let last = passes.len() - 1;
        let mut outer = Some(outer);
        for (i, pass) in passes.into_iter().enumerate() {
            if i > 0 {
                let holder = if i == last { outer.take().map_or_else(el, |outer| outer()) } else { el().absolute(0.0, 0.0).size(w, h) };
                e = holder.child(e);
                if keep == Keep::Itself {
                    keep = Keep::Never;
                }
            }
            if let Some(fx) = fx {
                e = recolor(e, s, fx, &pass, i == last, [w, h], masks);
            }
            if pass.blur > 0.0 {
                e = e.blur(pass.blur);
                if keep != Keep::Never && pass.colors.is_empty() && pass.surface.is_empty() {
                    e = e.cache();
                }
            }
            if let Some(shadow) = pass.shadow {
                keep = Keep::Never;
                // Rune takes the length a `box-shadow` has.
                e = e.drop_shadow(shadow.x, shadow.y, drop_shadow_sigma(shadow.blur) * 2.0, color(shadow.color.resolve(s.color)));
            }
        }
        if let Some(fx) = fx {
            e = e.blend_mode(blend_mode(fx.blend));
        }
        if !defer_opacity && s.opacity < 0.999 {
            e = if layered || last > 0 { e.layer_opacity(s.opacity) } else { e.opacity(s.opacity) };
        }
        e
    }
}

/// Applies color filters to a finished subtree, and the box's `clip-path` and `mask` when it is
/// `cut` here.
fn recolor(e: El, s: &ComputedStyle, fx: &EffectsStyle, pass: &Pass, cut: bool, [w, h]: [f32; 2], masks: &[Option<Picture>]) -> El {
    let steps = &pass.colors;
    let masked = cut && (fx.clip.is_some() || !fx.mask_images.is_empty());
    if !masked && steps.is_empty() && pass.surface.is_empty() {
        return e;
    }
    thread_local! {
        static SPEC: ShaderSpec = ShaderSpec::new(SUBTREE);
    }
    let mask = if masked { mask(s, fx, w, h, masks) } else { None };
    // Opacity is the one filter that changes alpha, and it changes nothing else.
    let alpha = steps.iter().map(|step| step.to_rows()[3][3]).product::<f32>();
    let mut shader = ElementShader::new(&SPEC.with(ShaderSpec::clone))
        .uniform_vec4([if mask.is_some() { 1.0 } else { 0.0 }, steps.len() as f32, alpha, pass.surface.len() as f32]);
    for [r, g, b, _, offset] in steps.iter().flat_map(|step| step.to_rows().into_iter().take(3)) {
        shader = shader.uniform_vec4([r, g, b, offset]);
    }
    for &data in &pass.surface { shader = shader.uniform_vec4(data); }
    if let Some(mask) = &mask {
        shader = shader.texture(mask);
    }
    e.shader(shader)
}

/// The path data of a clip shape in a `w`×`h` box.
pub(crate) fn clip_path(shape: &ClipShape, w: f32, h: f32) -> (String, bool) {
    let point = |[x, y]: &[Length; 2]| [x.resolve(w).unwrap_or(0.0), y.resolve(h).unwrap_or(0.0)];
    match shape {
        ClipShape::Inset([t, r, b, l], radii) => {
            let (top, bottom) = (t.resolve(h).unwrap_or(0.0), b.resolve(h).unwrap_or(0.0));
            let (left, right) = (l.resolve(w).unwrap_or(0.0), r.resolve(w).unwrap_or(0.0));
            let (iw, ih) = ((w - left - right).max(0.0), (h - top - bottom).max(0.0));
            // Their percentages are of the whole box, and they shrink to fit the shape.
            let radii = radii.each_ref().map(|[x, y]| [x.resolve(w), y.resolve(h)].map(|r| Length::px(r.unwrap_or(0.0))));
            (rounded_rect_path([left, top, iw, ih], resolve_radii(&radii, iw, ih)), false)
        }
        ClipShape::Ellipse { circle, radii, center } => {
            let [cx, cy] = point(center);
            let near = [cx.abs().min((w - cx).abs()), cy.abs().min((h - cy).abs())];
            let far = [cx.abs().max((w - cx).abs()), cy.abs().max((h - cy).abs())];
            let radius = |axis: usize| match &radii[axis] {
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
                let [x, y] = point(p);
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
fn mask(s: &ComputedStyle, fx: &EffectsStyle, w: f32, h: f32, masks: &[Option<Picture>]) -> Option<rune::Pixels> {
    if fx.clip.is_none() && let [Some(Picture { pixels, natural: None })] = masks {
        return Some(pixels.clone());
    }
    let key = format!("{w} {h} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}", drawn_from(masks), fx.clip, fx.mask_images, fx.mask_layers, fx.mask_size, fx.mask_position, fx.mask_repeat, s.color);
    kept(key, || draw_mask(s, fx, w, h, masks))
}

/// What a layer is drawn from.
pub(super) struct Picture {
    pixels: rune::Pixels,
    /// Its own size, for CSS to scale, place and repeat it. One without covers the box, whatever CSS
    /// says about its layers.
    natural: Option<(f32, f32)>,
}

/// The pictures among `layers`. One that is loading or missing is a clear layer, as in CSS.
fn pictures(layers: &[Image], images: &crate::Images) -> Vec<Option<Picture>> {
    layers.iter().map(|image| match image {
        Image::Url(src) => images.get(src).map(|(pixels, natural)| Picture { pixels, natural: Some(natural) }),
        _ => None,
    }).collect()
}

/// The pictures among the layers of the mask of box `b`, with each `<mask>` in its own SVG as one.
pub(super) fn masks(doc: &Document, styled: &StyledTree, b: &LaidBox, images: &crate::Images) -> Vec<Option<Picture>> {
    picture::mask_layers(&styled.nodes[b.styled].style).iter().flat_map(|layer| match picture::own_mask(styled, b, layer) {
        Some(id) => vec![picture::mask(doc, styled, b, id).map(|pixels| Picture { pixels, natural: None })],
        None => pictures(std::slice::from_ref(layer), images),
    }).collect()
}

/// Tells pictures apart that came from the same address at different times.
fn drawn_from(pictures: &[Option<Picture>]) -> Vec<Option<(u64, u64)>> {
    pictures.iter().map(|picture| picture.as_ref().map(|picture| picture.pixels.signature())).collect()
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

/// Keeps what is inside the corners of the element, or with `hole` what is outside the box itself.
/// Rune's own corners are round, and no larger than half the shorter side.
const CORNERS: &str = r#"
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let size = u_rune.pixel_size;
    let p = in.uv * size;
    let hole = u_rune.params[2].x > 0.5;
    let edge = min(p, size - p);
    // Without a hole the element's own clip cuts the straight sides.
    var inside = select(1.0, clamp(min(edge.x, edge.y) + 0.5, 0.0, 1.0), hole);
    for (var i = 0; i < 4; i++) {
        let r = vec2<f32>(u_rune.params[0][i], u_rune.params[1][i]) * size;
        // How far short of the middle of its ellipse this is, going in from the corner.
        let q = r - select(p, size - p, vec2<bool>(i == 1 || i == 2, i >= 2));
        if (min(r.x, r.y) > 0.0 && min(q.x, q.y) > 0.0) {
            let k = length(q / r);
            inside = min(inside, clamp(0.5 - k * (k - 1.0) / length(q / (r * r)), 0.0, 1.0));
        }
    }
    return rune_sample(in.uv) * select(inside, 1.0 - inside, hole);
}
"#;

/// Cuts everything a `w`×`h` element draws off along `radii`, or with `hole` everything it draws
/// over the box with those corners.
pub(super) fn cut_corners(e: El, radii: &Radii, w: f32, h: f32, hole: bool) -> El {
    thread_local! {
        static SPEC: ShaderSpec = ShaderSpec::new(CORNERS);
    }
    let e = if hole { e } else { e.clip_corners([0.0; 4]) };
    e.shader(ElementShader::new(&SPEC.with(ShaderSpec::clone))
        .uniform_vec4(radii.map(|[x, _]| x / w.max(f32::EPSILON)))
        .uniform_vec4(radii.map(|[_, y]| y / h.max(f32::EPSILON)))
        .uniform_vec4([if hole { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0]))
}

/// A solid border of one color, with these widths at the top, right, bottom and left, in a `w`×`h`
/// box whose corners Rune can't round.
pub(super) fn ring(widths: [f32; 4], ink: Color, radii: &Radii, w: f32, h: f32) -> El {
    cut_corners(el().absolute(0.0, 0.0).size(w, h).child(around_hole(ink, widths, &inner_radii(*radii, widths), w, h)), radii, w, h, false)
}

/// Fills a `w`×`h` box but for a hole this far from its top, right, bottom and left, rounded by
/// `radii`.
pub(super) fn around_hole(ink: Color, insets: [f32; 4], radii: &Radii, w: f32, h: f32) -> El {
    let solid = el().size(w, h).fill(ink);
    let [x, y, iw, ih] = inset([0.0, 0.0, w, h], insets);
    if iw <= 0.0 || ih <= 0.0 {
        return solid.absolute(0.0, 0.0);
    }
    cut_corners(el().absolute(x, y).size(iw, ih).child(solid.absolute(-x, -y)), radii, iw, ih, true)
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

/// Fills the letters drawn in a `w`×`h` box with the backgrounds clipped to them.
pub(super) fn fill_text(e: El, s: &ComputedStyle, w: f32, h: f32, padding: [f32; 4], images: &crate::Images) -> Option<El> {
    thread_local! {
        static SPEC: ShaderSpec = ShaderSpec::new(FILL);
    }
    let fill = lettered(s, w, h, padding, images)?;
    Some(e.shader(ElementShader::new(&SPEC.with(ShaderSpec::clone)).texture(&fill)))
}

/// What shows in the letters of a `w`×`h` box alone, as one picture to cut to them.
pub(crate) fn lettered(s: &ComputedStyle, w: f32, h: f32, padding: [f32; 4], images: &crate::Images) -> Option<rune::Pixels> {
    let fx = s.effects.as_deref()?;
    backgrounds(s, fx, Part::Letters, [w, h], padding, 1_024.0, &pictures(&fx.background_images, images))
}

/// Whether letters show more than the backgrounds clipped to them. They show the layers over their
/// own too, and mix with what lies below them.
pub(crate) fn letters_mix(fx: &EffectsStyle) -> bool {
    !fx.background_blend.is_empty() || fx.lowest_text_layer().is_some_and(|lowest| box_images(fx).any(|(k, ..)| fx.background_layer(k) < lowest))
}

/// The backgrounds and the color a box shows, mixed by `background-blend-mode`, as one picture.
pub(crate) fn blended(s: &ComputedStyle, w: f32, h: f32, padding: [f32; 4], images: &crate::Images) -> Option<rune::Pixels> {
    let fx = s.effects.as_deref()?;
    let pictures = pictures(&fx.background_images, images);
    let most = if pictures.iter().any(Option::is_some) { MASK_SIDE } else { 1_024.0 };
    backgrounds(s, fx, Part::Box, [w, h], padding, most, &pictures)
}

fn backgrounds(s: &ComputedStyle, fx: &EffectsStyle, part: Part, [w, h]: [f32; 2], padding: [f32; 4], most: f32, pictures: &[Option<Picture>]) -> Option<rune::Pixels> {
    let placement = Placement::background(s, fx, padding);
    let mixed = part == Part::Letters && letters_mix(fx);
    let shown = if mixed { Part::Both } else { part };
    let places: Vec<_> = (0..fx.background_images.len()).map(|k| (fx.image_clip(k), placement.origin(k, w, h), placement.clip(k, shown, w, h))).collect();
    let ground = (fx.color_clip(), placement.ground(shown, w, h));
    let key = format!("backgrounds {part:?} {w} {h} {places:?} {ground:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}", drawn_from(pictures), fx.background_images, fx.background_layers, fx.background_size, fx.background_position, fx.background_repeat, fx.background_blend, s.color);
    kept(key, || {
        let size = raster(w, h, (w.max(h) * 2.0).clamp(64.0, most))?;
        let draw = |part| compose(&fx.background_images, &placement, &fx.background_blend, part, s, [w, h], size, pictures);
        let mut drawn = draw(part);
        if mixed {
            // What the letters add to the box they lie on, so that it doesn't show in them twice.
            for ((out, all), below) in drawn.iter_mut().zip(draw(Part::Both)).zip(draw(Part::Box)) {
                let a = out[3];
                *out = std::array::from_fn(|i| if i < 3 { (all[i] - below[i] * (1.0 - a)).clamp(0.0, a) } else { a });
            }
        }
        let rgba = drawn.into_iter().flat_map(|[r, g, b, a]| {
            [r / a.max(1e-6), g / a.max(1e-6), b / a.max(1e-6), a].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        }).collect();
        Some(rune::Pixels::from_rgba(size.0, size.1, rgba))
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

/// How much `clip` covers of the pixel around a point, `sx` wide and `sy` high. Its corners are cut
/// as [`CORNERS`] cuts them.
fn coverage(([left, top, w, h], radii): &Clip, (x, y): (f32, f32), [sx, sy]: [f32; 2]) -> f32 {
    let (x, y, w, h) = ((x - left) / sx, (y - top) / sy, w / sx, h / sy);
    let along = |at: f32, side: f32| ((at + 0.5).min(side) - (at - 0.5).max(0.0)).clamp(0.0, 1.0);
    let mut inside = along(x, w) * along(y, h);
    for (i, [rx, ry]) in radii.iter().enumerate() {
        let (rx, ry) = (rx / sx, ry / sy);
        // How far short of the middle of its ellipse this is, going in from the corner.
        let qx = rx - if matches!(i, 1 | 2) { w - x } else { x };
        let qy = ry - if i >= 2 { h - y } else { y };
        if rx.min(ry) > 0.0 && qx.min(qy) > 0.0 {
            let k = (qx / rx).hypot(qy / ry);
            inside = inside.min((0.5 - k * (k - 1.0) / (qx / (rx * rx)).hypot(qy / (ry * ry))).clamp(0.0, 1.0));
        }
    }
    inside
}

/// Sample one point without decoding images or rasterizing the entire background.
pub(crate) fn background_at(s: &ComputedStyle, b: &LaidBox, point: (f32, f32), mut bg: Color) -> Color {
    let Some(fx) = s.effects.as_deref() else {
        return s.box_color().map_or(bg, |fill| bg.mix(color(fill), fill.a));
    };
    let [_, _, w, h] = b.rect;
    let placement = Placement::background(s, fx, b.padding);
    if blends(fx) {
        // Blend the box's own layers in isolation before compositing onto its parent.
        let mut sample = [[0.; 4]];
        compose_into(&fx.background_images, &placement, &fx.background_blend, Part::Box, s,
            [w, h], &[], [1., 1.], |_| point, &mut sample);
        let [r, g, b, a] = sample[0];
        if a <= 0. { return bg; }
        return bg.mix(color(sheet_css::Rgba { r: r / a, g: g / a, b: b / a, a }), a);
    }
    if let Some((fill, clip)) = placement.ground(Part::Box, w, h) {
        bg = bg.mix(color(fill), fill.a * coverage(&clip, point, [1., 1.]));
    }
    for (k, image, _) in box_images(fx).rev() {
        if matches!(image, Image::Url(_)) { continue; }
        let Some(clip) = placement.clip(k, Part::Box, w, h) else { continue };
        let tiles = placement.tiles(k, w, h, None);
        let Some((x, y)) = tiles.local(point) else { continue };
        let [_, _, tw, th] = tiles.rect;
        let [r, g, b, a] = sampler(image, None, s, tw, th, Some(MAX_STOPS))(x, y);
        if a > 0. {
            let fill = color(sheet_css::Rgba { r: r / a, g: g / a, b: b / a, a });
            bg = bg.mix(fill, a * coverage(&clip, point, [1., 1.]));
        }
    }
    bg
}

/// The layers of `part` painted over each other and over the color below them, the first on top,
/// as premultiplied pixels.
#[allow(clippy::too_many_arguments)]
fn compose(layers: &[Image], placement: &Placement, blends: &[Blend], part: Part, s: &ComputedStyle, [w, h]: [f32; 2], size: (u32, u32), pictures: &[Option<Picture>]) -> Vec<[f32; 4]> {
    let pixel @ [sx, sy] = [w / size.0 as f32, h / size.1 as f32];
    let point = |i: usize| ((i as u32 % size.0) as f32 * sx + sx / 2.0, (i as u32 / size.0) as f32 * sy + sy / 2.0);
    let mut out = vec![[0.0; 4]; (size.0 * size.1) as usize];
    compose_into(layers, placement, blends, part, s, [w, h], pictures, pixel, point, &mut out);
    out
}

/// Paint into transparent samples at the requested points, for a full raster or a status icon.
#[allow(clippy::too_many_arguments)]
fn compose_into(layers: &[Image], placement: &Placement, blends: &[Blend], part: Part, s: &ComputedStyle,
    [w, h]: [f32; 2], pictures: &[Option<Picture>], pixel: [f32; 2], point: impl Fn(usize) -> (f32, f32), out: &mut [[f32; 4]]) {
    if let Some((color, clip)) = placement.ground(part, w, h) {
        let fill = premultiplied(color);
        for (i, sample) in out.iter_mut().enumerate() {
            *sample = fill.map(|v| v * coverage(&clip, point(i), pixel));
        }
    }
    for (k, image) in layers.iter().enumerate().rev() {
        let blend = if blends.is_empty() { Blend::Normal } else { blends[placement.layer(k) % blends.len()] };
        let picture = pictures.get(k).and_then(Option::as_ref);
        let tiles = match picture {
            Some(Picture { natural: None, .. }) => Tiles { rect: [0.0, 0.0, w, h], repeat: BackgroundRepeat::NoRepeat },
            _ => placement.tiles(k, w, h, picture.and_then(|picture| picture.natural)),
        };
        let [_, _, tw, th] = tiles.rect;
        if tw <= 0.0 || th <= 0.0 {
            continue;
        }
        let Some(clip) = placement.clip(k, part, w, h) else { continue };
        let sample = sampler(image, picture, s, tw, th, Some(MAX_STOPS));
        for (i, out) in out.iter_mut().enumerate() {
            let at = point(i);
            let covered = coverage(&clip, at, pixel);
            if covered <= 0.0 {
                continue;
            }
            if let Some((x, y)) = tiles.local(at) {
                *out = blend_over(blend, *out, sample(x, y).map(|v| v * covered));
            }
        }
    }
}

/// One layer alone, its tiles where `tiles` puts them, as straight RGBA: `ratio` pixels to a point
/// from `[left, top]`. A `mask` keeps only how opaque it is.
#[allow(clippy::too_many_arguments)]
pub(crate) fn layer_pixels(image: &Image, tiles: Tiles, s: &ComputedStyle, images: &crate::Images, [left, top]: [f32; 2], ratio: f32, [pw, ph]: [u32; 2], mask: bool) -> Vec<u8> {
    let [tx, ty, tw, th] = tiles.rect;
    let (across, down) = tiles.repeat.tiles();
    let picture = pictures(std::slice::from_ref(image), images).pop().flatten();
    let sample = sampler(image, picture.as_ref(), s, tw, th, None);
    // A picture has edges of its own, which would turn ragged with one sample to a pixel.
    let grid = if picture.is_some() { 3 } else { 1 };
    let at = |k: u32, start: f32, own: f32, size: f32, repeats: bool| -> Vec<Option<f32>> {
        (0..grid).map(|n| {
            let at = f64::from(start) + (f64::from(k) + (f64::from(n) + 0.5) / f64::from(grid)) / f64::from(ratio) - f64::from(own);
            let at = if repeats { at.rem_euclid(f64::from(size)) } else { at } as f32;
            (at >= 0.0 && at <= size).then_some(at)
        }).collect()
    };
    let columns: Vec<_> = (0..pw).map(|x| at(x, left, tx, tw, across)).collect();
    let mut out = Vec::with_capacity(pw as usize * ph as usize * 4);
    for y in 0..ph {
        let rows = at(y, top, ty, th, down);
        for column in &columns {
            let mut sum = [0.0; 4];
            for (x, y) in rows.iter().flatten().flat_map(|y| column.iter().flatten().map(move |x| (*x, *y))) {
                let c = sample(x, y);
                sum = std::array::from_fn(|i| sum[i] + c[i]);
            }
            let [r, g, b, a] = sum.map(|v| v / (grid * grid) as f32);
            let c = if mask { [1.0, 1.0, 1.0, a] } else { [r / a.max(1e-6), g / a.max(1e-6), b / a.max(1e-6), a] };
            out.extend(c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
    }
    out
}

fn draw_mask(s: &ComputedStyle, fx: &EffectsStyle, w: f32, h: f32, pictures: &[Option<Picture>]) -> Option<rune::Pixels> {
    // Shapes stay sharp when zoomed in; a soft mask doesn't need it.
    let shaped = fx.clip.is_some() || pictures.iter().flatten().any(|picture| picture.natural.is_none());
    let scale = if shaped { shape_side(w, h) } else { w.max(h).clamp(64.0, 1_024.0) };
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
        let layers: Vec<f32> = compose(&fx.mask_images, &Placement::mask(fx), &[], Part::Box, s, [w, h], size, pictures).into_iter().map(|c| c[3]).collect();
        alpha = Some(match alpha {
            Some(shape) => shape.iter().zip(&layers).map(|(a, b)| a * b).collect(),
            None => layers,
        });
    }
    let rgba = alpha?.iter().flat_map(|a| [255, 255, 255, (a.clamp(0.0, 1.0) * 255.0).round() as u8]).collect();
    Some(rune::Pixels::from_rgba(size.0, size.1, rgba))
}

/// The premultiplied color of a layer at a point of its `w`×`h` tile.
fn sampler(image: &Image, picture: Option<&Picture>, s: &ComputedStyle, w: f32, h: f32, most: Option<usize>) -> Box<dyn Fn(f32, f32) -> [f32; 4]> {
    let ramp = |stops: &Stops, line: f32| gradient_stops_exact(stops, s.color, line, false, most);
    // A repeating gradient goes on with its pattern on both sides of its stops.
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
        Image::Linear { direction, stops, repeating } => {
            let (dx, dy, line) = linear_gradient_line(*direction, w, h);
            let at = along(ramp(stops, line), *repeating);
            Box::new(move |x, y| at(((x - w / 2.0) * dx + (y - h / 2.0) * dy) / line.max(f32::EPSILON) + 0.5))
        }
        Image::Radial { center: [cx, cy], circle, reach, stops, repeating } => {
            let [rx, ry] = reach.radii([*cx, *cy], *circle, w, h);
            let (cx, cy) = (cx * w, cy * h);
            let at = along(ramp(stops, rx), *repeating);
            Box::new(move |x, y| at(((x - cx) / rx.max(0.01)).hypot((y - cy) / ry.max(0.01))))
        }
        Image::Conic { from, center: [cx, cy], stops } => {
            let (from, cx, cy) = (*from, cx * w, cy * h);
            let at = along(ramp(stops, 0.0), false);
            Box::new(move |x, y| at(((x - cx).atan2(cy - y) - from).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU))
        }
        Image::Url(_) => {
            let Some((pw, ph, rgba)) = picture.and_then(|picture| picture.pixels.to_rgba()) else { return Box::new(|_, _| [0.0; 4]) };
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
