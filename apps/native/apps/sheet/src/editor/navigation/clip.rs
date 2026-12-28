//! Marquee visibility in the frame's local coordinates, before its CSS transform.

use sheet_css::{ComputedStyle, paint::BoxArea};
use sheet_render::{css_geom::{Radii, area_shape, fit_radii}, paint::BoxTransform};
use std::borrow::Cow;

type Point = [f32; 2];

pub(super) struct Clip {
    rect: [f32; 4],
    radii: Radii,
}

impl Clip {
    pub(super) fn new(frame: &sheet_layout::LaidBox, style: &ComputedStyle) -> Self {
        let (rect, radii) = area_shape(BoxArea::Padding, frame.rect, style, frame.padding);
        Self { rect, radii: fit_radii(radii, rect[2], rect[3]) }
    }

    pub(super) fn intersects(&self, rect: [f32; 4], style: &ComputedStyle) -> bool {
        let [x, y, w, h] = self.rect;
        let [l, t, width, height] = rect;
        if w <= 0. || h <= 0. || width <= 0. || height <= 0. { return false; }
        let mut points = [[l, t], [l + width, t], [l + width, t + height], [l, t + height]];
        if !style.transforms().is_empty() {
            // Project forwards. A large layer scaled down to a few pixels can
            // still be visible even when its transform is too small to invert.
            let transform = BoxTransform::new(rect, style);
            points = points.map(|p| transform.project(p));
            let [a, b, _, d] = points;
            if (b[0] - a[0]) * (d[1] - a[1]) == (b[1] - a[1]) * (d[0] - a[0]) { return false; }
        }

        // Clip each crossing edge to the padding box. Wholly enclosed layers
        // stay on the stack, and touching a side alone has no visible area.
        let mut polygon = Cow::Borrowed(points.as_slice());
        for (axis, limit, sign) in [(0, x, 1.), (0, x + w, -1.), (1, y, 1.), (1, y + h, -1.)] {
            let distance = |p: Point| (p[axis] - limit) * sign;
            if polygon.iter().all(|&p| distance(p) <= 0.) { return false; }
            if polygon.iter().all(|&p| distance(p) >= 0.) { continue; }
            let mut clipped = Vec::with_capacity(polygon.len() + 1);
            for (a, b) in edges(&polygon) {
                let (da, db) = (distance(a), distance(b));
                if da >= 0. { clipped.push(a); }
                if (da < 0. && db > 0.) || (da > 0. && db < 0.) {
                    let mut p = a;
                    p[axis] = limit;
                    p[1 - axis] += (b[1 - axis] - a[1 - axis]) * (da / (da - db));
                    clipped.push(p);
                }
            }
            polygon = Cow::Owned(clipped);
        }

        // The clipped polygon is connected. Only a single rounded corner
        // can hide all of it. Check the edges too: a strip can cross the arc
        // with every vertex outside.
        let corners = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        corners.into_iter().zip(self.radii).all(|([cx, cy], [rx, ry])| {
            if rx <= 0. || ry <= 0. { return true; }
            let unit = |[u, v]: Point| [1. - (u - cx).abs() / rx, 1. - (v - cy).abs() / ry];
            edges(&polygon).any(|(a, b)| {
                let [ax, ay] = unit(a);
                if ax < 0. || ay < 0. { return true; }
                let [bx, by] = unit(b);
                let (dx, dy) = (bx - ax, by - ay);
                let len2 = dx * dx + dy * dy;
                let t = if len2 > 0. { (-(ax * dx + ay * dy) / len2).clamp(0., 1.) } else { 0. };
                (ax + t * dx).hypot(ay + t * dy) < 1.
            })
        })
    }
}

fn edges(points: &[Point]) -> impl Iterator<Item = (Point, Point)> {
    points.iter().copied().zip(points.iter().copied().cycle().skip(1))
}
