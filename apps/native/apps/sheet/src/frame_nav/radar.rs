//! Frames as blocks where they stand on the page. The whole map is one shape, so a page of a
//! thousand frames is still a single element.

use rune::Color;
use rune::Shape;

use super::index::Frame;
use crate::theme::Theme;

/// The preview's map: this many units across and down, drawn a tenth smaller.
pub(super) const UNITS: [f32; 2] = [96., 60.];
pub(super) const SIZE: [f32; 2] = [87., 54.];
const INSET: f32 = 6.;

/// Fits page rectangles into a box, centred.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Map {
    k: f32,
    dx: f32,
    dy: f32,
}

impl Map {
    pub fn new(rects: impl Iterator<Item = [f32; 4]>, [w, h]: [f32; 2]) -> Option<Self> {
        let mut edges = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for [x, y, rw, rh] in rects {
            if !(rw > 0. && rh > 0. && x.is_finite() && y.is_finite() && rw.is_finite() && rh.is_finite()) { continue; }
            edges = [edges[0].min(x), edges[1].min(y), edges[2].max(x + rw), edges[3].max(y + rh)];
        }
        let [x, y, right, bottom] = edges;
        let (bw, bh) = (right - x, bottom - y);
        if !(bw > 0. && bh > 0. && bw.is_finite() && bh.is_finite()) { return None; }
        let k = ((w - 2. * INSET) / bw).min((h - 2. * INSET) / bh);
        Some(Self { k, dx: (w - bw * k) * 0.5 - x * k, dy: (h - bh * k) * 0.5 - y * k })
    }

    pub fn rect(&self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        [x * self.k + self.dx, y * self.k + self.dy, w * self.k, h * self.k]
    }
}

/// What to draw on a map besides its frames.
#[derive(Default)]
pub(super) struct Marks<'a> {
    /// The part of the page on the canvas.
    pub viewport: Option<[f32; 4]>,
    pub hot: Option<&'a str>,
    /// Frames an agent is working in.
    pub agents: &'a [String],
}

pub(super) fn map(t: &Theme, frames: &[Frame], size: [f32; 2], marks: &Marks<'_>) -> Shape {
    let shape = Shape::with_capacity(frames.len() + 8).view_box(size[0], size[1]);
    let drawn = frames.iter().map(|f| f.rect);
    let Some(map) = Map::new(drawn.chain(marks.viewport), size) else { return shape };
    let mut shape = shape;
    let mut cues = Vec::new();
    for frame in frames {
        let [x, y, w, h] = map.rect(frame.rect);
        if frame.rect[2] <= 0. || frame.rect[3] <= 0. { continue; }
        // Neighbours stay apart however far out this is.
        let gap = 1.15_f32.min(0.05 * w);
        let hot = marks.hot == Some(frame.id.as_str());
        let fill = if hot { t.selection } else { t.muted_fg.alpha(0.31) };
        shape = shape.rounded_rect(
            [x + gap * 0.5, y + gap * 0.5, (w - gap).max(0.5), (h - gap).max(0.5)], 1_f32.min(0.09 * h), fill,
        );
        let agent = marks.agents.contains(&frame.id);
        if agent || frame.comments > 0 {
            let radius = (if agent { 2.3_f32 } else { 1.75 }).min((0.3 * h).max(1.));
            cues.push(([x + w - 1., y + 1.], radius, if agent { t.component } else { t.selection }));
        }
    }
    for ([x, y], r, color) in cues {
        shape = dot(shape, [x, y], r + 0.35, t.float);
        shape = dot(shape, [x, y], r - 0.35, color);
    }
    if let Some(viewport) = marks.viewport {
        let [x, y, w, h] = map.rect(viewport);
        let (w, h) = (w.max(1.), h.max(1.));
        shape = shape.rounded_rect([x, y, w, h], 1., t.selection.alpha(0.10))
            .stroke_with(vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]], true, 1.25, rune::LineCap::Round, t.selection);
    }
    shape
}

fn dot(shape: Shape, [x, y]: [f32; 2], r: f32, color: Color) -> Shape {
    shape.rounded_rect([x - r, y - r, 2. * r, 2. * r], r, color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_centres_whatever_is_on_the_page_at_any_position() {
        let page = [[-4000., -200., 390., 844.], [1200., 900., 1440., 900.]];
        let map = Map::new(page.into_iter(), UNITS).expect("bounds");
        for rect in page {
            let [x, y, w, h] = map.rect(rect);
            assert!(x >= 6. - 0.01 && y >= 6. - 0.01 && x + w <= 90.01 && y + h <= 54.01, "{x} {y} {w} {h}");
        }
        let [left, ..] = map.rect(page[0]);
        let [x, _, w, _] = map.rect(page[1]);
        assert!((left - 6.).abs() < 0.01 && (x + w - 90.).abs() < 0.01, "the wide axis fills the map");
    }

    #[test]
    fn empty_and_broken_bounds_draw_nothing() {
        assert_eq!(Map::new([].into_iter(), UNITS), None);
        assert_eq!(Map::new([[0., 0., 0., 0.], [f32::NAN, 0., 10., 10.]].into_iter(), UNITS), None);
        assert!(map(&Theme::of(false), &[], UNITS, &Marks::default()).is_empty());
    }
}
