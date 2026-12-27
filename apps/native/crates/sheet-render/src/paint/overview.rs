//! A far-out view of a flat page can contain hundreds of thousands of
//! rectangles. Only the editor uses these batches. Selection, hit testing,
//! exports and the document still see the individual layers.

use super::*;

struct Solid {
    rect: [f32; 4],
    radii: [f32; 4],
    ink: sheet_css::Rgba,
}

impl Paint<'_> {
    /// Combine consecutive plain fills in paint order, keeping placement
    /// relative to the parent. Return the number of siblings consumed.
    /// Stop at anything that needs its own wrapper or backdrop.
    pub fn overview_batch(
        &self, roots: &[usize], parent: [f32; 2], lod: f32, visible: usize, pinned: impl Fn(usize) -> bool,
    ) -> Option<(usize, El)> {
        let mut fills = Vec::new();
        let (mut left, mut top) = (f32::INFINITY, f32::INFINITY);
        let (mut right, mut bottom) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        // Larger runs keep rows of tiny fills together when a grid wraps.
        let run = if lod < 0.01 { 4096 } else { 1024 };
        for &i in roots.iter().take(run) {
            let b = &self.layout.boxes[i];
            let node = &self.styled.nodes[b.styled];
            let s = &node.style;
            let [x, y, w, h] = b.rect;
            if !b.children.is_empty() || b.anonymous || !matches!(b.content, Content::Box)
                || !s.visible || s.opacity != 1. || s.effects.is_some() || !s.background_color.is_visible()
                || border_widths(s) != [0.; 4] || w <= 0. || h <= 0. || pinned(i)
                || node.attributes.contains_key(sheet_model::frames::DEVICE_ATTRIBUTE)
                || node.attributes.contains_key(sheet_model::three::ATTRIBUTE)
                || node.node_id().is_none_or(|id| self.media.frame(id).is_some())
            {
                break;
            }
            let ink = s.background_color;
            // The individual LOD painter adds a thin outline to dark screens.
            if w.min(h) * lod >= 12. && ink.a > 0.95 && color(ink).luminance() < 0.025 { break; }
            let Some(radii) = plain_corners(&corners_elliptical(s, w, h), w, h) else { break };
            fills.push(Solid { rect: b.rect, radii, ink });
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + w);
            bottom = bottom.max(y + h);
        }
        let count = fills.len();
        if count < 2 { return None; }
        let (w, h) = (right - left, bottom - top);
        if w <= 0. || h <= 0. || !w.is_finite() || !h.is_finite() { return None; }
        let layer = el().absolute(left - parent[0], top - parent[1]).size(w, h);
        if lod < 0.01 && let Some(pixels) = tiny_fills(&fills, [left, top, w, h], visible) {
            return Some((count, layer.pixels_fit(&pixels, rune::SurfaceFit::Fill)));
        }
        let mut shape = Shape::with_capacity(count).view_box(w, h);
        for Solid { rect: [x, y, width, height], radii, ink } in fills {
            shape = shape.rounded_rect_corners([x - left, y - top, width, height], radii, color(ink));
        }
        Some((count, layer.shape(shape)))
    }
}

/// Below 1% zoom, sample dense runs of tiny opaque boxes at up to twice the
/// overview scale. Each fill draws at most 8 × 8 pixels, so even overlapping
/// stacks have bounded cost. Sparse and translucent runs stay vector.
fn tiny_fills(fills: &[Solid], [left, top, w, h]: [f32; 4], visible: usize) -> Option<rune::Pixels> {
    if fills.len() < 64 { return None; }
    // A proportional share of at most 16 MiB of RGBA for the whole overview.
    let budget = (4 * 1024 * 1024 / visible.max(fills.len())).min(16) * fills.len();
    let budget = budget as f32;
    let mut width = (w * crate::OVERVIEW_ZOOM * 2.).ceil();
    let mut height = (h * crate::OVERVIEW_ZOOM * 2.).ceil();
    if width.max(height) > 4096. || width * height > budget {
        // A million visible fills have only four pixels each. Reduce the
        // sampling rate before falling back to individual vector primitives.
        let scale = (budget / (w * h)).sqrt().min(4096. / w.max(h));
        width = (w * scale).floor();
        height = (h * scale).floor();
        if width.min(height) < 1. || width * height > budget { return None; }
    }
    let (sx, sy) = (width / w, height / h);
    if !fills.iter().all(|f| f.radii == [0.; 4] && f.ink.a == 1.
        && (1.0..=8.0).contains(&(f.rect[2] * sx)) && (1.0..=8.0).contains(&(f.rect[3] * sy)))
    {
        return None;
    }
    let (cols, rows) = (width as usize, height as usize);
    let mut pixels = vec![0; cols * rows * 4];
    let col = |x: f32| (((x - left) * sx).round() as usize).min(cols);
    let row = |y: f32| (((y - top) * sy).round() as usize).min(rows);
    for Solid { rect: [x, y, rw, rh], ink, .. } in fills {
        let rgba = [ink.r, ink.g, ink.b, ink.a].map(|v| (v * 255.).round() as u8);
        for j in row(*y)..row(y + rh) {
            for i in col(*x)..col(x + rw) {
                let at = (j * cols + i) * 4;
                pixels[at..at + 4].copy_from_slice(&rgba);
            }
        }
    }
    Some(rune::Pixels::from_rgba(cols as u32, rows as u32, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_css::Rgba;

    #[test]
    fn tiny_fills_preserve_gaps_and_paint_order_and_respect_the_pixel_budget() {
        let mut fills: Vec<_> = (0..64).map(|i| Solid {
            rect: [64. + 192. * (i % 8) as f32, -128. + 192. * (i / 8) as f32, 128., 128.],
            radii: [0.; 4], ink: Rgba::rgb8(255, 0, 0),
        }).collect();
        fills.push(Solid { rect: fills[0].rect, radii: [0.; 4], ink: Rgba::rgb8(0, 0, 255) });
        let bounds = [64., -128., 1472., 1472.];
        let image = tiny_fills(&fills, bounds, 1024).expect("dense overview");
        assert_eq!(image.size(), (23, 23));
        assert_eq!(&image.rgba()[..16], &[0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 0, 0, 255, 0, 0, 255]);
        let smaller = tiny_fills(&fills, bounds, 1_000_000).expect("sample within a smaller share");
        assert_eq!(smaller.size(), (16, 16));
        assert!(smaller.rgba().len() <= 4 * 4 * fills.len());
        assert!(tiny_fills(&fills, [64., -128., 10_000., 1472.], 1_000_000).is_none());
        fills[0].ink.a = 0.5;
        assert!(tiny_fills(&fills, bounds, 1024).is_none());
    }
}
