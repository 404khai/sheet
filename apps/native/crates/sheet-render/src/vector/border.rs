//! Borders and outlines. A line of one width around plain corners is a stroke, which design tools
//! read as one; the rest are filled shapes, cut the way CSS cuts them.

use sheet_css::Rgba;
use sheet_css::style::{Border, BorderStyle};

use super::fill::{Paint, painted, stroked};
use super::space::{between, shape};
use super::xml::{Element, num, nums};
use crate::css_geom::{Radii, chrome_dash_pattern, dash_lengths, fit_radii, inner_radii, inset};
use crate::paint::{effect, moved_path};

/// A border drawn as a stroke along the middle of its line.
pub(super) struct Stroke {
    pub color: Rgba,
    width: f32,
    rect: [f32; 4],
    radii: Radii,
    round: bool,
}

/// The four sides when they are one line: the same style, color and width all around.
fn even(sides: &[Border; 4]) -> Option<Border> {
    let first = sides[0];
    (first.used_width() > 0.0 && first.color.is_visible() && sides.iter().all(|side| *side == first)).then_some(first)
}

/// Whether sides of different colors or styles meet at a corner.
pub(super) fn seams(sides: &[Border; 4]) -> bool {
    let mut drawn = sides.iter().filter(|side| side.used_width() > 0.0);
    drawn.next().is_some_and(|first| drawn.any(|side| side.color != first.color || side.style != first.style))
}

impl Stroke {
    /// The stroke that draws exactly this border, if one does. A stroke rounds its inner edge as
    /// CSS does only around circular corners no tighter than half its width.
    pub fn of(sides: &[Border; 4], rect: [f32; 4], radii: &Radii) -> Option<Self> {
        let line = even(sides).filter(|line| line.style == BorderStyle::Solid)?;
        let half = line.width / 2.0;
        let sharp = |r: f32| r <= 0.0;
        let tight = |r: f32| !sharp(r) && (r - half).abs() < 1e-3;
        let circular = radii.iter().all(|[x, y]| (x - y).abs() < 1e-3);
        let corners = radii.map(|[x, _]| x);
        let round = corners.iter().any(|r| tight(*r));
        // A join is round or pointed for all four corners alike.
        let fits = corners.iter().all(|r| tight(*r) || !round && (sharp(*r) || *r > half));
        (circular && fits && line.width <= rect[2].min(rect[3])).then(|| Self {
            color: line.color,
            width: line.width,
            rect: inset(rect, [half; 4]),
            radii: inner_radii(*radii, [half; 4]),
            round,
        })
    }

    pub fn opaque(&self) -> bool {
        self.color.a >= 0.999
    }

    /// The border, over `fill` when it hides where that ends.
    pub fn draw(&self, fill: Option<&Paint>) -> Element {
        let e = painted(shape(self.rect, self.radii), fill);
        let e = stroked(e, self.color, self.width);
        if self.round { e.with("stroke-linejoin", "round") } else { e }
    }
}

/// Everything a border draws, over a box at `rect`. An outline is a border of a larger box.
pub(super) fn border(sides: &[Border; 4], rect: [f32; 4], radii: &Radii) -> Vec<Element> {
    if let Some(stroke) = Stroke::of(sides, rect, radii) {
        return vec![stroke.draw(None)];
    }
    let widths = sides.map(|side| side.used_width());
    let Some(first) = sides.iter().find(|side| side.used_width() > 0.0) else { return Vec::new() };
    if seams(sides) {
        return apart(sides, rect, radii);
    }
    if !first.color.is_visible() {
        return Vec::new();
    }
    let ink = Paint::Color(first.color);
    match first.style {
        BorderStyle::Solid => vec![painted(ring(rect, radii, widths), Some(&ink))],
        BorderStyle::Double if even(sides).is_some() => {
            // Two lines, each a third of the width in whole pixels.
            let line = (first.width / 3.0).ceil();
            let gap = first.width - line;
            if gap < line {
                return vec![painted(ring(rect, radii, widths), Some(&ink))];
            }
            let inner = (inset(rect, [gap; 4]), inner_radii(*radii, [gap; 4]));
            vec![painted(ring(rect, radii, [line; 4]), Some(&ink)), painted(ring(inner.0, &inner.1, [line; 4]), Some(&ink))]
        }
        BorderStyle::Dashed | BorderStyle::Dotted if even(sides).is_some() && *radii != [[0.0; 2]; 4] => {
            around(first, rect, radii).map_or_else(|| apart(sides, rect, radii), |line| vec![line])
        }
        _ => apart(sides, rect, radii),
    }
}

fn ring(rect: [f32; 4], radii: &Radii, widths: [f32; 4]) -> Element {
    between((rect, *radii), (inset(rect, widths), inner_radii(*radii, widths)))
}

