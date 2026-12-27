//! What layers cover once everything about them is drawn: shadows, outlines, letters that hang out
//! of their line, and all the transforms around them.

use rune::Path;
use sheet_css::paint::{BoxArea, FilterOp};
use sheet_css::style::{Border, ComputedStyle, Overflow};
use sheet_layout::{Content, LaidBox};

pub(crate) use super::space::union;
use super::media::{Declared, Steady, placed, said, steadied};
use super::space::{Affine, Bounds};
use super::text::Placed;
use crate::capture::Scene;
use crate::css_geom::{area_box, box_shadow_sigma, content_insets, drop_shadow_sigma, filter_blur_sigma, inset, object_fit_rect, padding_box, text_shadow_sigma};
use crate::paint::{effect, has_layers, own_fill, picture, shape_d, svg_length, svg_paths, svg_view, transform_svg_path};

pub(crate) struct Ink<'a> {
    scene: &'a Scene,
    declared: &'a Declared,
    /// Pixels to a point where it is drawn.
    ratio: f32,
    /// The box each box is in.
    parents: Vec<Option<usize>>,
}

/// Whether what sticks out of a box is cut off.
pub(super) fn clips(s: &ComputedStyle) -> bool {
    s.overflow_x != Overflow::Visible || s.overflow_y != Overflow::Visible
}

/// Whether a box is drawn at all.
pub(super) fn shows(s: &ComputedStyle) -> bool {
    s.visible && s.opacity > 0.001
}

pub(super) fn sides(s: &ComputedStyle) -> [Border; 4] {
    [s.border.top, s.border.right, s.border.bottom, s.border.left]
}

/// How far a blur reaches. Past three deviations nothing of it shows.
fn blurred(sigma: f32) -> f64 {
    f64::from(super::effects::reach(sigma))
}

/// Where the text of a form control is.
pub(super) fn field(run: &sheet_layout::TextRun, s: &ComputedStyle, [x, y, w, h]: [f32; 4], padding: [f32; 4]) -> [f32; 4] {
    let [top, right, _, left] = content_insets(s, padding);
    let line = run.base.line_height;
    let top = if run.wrap { top } else { ((h - line) / 2.0).max(0.0) };
    [x + left, y + top, (w - left - right).max(0.0), line]
}

/// Curves come as short lines, and a corner that sticks out by less than this part of the width of its
/// line is only where two of those meet.
const SMOOTH: f64 = 0.005;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cap {
    Butt,
    Round,
    Square,
}

