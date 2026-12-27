//! The geometry CSS gives a box before anything draws it: corners, shadows, gradients, dashes and
//! fitted pictures. The canvas painter and the SVG writer both read it from here, so a design
//! exports with the shapes it has on the canvas. Nothing here knows about Rune.

use sheet_css::color::Rgba;
use sheet_css::length::Length;
use sheet_css::paint::{BoxArea, LinearDirection, Space, Stops};
use sheet_css::style::{BorderStyle, ComputedStyle, ObjectFit};

/// The horizontal and vertical radius of each corner: top left, top right, bottom right, bottom
/// left.
pub type Radii = [[f32; 2]; 4];

/// The colors of a gradient, each at a fraction of its line.
pub type Ramp = Vec<(f32, Rgba)>;

/// Half of one step of an 8-bit channel: a smaller error rounds away.
const HALF_STEP: f32 = 0.5 / 255.0;

/// Corner radii in a `w`×`h` box, which percentages are of.
pub fn resolve_radii(radius: &[[Length; 2]; 4], w: f32, h: f32) -> Radii {
    let radii = radius.each_ref().map(|[x, y]| {
        let [x, y] = [x.resolve(w), y.resolve(h)].map(|r| r.unwrap_or(0.0).max(0.0));
        // A corner with one flat side is square.
        if x > 0.0 && y > 0.0 { [x, y] } else { [0.0; 2] }
    });
    fit_radii(radii, w, h)
}

/// Shrinks radii that don't fit on a side of a `w`×`h` box, all by the same factor, so that each
/// corner keeps its proportions (CSS Backgrounds 3, "Corner Overlap").
pub fn fit_radii(radii: Radii, w: f32, h: f32) -> Radii {
    let [tl, tr, br, bl] = radii;
    let (side, sum) = [(w, tl[0] + tr[0]), (h, tr[1] + br[1]), (w, br[0] + bl[0]), (h, bl[1] + tl[1])]
        .into_iter()
        .filter(|(_, sum)| *sum > 0.0)
        .fold((1.0, 1.0), |least: (f32, f32), next| if next.0 * least.1 < least.0 * next.1 { next } else { least });
    radii.map(|r| r.map(|v| v * side.max(0.0) / sum))
}

/// The corners of a box as CSS rounds them.
pub fn corners_elliptical(s: &ComputedStyle, w: f32, h: f32) -> Radii {
    resolve_radii(&s.radius, w, h)
}

/// The corners of a box for a renderer that only draws round ones: the shorter radius of each.
pub fn corners(s: &ComputedStyle, w: f32, h: f32) -> [f32; 4] {
    circular(&corners_elliptical(s, w, h))
}

pub fn circular(radii: &Radii) -> [f32; 4] {
    radii.map(|[x, y]| x.min(y))
}

/// `radii` as one radius for each corner of a `w`×`h` box, where a renderer that only draws round
/// corners, none of them past the middle of the shorter side, draws them right.
pub fn plain_corners(radii: &Radii, w: f32, h: f32) -> Option<[f32; 4]> {
    let most = w.min(h) / 2.0 + 0.01;
    radii.iter().all(|[x, y]| (x - y).abs() < 0.01 && *x <= most).then(|| circular(radii))
}

/// The corners `widths` (top, right, bottom, left) inside a box with `radii`, as a border's inner
/// edge has them.
pub fn inner_radii(radii: Radii, [top, right, bottom, left]: [f32; 4]) -> Radii {
    let sides = [[left, top], [right, top], [right, bottom], [left, bottom]];
    std::array::from_fn(|i| std::array::from_fn(|axis| (radii[i][axis] - sides[i][axis]).max(0.0)))
}

/// The corners of a shape `spread` larger than a box on every side. A radius smaller than the
/// spread grows by less, so an almost square corner stays almost square.
pub fn shadow_spread_radii(radii: Radii, spread: f32) -> Radii {
    radii.map(|corner| {
        corner.map(|r| {
            if r <= 0.0 {
                0.0
            } else if r < spread {
                r + spread * (1.0 + (r / spread - 1.0).powi(3))
            } else {
                (r + spread).max(0.0)
            }
        })
    })
}

