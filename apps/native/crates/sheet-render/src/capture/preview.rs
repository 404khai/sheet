use std::sync::{Arc, OnceLock};

use super::visibility::intersection;
use sheet_model::Document;

use super::{BoxTransform, CaptureError, CaptureOptions, Captured, ImageFormat, MAX_SIDE, Scene, draw_observed, scene};

pub use crate::image_issues::{SkippedImage, export_image_issues};
use crate::image_issues::image_issues;

mod motion;
pub mod review;
pub use motion::ShaderSurface;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewOptions {
    scale: f32,
    max_pixels: Option<u32>,
    region: Option<[f32; 4]>,
    preserve_alpha: bool,
    preview_devices: bool,
    check_nested_svg: bool,
    limit_image_decode: bool,
    pdf_pixel_budget: Option<u64>,
}

#[derive(Debug)]
pub struct Preview {
    pub image: Captured,
    pub scale: f32,
    pub region: [f32; 4],
    pub skipped_images: Vec<SkippedImage>,
}

/// Reuse the page's layout and decoded assets across the overview and all
/// viewport tiles. Camera changes never change the document's layout width.
pub struct PagePreview {
    scene: Scene,
    pub layers: Vec<(String, [f32; 4], &'static str)>,
    pub surfaces: Vec<ShaderSurface>,
    shader_pixels: f32,
    stills: OnceLock<super::Frames>,
}

pub fn page_preview(doc: Arc<Document>, page: &sheet_model::PageId, images: &crate::Images) -> PagePreview {
    let (styled, layout) = crate::lay_out(&doc, page, images);
    let root = page.as_ref().and_then(|id| layout.by_node.get(id).copied()).unwrap_or(0);
    let size = crate::page_box(&doc, page);
    let region = super::page_region(&doc, page, &layout, size);
    let [left, top, ..] = region;
    let index = doc.index();
    let slots = doc.live_slots();
    let layers = layout.boxes.get(root).into_iter().flat_map(|b| b.children.iter()).filter_map(|&i| {
        let b = &layout.boxes[i];
        let node = &styled.nodes[b.styled];
        if b.anonymous || !node.style.visible || node.style.opacity <= 0. { return None; }
        let [x, y, width, height] = intersection(region, BoxTransform::new(b.rect, &node.style).bounds(b.rect))?;
        let id = node.node_id()?;
        let item = doc.nodes.get(id)?;
        let glyph = if doc.instance_rooted_at(id).is_some() { "component" }
            else if slots.contains(id) { "viewfinder" }
            else if matches!(item, sheet_model::Node::Element(e) if e.tag == "div")
                && matches!(index.children(id), [only] if matches!(doc.nodes.get(only), Some(sheet_model::Node::Text(_)))) { "type" }
            else { crate::layer_glyph(item, 0) };
        Some((doc.layer_name(id).chars().take(100).collect(), [x - left, y - top, width, height], glyph))
    }).collect();
    let background = doc.stage_color(page).and_then(sheet_css::color::parse_color)
        .map(|c| crate::color(c.resolve(sheet_css::Rgba::BLACK))).unwrap_or(rune::Color::TRANSPARENT);
    let scene = Scene { doc, styled, layout, lists: Default::default(), record_page: false, preview_devices: false, screen: None, region, background, shaders: Default::default(), images: images.clone(), markup: vec![] };
    let (surfaces, shader_pixels) = motion::surfaces(&scene);
    PagePreview { scene, layers, surfaces, shader_pixels, stills: OnceLock::new() }
}

pub struct AtlasPage {
    pub region: [f32; 4],
    pub crop: [u32; 4],
    pub layers: Vec<(String, [f32; 4], &'static str)>,
}

struct AtlasCell {
    scene: Scene,
    scale: f32,
    crop: [u32; 4],
}

fn atlas_view(cells: &Vec<AtlasCell>, _: &mut rune::Cx<Vec<AtlasCell>>) -> rune::El {
    let mut atlas = rune::el();
    let budget = crate::three::StillBudget::default();
    for cell in cells {
        let [x, y, w, h] = cell.crop;
        let page = super::scene_element(&cell.scene, cell.scale, &budget)
            .absolute(0., 0.).origin(0., 0.).scale(cell.scale);
        atlas = atlas.child(rune::el().absolute(x as f32, y as f32).size(w as f32, h as f32).clip_rounded(0.).child(page));
    }
    atlas
}

pub fn page_atlas(doc: Arc<Document>, pages: &[sheet_model::PageId], images: &crate::Images) -> Result<(Captured, Vec<AtlasPage>), CaptureError> {
    page_atlas_with(super::gpu().ok(), doc, pages, images)
}

/// `gpu` is a parameter so a test can draw without one.
fn page_atlas_with(gpu: Option<Arc<rune::render::Gpu>>, doc: Arc<Document>, pages: &[sheet_model::PageId], images: &crate::Images) -> Result<(Captured, Vec<AtlasPage>), CaptureError> {
    let count = pages.len() as u32;
    if count == 0 || pages.len() > sheet_model::MAX_NODES + 1 {
        return Err(CaptureError::InvalidPreview("Invalid shared page count."));
    }
    let cols = (count as f32).sqrt().ceil() as u32;
    let side = (2304 / cols).min(896) & !1;
    let (width, height) = (side * cols, side * count.div_ceil(cols));
    let images = images.at_most(side);
    let mut shaders_missing = false;
    let mut cells = Vec::with_capacity(pages.len());
    let mut metadata = Vec::with_capacity(pages.len());
    for (i, page) in pages.iter().enumerate() {
        let PagePreview { mut scene, layers, .. } = page_preview(doc.clone(), page, &images);
        let [_, _, w, h] = scene.region;
        let scale = ((side - 4) as f32 / w.max(h)).min(1.5);
        let crop = [i as u32 % cols * side + 2, i as u32 / cols * side + 2,
            (w * scale).ceil().max(1.) as u32, (h * scale).ceil().max(1.) as u32];
        if let Some(gpu) = &gpu {
            scene.shaders = super::surface_stills(gpu, &doc, &scene.styled, &scene.layout, &images, scale, &[], Some(scene.region));
        }
        shaders_missing |= shader_missing(&scene);
        metadata.push(AtlasPage { region: scene.region, crop, layers });
        cells.push(AtlasCell { scene, scale, crop });
    }
    let mut rt = rune::Runtime::new(cells, atlas_view, (width as f32, height as f32), rune::Env::new(false, 1.));
    rt.set_transparent(true);
    let (drawn, painted) = crate::Images::painted(|| super::draw_pixels(gpu.as_ref(), width, height, &mut rt, true));
    let super::Drawn { mut rgba, approximate, .. } = drawn?;
    super::straight_alpha(&mut rgba);
    let bytes = super::webp_bytes(&rgba, width, height, 72., 2)?;
    Ok((Captured::painted(bytes, width, height, ImageFormat::Webp, approximate || shaders_missing, &painted), metadata))
}

impl PagePreview {
    pub fn region(&self) -> [f32; 4] { self.scene.region }