/// Whether a dotted line is drawn with round dots: thinner ones are square.
fn dots(line: &Border) -> bool {
    line.style == BorderStyle::Dotted && line.width > 3.0
}

/// A dashed or dotted line that goes once around the box from the end of its top left corner, in a
/// whole number of steps, as the canvas draws one. `None` for corners the canvas dashes by side.
fn around(line: &Border, rect: [f32; 4], radii: &Radii) -> Option<Element> {
    let [on, off] = dash_lengths(line.width, line.style)?;
    let half = line.width / 2.0;
    let radii = crate::css_geom::plain_corners(&fit_radii(*radii, rect[2], rect[3]), rect[2], rect[3])?;
    let [x, y, w, h] = inset(rect, [half; 4]);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let [tl, tr, br, bl] = radii.map(|r| (r - half).max(0.0));
    let length = 2.0 * (w + h) - (2.0 - std::f32::consts::FRAC_PI_2) * (tl + tr + br + bl);
    let steps = (length / (on + off) + 0.5).floor().max(1.0);
    let step = length / steps;
    let on = on * step / (on + off);
    // A round dot is a dash without length, in the middle of the square one it stands for.
    let (dash, gap, shift) = if dots(line) { (0.0, step, on / 2.0) } else { (on, step - on, 0.0) };
    // Not closed, or the end of the last step could round into another dash that joins the first.
    let arc = |r: f32, to: [f32; 2]| if r > 0.0 { format!("A{r} {r} 0 0 1 {}", nums(&to)) } else { String::new() };
    let d = format!(
        "M{}H{}{}V{}{}H{}{}V{}{}",
        nums(&[x + tl, y]), num(x + w - tr), arc(tr, [x + w, y + tr]), num(y + h - br), arc(br, [x + w - br, y + h]),
        num(x + bl), arc(bl, [x, y + h - bl]), num(y + tl), arc(tl, [x + tl, y]),
    );
    let mut e = stroked(painted(Element::new("path").with("d", d), None), line.color, line.width).with("stroke-dasharray", nums(&[dash, gap]));
    if shift != 0.0 {
        e = e.with("stroke-dashoffset", -shift);
    }
    Some(if dots(line) { e.with("stroke-linecap", "round") } else { e })
}

/// The sides one by one, each up to the diagonal it shares with the next.
fn apart(sides: &[Border; 4], rect: [f32; 4], radii: &Radii) -> Vec<Element> {
    let [x, y, w, h] = rect;
    let rounded = radii.iter().flatten().any(|r| *r > 0.0);
    // Sides of one color are drawn together, so a see-through one is no darker where two meet.
    let mut inks: Vec<Rgba> = Vec::new();
    for side in sides.iter().filter(|side| side.used_width() > 0.0 && side.color.is_visible()) {
        if !inks.contains(&side.color) {
            inks.push(side.color);
        }
    }
    let mut out = Vec::new();
    for ink in inks {
        let own = std::array::from_fn(|i| if sides[i].color == ink { sides[i] } else { Border { color: Rgba::TRANSPARENT, ..sides[i] } });
        let solid = own.iter().all(|side: &Border| !side.color.is_visible() || side.used_width() <= 0.0 || side.style == BorderStyle::Solid);
        if rounded && solid {
            let d: String = (0..4).filter(|&i| own[i].used_width() > 0.0 && own[i].color.is_visible()).map(|i| side_arc(i, &own, radii, rect)).collect();
            out.push(painted(Element::new("path").with("d", d), Some(&Paint::Color(ink))));
            continue;
        }
        let dashed = |side: &Border| !rounded && dash_lengths(side.width, side.style).is_some();
        let mut parts = lines(&own, rect, dashed);
        let filled = own.map(|side| if dashed(&side) { Border { color: Rgba::TRANSPARENT, ..side } } else { side });
        parts.extend(effect::side_paths(&filled, radii, w, h).into_iter().map(|(_, d)| Element::new("path").with("d", moved_path(&d, [x, y]))));
        let opaque = Paint::Color(Rgba { a: 1.0, ..ink });
        let parts: Vec<Element> = parts.into_iter().map(|part| match part.get("stroke") {
            Some(_) => part,
            None => painted(part, Some(&opaque)),
        }).collect();
        match parts.len() {
            0 => {}
            // Faded as one, so that they don't show through each other where they cross.
            _ if ink.a < 1.0 => out.extend(Element::new("g").with("opacity", ink.a).children(parts).flattened()),
            _ => out.extend(parts),
        }
    }
    out
}