/// How wide the border is on each side: top, right, bottom, left.
pub fn border_widths(s: &ComputedStyle) -> [f32; 4] {
    [s.border.top, s.border.right, s.border.bottom, s.border.left].map(|side| side.used_width())
}

/// A box with this much taken off its top, right, bottom and left.
pub fn inset([x, y, w, h]: [f32; 4], [top, right, bottom, left]: [f32; 4]) -> [f32; 4] {
    [x + left, y + top, (w - left - right).max(0.0), (h - top - bottom).max(0.0)]
}

/// The box inside the border.
pub fn padding_box(rect: [f32; 4], s: &ComputedStyle) -> [f32; 4] {
    inset(rect, border_widths(s))
}

/// The padding of an inline element, whose percentages are of the `width` of the block around it.
pub fn inline_padding(s: &ComputedStyle, width: f32) -> [f32; 4] {
    [&s.padding.top, &s.padding.right, &s.padding.bottom, &s.padding.left].map(|side| side.resolve(width).unwrap_or(0.0).max(0.0))
}

/// How far the content is from the outer edge on each side of a box with `padding`.
pub fn content_insets(s: &ComputedStyle, padding: [f32; 4]) -> [f32; 4] {
    let border = border_widths(s);
    std::array::from_fn(|i| border[i] + padding[i])
}

/// How far each side of `area` is from the outer edge of a box with `padding`.
pub fn area_insets(area: BoxArea, s: &ComputedStyle, padding: [f32; 4]) -> [f32; 4] {
    match area {
        BoxArea::Border => [0.0; 4],
        BoxArea::Padding => border_widths(s),
        BoxArea::Content => content_insets(s, padding),
    }
}

/// The rectangle of `area` in a box at `rect` with `padding`.
pub fn area_box(area: BoxArea, rect: [f32; 4], s: &ComputedStyle, padding: [f32; 4]) -> [f32; 4] {
    inset(rect, area_insets(area, s, padding))
}

/// The rectangle of `area` in a box at `rect` with `padding`, and the corners it has inside those
/// of the box.
pub fn area_shape(area: BoxArea, rect: [f32; 4], s: &ComputedStyle, padding: [f32; 4]) -> ([f32; 4], Radii) {
    (area_box(area, rect, s, padding), inner_radii(corners_elliptical(s, rect[2], rect[3]), area_insets(area, s, padding)))
}

/// The outline of a box with `radii`, as SVG path data.
pub fn rounded_rect_path([x, y, w, h]: [f32; 4], radii: Radii) -> String {
    // Two adjacent radii may still be too long for a shape a shadow or an inner edge shrank.
    let [tl, tr, br, bl] = fit_radii(radii, w, h).map(|r| r.map(place));
    let (left, top, right, bottom) = (place(x), place(y), place(x + w), place(y + h));
    if [tl, tr, br, bl].iter().flatten().all(|r| *r <= 0.0) {
        return format!("M{left} {top}h{}v{}h{}Z", place(w), place(h), place(-w));
    }
    format!(
        "M{} {top}H{}A{} {} 0 0 1 {right} {}V{}A{} {} 0 0 1 {} {bottom}H{}A{} {} 0 0 1 {left} {}V{}A{} {} 0 0 1 {} {top}Z",
        place(x + tl[0]), place(x + w - tr[0]), tr[0], tr[1], place(y + tr[1]), place(y + h - br[1]), br[0], br[1], place(x + w - br[0]),
        place(x + bl[0]), bl[0], bl[1], place(y + h - bl[1]), place(y + tl[1]), tl[0], tl[1], place(x + tl[0]),
    )
}

/// A coordinate to a thousandth of a pixel.
fn place(v: f32) -> f32 {
    // Adding zero drops the sign of a negative one.
    if v.is_finite() { (v * 1000.0).round() / 1000.0 + 0.0 } else { 0.0 }
}

