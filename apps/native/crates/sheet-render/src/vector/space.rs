//! Positions and transforms of an export, worked out in `f64` and written as `f32`.

use sheet_css::length::Length;
use sheet_css::style::ComputedStyle;

use super::xml::{Element, num, nums};
use crate::css_geom::{Radii, fit_radii, rounded_rect_path};
use crate::paint::BoxTransform;

/// `[a, b, c, d, e, f]`, mapping `(x, y)` to `(a x + c y + e, b x + d y + f)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Affine(pub [f64; 6]);

impl Affine {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn translate(x: f64, y: f64) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, x, y])
    }

    /// This transform with `inner` applied before it.
    pub fn after(self, inner: Self) -> Self {
        let (m, n) = (self.0, inner.0);
        Self([
            m[0] * n[0] + m[2] * n[1],
            m[1] * n[0] + m[3] * n[1],
            m[0] * n[2] + m[2] * n[3],
            m[1] * n[2] + m[3] * n[3],
            m[0] * n[4] + m[2] * n[5] + m[4],
            m[1] * n[4] + m[3] * n[5] + m[5],
        ])
    }

    /// `matrix` applied about `pivot`.
    pub fn about(matrix: [f64; 6], [x, y]: [f64; 2]) -> Self {
        Self::translate(x, y).after(Self(matrix)).after(Self::translate(-x, -y))
    }

    /// The transform a box at `rect` draws through, in the space `rect` is in.
    pub fn of(rect: [f32; 4], s: &ComputedStyle) -> Self {
        if s.transforms().is_empty() {
            return Self::IDENTITY;
        }
        let [x, y, w, h] = rect;
        let origin = s.transform_origin();
        // Worked out here, as the pivot of a large box takes more digits than an `f32` has.
        let pivot = |start: f32, side: f32, at: &Length| f64::from(start) + match at {
            Length::Calc { px, pct } => f64::from(*px) + f64::from(*pct) / 100.0 * f64::from(side),
            Length::Math(math) => f64::from(math.resolve(side)),
            _ => f64::from(side) * 0.5,
        };
        Self::about(BoxTransform::new(rect, s).matrix.map(f64::from), [pivot(x, w, &origin[0]), pivot(y, h, &origin[1])])
    }

    pub fn point(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.0;
        [a * x + c * y + e, b * x + d * y + f]
    }

    /// The transform that undoes this one, unless it flattens everything.
    pub fn inverse(self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let area = a * d - b * c;
        (area.abs() > 1e-12).then(|| Self([d / area, -b / area, -c / area, a / area, (c * f - d * e) / area, (b * e - a * f) / area]))
    }

    /// What it scales by, if that is the same in every direction.
    pub fn even_scale(self) -> Option<f64> {
        let [a, b, c, d, ..] = self.0;
        let area = (a * d - b * c).abs();
        let uneven = (a * a + b * b - c * c - d * d).abs().max((a * c + b * d).abs());
        (area > 0.0 && uneven <= area * 1e-5).then(|| area.sqrt())
    }

    /// Whether level and upright lines stay level or upright.
    pub fn is_square(self) -> bool {
        let [a, b, c, d, ..] = self.0.map(f64::abs);
        let most = a.max(b).max(c).max(d) * 1e-6;
        b <= most && c <= most || a <= most && d <= most
    }

    /// How far something `x` and `y` across reaches once transformed.
    fn reach(self, x: f64, y: f64) -> [f64; 2] {
        let [a, b, c, d, ..] = self.0;
        [a.abs() * x + c.abs() * y, b.abs() * x + d.abs() * y]
    }

    /// The value of a `transform` attribute, or `None` when it would change nothing.
    pub fn written(self) -> Option<String> {
        const NOTHING: f64 = 1e-6;
        let [a, b, c, d, e, f] = self.0;
        let still = |v: f64| v.abs() < NOTHING;
        if still(a - 1.0) && still(b) && still(c) && still(d - 1.0) {
            return (!still(e) || !still(f)).then(|| format!("translate({} {})", num(e as f32), num(f as f32)));
        }
        Some(format!("matrix({})", nums(&self.0.map(|v| v as f32))))
    }
}

/// What something covers: its left, top, right and bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds(pub [f64; 4]);

