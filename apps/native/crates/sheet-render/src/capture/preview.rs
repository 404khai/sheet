use std::sync::Arc;

use sheet_css::{paint::Image, style::Overflow};
use sheet_layout::Content;
use sheet_model::Document;

use super::{BoxTransform, CaptureError, CaptureOptions, Captured, MAX_SIDE, Scene, draw_observed, scene};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewOptions {
    scale: f32,
    max_pixels: Option<u32>,
    region: Option<[f32; 4]>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SkippedImage {
    pub node_id: String,
    pub reason: &'static str,
}

#[derive(Debug)]
pub struct Preview {
    pub image: Captured,
    pub scale: f32,
    pub region: [f32; 4],
    pub skipped_images: Vec<SkippedImage>,
}

/// Apply the root-local crop and output scale after layout, just before rasterization.
pub fn preview(doc: Arc<Document>, opts: &CaptureOptions<'_>, request: PreviewOptions) -> Result<Preview, CaptureError> {
    let mut scene = scene(doc, opts)?;
    let [left, top, w, h] = scene.region;
    let (region, scale) = request.fit(w, h, opts.pixel_ratio)?;
    scene.region = [left + region[0], top + region[1], region[2], region[3]];
    let (image, skipped_images) = draw_observed(scene, scale, opts.format, skipped_images)?;
    Ok(Preview { image, scale, region, skipped_images })
}

impl PreviewOptions {
    pub fn new(scale: f32, max_pixels: Option<u32>, region: Option<[f32; 4]>) -> Result<Self, CaptureError> {
        if !(0.01..=1.0).contains(&scale) {
            return Err(CaptureError::InvalidPreview("Use a previewScale between 0.01 and 1."));
        }
        if max_pixels.is_some_and(|limit| !(1..=MAX_SIDE * MAX_SIDE).contains(&limit)) {
            return Err(CaptureError::InvalidPreview("Use a maxPixels budget of 1 to 67108864 pixels."));
        }
        if region.is_some_and(|r| r.iter().any(|n| !n.is_finite()) || r[2] <= 0. || r[3] <= 0.) {
            return Err(CaptureError::InvalidPreview("Use finite region coordinates and positive width and height in CSS pixels."));
        }
        Ok(Self { scale, max_pixels, region })
    }

    fn fit(self, width: f32, height: f32, ratio: f32) -> Result<([f32; 4], f32), CaptureError> {
        let root = [0., 0., width, height];
        let region = match self.region {
            None => root,
            Some(r) => intersection(root, r)
                .ok_or(CaptureError::InvalidPreview("Pass a positive region overlapping the root, in CSS pixels from its top left."))?,
        };
        let mut scale = self.scale * ratio.clamp(1., 3.);
        if let Some(limit) = self.max_pixels {
            let fits = |k: f32| {
                let pixels = |n: f32| ((n * k).ceil() as u32).max(1);
                let (w, h) = (pixels(region[2]), pixels(region[3]));
                w <= MAX_SIDE && h <= MAX_SIDE && w * h <= limit
            };
            if !fits(scale) {
                // Search representable positive scales: rounding either side up can exceed the budget.
                let (mut low, mut high) = (0, scale.to_bits());
                while high - low > 1 {
                    let mid = (low + high) / 2;
                    if fits(f32::from_bits(mid)) { low = mid; } else { high = mid; }
                }
                scale = f32::from_bits(low);
            }
        }
        Ok((region, scale))
    }
}

fn intersection([x, y, w, h]: [f32; 4], [l, t, a, b]: [f32; 4]) -> Option<[f32; 4]> {
    let (left, top) = (x.max(l), y.max(t));
    let (width, height) = ((x + w).min(l + a) - left, (y + h).min(t + b) - top);
    (width > 0. && height > 0.).then_some([left, top, width, height])
}

fn in_frame(scene: &Scene, styled: usize, mut rect: [f32; 4]) -> bool {
    let screen = scene.screen.map(|i| scene.layout.boxes[i].styled);
    for i in std::iter::successors(Some(styled), |&i| scene.styled.nodes[i].parent) {
        let node = &scene.styled.nodes[i];
        let Some(&slot) = node.node_id().and_then(|id| scene.layout.by_node.get(id)) else { continue };
        let s = &node.style;
        if !s.visible || s.opacity <= 0.001 { return false; }
        let bounds = scene.layout.boxes[slot].rect;
        if i != styled && (s.overflow_x != Overflow::Visible || s.overflow_y != Overflow::Visible) {
            let Some(clipped) = intersection(rect, bounds) else { return false };
            rect = clipped;
        }
        if !s.transforms().is_empty() {
            rect = BoxTransform::new(bounds, s).bounds(rect);
        }
        if screen == Some(i) { return intersection(scene.region, rect).is_some(); }
    }
    screen.is_none() && intersection(scene.region, rect).is_some()
}

fn skipped_images(scene: &Scene, painted: &crate::images::Painted) -> Vec<SkippedImage> {
    let reason = |src: &str| match painted.get(src.trim()) {
        Some(reason) => *reason,
        None => scene.images.skipped(src),
    };
    image_issues(&scene.styled, &scene.layout, reason, |id, rect| in_frame(scene, id, rect))
}

pub fn export_image_issues(styled: &sheet_css::StyledTree, layout: &sheet_layout::Layout, images: &crate::Images, root: Option<&str>) -> Vec<SkippedImage> {
    image_issues(styled, layout, |src| images.skipped(src), |id, _| {
        for i in std::iter::successors(Some(id), |&i| styled.nodes[i].parent) {
            let node = &styled.nodes[i];
            if !node.style.visible || node.style.opacity <= 0.001 { return false; }
            if root.is_some() && node.node_id() == root { return true; }
        }
        root.is_none()
    })
}

fn image_issues(styled: &sheet_css::StyledTree, layout: &sheet_layout::Layout, reason_for: impl Fn(&str) -> Option<&'static str>, visible: impl Fn(usize, [f32; 4]) -> bool) -> Vec<SkippedImage> {
    let mut skipped = Vec::new();
    for b in layout.boxes.iter().filter(|b| !b.anonymous) {
        let node = &styled.nodes[b.styled];
        let Some(id) = node.node_id() else { continue };
        let image = match &b.content {
            Content::Image { src } => Some(src),
            _ => None,
        };
        let backgrounds = node.style.background_images().iter().filter_map(|layer| match layer {
            Image::Url(src) => Some(src),
            _ => None,
        });
        for src in image.into_iter().chain(backgrounds) {
            if let Some(reason) = reason_for(src)
                && visible(b.styled, b.rect)
            {
                skipped.push(SkippedImage { node_id: id.to_owned(), reason });
            }
        }
    }
    skipped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_the_intersection_after_layout_and_respects_rounded_pixel_limits() {
        let fit = |region, scale, budget| {
            PreviewOptions::new(scale, budget, region).expect("options").fit(640., 360., 1.)
        };
        assert_eq!(fit(None, 0.5, None).expect("preview"), ([0., 0., 640., 360.], 0.5));
        let crop = fit(Some([-20., 340., 100., 100.]), 1., None).expect("crop");
        assert_eq!(crop, ([0., 340., 80., 20.], 1.));
        assert!(fit(Some([640., 0., 100., 100.]), 1., None).is_err());
        assert_eq!(fit(None, 1., Some(320 * 180)).expect("fit").1, 0.5);
        for (w, h) in [(641., 361.), (1., 100_000.), (80_000., 0.25), (31.7, 46.2)] {
            for budget in [1, 7, 321, 1_000, 1_000_000] {
                let request = PreviewOptions::new(0.75, Some(budget), None).expect("budget");
                let (_, scale) = request.fit(w, h, 2.).expect("fit");
                let (pw, ph) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
                assert!(scale > 0. && scale <= 1.5);
                assert!(pw <= MAX_SIDE && ph <= MAX_SIDE && pw * ph <= budget, "{pw}×{ph} exceeds {budget}");
            }
        }
    }

    #[test]
    fn pending_images_have_a_source_free_reason_without_retrying_the_read() {
        let done = Arc::new(std::sync::Barrier::new(2));
        let gate = done.clone();
        let images = crate::Images::new(Arc::new(move |_| { gate.wait(); None }), true);
        assert!(images.get("asset:waiting").is_none());
        let reason = images.skipped("asset:waiting");
        done.wait();
        assert_eq!(reason, Some("pending"));
    }

    #[test]
    fn a_frame_keeps_the_placeholder_reason_after_a_background_load_finishes() {
        let done = Arc::new(std::sync::Barrier::new(2));
        let gate = done.clone();
        let images = crate::Images::new(Arc::new(move |_| { gate.wait(); None }), true);
        let (drawn, painted) = crate::Images::painted(|| images.get("asset:late").is_some());
        done.wait();
        for _ in 0..200 {
            if images.skipped("asset:late") != Some("pending") { break; }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!drawn);
        assert_ne!(images.skipped("asset:late"), Some("pending"));
        assert_eq!(painted.get("asset:late"), Some(&Some("pending")));
        let (_, empty) = crate::Images::painted(|| ());
        assert!(empty.is_empty());
    }
}