/// Where a picture of `natural` size lands in a `w`×`h` box: sized by `object-fit`, then placed by
/// `object-position`, whose percentages are of the space left over.
pub fn object_fit_rect(fit: ObjectFit, pos: &[Length; 2], natural: (f32, f32), w: f32, h: f32) -> [f32; 4] {
    let (nw, nh) = (natural.0.max(1.0), natural.1.max(1.0));
    let scaled = |k: f32| (nw * k, nh * k);
    let (dw, dh) = match fit {
        ObjectFit::Fill => (w, h),
        ObjectFit::Contain => scaled((w / nw).min(h / nh)),
        ObjectFit::Cover => scaled((w / nw).max(h / nh)),
        ObjectFit::None => scaled(1.0),
        ObjectFit::ScaleDown => scaled((w / nw).min(h / nh).min(1.0)),
    };
    [pos[0].resolve(w - dw).unwrap_or(0.0), pos[1].resolve(h - dh).unwrap_or(0.0), dw, dh]
}

/// The unit vector a linear gradient follows in a `w`×`h` box, y pointing down, and the length of
/// its line, which runs through the middle of the box.
pub fn linear_gradient_line(direction: LinearDirection, w: f32, h: f32) -> (f32, f32, f32) {
    let (dx, dy) = direction.resolve(w, h);
    (dx, dy, (w * dx).abs() + (h * dy).abs())
}

/// The angle of that line in radians, clockwise from the top.
pub fn linear_gradient_angle(direction: LinearDirection, w: f32, h: f32) -> f32 {
    match direction {
        LinearDirection::Angle(angle) => angle,
        LinearDirection::Corner { .. } => {
            let (dx, dy) = direction.resolve(w, h);
            dx.atan2(-dy)
        }
    }
}

/// What a gradient does between two of its stops.
struct Segment {
    start: f32,
    end: f32,
    from: Rgba,
    to: Rgba,
    space: Space,
    /// How far along the color is halfway, when that isn't in the middle.
    half: Option<f32>,
}

impl Segment {
    /// The color `k` of the way along.
    fn color(&self, k: f32) -> Rgba {
        let k = match self.half {
            Some(half) if half <= 0.0 => 1.0,
            Some(half) if half >= 1.0 => 0.0,
            Some(half) => k.powf(0.5f32.ln() / half.ln()),
            None => k,
        };
        self.space.mix(self.from, self.to, k)
    }

    /// The color at one end. Clear colors add nothing to a CSS gradient, so where the channels are
    /// mixed on their own a clear end takes the color that fades into it.
    fn edge(&self, last: bool, straight: bool) -> Rgba {
        let (own, other) = if last { (self.to, self.from) } else { (self.from, self.to) };
        if !straight || own.a > 0.0 || other.a <= 0.0 || self.end <= self.start {
            return own;
        }
        let near = if self.space == Space::Srgb { other } else { self.color(if last { 1.0 - 1e-4 } else { 1e-4 }) };
        Rgba { a: 0.0, ..near }
    }

    /// The change of color all at once that a halfway point at one of the ends makes.
    fn jump(&self) -> Option<(f32, bool)> {
        match self.half {
            Some(half) if half <= 0.0 => Some((self.start, true)),
            Some(half) if half >= 1.0 => Some((self.end, false)),
            _ => None,
        }
    }

    fn curved(&self) -> bool {
        self.jump().is_none() && self.end > self.start && self.from != self.to && (self.space != Space::Srgb || self.half.is_some())
    }