    fn crop(&self, region: [f32; 4]) -> Result<Scene, CaptureError> {
        let s = &self.scene;
        // Share the stills across concurrent tile requests. Match the editor's
        // shader budget so zooming never recompiles a shader per tile.
        // Without a GPU the shader boxes paint empty, as they do in a window without one.
        let shaders = if self.shader_pixels > 0. && let Ok(gpu) = super::gpu() {
            self.stills.get_or_init(|| {
                let scale = (2_500_000. / self.shader_pixels).sqrt().min(2.);
                super::surface_stills(&gpu, &s.doc, &s.styled, &s.layout, &s.images, scale, &[], Some(s.region))
            }).clone()
        } else {
            super::Frames::default()
        };
        Ok(Scene {
            doc: s.doc.clone(), styled: s.styled.clone(), layout: s.layout.clone(), lists: Default::default(), record_page: false, preview_devices: false,
            region, background: s.background, images: s.images.clone(),
            screen: None, shaders, markup: vec![],
        })
    }

    fn draw(&self, region: [f32; 4], scale: f32, format: ImageFormat) -> Result<Captured, CaptureError> {
        draw_observed(self.crop(region)?, scale, format, true, |_, _| ()).map(|(image, ())| image)
    }

    /// Decode the whole page once at up to 2x. Bound the guest's decoded
    /// image to 128 MB even for unbounded canvases.
    pub fn overview(&self) -> Result<Captured, CaptureError> {
        let [_, _, w, h] = self.region();
        let scale = overview_scale(w, h)?;
        let format = if w * h * scale * scale > 2_000_000. { ImageFormat::Webp } else { ImageFormat::Png };
        self.draw(self.region(), scale, format)
    }

