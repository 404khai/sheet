//! A marquee only selects a layer if some part survives every ancestor's overflow clip.

use super::Editor;
use sheet_css::{ComputedStyle, paint::BoxArea};
use sheet_render::{css_geom::{Radii, area_shape}, paint::BoxTransform};
use std::borrow::Cow;

type Point = [f32; 2];

struct Clip {
    rect: [f32; 4],
    radii: Radii,
    // Apply just the transforms below this clip, as the painter clips before transforming.
    depth: usize,
}

pub(super) struct Marquee {
    /// Left, top, right and bottom in page coordinates.
    bounds: [f32; 4],
    transforms: Vec<BoxTransform>,
    areas: Vec<Clip>,
}

impl Marquee {
    /// All candidate siblings share the same clip chain.
    pub(super) fn new(ed: &Editor, parent: usize, bounds: [f32; 4]) -> Self {
        let mut marquee = Self { bounds, transforms: Vec::new(), areas: Vec::new() };
        for i in std::iter::successors(Some(parent), |&i| ed.styled.nodes[i].parent) {
            let node = &ed.styled.nodes[i];
            let Some(&j) = node.node_id().and_then(|id| ed.layout.by_node.get(id)) else { continue };
            let b = &ed.layout.boxes[j];
            if b.anonymous { continue; }
            if crate::frame_cache::clips(&node.style) {
                // area_shape already resolves the outer radii and subtracts the borders.
                // The canvas uses those inner radii directly, even for asymmetric borders.
                let (rect, radii) = area_shape(BoxArea::Padding, b.rect, &node.style, b.padding);
                marquee.areas.push(Clip { rect, radii, depth: marquee.transforms.len() });
            }
            if !node.style.transforms().is_empty() {
                marquee.transforms.push(BoxTransform::new(b.rect, &node.style));
            }
        }
        marquee
    }

    fn local(&self, clip: &Clip, point: Point) -> Point {
        self.transforms[..clip.depth].iter().fold(point, |p, transform| transform.project(p))
    }

    /// The entire transformed box must be enclosed and some of it must be visible.
    pub(super) fn selects(&self, rect: [f32; 4], style: &ComputedStyle) -> bool {
        let [l, t, width, height] = rect;
        if width <= 0. || height <= 0. { return false; }
        let mut points = [[l, t], [l + width, t], [l + width, t + height], [l, t + height]];
        if !style.transforms().is_empty() {
            // Forward projection keeps tiny but visible scales that cannot be inverted.
            let transform = BoxTransform::new(rect, style);
            points = points.map(|p| transform.project(p));
        }

        // A diagonal line has a nonempty bounding box. Check the actual
        // projected area even on open pages and under transformed ancestors.
        let projected = self.transforms.iter().fold(points, |quad, transform| quad.map(|p| transform.project(p)));
        let [a, b, _, d] = projected;
        if (b[0] - a[0]) * (d[1] - a[1]) == (b[1] - a[1]) * (d[0] - a[0]) { return false; }
        let [left, top, right, bottom] = self.bounds;
        if !projected.iter().all(|&[x, y]| x >= left && x <= right && y >= top && y <= bottom) { return false; }
        if self.areas.is_empty() { return true; }

        // Keep one polygon in the parent's space. Evaluate each cut in the
        // corresponding ancestor's space, so disjoint visible pieces never count.
        let mut polygon = Cow::Borrowed(points.as_slice());
        for clip in &self.areas {
            let [x, y, w, h] = clip.rect;
            if w <= 0. || h <= 0. { return false; }
            for (axis, limit, sign) in [(0, x, 1.), (0, x + w, -1.), (1, y, 1.), (1, y + h, -1.)] {
                if !cut(&mut polygon, |p| (self.local(clip, p)[axis] - limit) * sign) { return false; }
            }
        }

        // A point inside every rounded clip proves visibility. Otherwise cut
        // along the offending ellipse's tangent, which retains every possible
        // visible point. Bound refinement for tangencies at float precision.
        'search: for _ in 0..64 {
            let center = [0, 1].map(|i| polygon.iter().map(|p| p[i]).sum::<f32>() / polygon.len() as f32);
            for clip in &self.areas {
                let [x, y, w, h] = clip.rect;
                let corners = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
                for ([cx, cy], [rx, ry]) in corners.into_iter().zip(clip.radii) {
                    if rx <= 0. || ry <= 0. { continue; }
                    // Scale the corner to a unit circle, positive towards the outside.
                    let unit = |p| {
                        let [u, v] = self.local(clip, p);
                        [1. - (u - cx).abs() / rx, 1. - (v - cy).abs() / ry]
                    };
                    let [a, b] = unit(center);
                    if a <= 0. || b <= 0. { continue; }
                    let length = a.hypot(b);
                    if length < 1. { continue; }
                    if !cut(&mut polygon, |p| {
                        let [u, v] = unit(p);
                        length - a * u - b * v
                    }) { return false; }
                    continue 'search;
                }
            }
            return true;
        }
        false
    }
}

/// Keep the positive side of a line. Touching it alone has no visible area.
fn cut(polygon: &mut Cow<'_, [Point]>, distance: impl Fn(Point) -> f32) -> bool {
    if polygon.iter().all(|&p| distance(p) <= 0.) { return false; }
    if polygon.iter().all(|&p| distance(p) >= 0.) { return true; }
    let mut clipped = Vec::with_capacity(polygon.len() + 1);
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        let (da, db) = (distance(a), distance(b));
        if da >= 0. { clipped.push(a); }
        if (da < 0. && db > 0.) || (da > 0. && db < 0.) {
            let t = da / (da - db);
            clipped.push([0, 1].map(|i| a[i] + (b[i] - a[i]) * t));
        }
    }
    *polygon = Cow::Owned(clipped);
    true
}