    /// How many straight pieces it takes to follow two colors of different opacity, when each
    /// channel is mixed on its own instead of weighed by its opacity.
    ///
    /// With `ρ = to.a / from.a` the second color's share is `ρt / (1 + (ρ - 1)t)`. `N` chords that
    /// are equal steps of `(1 + (ρ - 1)t)^-½` all miss it by the same `|√ρ - 1| / ((√ρ + 1) N²)`,
    /// the least any `N` can. So 23 are enough for every pair of colors.
    fn pieces(&self, straight: bool) -> usize {
        let (from, to) = (self.from, self.to);
        if !straight || self.jump().is_some() || self.end <= self.start || from.a <= 0.0 || to.a <= 0.0 || from.a == to.a {
            return 1;
        }
        let apart = (from.r - to.r).abs().max((from.g - to.g).abs()).max((from.b - to.b).abs());
        let root = (to.a / from.a).sqrt();
        (apart * (root - 1.0).abs() / (root + 1.0) / HALF_STEP).sqrt().ceil().max(1.0) as usize
    }

    fn bends(&self, straight: bool) -> bool {
        self.curved() || self.pieces(straight) > 1
    }

    /// The stops to add between the ends, at most `extra` of them: fractions of the segment and
    /// the color there.
    fn between(&self, straight: bool, extra: Option<usize>) -> Vec<(f32, Rgba)> {
        let mut out = Vec::new();
        if self.curved() {
            match extra {
                Some(extra) => out.extend((1..=extra).map(|k| k as f32 / (extra + 1) as f32).map(|k| (k, self.color(k)))),
                None => self.follow(straight, (0.0, self.edge(false, straight)), (1.0, self.edge(true, straight)), 14, &mut out),
            }
            return out;
        }
        let pieces = self.pieces(straight).min(extra.map_or(usize::MAX, |extra| extra + 1));
        let ratio = f64::from(self.to.a) / f64::from(self.from.a);
        let step = (1.0 - ratio.powf(-0.5)) / pieces as f64;
        out.extend((1..pieces).map(|k| {
            let k = (((1.0 - k as f64 * step).powi(-2) - 1.0) / (ratio - 1.0)) as f32;
            (k, self.color(k))
        }));
        out
    }

    /// Halves the way from `a` to `b` until mixing the stops looks like the gradient itself.
    fn follow(&self, straight: bool, a: (f32, Rgba), b: (f32, Rgba), depth: u8, out: &mut Vec<(f32, Rgba)>) {
        let part = |t: f32| a.0 + (b.0 - a.0) * t;
        let same = |t: f32| {
            let drawn = if straight { lerp(a.1, b.1, t) } else { a.1.mix(b.1, t, false) };
            let want = self.color(part(t));
            let seen = |c: Rgba| [c.r * c.a, c.g * c.a, c.b * c.a, c.a];
            seen(drawn).into_iter().zip(seen(want)).all(|(x, y)| (x - y).abs() < HALF_STEP)
        };
        if depth == 0 || [0.25, 0.5, 0.75].into_iter().all(same) {
            return;
        }
        let middle = (part(0.5), self.color(part(0.5)));
        self.follow(straight, a, middle, depth - 1, out);
        out.push(middle);
        self.follow(straight, middle, b, depth - 1, out);
    }
}

/// Each channel mixed on its own, as SVG 1.1 mixes stops.
fn lerp(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let mix = |x: f32, y: f32| x + (y - x) * t;
    Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: mix(a.a, b.a) }
}

/// Where a gradient's stops are along a line `line` points long: ones without a position spread
/// evenly between their neighbors, and none comes before the one ahead of it.
fn stop_positions(stops: &Stops, line: f32) -> Vec<f32> {
    let n = stops.list.len();
    let mut at: Vec<Option<f32>> = stops.list.iter().map(|s| s.at.as_ref().map(|at| at.resolve(line))).collect();
    if let Some(first) = at.first_mut() {
        first.get_or_insert(0.0);
    }
    if let Some(last) = at.last_mut() {
        last.get_or_insert(1.0);
    }
    let mut furthest = f32::NEG_INFINITY;
    for t in at.iter_mut().flatten() {
        furthest = furthest.max(*t);
        *t = furthest;
    }
    let mut placed = Vec::with_capacity(n);
    let mut before = (0, 0.0);
    for (i, t) in at.iter().enumerate() {
        let Some(t) = *t else { continue };
        let (from, start) = before;
        placed.extend((placed.len()..i).map(|k| start + (t - start) * (k - from) as f32 / (i - from) as f32));
        placed.push(t);
        before = (i, t);
    }
    placed
}