    /// Serve small designs at native 2× density in one request. Bound large
    /// overviews to 16 MiB decoded, then resolve just the visible tiles.
    pub fn fast_overview(&self) -> Result<Captured, CaptureError> {
        let [_, _, w, h] = self.region();
        let (_, scale) = PreviewOptions::new(1., Some(4_194_304), None)?.fit(w, h, 2.)?;
        let format = if w * h * scale * scale > 1_000_000. { ImageFormat::Webp } else { ImageFormat::Png };
        self.draw(self.region(), scale, format)
    }

    /// Half-octave zoom levels, matching the web viewer. Each request has
    /// a fixed pixel budget even at maximum zoom on a high-density screen.
    pub fn tile(&self, level: i8, column: u32, row: u32) -> Result<Captured, CaptureError> {
        const SIDE: f64 = 1024.;
        let outside = CaptureError::InvalidPreview("Tile outside the shared page.");
        if !(-20..=12).contains(&level) { return Err(outside); }
        let [x, y, w, h] = self.region();
        let scale = 2_f64.powf(f64::from(level) / 2.);
        let left = f64::from(column) * SIDE / scale;
        let top = f64::from(row) * SIDE / scale;
        let width = (f64::from(w) - left).min(SIDE / scale);
        let height = (f64::from(h) - top).min(SIDE / scale);
        if width <= 0. || height <= 0. { return Err(outside); }
        self.draw([x + left as f32, y + top as f32, width as f32, height as f32], scale as f32, ImageFormat::Png)
    }
}

fn overview_scale(w: f32, h: f32) -> Result<f32, CaptureError> {
    let (_, scale) = PreviewOptions::new(1., Some(32_000_000), None)?.fit(w, h, 2.)?;
    // Keep pixel-aligned edges at actual size when there's little room to oversample.
    Ok(if (1.0..1.25).contains(&scale) { 1. } else { scale })
}

/// Largest device-pixel side any image in `scene.region` needs at `scale`, when every such image
/// is an untransformed `<img>` fitted within its own box (`fill`, `contain`, or `scale-down`).
/// Decoding larger than this wastes CPU and GPU texture memory without adding visible detail.
#[cfg(not(target_arch = "wasm32"))]
fn needed_image_side(scene: &Scene, scale: f32) -> Option<u32> {
    use sheet_css::paint::Image;
    use sheet_css::style::ObjectFit;
    use sheet_layout::Content;

    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let mut max_side = 0.0_f64;
    let mut has_image = false;
    for b in &scene.layout.boxes {
        if b.anonymous {
            continue;
        }
        let node = &scene.styled.nodes[b.styled];
        let s = &node.style;
        let is_img = matches!(b.content, Content::Image { .. });
        let has_bg_url = s.effects.as_deref().is_some_and(|fx| {
            fx.background_images.iter().any(|img| matches!(img, Image::Url(_)))
                || fx.mask_images.iter().any(|img| matches!(img, Image::Url(_)))
        });
        let is_shader = node.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE);
        if !is_img && !has_bg_url && !is_shader {
            continue;
        }
        // Any transform on this box or an ancestor can scale the image up beyond its layout box.
        let transformed = std::iter::successors(Some(b.styled), |&i| scene.styled.nodes[i].parent)
            .any(|i| !scene.styled.nodes[i].style.transforms().is_empty());
        if !transformed && !in_frame(scene, b.styled, b.rect) {
            continue;
        }
        if has_bg_url || is_shader || transformed {
            return None;
        }
        let required = match (&b.content, s.object_fit) {
            (Content::Image { src }, ObjectFit::Fill) => {
                let Some((nw, nh)) = scene.images.natural_size(src) else {
                    if scene.images.skipped(src).is_some_and(|reason| reason != "pending") {
                        continue;
                    }
                    return None;
                };
                if !nw.is_finite() || !nh.is_finite() || nw <= 0.0 || nh <= 0.0 {
                    return None;
                }
                let (nw, nh) = (f64::from(nw), f64::from(nh));
                let (req_w, req_h) = (f64::from(b.rect[2]) * f64::from(scale), f64::from(b.rect[3]) * f64::from(scale));
                req_w.max(req_h).max(req_w * nh / nw).max(req_h * nw / nh)
            }
            (Content::Image { .. }, ObjectFit::Contain | ObjectFit::ScaleDown) => {
                f64::from(b.rect[2].max(b.rect[3]) * scale)
            }
            _ => return None,
        };
        if !required.is_finite() || required >= 4096.0 {
            return None;
        }
        has_image = true;
        max_side = max_side.max(required);
    }
    if !has_image || max_side <= 0.0 || !max_side.is_finite() {
        return None;
    }
    let side = max_side.ceil();
    (side < 4096.0).then_some((side as u32).max(1))
}

/// Apply the root-local crop and output scale after layout, just before rasterization.
pub fn preview(doc: Arc<Document>, opts: &CaptureOptions<'_>, request: PreviewOptions) -> Result<Preview, CaptureError> {
    let mut scene = scene(doc, opts, request.region.is_none())?;
    scene.preview_devices = request.preview_devices;
    let [left, top, w, h] = scene.region;
    let (region, scale) = request.fit(w, h, opts.pixel_ratio)?;
    scene.region = [left + region[0], top + region[1], region[2], region[3]];
    #[cfg(not(target_arch = "wasm32"))]
    if request.limit_image_decode && let Some(side) = needed_image_side(&scene, scale) {
        scene.images = scene.images.at_most(side);
    }
    let transparent = request.preserve_alpha && opts.format != ImageFormat::Jpeg && opts.root.is_some_and(|id| {
        let page = super::page_of(&scene.doc, id);
        page.as_deref() != Some(id) && scene.doc.stage_color(&page).is_none()
    });
    if transparent { scene.background = rune::Color::TRANSPARENT; }
    let (image, skipped_images) = draw_observed(scene, scale, opts.format, transparent, |scene, painted| {
        skipped_images(scene, painted, request.check_nested_svg)
    })?;
    Ok(Preview { image, scale, region, skipped_images })
}

impl PreviewOptions {
    pub fn with_devices(self) -> Self {
        Self { preview_devices: true, ..self }
    }

