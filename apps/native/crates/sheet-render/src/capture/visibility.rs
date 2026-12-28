use sheet_css::paint::FilterOp;
use sheet_css::style::Overflow;

use super::{BoxTransform, Scene};
use crate::css_geom::{drop_shadow_sigma, filter_blur_sigma, padding_box};

type Rect = [f32; 4];

pub(super) fn intersection([x, y, w, h]: Rect, [l, t, a, b]: Rect) -> Option<Rect> {
    let (left, top) = (x.max(l), y.max(t));
    let (width, height) = ((x + w).min(l + a) - left, (y + h).min(t + b) - top);
    (width > 0. && height > 0.).then_some([left, top, width, height])
}

fn clip(areas: &mut Vec<Rect>, bounds: Rect) {
    areas.retain_mut(|area| {
        let Some(part) = intersection(*area, bounds) else { return false };
        *area = part;
        true
    });
}

fn spread([x, y, w, h]: Rect, dx: f32, dy: f32, sigma: f32) -> Rect {
    let reach = (3. * sigma).ceil();
    [x + dx - reach, y + dy - reach, w + 2. * reach, h + 2. * reach]
}

fn shadow(areas: &mut Vec<Rect>, dx: f32, dy: f32, sigma: f32) {
    // Keep a detached shadow separate so the gap doesn't count as visible.
    // Bound growth for chains of shadows by enclosing later copies in pairs.
    for i in 0..areas.len() {
        let copy = spread(areas[i], dx, dy, sigma);
        if areas.len() < 32 {
            areas.push(copy);
        } else {
            let [x, y, w, h] = areas[i];
            let [l, t, a, b] = copy;
            let (left, top) = (x.min(l), y.min(t));
            areas[i] = [left, top, (x + w).max(l + a) - left, (y + h).max(t + b) - top];
        }
    }
}

impl Scene {
    /// Follow just this layer's contribution through the same clips, filters
    /// and transforms as its pixels. Ancestor bounds also include siblings.
    pub(crate) fn shows_layer(&self, styled: usize, rect: Rect, casts: impl Fn(usize) -> bool) -> bool {
        if rect[2] <= 0. || rect[3] <= 0. { return false; }
        let mut areas = vec![rect];
        for i in std::iter::successors(Some(styled), |&i| self.styled.nodes[i].parent) {
            let node = &self.styled.nodes[i];
            let Some(&slot) = node.node_id().and_then(|id| self.layout.by_node.get(id)) else { continue };
            let s = &node.style;
            if (i == styled && !s.visible) || s.opacity <= 0.001 { return false; }
            let bounds = self.layout.boxes[slot].rect;
            if i != styled && (s.overflow_x != Overflow::Visible || s.overflow_y != Overflow::Visible) {
                clip(&mut areas, padding_box(bounds, s));
                if areas.is_empty() { return false; }
            }
            if let Some(fx) = &s.effects {
                for op in &fx.filter {
                    match *op {
                        FilterOp::Blur(blur) => {
                            for area in &mut areas {
                                *area = spread(*area, 0., 0., filter_blur_sigma(blur));
                            }
                        }
                        FilterOp::DropShadow(sh) if casts(slot) && sh.color.resolve(s.color).is_visible() => {
                            shadow(&mut areas, sh.x, sh.y, drop_shadow_sigma(sh.blur));
                        }
                        _ => {}
                    }
                }
                if let Some(path) = &fx.clip {
                    let [x, y, w, h] = bounds;
                    let (d, _) = crate::paint::effect::clip_path(path, w, h);
                    let Some([l, t, a, b]) = rune::Path::from_svg(&d).bounds() else { return false };
                    clip(&mut areas, [x + l, y + t, a, b]);
                }
                if !fx.mask_images.is_empty() { clip(&mut areas, bounds); }
                if areas.is_empty() { return false; }
            }
            if !s.transforms().is_empty() {
                let transform = BoxTransform::new(bounds, s);
                for area in &mut areas { *area = transform.bounds(*area); }
            }
            if self.screen == Some(slot) {
                return areas.iter().any(|&area| intersection(self.region, area).is_some());
            }
        }
        self.screen.is_none() && areas.iter().any(|&area| intersection(self.region, area).is_some())
    }
}