/// A gradient's stops at the fractions of its line they are authored at, which can lie outside 0
/// to 1, for a renderer that only mixes neighboring stops in sRGB. Stops are added where the
/// gradient mixes in another space or has an uneven halfway point.
///
/// `premult_subdivide` is for a renderer that mixes each channel on its own instead of weighing it
/// by its opacity, as SVG 1.1 does: colors that fade then get the stops that hide the difference.
///
/// `max_stops` bounds the stops this adds. A list already longer than that is returned whole.
/// Without a bound the result is within half an 8-bit step of the gradient CSS describes.
pub fn gradient_stops_exact(stops: &Stops, current: Rgba, line: f32, premult_subdivide: bool, max_stops: Option<usize>) -> Ramp {
    let at = stop_positions(stops, line);
    let colors: Vec<Rgba> = stops.list.iter().map(|s| s.color.resolve(current)).collect();
    if let ([at], [color]) = (at.as_slice(), colors.as_slice()) {
        return vec![(*at, *color)];
    }
    let segments: Vec<Segment> = at.windows(2).zip(colors.windows(2)).zip(&stops.list).map(|((at, colors), stop)| {
        let span = (at[1] - at[0]).max(f32::EPSILON);
        let half = stop.hint.as_ref().map(|hint| ((hint.resolve(line) - at[0]) / span).clamp(0.0, 1.0));
        Segment { start: at[0], end: at[1], from: colors[0], to: colors[1], space: stops.space, half }
    }).collect();
    let ramp = |extra: Option<usize>| {
        let mut out = Ramp::new();
        for segment in &segments {
            let start = (segment.start, segment.edge(false, premult_subdivide));
            // The segment before ended on this stop, unless the two fade it into different colors.
            if out.is_empty() || segment.end > segment.start && out.last() != Some(&start) {
                out.push(start);
            }
            out.extend(segment.jump().map(|(at, last)| (at, segment.edge(last, premult_subdivide))));
            out.extend(segment.between(premult_subdivide, extra).into_iter().map(|(k, color)| (segment.start + (segment.end - segment.start) * k, color)));
            out.push((segment.end, segment.edge(true, premult_subdivide)));
        }
        out
    };
    let Some(most) = max_stops else { return ramp(None) };
    let plain = ramp(Some(0));
    match segments.iter().filter(|segment| segment.bends(premult_subdivide)).count() {
        0 => plain,
        bends => match most.saturating_sub(plain.len()) / bends {
            0 => plain,
            extra => ramp(Some(extra)),
        },
    }
}

/// The part of a ramp from `lo` to `hi`: the stops inside it and the colors the ramp has at the two
/// edges, so a cut gradient keeps its slope. An infinite edge cuts nothing.
pub fn cut_stops(ramp: &[(f32, Rgba)], lo: f32, hi: f32) -> Ramp {
    let (Some(&first), Some(&last)) = (ramp.first(), ramp.last()) else { return Vec::new() };
    let between = |a: &(f32, Rgba), b: &(f32, Rgba), x: f32| a.1.mix(b.1, ((x - a.0) / (b.0 - a.0)).clamp(0.0, 1.0), false);
    // At a hard stop the first edge takes the color after it and the last edge the one before.
    let start = ramp.windows(2).find(|p| p[0].0 <= lo && lo < p[1].0).map(|p| (lo, between(&p[0], &p[1], lo)));
    let end = ramp.windows(2).rev().find(|p| p[0].0 < hi && hi <= p[1].0).map(|p| (hi, between(&p[0], &p[1], hi)));
    let inside = ramp.iter().copied().filter(|(x, _)| *x > lo && *x < hi);
    let out: Ramp = start.into_iter().chain(inside).chain(end).collect();
    match out.is_empty() {
        // The whole ramp lies to one side, and its nearest color fills the part.
        true if last.0 <= lo => vec![(lo, last.1)],
        true => vec![(hi, first.1)],
        false => out,
    }
}