    /// Full-size capture with the same layer transparency as `capture`, plus
    /// diagnostics from the frame that produced the exported bytes.
    pub fn for_export() -> Self {
        Self { scale: 1., max_pixels: None, region: None, preserve_alpha: true, preview_devices: false, check_nested_svg: false, limit_image_decode: false, pdf_pixel_budget: None }
    }

    /// Report nested SVG images whose presence in a flattened PDF cannot be verified.
    pub fn for_pdf() -> Self {
        Self { check_nested_svg: true, ..Self::for_export() }
    }

    /// Refuse an oversized page before drawing, without reducing its resolution.
    pub fn for_pdf_page(remaining_pixels: u64) -> Self {
        Self { pdf_pixel_budget: Some(remaining_pixels), ..Self::for_pdf() }
    }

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
        Ok(Self { scale, max_pixels, region, preserve_alpha: false, preview_devices: false, check_nested_svg: false, limit_image_decode: true, pdf_pixel_budget: None })
    }

    fn fit(self, width: f32, height: f32, ratio: f32) -> Result<([f32; 4], f32), CaptureError> {
        let root = [0., 0., width, height];
        let region = match self.region {
            None => root,
            Some(r) => intersection(root, r)
                .ok_or(CaptureError::InvalidPreview("Pass a positive region overlapping the root, in CSS pixels from its top left."))?,
        };
        let mut scale = self.scale * ratio.clamp(1., 3.);
        if let Some(limit) = self.pdf_pixel_budget {
            let pixels = |n: f32| ((n * scale).ceil() as u32).max(1) as u64;
            if pixels(region[2]) * pixels(region[3]) > limit {
                return Err(CaptureError::InvalidPreview("PDF pixel budget exceeded. Use fewer pages or a lower pixelRatio."));
            }
        }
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

fn in_frame(scene: &Scene, styled: usize, rect: [f32; 4]) -> bool {
    scene.shows_layer(styled, rect, |_| true)
}

/// Whether a shader that shows in the frame has no still to draw.
pub(super) fn shader_missing(scene: &Scene) -> bool {
    scene.layout.boxes.iter().filter(|b| !b.anonymous).any(|b| {
        let node = &scene.styled.nodes[b.styled];
        !node.attributes.contains_key(sheet_shaders::HIDDEN_ATTRIBUTE)
            && node.node_id().is_some_and(|id| {
                sheet_shaders::info(scene.doc.nodes.get(id)).is_some()
                    && !scene.shaders.nodes.contains_key(id)
                    && in_frame(scene, b.styled, b.rect)
            })
    })
}

fn skipped_images(scene: &Scene, painted: &crate::images::Painted, check_nested_svg: bool) -> Vec<SkippedImage> {
    let reason = |src: &str| match painted.sources.get(src.trim()) {
        Some(reason) => *reason,
        None => scene.images.skipped(src),
    };
    let mut skipped = image_issues(&scene.styled, &scene.layout, check_nested_svg.then_some(scene.doc.as_ref()), reason, |id, rect| in_frame(scene, id, rect));
    skipped.extend(painted.rejected_layers.iter().map(|(id, &reason)| SkippedImage { node_id: id.clone(), reason }));
    skipped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{doc, shader_doc, styled_frame};

    #[test]
    fn an_atlas_drawn_without_a_gpu_reports_what_it_left_out() {
        for (name, sample, approximate) in [
            ("flat boxes", doc(), false),
            ("blur", styled_frame(doc(), "filter", "blur(8px)"), true),
            ("shader", shader_doc("f"), true),
            ("transparent shader", styled_frame(shader_doc("f"), "opacity", "0"), false),
            ("hidden shader", {
                let mut d = shader_doc("f");
                if let Some(sheet_model::Node::Element(el)) = d.nodes.get_mut("f") {
                    el.attributes.insert(sheet_shaders::HIDDEN_ATTRIBUTE.into(), "true".into());
                }
                d
            }, false),
        ] {
            let (atlas, _) = page_atlas_with(None, Arc::new(sample), &[None], &crate::Images::default()).expect(name);
            assert_eq!(atlas.approximate, approximate, "{name}");
        }
    }

    #[test]
    fn three_atlas_shares_the_layer_limit_and_reports_omissions_across_pages() {
        let scene = include_str!("../../../sheet-model/tests/fixtures/three.json");
        let layer = format!("<div data-sheet-three='{scene}' style='position:absolute;left:0;top:0;width:16px;height:16px'></div>");
        let mut sample = doc();
        let pages = [None, Some("p".into())];
        for (parent, count) in [("f", 8), ("p", 8), ("p", 1)] {
            let plan = sample.import_html(&layer.repeat(count), sheet_model::html::Target::Append { parent: Some(parent) }).expect("layers");
            sample = sample.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document;
            if parent == "f" { continue; }
            let (atlas, cells) = page_atlas_with(None, Arc::new(sample.clone()), &pages, &crate::Images::default()).expect("atlas");
            assert_eq!(cells.len(), 2);
            assert_eq!(atlas.approximate, count == 1, "only the seventeenth layer is omitted");
            assert!(!atlas.gpu_limited);
        }
    }

    #[test]
    fn full_page_recording_waits_for_the_final_pixel_budget() {
        let doc = Document::empty("wide", "Wide", 0.);
        let mut html = String::new();
        for left in [0, 9000] {
            html.push_str(&format!("<main style='position:absolute;left:{left}px;top:0;width:100px;height:100px'>{}</main>", "<p>text</p>".repeat(100)));
        }
        let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("frames");
        let doc = Arc::new(doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document);
        let opts = CaptureOptions { root: None, width: 1440., pixel_ratio: 1., format: ImageFormat::Png, images: &crate::Images::default() };
        let mut page = scene(doc, &opts, true).expect("layout");
        assert_eq!(page.region[2], 9100.);
        assert!(page.record_page);
        assert_eq!(page.lists.get_mut().expect("lists").len(), 0);
        assert!(matches!(page.prepare_output(1.), Err(CaptureError::TooLarge { width: 9100, .. })));
        assert_eq!(page.lists.get_mut().expect("lists").len(), 0);
        let (_, scale) = PreviewOptions::new(0.5, None, None).expect("request").fit(9100., 100., 1.).expect("fit");
        assert_eq!(page.prepare_output(scale).expect("preview"), (4550, 50));
        if crate::workers::frames(&page.layout.boxes[0].children, |_| ()).is_some() {
            assert_eq!(page.lists.get_mut().expect("lists").len(), 2);
        }
    }

    #[test]
    fn shared_page_opens_at_design_resolution_within_texture_and_memory_limits() {
        assert_eq!(overview_scale(1440., 900.).expect("desktop"), 2.);
        assert_eq!(overview_scale(3918., 6875.).expect("large board"), 1.);
        for (w, h) in [(90_000., 600.), (11_000., 10_000.)] {
            let scale = overview_scale(w, h).expect("oversized canvas");
            let (pw, ph) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
            assert!(pw <= MAX_SIDE && ph <= MAX_SIDE && pw * ph <= 32_000_000);
        }
    }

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
        assert_eq!(painted.sources.get("asset:late"), Some(&Some("pending")));
        let (_, empty) = crate::Images::painted(|| ());
        assert!(empty.sources.is_empty());
    }
}

#[test]
fn pdf_page_budget_checks_rounded_pixels_without_downscaling() {
    assert_eq!(PreviewOptions::for_pdf_page(110).fit(5.1, 5., 2.).unwrap().1, 2.);
    assert!(PreviewOptions::for_pdf_page(109).fit(5.1, 5., 2.).is_err());
    assert!(PreviewOptions::new(0.5, None, None).unwrap().limit_image_decode);
    assert!(!PreviewOptions::for_export().limit_image_decode);
    assert!(!PreviewOptions::for_pdf().limit_image_decode);
    assert!(!PreviewOptions::for_pdf_page(110).limit_image_decode);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn needed_image_side_respects_source_aspect_for_object_fit_fill() {
    let make_scene = |nat_w: u32, nat_h: u32, box_w: u32, box_h: u32| {
        let html = format!(
            "<div style='position:absolute;left:0;top:0;width:{box_w}px;height:{box_h}px'>\
             <img src='asset:img' style='display:block;width:{box_w}px;height:{box_h}px'></div>"
        );
        let doc = Document::empty("fill", "Fill", 0.0);
        let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("frame");
        let doc = Arc::new(doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document);
        let frame = doc.visible_roots(&None)[0].clone();
        let images = crate::Images::new(Arc::new(move |id| {
            if id != "img" { return None; }
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(nat_w, nat_h, image::Rgba([10, 20, 30, 255]))
                .write_to(&mut png, image::ImageFormat::Png).ok()?;
            Some(png.into_inner())
        }), false);
        let opts = CaptureOptions { root: Some(&frame), width: 1200.0, pixel_ratio: 1.0, format: ImageFormat::Png, images: &images };
        scene(doc, &opts, false).expect("scene")
    };
    let extreme = make_scene(4000, 40, 200, 200);
    assert_eq!(needed_image_side(&extreme, 0.5), None);
    let stretched = make_scene(400, 40, 200, 200);
    assert_eq!(needed_image_side(&stretched, 0.5), Some(1000));
    let matched = make_scene(3560, 2220, 1780, 1110);
    assert_eq!(needed_image_side(&matched, 0.5), Some(890));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn needed_image_side_keeps_off_crop_image_with_ancestor_drop_shadow() {
    let html = "<div style='position:absolute;left:0;top:0;width:240px;height:100px'>\
        <div style='filter:drop-shadow(-120px 0 0 red)'>\
            <img src='asset:img' style='position:absolute;left:150px;top:10px;width:60px;height:60px;object-fit:contain'>\
        </div>\
    </div>";
    let doc = Document::empty("shadow", "Shadow", 0.0);
    let plan = doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("frame");
    let doc = Arc::new(doc.apply(&sheet_model::Transaction::new("Insert", plan.operations)).expect("insert").document);
    let frame = doc.visible_roots(&None)[0].clone();
    let images = crate::Images::new(Arc::new(|_| None), false);
    let opts = CaptureOptions { root: Some(&frame), width: 1200.0, pixel_ratio: 1.0, format: ImageFormat::Png, images: &images };
    let mut s = scene(doc, &opts, false).expect("scene");
    s.region = [0.0, 0.0, 100.0, 100.0];
    assert_eq!(needed_image_side(&s, 0.5), Some(30));
}