/// The dashed and dotted sides of a square border as strokes, each from its own corner to the next
/// and beginning and ending on a dash.
fn lines(sides: &[Border; 4], [x, y, w, h]: [f32; 4], dashed: impl Fn(&Border) -> bool) -> Vec<Element> {
    let mut out: Vec<(Element, String)> = Vec::new();
    for (i, side) in sides.iter().enumerate().filter(|(_, side)| side.used_width() > 0.0 && side.color.is_visible() && dashed(side)) {
        let half = side.width / 2.0;
        // Clockwise: the top from the left, the right from the top, and so on.
        let (from, along, length) = [
            ([x, y + half], [1.0, 0.0], w), ([x + w - half, y], [0.0, 1.0], h),
            ([x + w, y + h - half], [-1.0, 0.0], w), ([x + half, y + h], [0.0, -1.0], h),
        ][i];
        let at = |distance: f32| nums(&[from[0] + along[0] * distance, from[1] + along[1] * distance]);
        let mut e = stroked(painted(Element::new("path"), None), Rgba { a: 1.0, ..side.color }, side.width);
        let mut ends = [0.0, length];
        if let Some((dash, gap, count)) = chrome_dash_pattern(length, side.width, side.style) {
            if dots(side) {
                // Past the last dot, but short of where another one would be.
                ends = [half, half + (count as f32 - 0.75) * (dash + gap)];
                e = e.with("stroke-dasharray", nums(&[0.0, dash + gap])).with("stroke-linecap", "round");
            } else if count > 1 {
                e = e.with("stroke-dasharray", nums(&[dash, gap]));
            } else {
                ends = [0.0, dash];
            }
        }
        let d = format!("M{}L{}", at(ends[0]), at(ends[1]));
        match out.iter_mut().find(|(like, _)| *like == e) {
            Some((_, all)) => all.push_str(&d),
            None => out.push((e, d)),
        }
    }
    out.into_iter().map(|(e, d)| e.with("d", d)).collect()
}

/// Side `i` of a solid rounded border, from the middle of one corner to the middle of the next.
fn side_arc(i: usize, sides: &[Border; 4], radii: &Radii, [x, y, w, h]: [f32; 4]) -> String {
    let widths = sides.map(|side| side.used_width());
    let width = widths[i];
    let length = if i.is_multiple_of(2) { w } else { h };
    // The corners it runs between, going right or down, and the sides it meets there.
    let ([from, to], [before, after]) = [([0, 1], [3, 1]), ([1, 2], [0, 2]), ([3, 2], [3, 1]), ([0, 3], [0, 2])][i];
    let place = |[along, depth]: [f32; 2]| match i {
        0 => [x + along, y + depth],
        1 => [x + w - depth, y + along],
        2 => [x + along, y + h - depth],
        _ => [x + depth, y + along],
    };
    // A radius along the side and one across it.
    let turned = |[a, b]: [f32; 2]| if i.is_multiple_of(2) { [a, b] } else { [b, a] };
    let middle = 1.0 - std::f32::consts::FRAC_1_SQRT_2;
    // The middle of a corner and where the side turns straight, on the outer and the inner edge.
    let corner = |radii: [f32; 2], next: f32| {
        let outer = turned(radii);
        let inner = [outer[0] - next, outer[1] - width];
        let inner = if inner[0] > 0.0 && inner[1] > 0.0 { inner } else { [0.0; 2] };
        (
            (outer, [outer[0] * middle, outer[1] * middle], [outer[0], 0.0]),
            (inner, [next + inner[0] * middle, width + inner[1] * middle], [next + inner[0], width]),
        )
    };
    let flip = |[along, depth]: [f32; 2]| [length - along, depth];
    // The first two sides turn clockwise as they are followed, and the other two the other way.
    let sweep = |turn: bool| u8::from(turn == (i == 0 || i == 1));
    let arc = |radii: [f32; 2], to: [f32; 2], turn: bool| {
        let r = turned(radii);
        if r[0] > 0.0 && r[1] > 0.0 { format!("A{} 0 0 {} {}", nums(&r), sweep(turn), nums(&place(to))) } else { format!("L{}", nums(&place(to))) }
    };
    let ((outer, a, b), (inner, g, f)) = corner(radii[from], widths[before]);
    let ((outer_to, d, c), (inner_to, e, k)) = corner(radii[to], widths[after]);
    let (c, d, e, k) = (flip(c), flip(d), flip(e), flip(k));
    let to = |p: [f32; 2]| format!("L{}", nums(&place(p)));
    [
        format!("M{}", nums(&place(a))), arc(outer, b, true), to(c), arc(outer_to, d, true),
        to(e), arc(inner_to, k, false), to(f), arc(inner, g, false), "Z".to_owned(),
    ].concat()
}