/// A ramp for a renderer that takes no stops outside 0 to 1: cut at the ends of the line.
pub fn stops_within_line(ramp: Ramp) -> Ramp {
    let (Some(first), Some(last)) = (ramp.first(), ramp.last()) else { return ramp };
    if first.0 >= 0.0 && last.0 <= 1.0 {
        return ramp;
    }
    let lo = if first.0 < 0.0 { 0.0 } else { f32::NEG_INFINITY };
    let hi = if last.0 > 1.0 { 1.0 } else { f32::INFINITY };
    cut_stops(&ramp, lo, hi)
}

/// The same without cutting anything: the line grows to reach every stop instead. Returns where it
/// then starts and ends, as fractions of the line it was, and the ramp along it.
pub fn line_around_stops(ramp: &[(f32, Rgba)]) -> (f32, f32, Ramp) {
    let lo = ramp.first().map_or(0.0, |first| first.0.min(0.0));
    let hi = ramp.last().map_or(1.0, |last| last.0.max(1.0));
    (lo, hi, ramp.iter().map(|&(at, color)| ((at - lo) / (hi - lo), color)).collect())
}

/// The standard deviation of a `box-shadow`'s blur.
pub fn box_shadow_sigma(blur: f32) -> f32 {
    blur / 2.0
}

/// The standard deviation of a `text-shadow`'s blur.
pub fn text_shadow_sigma(blur: f32) -> f32 {
    blur / 2.0
}

/// The standard deviation of `filter: blur()`, which its length already is.
pub fn filter_blur_sigma(blur: f32) -> f32 {
    blur
}

/// The standard deviation of `filter: drop-shadow()`, which its third length already is.
pub fn drop_shadow_sigma(blur: f32) -> f32 {
    blur
}

/// The dash and the gap Chrome starts from for a border `width` wide, before it fits a whole number
/// of them on the line. `None` for a style without gaps. Chrome measures the width in device
/// pixels to choose between the two kinds of dashes; this is what it draws at a scale of 1.
pub fn dash_lengths(width: f32, style: BorderStyle) -> Option<[f32; 2]> {
    let width = width.max(1.0);
    match style {
        BorderStyle::Dashed if width >= 3.0 => Some([width * 2.0, width]),
        BorderStyle::Dashed => Some([width * 3.0, width * 2.0]),
        BorderStyle::Dotted => Some([width; 2]),
        _ => None,
    }
}

/// How Chrome dashes a line `length` long and `width` wide, which starts and ends on a dash: the
/// dash, the gap, and how many dashes. The gap stretches or shrinks to fit, with whichever number
/// of dashes changes it less. `None` is a line without gaps.
pub fn chrome_dash_pattern(length: f32, width: f32, style: BorderStyle) -> Option<(f32, f32, usize)> {
    let [dash, gap] = dash_lengths(width, style)?;
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    let shortest = dash * 2.0 + gap;
    if style == BorderStyle::Dashed && length <= shortest {
        // Two dashes at most, and none that would touch.
        let k = length / shortest;
        return (length > dash * 2.0).then_some((dash * k, gap * k, 2));
    }
    let fewer = ((length + gap) / (dash + gap)).floor().max(1.0);
    let fitted = |count: f32| (length - count * dash) / (count - 1.0);
    let (wide, narrow) = (fitted(fewer), fitted(fewer + 1.0));
    if fewer < 2.0 && narrow <= 0.0 {
        return Some((dash, 0.0, 1));
    }
    if fewer >= 2.0 && (narrow <= 0.0 || (wide - gap).abs() < (narrow - gap).abs()) {
        Some((dash, wide, fewer as usize))
    } else {
        Some((dash, narrow, fewer as usize + 1))
    }
}