impl Bounds {
    /// `rect` seen through `m`, or `None` for one without an area.
    pub fn of([x, y, w, h]: [f32; 4], m: Affine) -> Option<Self> {
        if !(w > 0.0 && h > 0.0 && [x, y, w, h].iter().all(|v| v.is_finite())) {
            return None;
        }
        let [x, y, w, h] = [x, y, w, h].map(f64::from);
        Self::around([[x, y], [x + w, y], [x, y + h], [x + w, y + h]].map(|p| m.point(p)))
    }

    pub fn around(points: impl IntoIterator<Item = [f64; 2]>) -> Option<Self> {
        points.into_iter().map(|[x, y]| Self([x, y, x, y])).reduce(Self::and)
    }

    pub fn and(self, other: Self) -> Self {
        let ([a, b, c, d], [e, f, g, h]) = (self.0, other.0);
        Self([a.min(e), b.min(f), c.max(g), d.max(h)])
    }

    pub fn within(self, other: Self) -> Option<Self> {
        let ([a, b, c, d], [e, f, g, h]) = (self.0, other.0);
        let cut = [a.max(e), b.max(f), c.min(g), d.min(h)];
        (cut[2] > cut[0] && cut[3] > cut[1]).then_some(Self(cut))
    }

    /// Grown by `pad` on every side and moved by `shift`, both measured before `m`.
    pub fn spread(self, pad: f64, [dx, dy]: [f64; 2], m: Affine) -> Self {
        let [x, y] = m.reach(pad, pad);
        let [a, b, c, d, ..] = m.0;
        let (dx, dy) = (a * dx + c * dy, b * dx + d * dy);
        let [left, top, right, bottom] = self.0;
        Self([left - x + dx, top - y + dy, right + x + dx, bottom + y + dy])
    }

    /// These with each edge that `ink` goes past moved out by whole pixels, so that everything
    /// inside stays where it is on the pixels.
    pub fn grown_to(self, ink: Self) -> Self {
        // Less than this is only rounding.
        const NEAR: f64 = 1e-3;
        let past = |by: f64| (by - NEAR).max(0.0).ceil();
        let ([a, b, c, d], [e, f, g, h]) = (self.0, ink.0);
        Self([a - past(a - e), b - past(b - f), c + past(g - c), d + past(h - d)])
    }

    /// As `x`, `y`, a width and a height.
    pub fn rect(self) -> [f32; 4] {
        let [left, top, right, bottom] = self.0;
        [left, top, right - left, bottom - top].map(|v| v as f32)
    }

    /// As `x`, `y`, a width and a height, rounded outwards to whole pixels.
    pub fn whole(self) -> [f32; 4] {
        let [left, top, right, bottom] = self.0;
        let (left, top) = (left.floor(), top.floor());
        [left as f32, top as f32, (right.ceil() - left) as f32, (bottom.ceil() - top) as f32]
    }
}

/// The larger of two bounds that may not be there.
pub(crate) fn union(a: Option<Bounds>, b: Option<Bounds>) -> Option<Bounds> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.and(b)),
        (a, b) => a.or(b),
    }
}

/// A box with `radii`: a `rect` while its corners are all alike, else a path.
pub(crate) fn shape(rect: [f32; 4], radii: Radii) -> Element {
    let [x, y, w, h] = rect;
    let radii = fit_radii(radii, w, h);
    if radii.iter().any(|r| *r != radii[0]) {
        return Element::new("path").with("d", rounded_rect_path(rect, radii));
    }
    let [rx, ry] = radii[0];
    let mut e = Element::new("rect").with("x", x).with("y", y).with("width", w).with("height", h);
    if rx > 0.0 && ry > 0.0 {
        e = e.with("rx", rx).with("ry", ry);
    }
    e
}

/// What is between two shapes, as one path to fill by the even-odd rule.
pub(crate) fn between(outer: ([f32; 4], Radii), inner: ([f32; 4], Radii)) -> Element {
    let mut d = rounded_rect_path(outer.0, outer.1);
    let [_, _, w, h] = inner.0;
    if w > 0.0 && h > 0.0 {
        d.push_str(&rounded_rect_path(inner.0, inner.1));
    }
    Element::new("path").with("d", d).with("fill-rule", "evenodd")
}