/// An SVG basic shape as path data, resolving percentage geometry against `view` per SVG 1.1 §7.10.
fn shape_d_in(tag: &str, view: [f32; 2], attrs: &sheet_model::Props) -> Option<String> {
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

/// Splits one subpath into its painted dash runs (`None` when too many dashes to enumerate safely).
fn dash_runs(points: &[[f64; 2]], closed: bool, dash: &[f64], offset: f64) -> Option<Vec<(Vec<[f64; 2]>, bool)>> {
    const MAX_DASHES: f64 = 10_000.0;
    let period: f64 = dash.iter().sum();
    if dash.is_empty() || period <= 0.0 {
        return Some(vec![(points.to_vec(), closed)]);
    }
    let edges = || points.iter().zip(points.iter().skip(1).chain(points.first().filter(|_| closed))).map(|(&a, &b)| (a, b, (b[0] - a[0]).hypot(b[1] - a[1])));
    let total: f64 = edges().map(|(.., l)| l).sum();
    let count = total / period * dash.len() as f64;
    if !count.is_finite() || count > MAX_DASHES {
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
    let mut pieces: Vec<Vec<[f64; 2]>> = Vec::new();
    for (a, b, len) in edges() {
        if len <= 0.0 {
            continue;
        }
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
        if closed && starts_on {
            if pieces.is_empty() {
                return Some(vec![(points.to_vec(), true)]);
            }
            last.extend(pieces.remove(0).into_iter().skip(1));
        }
        pieces.push(last);
    }
    Some(pieces.into_iter().map(|p| (p, false)).collect())
}

/// Unit directions where a circle reaches its extrema under affine transform `m`.
fn arc_extrema(m: Affine) -> Vec<[f64; 2]> {
    let [a, b, c, d, ..] = m.0;
    let mut dirs = Vec::with_capacity(4);
    let lx = a.hypot(c);
    if lx > 0.0 {
        dirs.push([a / lx, c / lx]);
        dirs.push([-a / lx, -c / lx]);
    }
    let ly = b.hypot(d);
    if ly > 0.0 {
        dirs.push([b / ly, d / ly]);
        dirs.push([-b / ly, -d / ly]);
    }
    dirs
}

/// Exact stroke hull points in pen space (covered at radius 0 under `m`), bounding segments,
/// miter/bevel/round joins, and butt/round/square caps without full-disk over-padding.
fn stroke_hull(mut points: Vec<[f64; 2]>, closed: bool, half: f64, limit: Option<f64>, round_join: bool, cap: Cap, m: Affine) -> Vec<[f64; 2]> {
    points.dedup();
    if closed && points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    let n = points.len();
    let mut exact = Vec::new();
    if n == 0 {
        return exact;
    }
    let dirs = arc_extrema(m);
    if n == 1 {
        let p = points[0];
        match cap {
            Cap::Round => exact.extend(dirs.iter().map(|&u| [p[0] + u[0] * half, p[1] + u[1] * half])),
            Cap::Square => exact.extend([[p[0] - half, p[1] - half], [p[0] + half, p[1] + half]]),
            Cap::Butt => {}
        }
        return exact;
    }
    let toward = |a: [f64; 2], b: [f64; 2]| {
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let length = x.hypot(y);
        (length > 0.0).then(|| [x / length, y / length])
    };
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let Some([tx, ty]) = toward(a, b) else { continue };
        let [nx, ny] = [-ty * half, tx * half];
        exact.extend([[a[0] + nx, a[1] + ny], [a[0] - nx, a[1] - ny], [b[0] + nx, b[1] + ny], [b[0] - nx, b[1] - ny]]);
    }
    for i in (0..n).filter(|&i| closed || i > 0 && i + 1 < n) {
        let p = points[i];
        let (Some(into), Some(from)) = (toward(points[(i + n - 1) % n], p), toward(p, points[(i + 1) % n])) else { continue };
        if round_join {
            // Only the outer join arc (from incoming outer normal to outgoing outer normal) is painted.
            let cross = into[0] * from[1] - into[1] * from[0];
            if cross.abs() > 1e-9 {
                let s = cross.signum();
                let n1 = [s * into[1], -s * into[0]];
                let n2 = [s * from[1], -s * from[0]];
                for &u in &dirs {
                    if (n1[0] * u[1] - n1[1] * u[0]) * s >= -1e-9 && (u[0] * n2[1] - u[1] * n2[0]) * s >= -1e-9 {
                        exact.push([p[0] + u[0] * half, p[1] + u[1] * half]);
                    }
                }
            } else if into[0] * from[0] + into[1] * from[1] < 0.0 {
                for &u in &dirs {
                    if u[0] * into[0] + u[1] * into[1] >= -1e-9 {
                        exact.push([p[0] + u[0] * half, p[1] + u[1] * half]);
                    }
                }
            }
            continue;
        }
        let Some(limit) = limit else { continue };
        let sharp = ((1.0 + into[0] * from[0] + into[1] * from[1]) / 2.0).max(0.0).sqrt();
        if let Some(away) = toward(from, into).filter(|_| sharp * limit >= 1.0 && sharp * (1.0 + SMOOTH) < 1.0) {
            exact.push([p[0] + away[0] * half / sharp, p[1] + away[1] * half / sharp]);
        }
    }
    if !closed {
        match cap {
            Cap::Butt => {}
            Cap::Round => {
                for (end, before) in [(points[0], points[1]), (points[n - 1], points[n - 2])] {
                    let Some(t) = toward(before, end) else { continue };
                    for &u in &dirs {
                        if u[0] * t[0] + u[1] * t[1] >= -1e-9 {
                            exact.push([end[0] + u[0] * half, end[1] + u[1] * half]);
                        }
                    }
                }
            }
            Cap::Square => {
                for (end, before) in [(points[0], points[1]), (points[n - 1], points[n - 2])] {
                    let Some([x, y]) = toward(before, end) else { continue };
                    exact.extend([1.0, -1.0].map(|side| [end[0] + (x - y * side) * half, end[1] + (y + x * side) * half]));
                }
            }
        }
    }
    exact
}

impl<'a> Ink<'a> {
    pub fn new(scene: &'a Scene, declared: &'a Declared, ratio: f32) -> Self {
        let mut parents = vec![None; scene.layout.boxes.len()];
        for (i, b) in scene.layout.boxes.iter().enumerate() {
            for &child in &b.children {
                parents[child] = Some(i);
            }
        }
        Self { scene, declared, ratio, parents }
    }

    /// The boxes around box `i`, the nearest first.
    pub fn around(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.parents[i], |&at| self.parents[at])
    }

    fn style(&self, i: usize) -> Option<&'a ComputedStyle> {
        let b = &self.scene.layout.boxes[i];
        (!b.anonymous).then(|| &*self.scene.styled.nodes[b.styled].style)
    }

    /// The part of the page that shows layer `i`: its box, grown by whole pixels where it draws
    /// past an edge. `None` when nothing of it shows.
    pub fn region(&self, i: usize) -> Option<Bounds> {
        let around: Vec<usize> = self.around(i).collect();
        if around.iter().chain([&i]).filter_map(|&at| self.style(at)).any(|s| !shows(s)) {
            return None;
        }
        let place = |m: Affine, at: usize| self.style(at).map_or(m, |s| m.after(Affine::of(self.scene.layout.boxes[at].rect, s)));
        let mut outer = Affine::IDENTITY;
        let mut spaces = Vec::new();
        for &at in around.iter().rev() {
            outer = place(outer, at);
            spaces.push((at, outer));
        }
        let own = Bounds::of(self.scene.layout.boxes[i].rect, place(outer, i));
        let ink = self.drawn(i, outer);
        let mut all = match (own, ink) {
            (Some(own), Some(ink)) => own.grown_to(ink),
            (own, ink) => own.or(ink.map(|ink| { let [x, y, w, h] = ink.whole().map(f64::from); Bounds([x, y, x + w, y + h]) }))?,
        };
        for &(at, m) in spaces.iter().rev() {
            let Some(s) = self.style(at) else { continue };
            if clips(s) {
                all = all.within(Bounds::of(padding_box(self.scene.layout.boxes[at].rect, s), m)?)?;
            }
            all = self.changed(at, m, all, false)?;
        }
        Some(all)
    }

    /// Everything box `i` draws, seen through `m`.
    pub fn drawn(&self, i: usize, m: Affine) -> Option<Bounds> {
        let Some(s) = self.style(i) else { return self.inside(i, m) };
        if !shows(s) {
            return None;
        }
        let m = m.after(Affine::of(self.scene.layout.boxes[i].rect, s));
        self.changed(i, m, self.inside(i, m)?, true)
    }

    /// What the filters, clip and mask of box `i` make of `ink`. Only what the box draws itself
    /// casts its `drop-shadow()`s.
    fn changed(&self, i: usize, m: Affine, mut ink: Bounds, casts: bool) -> Option<Bounds> {
        let b = &self.scene.layout.boxes[i];
        let Some(fx) = self.style(i).and_then(|s| s.effects.as_deref()) else { return Some(ink) };
        for op in &fx.filter {
            match *op {
                FilterOp::Blur(blur) => ink = ink.spread(blurred(filter_blur_sigma(blur)), [0.0; 2], m),
                FilterOp::DropShadow(shadow) if casts => {
                    ink = ink.and(ink.spread(blurred(drop_shadow_sigma(shadow.blur)), [shadow.x, shadow.y].map(f64::from), m));
                }
                _ => {}
            }
        }
        let [x, y, w, h] = b.rect;
        if let Some(clip) = &fx.clip {
            let (d, _) = effect::clip_path(clip, w, h);
            let [cx, cy, cw, ch] = Path::from_svg(&d).bounds()?;
            ink = ink.within(Bounds::of([x + cx, y + cy, cw, ch], m)?)?;
        }
        if !fx.mask_images.is_empty() {
            ink = ink.within(Bounds::of(b.rect, m)?)?;
        }
        Some(ink)
    }

    /// What box `i` draws before its own transform and effects.
    pub fn inside(&self, i: usize, m: Affine) -> Option<Bounds> {
        let b = &self.scene.layout.boxes[i];
        let children = || b.children.iter().map(|&child| self.drawn(child, m)).fold(None, union);
        let node = &self.scene.styled.nodes[b.styled];
        if let Content::Text(run) = &b.content {
            return self.text(run, b.rect, &node.style, m);
        }
        let Some(s) = self.style(i) else { return children() };
        let fx = s.effects.as_deref();
        let painted = own_fill(s, b.padding).is_some() || has_layers(s, b.padding)
            || sides(s).iter().any(|side| side.used_width() > 0.0 && side.color.is_visible())
            || s.shadows().iter().any(|shadow| shadow.inset && shadow.color.resolve(s.color).is_visible());
        let mut all = Bounds::of(b.rect, m).filter(|_| painted);
        for shadow in s.shadows().iter().filter(|shadow| !shadow.inset && shadow.color.resolve(s.color).is_visible()) {
            let [x, y, w, h] = inset(b.rect, [-shadow.spread; 4]);
            let own = Bounds::of([x + shadow.x, y + shadow.y, w, h], m);
            all = union(all, own.map(|own| own.spread(blurred(box_shadow_sigma(shadow.blur)), [0.0; 2], m)));
        }
        if let Some(fx) = fx.filter(|fx| fx.outline.used_width() > 0.0 && fx.outline.color.is_visible()) {
            all = union(all, Bounds::of(inset(b.rect, [-(fx.outline.width + fx.outline_offset); 4]), m));
        }
        let media = node.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE) || node.attributes.contains_key(sheet_model::three::ATTRIBUTE);
        let own = match &b.content {
            Content::Svg => union(Bounds::of(b.rect, m), self.shapes(b, m)),
            Content::Image { src } => {
                let within = area_box(BoxArea::Content, b.rect, s, b.padding);
                let natural = self.scene.images.get(src).map(|(_, natural)| natural);
                let [x, y, w, h] = natural.map_or([0.0, 0.0, within[2], within[3]], |natural| object_fit_rect(s.object_fit, &s.object_position, natural, within[2], within[3]));
                Bounds::of(super::fill::overlap([within[0] + x, within[1] + y, w, h], within), m)
            }
            Content::Field(run) => Placed::of(run, &self.scene.styled, field(run, s, b.rect, b.padding), self.ratio).and_then(|placed| placed.ink(m)),
            Content::Box | Content::Text(_) => None,
        };
        let content = union(union(own, children()), Bounds::of(b.rect, m).filter(|_| media));
        let content = if clips(s) { content.and_then(|content| content.within(Bounds::of(padding_box(b.rect, s), m)?)) } else { content };
        union(all, content)
    }

    fn text(&self, run: &sheet_layout::TextRun, rect: [f32; 4], s: &ComputedStyle, m: Affine) -> Option<Bounds> {
        let placed = Placed::of(run, &self.scene.styled, rect, self.ratio)?;
        let mut all = placed.ink(m)?;
        let mut shadows = s.text_shadows().iter().filter(|shadow| shadow.color.resolve(run.base.color).is_visible()).peekable();
        if shadows.peek().is_some() && let Some(casts) = placed.casts(m) {
            all = shadows.fold(all, |all, shadow| all.and(casts.spread(blurred(text_shadow_sigma(shadow.blur)), [shadow.x, shadow.y].map(f64::from), m)));
        }
        Some(all)
    }

    /// What the shapes of the inline SVG in box `b` cover, for one that doesn't cut them off at its
    /// box. Their lines are as wide as in the file.
    fn shapes(&self, b: &LaidBox, m: Affine) -> Option<Bounds> {
        let styled = &self.scene.styled;
        let [x, y, w, h] = b.rect;
        if w <= 0.0 || h <= 0.0 || picture::is_rich(styled, b) {
            return None;
        }
        let m = m.after(Affine::translate(x.into(), y.into()));
        let (view, fit) = svg_view(&styled.nodes[b.styled].attributes, w, h);
        let fit = Affine(fit.map(f64::from));
        let mut all: Option<Bounds> = None;
        svg_paths(styled, b.styled, &mut |path| {
            let Some(&at) = styled.by_id.get(path.id) else { return };
            let node = &styled.nodes[at];
            let Some(d) = node.tag().and_then(|tag| shape_d_in(tag, view, &node.attributes)) else { return };
            // The shape and all that is around it in the SVG, the nearest first.
            let around: Vec<usize> = std::iter::successors(Some(at), |&i| styled.nodes[i].parent.filter(|_| i != b.styled)).collect();
            let said = |at: usize, name: &str| said(styled, self.declared, at, name);
            let inherited = |name: &str| around.iter().find_map(|&i| said(i, name).filter(|v| !v.is_empty() && *v != "inherit" && !v.starts_with("var(")));
            // Shares are of the diagonal of the view.
            let diag = f64::from(view[0]).hypot(f64::from(view[1])) / std::f64::consts::SQRT_2;
            let length = |raw: &str| -> Option<f64> {
                let raw = raw.trim();
                if let Some(pct) = raw.strip_suffix('%') {
                    pct.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(|p| p * diag / 100.0)
                } else {
                    svg_length(raw).map(f64::from)
                }
            };
            // The closest width that is one, as a reader of the file finds it.
            let width = around.iter().find_map(|&i| said(i, "stroke-width").and_then(length)).unwrap_or(1.0);
            let lined = path.stroke.is_some() && width > 0.0;
            if path.fill.is_none() && !lined {
                return;
            }
            let place = around.iter().rev().skip(1).try_fold(fit, |place, &i| placed(&styled.nodes[i], place, view));
            let to_box = place.unwrap_or_else(|| fit.after(Affine(path.matrix.map(f64::from))));
            // Curves are cut into lines that are right to a part of a unit, so in units a lot smaller
            // than a pixel.
            let [across, down] = [[to_box.0[0], to_box.0[1]], [to_box.0[2], to_box.0[3]]].map(|[x, y]| x.hypot(y));
            let fine = Some((across.max(down) * 16.0) as f32).filter(|fine| fine.is_normal()).unwrap_or(1.0);
            let line = Path::from_svg(&transform_svg_path(&d, [fine, 0.0, 0.0, fine, 0.0, 0.0]));
            let own = |p: &[f32; 2]| p.map(|v| f64::from(v) / f64::from(fine));
            let subpaths: Vec<(Vec<[f64; 2]>, bool)> = line.subpaths.iter()
                .map(|s| (s.points.iter().filter(|p| p.iter().all(|v| v.is_finite())).map(own).collect(), s.closed)).collect();
            let mut cover = |points: &[[f64; 2]], wide: f64, m: Affine| {
                let [a, b, c, d, ..] = m.0;
                let (x, y) = (a.hypot(c) * wide, b.hypot(d) * wide);
                all = points.iter().map(|&p| m.point(p)).map(|[px, py]| Some(Bounds([px - x, py - y, px + x, py + y]))).fold(all, union);
            };
            let shown = m.after(to_box);
            subpaths.iter().for_each(|(points, _)| cover(points, 0.0, shown));
            if !lined {
                return;
            }
            let join = inherited("stroke-linejoin");
            let round_join = join == Some("round");
            let pointed = !matches!(join, Some("round" | "bevel"));
            let limit = pointed.then(|| inherited("stroke-miterlimit").and_then(svg_length).map_or(4.0, f64::from));
            let cap = match inherited("stroke-linecap") {
                Some("round") => Cap::Round,
                Some("square") => Cap::Square,
                _ => Cap::Butt,
            };
            let mut raw_dash: Vec<f64> = inherited("stroke-dasharray")
                .filter(|v| !v.eq_ignore_ascii_case("none") && !v.split(',').any(|p| p.trim().is_empty()))
                .and_then(|v| v.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).map(length).collect::<Option<Vec<_>>>())
                .filter(|d| !d.is_empty() && d.iter().all(|v| v.is_finite() && *v >= 0.0))
                .unwrap_or_default();
            if raw_dash.len() % 2 == 1 {
                raw_dash.extend_from_within(..);
            }
            let raw_offset = inherited("stroke-dashoffset").and_then(length).unwrap_or(0.0);
            let steady = said(at, "vector-effect") == Some("non-scaling-stroke");
            // Where the file has no way to keep a line as wide, the line may scale after all.
            let boxed = ["clip-path", "mask", "filter"].iter().any(|name| said(at, name).is_some());
            let scales = !steady || matches!(steadied(styled, at, place, false, boxed), Steady::Never);
            let half = width / 2.0;
            // A pen draws in pixels of the box or in the units of the shape.
            for (is_steady, to_pen, m) in [steady.then_some((true, to_box, m)), scales.then_some((false, Affine::IDENTITY, shown))].into_iter().flatten() {
                let mapped: Vec<(Vec<[f64; 2]>, bool)> = subpaths.iter().map(|(pts, closed)| (pts.iter().map(|&p| to_pen.point(p)).collect(), *closed)).collect();
                let declared_len = node.attributes.get("pathLength").and_then(|v| v.trim().parse::<f64>().ok()).filter(|&l| l.is_finite() && l > 0.0);
                let unit = if !is_steady && let Some(declared) = declared_len {
                    let total: f64 = mapped.iter().flat_map(|(pts, closed)| {
                        pts.iter().zip(pts.iter().skip(1).chain(pts.first().filter(|_| *closed))).map(|(&a, &b)| (b[0] - a[0]).hypot(b[1] - a[1]))
                    }).sum();
                    if total > 0.0 { total / declared } else { 1.0 }
                } else {
                    1.0
                };
                let dash: Vec<f64> = raw_dash.iter().map(|&v| v * unit).collect();
                let offset = raw_offset * unit;
                for (points, closed) in mapped {
                    match dash_runs(&points, closed, &dash, offset) {
                        Some(runs) => {
                            for (run, run_closed) in runs {
                                cover(&stroke_hull(run, run_closed, half, limit, round_join, cap, m), 0.0, m);
                            }
                        }
                        None => {
                            // Too many dashes to enumerate: conservatively pad vertices for any dash cap.
                            let pad = if cap == Cap::Square { half * std::f64::consts::SQRT_2 } else { half };
                            cover(&points, pad, m);
                            cover(&stroke_hull(points, closed, half, limit, round_join, cap, m), 0.0, m);
                        }
                    }
                }
            }
        });
        all
    }
}
