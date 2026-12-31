//! Offscreen captures: a page or one node rendered by Rune's GPU renderer with no window, read
//! back and encoded as PNG, JPG, or WebP. The same paint code draws the editor canvas, so a capture
//! shows what the person sees.

#[cfg(not(target_arch = "wasm32"))]
use std::cell::RefCell;
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Condvar, Weak};

#[cfg(not(target_arch = "wasm32"))]
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer};
#[cfg(not(target_arch = "wasm32"))]
use rune::wgpu;
use rune::{Color, Cx, El, Runtime, el};
use sheet_css::StyledTree;
use sheet_css::color::parse_color;
use sheet_layout::Layout;
use sheet_model::Document;
use sheet_model::{annotations::Markup, pages::PageId};

use crate::outline::page_region;
use crate::paint::{BoxTransform, DisplayLists, Media, MediaFrame, Paint, content_bounds, content_bounds_in};
use crate::three::StillBudget;
use crate::text_host::color;
use crate::{lay_out_in, page_box, page_of};

mod visibility;

#[cfg(target_arch = "wasm32")]
#[path = "capture_web.rs"]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::{SkippedImage, box_pixels, export_image_issues, review};
#[cfg(target_arch = "wasm32")]
use web::draw_observed;
#[cfg(not(target_arch = "wasm32"))]
mod preview;
#[cfg(not(target_arch = "wasm32"))]
pub use preview::review;
#[cfg(not(target_arch = "wasm32"))]
pub use preview::{AtlasPage, PagePreview, Preview, PreviewOptions, ShaderSurface, SkippedImage, export_image_issues, page_atlas, page_preview, preview};

/// The largest side a capture may have, in device pixels: GPUs refuse bigger textures.
pub const MAX_SIDE: u32 = 8_192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Webp,
}

impl ImageFormat {
    pub fn mime(self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Webp => "image/webp",
        }
    }
}

#[derive(Clone)]
pub struct CaptureOptions<'a> {
    /// A node to capture alone; `None` captures Page 1.
    pub root: Option<&'a str>,
    /// The viewport width Page 1 lays out in, in CSS px.
    pub width: f32,
    /// Device pixels per CSS px.
    pub pixel_ratio: f32,
    pub format: ImageFormat,
    /// Where `<img>` and `url()` images come from; captures load remote ones inline.
    pub images: &'a crate::Images,
}

#[derive(Clone, Debug)]
pub struct Captured {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub format: ImageFormat,
    /// The renderer simplified an effect or omitted a generated layer.
    pub approximate: bool,
    /// Only this subset of approximations warrants a GPU warning.
    pub gpu_limited: bool,
}

impl Captured {
    fn painted(bytes: Vec<u8>, width: u32, height: u32, format: ImageFormat, gpu_limited: bool, painted: &crate::images::Painted) -> Self {
        let approximate = gpu_limited || !painted.rejected_layers.is_empty();
        Self { bytes, width, height, format, approximate, gpu_limited }
    }
}

#[derive(Debug)]
pub enum CaptureError {
    MissingNode(String),
    /// The node exists but lays out to nothing (hidden, or zero-sized).
    NotDrawn(String),
    InvalidPreview(&'static str),
    /// Layers of more than one page were asked for together: one on each of two pages.
    MixedPages { first: String, other: String },
    TooLarge { width: u32, height: u32 },
    Gpu(String),
    /// No usable GPU, and Rune's software painter cannot draw this frame.
    Cpu(String),
    Encode(String),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::MissingNode(id) => write!(f, "Web node \"{id}\" does not exist. Read the tree with getWebDocument for current ids. Nothing was rendered."),
            CaptureError::NotDrawn(id) => write!(f, "Web node \"{id}\" is not drawn (hidden, display: none, or zero-sized), so there is nothing to capture. Nothing was rendered."),
            CaptureError::InvalidPreview(message) => write!(f, "{message} Nothing was rendered."),
            CaptureError::MixedPages { first, other } => write!(f, "\"{first}\" and \"{other}\" are on different pages, which don't fit in one picture. Export the layers of each page on their own. Nothing was rendered."),
            CaptureError::TooLarge { width, height } => write!(f, "The image would be {width}×{height} pixels, over the {MAX_SIDE}px limit per side. Use a smaller width, pixelRatio, or a rootId. Nothing was rendered."),
            CaptureError::Gpu(e) => write!(f, "No GPU was available to render the capture ({e}). The design is untouched; retry, or read it with getWebDocument."),
            CaptureError::Cpu(e) => write!(f, "This machine has no usable GPU and its software painter could not draw the capture ({e}). The design is untouched; read it with getWebDocument, or capture it on a machine with a GPU."),
            CaptureError::Encode(e) => write!(f, "The capture rendered but could not be encoded ({e}). The design is untouched."),
        }
    }
}

impl std::error::Error for CaptureError {}

pub(crate) struct Scene {
    pub(crate) doc: Arc<Document>,
    pub(crate) styled: StyledTree,
    pub(crate) layout: Layout,
    lists: Mutex<DisplayLists>,
    record_page: bool,
    /// Agent screenshots include status bars and cameras. Artwork exports stay clean.
    preview_devices: bool,
    /// Isolate one device screen or cover frame from the rest of the canvas.
    screen: Option<usize>,
    /// The region captured, in page CSS px.
    pub(crate) region: [f32; 4],
    pub(crate) background: Color,
    /// Each shader box's still frame, rendered before the scene is drawn.
    pub(crate) shaders: Frames,
    pub(crate) images: crate::Images,
    markup: Vec<Markup>,
}

pub use sheet_shaders::Frames;

/// Prefer a single artboard when fitting the whole page would make it tiny.
/// Keep groups of loose layers and overlapping compositions together.
fn thumbnail_frame(styled: &StyledTree, layout: &Layout, page: [f32; 4], size: (f32, f32)) -> Option<usize> {
    let roots = &layout.boxes.first()?.children;
    if roots.len() < 2 {
        return None;
    }
    // Look at the largest root, keeping the first in document order on ties.
    let area = |i: usize| {
        let [_, _, w, h] = layout.boxes[i].rect;
        w * h
    };
    let &frame = roots.iter().rev().max_by(|&&a, &&b| area(a).total_cmp(&area(b)))?;
    let b = &layout.boxes[frame];
    let style = &styled.nodes[b.styled].style;
    let fit = |[_, _, w, h]: [f32; 4]| (size.0 / w).min(size.1 / h).min(1.0);
    if b.anonymous || b.children.is_empty() || !style.visible || style.opacity == 0.0
        || style.position != sheet_css::style::Position::Absolute || !style.transforms().is_empty()
        || (!style.background_color.is_visible() && style.background_images().is_empty())
        || fit(b.rect) < 1.5 * fit(page)
    {
        return None;
    }
    let [x, y, w, h] = b.rect;
    let overlaps = roots.iter().any(|&i| {
        let [l, t, width, height] = layout.boxes[i].rect;
        i != frame && width > 0.0 && height > 0.0
            && l < x + w && l + width > x && t < y + h && t + height > y
    });
    (!overlaps).then_some(frame)
}

/// Page 1 fitted into a file tile. A matching cover runs to the edge. Other
/// page shapes keep `pad` points around the artwork. Empty pages draw nothing.
pub fn thumbnail(doc: Arc<Document>, styled: StyledTree, layout: Layout, size: (f32, f32), pad: f32, ratio: f32, images: &crate::Images) -> Result<Option<rune::Pixels>, CaptureError> {
    thumbnail_prepared(doc, (styled, layout, DisplayLists::default()), size, pad, ratio, images)
}

pub fn thumbnail_prepared(doc: Arc<Document>, prepared: (StyledTree, Layout, DisplayLists), size: (f32, f32), pad: f32, ratio: f32, images: &crate::Images) -> Result<Option<rune::Pixels>, CaptureError> {
    let Some(page) = content_bounds(&prepared.1) else { return Ok(None) };
    let screen = thumbnail_frame(&prepared.0, &prepared.1, page, size);
    fitted(doc, prepared, &None, screen, page, size, pad, ratio, images).map(Some)
}

/// All of `page` fitted into `size` on its own stage colour, however small that makes its
/// frames: an overview to tell pages apart by. An empty page draws nothing.
pub fn page_thumbnail(doc: Arc<Document>, prepared: (StyledTree, Layout, DisplayLists), page: &PageId, size: (f32, f32), pad: f32, ratio: f32, images: &crate::Images) -> Result<Option<rune::Pixels>, CaptureError> {
    let layout = &prepared.1;
    // An open page is a coordinate system: what is on it counts, and its own box does not.
    let root = page.as_ref().filter(|_| !doc.is_bounded_page(page)).and_then(|id| layout.by_node.get(id).copied()).unwrap_or(0);
    let Some(bounds) = content_bounds_in(layout, root) else { return Ok(None) };
    fitted(doc, prepared, page, None, bounds, size, pad, ratio, images).map(Some)
}

#[allow(clippy::too_many_arguments)]
fn fitted(doc: Arc<Document>, prepared: (StyledTree, Layout, DisplayLists), page: &PageId, screen: Option<usize>, bounds: [f32; 4], size: (f32, f32), pad: f32, ratio: f32, images: &crate::Images) -> Result<rune::Pixels, CaptureError> {
    let b = screen.map_or(bounds, |i| prepared.1.boxes[i].rect);
    let (w, h) = size;
    let fit = (w / b[2]).min(h / b[3]);
    let pad = if fit <= 1.0 && (w - b[2] * fit).max(h - b[3] * fit) < 1.0 { 0.0 } else { pad };
    let k = ((w - pad * 2.0) / b[2].max(1.0)).min((h - pad * 2.0) / b[3].max(1.0)).min(1.0);
    // The page's own coordinates that land at the thumbnail's top-left corner, at scale `k`.
    let region = [b[0] - ((w - b[2] * k) / 2.0) / k, b[1] - ((h - b[3] * k) / 2.0) / k, w / k, h / k];
    let dimensions = ((w * ratio).ceil() as u32, (h * ratio).ceil() as u32);
    tile(doc, prepared, page, screen, region, k * ratio, dimensions, images)
}

/// Render the very same crop in two revisions, including its backdrop and
/// neighbours. The caller has already laid out both pages to find the crop.
#[cfg(not(target_arch = "wasm32"))]
pub fn review_tile(doc: Arc<Document>, prepared: (StyledTree, Layout), page: &PageId, region: [f32; 4], images: &crate::Images) -> Result<rune::Pixels, CaptureError> {
    if region.iter().any(|n| !n.is_finite()) || region[2] < 1. || region[3] < 1. {
        return Err(CaptureError::NotDrawn("review crop".into()));
    }
    let scale = (720. / region[2]).min(480. / region[3]).min(5.);
    let dimensions = ((region[2] * scale).round() as u32, (region[3] * scale).round() as u32);
    tile(doc, (prepared.0, prepared.1, DisplayLists::default()), page, None, region, scale, dimensions, images)
}

fn tile(doc: Arc<Document>, prepared: (StyledTree, Layout, DisplayLists), page: &PageId, screen: Option<usize>, region: [f32; 4], scale: f32, dimensions: (u32, u32), images: &crate::Images) -> Result<rune::Pixels, CaptureError> {
    let (styled, layout, lists) = prepared;
    let stage = doc.stage_color(page).and_then(parse_color).map(|c| color(c.resolve(sheet_css::Rgba::BLACK)));
    #[cfg(not(target_arch = "wasm32"))]
    let gpu = gpu().ok();
    #[cfg(not(target_arch = "wasm32"))]
    let shaders = gpu.as_deref()
        .map(|gpu| surface_stills(gpu, &doc, &styled, &layout, images, scale.clamp(0.25, 2.0), screen.as_slice(), Some(region)))
        .unwrap_or_default();
    #[cfg(target_arch = "wasm32")]
    let shaders = Frames::default();
    let scene = Scene { doc, styled, layout, lists: Mutex::new(lists), record_page: false, preview_devices: false, screen, region, background: stage.unwrap_or(Color::TRANSPARENT), shaders, images: images.clone(), markup: Vec::new() };
    let (pw, ph) = dimensions;
    // The scene lays out at page size and the device scale shrinks it into the thumbnail.
    let mut rt = Runtime::new(scene, view, (region[2], region[3]), rune::Env::new(false, scale));
    // An unset stage lets the card's own canvas show through in either theme.
    rt.set_transparent(true);
    let (pw, ph) = (pw.max(1), ph.max(1));
    #[cfg(not(target_arch = "wasm32"))]
    let mut pixels = draw_pixels(gpu.as_ref(), pw, ph, &mut rt, true)?.rgba;
    #[cfg(target_arch = "wasm32")]
    let mut pixels = draw_cpu_pixels(&mut rt, pw, ph, true)?.rgba;
    straight_alpha(&mut pixels);
    Ok(rune::Pixels::from_rgba(pw, ph, pixels))
}

/// Renders one laid-out box and its descendants to straight-alpha pixels, without a window.
/// `stage` is only the color a backdrop blur picks up from around the box. Returns `None` for
/// an undrawable box, unsettled images, WARP or GPU failure.
#[cfg(not(target_arch = "wasm32"))]
pub fn box_pixels(
    doc: &Document, styled: &StyledTree, layout: &Layout, images: &crate::Images,
    root: usize, stage: Color, env: rune::Env,
) -> Option<rune::Pixels> {
    let scale = env.scale;
    let [x, y, w, h] = layout.boxes.get(root)?.rect;
    let (pw, ph) = ((w * scale).ceil(), (h * scale).ceil());
    if !scale.is_finite() || scale <= 0.0 || !(1.0..=4096.0).contains(&pw)
        || !(1.0..=4096.0).contains(&ph) || pw * ph > 4_194_304.0
    {
        return None;
    }
    let media = CaptureMedia { scene: None, budget: &StillBudget::default() };
    let paint = Paint { blur_allowed: true, doc, styled, layout, images, media: &media, skip: None, scale };
    let ((content, awaits), failed) = crate::Images::failing(|| {
        crate::Images::awaiting(|| paint.boxed(root, [x, y], &|_| None))
    });
    if awaits || failed { return None; }
    // Device pixels drawn around the box: as far as its widest backdrop blur samples.
    let pad = (blur_reach(styled, layout, root) * scale).ceil();
    let (dw, dh) = (pw + 2.0 * pad, ph + 2.0 * pad);
    if dw.max(dh) > MAX_SIDE as f32 { return None; }
    let margin = pad / scale;
    let mut view = el().size(dw / scale, dh / scale).child(el().absolute(margin, margin).size(w, h).child(content?));
    if pad > 0.0 { view = view.fill(stage); }
    let mut rt = Runtime::new(view, |view, _| view.clone(), (dw / scale, dh / scale), env);
    rt.set_transparent(true);
    let gpu = gpu().ok()?;
    if skip_warp(&gpu) { return None; }
    let (pw, ph, pad) = (pw as u32, ph as u32, pad as usize);
    let mut rgba = draw_gpu_pixels(&gpu, dw as u32, dh as u32, &mut rt)?;
    if pad > 0 {
        let (row, line) = (dw as usize * 4, pw as usize * 4);
        rgba = rgba.chunks_exact(row).skip(pad).take(ph as usize).flat_map(|r| &r[pad * 4..pad * 4 + line]).copied().collect();
    }
    straight_alpha(&mut rgba);
    Some(rune::Pixels::from_rgba(pw, ph, rgba))
}

/// How far outside a box the backdrop blurs in it sample, in CSS px: Rune reads 3σ + 2.
#[cfg(not(target_arch = "wasm32"))]
fn blur_reach(styled: &StyledTree, layout: &Layout, root: usize) -> f32 {
    let mut reach = 0.0_f32;
    let mut stack = vec![root];
    while let Some(i) = stack.pop() {
        let b = &layout.boxes[i];
        if !b.anonymous && let Some(fx) = &styled.nodes[b.styled].style.effects {
            reach = reach.max(fx.backdrop_blurs().filter(|v| *v > 0.).map(|v| 3. * v + 2.).sum());
        }
        stack.extend(&b.children);
    }
    reach
}

fn straight_alpha(pixels: &mut [u8]) {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if crate::workers::parallel_pixels(pixels, straight_alpha_part) { return; }
    straight_alpha_part(pixels);
}

fn straight_alpha_part(pixels: &mut [u8]) {
    // Rune blends into RGBA8 with premultiplied sRGB. Pixels and the saved PNG
    // expect straight alpha, including at the edges of text and soft shadows.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let pixels = sheet_appkit::straight_rgba_blocks::<false>(pixels);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let a = u32::from(pixel[3]);
        if (1..255).contains(&a) {
            for c in &mut pixel[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// Every shader's still frame, or only of the boxes in `within` when it names any.
#[cfg(not(target_arch = "wasm32"))]
fn surface_stills(gpu: &Gpu, doc: &Document, styled: &StyledTree, layout: &Layout, images: &crate::Images, scale: f32, within: &[usize], region: Option<[f32; 4]>) -> Frames {
    let mut out = Frames::default();
    let mut shaders = Vec::new();
    for b in layout.boxes.iter().filter(|b| !b.anonymous) {
        let node = &styled.nodes[b.styled];
        if !node.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE) || node.attributes.contains_key(sheet_shaders::HIDDEN_ATTRIBUTE) { continue; }
        if let Some([rx, ry, rw, rh]) = region {
            let ancestor_expands_paint = std::iter::successors(node.parent, |&i| styled.nodes[i].parent)
                .any(|i| {
                    let s = &styled.nodes[i].style;
                    !s.transforms().is_empty() || s.filter_blur() > 0.0 || !s.drop_shadows().is_empty()
                });
            if !ancestor_expands_paint {
                // paint_bounds already includes this box's own transform.
                let [x0, y0, x1, y1] = b.paint_bounds;
                if x1 <= rx || x0 >= rx + rw || y1 <= ry || y0 >= ry + rh {
                    continue;
                }
            }
        }
        // Only the isolated frame's shaders need a still at its larger scale.
        if !within.is_empty()
            && !std::iter::successors(Some(b.styled), |&i| styled.nodes[i].parent)
                .any(|i| within.iter().any(|&root| i == layout.boxes[root].styled))
        {
            continue;
        }
        let Some(id) = node.node_id() else { continue };
        let Some((shader, params)) = sheet_shaders::info(doc.nodes.get(id)) else { continue };
        let picture = params.image().and_then(|src| images.get(src)).map(|(pixels, _)| pixels);
        shaders.push((id, shader, params, picture, (b.rect[2], b.rect[3])));
    }
    if shaders.is_empty() { return out; }
    let mut renderer = sheet_shaders::Renderer::new(gpu);
    let draws: Vec<_> = shaders.iter().map(|(_, shader, params, picture, size)| {
        sheet_shaders::gpu::Draw::new(shader, params, *size, scale, sheet_shaders::STILL_SECONDS).with_picture(picture.as_ref())
    }).collect();
    let rendered = renderer.render_batch(&draws);
    for ((id, ..), result) in shaders.into_iter().zip(rendered) {
        if let Ok(f) = result {
            out.nodes.insert(id.to_owned(), rune::Pixels::from_rgba(f.width, f.height, f.rgba));
        }
    }
    out
}

struct CaptureMedia<'a> {
    scene: Option<&'a Scene>,
    budget: &'a StillBudget,
}

impl Media for CaptureMedia<'_> {
    fn frame(&self, node: &str) -> Option<MediaFrame> {
        self.scene?.shaders.frame(node)
    }

    fn three_still(&self, node: &str, images: &crate::Images, data: &str, size: [u32; 2]) -> Result<Option<rune::Pixels>, &'static str> {
        if let Some(scene) = self.scene {
            let Some(&slot) = scene.layout.by_node.get(node) else { return Ok(None) };
            let b = &scene.layout.boxes[slot];
            if !scene.shows_layer(b.styled, b.rect, |_| true) { return Ok(None); }
        }
        self.budget.get(images, node, data, size).map(Some)
    }
}

fn view(s: &Scene, cx: &mut Cx<Scene>) -> El {
    scene_element(s, cx.env().scale, &StillBudget::default())
}

fn scene_element(s: &Scene, scale: f32, budget: &StillBudget) -> El {
    let media = CaptureMedia { scene: Some(s), budget };
    let paint = Paint { blur_allowed: true, layout: &s.layout, styled: &s.styled, doc: &s.doc, media: &media, images: &s.images, skip: None, scale };
    let mut lists = std::mem::take(&mut *s.lists.lock().unwrap_or_else(|e| e.into_inner()));
    let wrap = |id: &str, rect, _clips, content| {
        if s.preview_devices { paint.preview_screen(id, rect, content) } else { content }
    };
    let world = match s.screen {
        Some(i) => el().child(lists.paint(&paint, i, [0.0, 0.0], &|_| None, &wrap).unwrap_or_else(el)),
        None => {
            let [x, y, w, h] = s.region;
            paint.world_in(None, &|_| None, Some([x, y, x + w, y + h]), &mut lists, &wrap)
        }
    }.absolute(-s.region[0], -s.region[1]);
    let mut crop = el().size(s.region[2], s.region[3]).fill(s.background).clip_rounded(0.0).child(world);
    for mark in &s.markup {
        crop = crop.child(crate::annotations::paint(mark, [s.region[0], s.region[1]], 1.0, rune::color::hex("#E53E50").unwrap_or(Color::BLACK)));
    }
    crop
}

// Capture threads share Rune's device and immutable pipeline cache. A thumbnail
// worker can exit and release the last reference without a permanent global GPU.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn gpu() -> Result<Arc<Gpu>, CaptureError> {
    static SHARED: Mutex<Weak<Gpu>> = Mutex::new(Weak::new());
    let acquire = || {
        let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(gpu) = shared.upgrade().filter(|g| !g.is_lost()) { return Ok(gpu); }
        let gpu = Arc::new(sheet_shaders::gpu::offscreen_gpu().map_err(CaptureError::Gpu)?);
        *shared = Arc::downgrade(&gpu);
        Ok(gpu)
    };
    #[cfg(target_os = "macos")]
    return objc2::rc::autoreleasepool(|_| acquire());
    #[cfg(not(target_os = "macos"))]
    acquire()
}

// Initialize this after readback. Queue teardown needs wgpu's thread-local lock
// tracer, and thread locals are destroyed in reverse order of initialization.
#[cfg(not(target_arch = "wasm32"))]
fn retain_gpu(gpu: &Arc<Gpu>) {
    thread_local! {
        static LOCAL: RefCell<Option<Arc<Gpu>>> = const { RefCell::new(None) };
    }
    LOCAL.with_borrow_mut(|slot| *slot = Some(gpu.clone()));
}

/// The box `page` lays out in: Page 1 takes the width a capture asks for.
fn viewport(doc: &Document, page: &PageId, opts: &CaptureOptions<'_>) -> (f32, f32) {
    match page {
        None => (opts.width, page_box(doc, &None).1),
        Some(_) => page_box(doc, page),
    }
}

fn stage(doc: &Document, page: &PageId) -> Option<Color> {
    doc.stage_color(page).and_then(parse_color).map(|c| color(c.resolve(sheet_css::Rgba::BLACK)))
}

/// Layers taken out of their page, each to be drawn with everything in it and nothing else.
pub(crate) struct Selection {
    pub(crate) scene: Scene,
    /// The boxes of the layers, none of them inside another.
    pub(crate) boxes: Vec<usize>,
    /// Layers that were asked for but show nothing.
    pub(crate) hidden: Vec<String>,
    /// What CSS declares inside the inline SVGs of their page.
    pub(crate) declared: crate::vector::media::Declared,
}

/// `roots`, or the layer or page `opts.root` names, or Page 1. The region of a selection of layers
/// holds everything they draw, shadows and all, where the transforms around them put it.
pub(crate) fn scene_for_roots(doc: Arc<Document>, opts: &CaptureOptions<'_>, roots: &[&str]) -> Result<Selection, CaptureError> {
    let asked = if roots.is_empty() { opts.root.as_slice() } else { roots };
    let mut layers: Vec<&str> = Vec::new();
    for &id in asked {
        if !doc.nodes.contains_key(id) {
            return Err(CaptureError::MissingNode(id.to_owned()));
        }
        if !layers.contains(&id) {
            layers.push(id);
        }
    }
    let page = layers.first().and_then(|id| page_of(&doc, id));
    if let Some(&other) = layers.iter().find(|id| page_of(&doc, id) != page) {
        return Err(CaptureError::MixedPages { first: doc.layer_name(layers[0]), other: doc.layer_name(other) });
    }
    // A layer already comes with the ones inside it.
    let inside = |id: &str| {
        let above = std::iter::successors(doc.nodes.get(id).and_then(|n| n.parent_id()), |&at| doc.nodes.get(at).and_then(|n| n.parent_id()));
        above.into_iter().any(|at| layers.contains(&at))
    };
    let layers: Vec<&str> = layers.iter().copied().filter(|id| !inside(id)).collect();
    let whole = layers.is_empty() || page.as_deref().is_some_and(|page| layers == [page]);
    let viewport = viewport(&doc, &page, opts);
    // Layout probes natural sizes across the whole page; only the selected artwork's draws
    // should contribute to loading/failure diagnostics, while external layout probes still count.
    let ((styled, layout), (_, _, external)) = crate::Images::observe(|| lay_out_in(&doc, &page, viewport, opts.images));
    crate::Images::note_observations((false, false, external));
    let boxes: Vec<usize> = match layers.as_slice() {
        [] => layout.boxes.first().map(|page| page.children.clone()).unwrap_or_default(),
        ids => ids.iter().filter_map(|id| layout.by_node.get(*id).copied()).collect(),
    };
    let one_screen = matches!(layers.as_slice(), [id] if doc.nodes.get(*id).and_then(sheet_model::frames::DeviceFrame::of).is_some());
    let background = if one_screen { Color::TRANSPARENT } else { stage(&doc, &page).unwrap_or(Color::WHITE) };
    let named = |ids: &[&str]| ids.first().map_or_else(|| "Page 1".to_owned(), |id| (*id).to_owned());
    let scene = Scene {
        doc, styled, layout, lists: Default::default(), record_page: false, preview_devices: false, screen: None, region: [0.0; 4], background,
        shaders: Frames::default(), images: opts.images.clone(), markup: Vec::new(),
    };
    let declared = crate::vector::media::declarations(&scene, &page, viewport);
    let mut selection = Selection { scene, boxes, hidden: Vec::new(), declared };
    let scene = &mut selection.scene;
    if whole {
        let bounded = page.is_some() && scene.doc.is_bounded_page(&page);
        let own = selection.boxes.first().filter(|_| bounded).map(|&i| scene.layout.boxes[i].rect);
        scene.region = own.unwrap_or_else(|| page_region(&scene.doc, &page, &scene.layout, viewport));
    } else {
        let ink = crate::vector::ink::Ink::new(scene, &selection.declared, crate::vector::density(opts));
        let mut region = None;
        for id in &layers {
            match scene.layout.by_node.get(*id).and_then(|&i| ink.region(i)) {
                Some(own) => region = crate::vector::ink::union(region, Some(own)),
                None => selection.hidden.push((*id).to_owned()),
            }
        }
        scene.region = region.map_or([0.0; 4], |region| region.rect());
        selection.boxes.retain(|&i| scene.styled.nodes[scene.layout.boxes[i].styled].node_id().is_none_or(|id| !selection.hidden.iter().any(|hidden| hidden == id)));
    }
    if scene.region[2] <= 0.0 || scene.region[3] <= 0.0 {
        return Err(CaptureError::NotDrawn(named(&layers)));
    }
    Ok(selection)
}

impl Selection {
    /// Draws the still frame of every shader in the selection, `scale` pixels to a point. There are
    /// none where no GPU could.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn draw_shaders(&mut self, scale: f32) {
        let scene = &mut self.scene;
        if !scene.styled.nodes.iter().any(|node| node.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE)) {
            return;
        }
        let Ok(gpu) = gpu() else { return };
        scene.shaders = surface_stills(&gpu, &scene.doc, &scene.styled, &scene.layout, &scene.images, scale, &self.boxes, None);
        if gpu.device.poll(wgpu::PollType::Poll).is_ok() && !gpu.is_lost() {
            retain_gpu(&gpu);
        }
    }

    /// Captures in a browser have no GPU of their own to draw them with.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn draw_shaders(&mut self, _scale: f32) {}
}

/// Conservative border-box rect of a top-level frame whose inline styles clip all descendants
/// and cannot paint outside its own box. Returns `None` when layout is needed to know its bounds.
pub(crate) fn clipped_frame_rect(e: &sheet_model::ElementNode) -> Option<[f32; 4]> {
    if !matches!(
        e.tag.to_ascii_lowercase().as_str(),
        "div" | "section" | "article" | "main" | "header" | "footer" | "nav" | "aside" | "form" | "figcaption"
    ) {
        return None;
    }
    if e.styles.get("display").is_some_and(|d| {
        let (val, _) = sheet_css::cascade::split_important(d);
        val.trim().eq_ignore_ascii_case("none")
    }) {
        return Some([0.0, 0.0, 0.0, 0.0]);
    }
    // Allowlist only properties that cannot change border-box geometry or paint outside it.
    let safe_prop = |k: &str| -> bool {
        k.starts_with("--")
            || matches!(
                k,
                "position" | "display" | "left" | "top" | "width" | "height"
                    | "overflow" | "overflow-x" | "overflow-y"
                    | "box-sizing" | "color" | "opacity" | "visibility" | "z-index"
                    | "cursor" | "pointer-events" | "user-select"
                    | "border-radius" | "border-top-left-radius" | "border-top-right-radius"
                    | "border-bottom-right-radius" | "border-bottom-left-radius"
                    | "mix-blend-mode" | "isolation" | "backdrop-filter"
                    | "background" | "background-color" | "background-image" | "background-size"
                    | "background-position" | "background-position-x" | "background-position-y"
                    | "background-repeat" | "background-clip" | "background-origin"
                    | "background-attachment" | "background-blend-mode"
                    | "font" | "font-family" | "font-size" | "font-weight" | "font-style"
                    | "font-variant" | "font-variant-numeric" | "font-feature-settings"
                    | "font-stretch" | "font-optical-sizing"
                    | "line-height" | "letter-spacing" | "word-spacing" | "word-break"
                    | "white-space" | "overflow-wrap" | "word-wrap"
                    | "text-align" | "text-decoration" | "text-decoration-line"
                    | "text-decoration-color" | "text-decoration-style" | "text-transform"
                    | "text-overflow" | "text-shadow" | "text-indent" | "text-wrap"
                    | "flex" | "flex-direction" | "flex-wrap" | "flex-flow"
                    | "gap" | "row-gap" | "column-gap"
                    | "grid-template-columns" | "grid-template-rows" | "grid-auto-flow"
                    | "grid-auto-rows" | "grid-auto-columns" | "grid-gap"
                    | "grid-row-gap" | "grid-column-gap"
                    | "align-items" | "align-content" | "justify-content" | "justify-items"
                    | "place-items" | "place-content" | "order"
            )
    };
    let mut overflow_x: Option<(bool, String)> = None;
    let mut overflow_y: Option<(bool, String)> = None;
    for (key, raw) in &e.styles {
        let k = key.as_str();
        if !safe_prop(k) {
            return None;
        }
        match k {
            "overflow" => {
                let (val, imp) = sheet_css::cascade::split_important(raw);
                let mut count = 0usize;
                sheet_css::shorthand::expand_into("overflow", &val, |lk, lv| {
                    count += 1;
                    let slot = match lk {
                        "overflow-x" => &mut overflow_x,
                        "overflow-y" => &mut overflow_y,
                        _ => return,
                    };
                    if slot.as_ref().is_none_or(|(prev_imp, _)| imp >= *prev_imp) {
                        *slot = Some((imp, lv.trim().to_ascii_lowercase()));
                    }
                });
                if count != 2 {
                    return None;
                }
            }
            "overflow-x" | "overflow-y" => {
                let (val, imp) = sheet_css::cascade::split_important(raw);
                let slot = if k == "overflow-x" { &mut overflow_x } else { &mut overflow_y };
                if slot.as_ref().is_none_or(|(prev_imp, _)| imp >= *prev_imp) {
                    *slot = Some((imp, val.trim().to_ascii_lowercase()));
                }
            }
            _ => {}
        }
    }
    let clips = |o: Option<(bool, String)>| o.is_some_and(|(_, v)| matches!(v.as_str(), "hidden" | "clip"));
    if !(clips(overflow_x) && clips(overflow_y)) {
        return None;
    }
    let px = |k: &str| -> Option<f32> {
        let v = e.styles.get(k)?.trim();
        let n = if v == "0" { 0.0 } else { v.strip_suffix("px")?.parse::<f32>().ok()? };
        n.is_finite().then_some(n)
    };
    let (x, y, w, h) = (px("left")?, px("top")?, px("width")?, px("height")?);
    (w >= 0.0 && h >= 0.0).then_some([x, y, w, h])
}

/// Lay out only `root_id`'s top-level frame (plus any sibling frame that may overlap it) when
/// Page 1 has no stylesheets and every top-level frame is independently positioned out of flow.
fn try_lay_out_root(
    doc: &Document,
    page: &PageId,
    root_id: &str,
    size: (f32, f32),
    images: &crate::Images,
) -> Option<(StyledTree, Layout)> {
    if page.is_some() || !doc.stylesheets.is_empty() {
        return None;
    }
    let all_roots = doc.visible_root_ids(page);
    if all_roots.len() < 2 {
        return None;
    }
    let target_frame = doc.top_of(root_id)?;
    if !all_roots.iter().any(|id| id == target_frame) {
        return None;
    }
    // Every top-level root must be out of normal flow so omitting siblings cannot change the
    // containing block size or static position.
    let out_of_flow = all_roots.iter().all(|id| {
        let Some(e) = doc.element(id) else { return false };
        e.namespace == sheet_model::Namespace::Html
            && e.styles.get("position").is_some_and(|p| matches!(p.trim(), "absolute" | "fixed"))
            && e.styles.get("display").is_none_or(|d| matches!(d.trim(), "block" | "flex" | "grid" | "none"))
            && e.styles.keys().all(|k| k.as_str() != "all" && !k.bytes().any(|b| b.is_ascii_uppercase()))
    });
    if !out_of_flow {
        return None;
    }
    let is_device_frame = doc.nodes.get(root_id).and_then(sheet_model::frames::DeviceFrame::of).is_some();
    if !is_device_frame
        && !all_roots
            .iter()
            .filter(|id| id.as_str() != target_frame)
            .any(|id| doc.element(id).and_then(clipped_frame_rect).is_some())
    {
        return None;
    }
    let (styled, layout) = crate::lay_out_roots(doc, &[target_frame.to_owned()], size, images);
    if layout.size != size || !styled.by_id.get(target_frame).is_some_and(|&i| crate::anchored_root(&styled.nodes[i].style)) {
        return None;
    }
    if is_device_frame {
        return Some((styled, layout));
    }
    let region = layout
        .boxes
        .iter()
        .find(|b| !b.anonymous && styled.nodes[b.styled].node_id() == Some(root_id))
        .map(|b| {
            let style = &styled.nodes[b.styled].style;
            if style.transforms().is_empty() { b.rect } else { BoxTransform::new(b.rect, style).bounds(b.rect) }
        })
        .filter(|r| r[2] > 0.0 && r[3] > 0.0);
    let Some([rx, ry, rw, rh]) = region else {
        return Some((styled, layout));
    };
    let mut needed: Vec<String> = Vec::new();
    for id in all_roots.iter() {
        if id == target_frame {
            needed.push(id.clone());
            continue;
        }
        if let Some(e) = doc.element(id)
            && let Some([ox, oy, ow, oh]) = clipped_frame_rect(e)
            && (ow <= 0.0 || oh <= 0.0 || ox + ow <= rx || ox >= rx + rw || oy + oh <= ry || oy >= ry + rh)
        {
            continue;
        }
        needed.push(id.clone());
    }
    if needed.len() == 1 {
        return Some((styled, layout));
    }
    if needed.len() < all_roots.len() {
        return Some(crate::lay_out_roots(doc, &needed, size, images));
    }
    None
}

/// The region and background a capture of `opts.root` shows, with the layout it comes from.
pub(crate) fn scene(doc: Arc<Document>, opts: &CaptureOptions<'_>, record: bool) -> Result<Scene, CaptureError> {
    let page = match opts.root {
        Some(id) if !doc.nodes.contains_key(id) => return Err(CaptureError::MissingNode(id.to_owned())),
        Some(id) => page_of(&doc, id),
        None => None,
    };
    let size = viewport(&doc, &page, opts);
    let ((styled, layout), (_, _, external)) = crate::Images::observe(|| {
        opts.root
            .filter(|&id| Some(id) != page.as_deref())
            .and_then(|id| try_lay_out_root(&doc, &page, id, size, opts.images))
            .unwrap_or_else(|| lay_out_in(&doc, &page, size, opts.images))
    });
    crate::Images::note_observations((false, false, external));
    let record_page = record && opts.root.is_none() && doc.nodes.len() >= crate::PARALLEL_NODES && crate::independent_part(&styled);
    let screen = opts.root
        .filter(|id| doc.nodes.get(*id).and_then(sheet_model::frames::DeviceFrame::of).is_some())
        .and_then(|id| layout.by_node.get(id).copied());
    let stage = stage(&doc, &page);
    let region = match opts.root {
        Some(id) if Some(id) != page.as_deref() || doc.is_bounded_page(&page) => layout
            .boxes
            .iter()
            .find(|b| !b.anonymous && styled.nodes[b.styled].node_id() == Some(id))
            .map(|b| {
                let style = &styled.nodes[b.styled].style;
                if style.transforms().is_empty() {
                    b.rect
                } else {
                    BoxTransform::new(b.rect, style).bounds(b.rect)
                }
            })
            .filter(|r| r[2] > 0.0 && r[3] > 0.0)
            .ok_or_else(|| CaptureError::NotDrawn(id.to_owned()))?,
        _ => page_region(&doc, &page, &layout, size),
    };
    let background = if screen.is_some() { Color::TRANSPARENT } else { stage.unwrap_or(Color::WHITE) };
    Ok(Scene { doc, styled, layout, lists: Default::default(), record_page, preview_devices: false, screen, region, background, shaders: Frames::default(), images: opts.images.clone(), markup: Vec::new() })
}

/// Renders `opts.root` (or Page 1) of `doc` to an encoded image. A layer keeps its transparency
/// in formats with alpha; a page, or a layer on a coloured stage, keeps that backdrop.
pub fn capture(doc: Arc<Document>, opts: &CaptureOptions<'_>) -> Result<Captured, CaptureError> {
    let transparent = opts.format != ImageFormat::Jpeg && opts.root.is_some_and(|id| {
        let page = page_of(&doc, id);
        page.as_deref() != Some(id) && doc.stage_color(&page).is_none()
    });
    let mut scene = scene(doc, opts, true)?;
    if transparent { scene.background = Color::TRANSPARENT; }
    draw_observed(scene, opts.pixel_ratio.clamp(1.0, 3.0), opts.format, transparent, |_, _| ()).map(|(image, ())| image)
}

/// Captures a frame from a browser preview document already scoped to that frame.
pub fn capture_play(doc: Arc<Document>, root: &str, viewport: (f32, f32), images: &crate::Images) -> Result<Captured, CaptureError> {
    let (styled, layout) = lay_out_in(&doc, &None, viewport, images);
    let screen = *layout.by_node.get(root).ok_or_else(|| CaptureError::NotDrawn(root.into()))?;
    let [x, y, width, height] = layout.boxes[screen].rect;
    if width <= 0.0 || height <= 0.0 {
        return Err(CaptureError::NotDrawn(root.into()));
    }
    let background = doc.stage_color(&None).and_then(parse_color)
        .map(|c| color(c.resolve(sheet_css::Rgba::BLACK)))
        .unwrap_or(Color::WHITE);
    let scene = Scene {
        doc, styled, layout, lists: Default::default(), record_page: false, preview_devices: false, screen: Some(screen),
        region: [x, y, viewport.0, viewport.1], background,
        shaders: Frames::default(), images: images.clone(), markup: Vec::new(),
    };
    draw(scene, 1.0, ImageFormat::Png)
}

/// Captures a shader node's pixels without baking the authored CSS box or its backdrop.
#[cfg(not(target_arch = "wasm32"))]
pub fn capture_surface(doc: &Document, id: &str, viewport: (f32, f32), images: &crate::Images) -> Result<Captured, CaptureError> {
    let page = crate::page_of(doc, id);
    let (styled, layout) = lay_out_in(doc, &page, viewport, images);
    let laid = layout.by_node.get(id).and_then(|&index| layout.boxes.get(index)).cloned()
        .filter(|b| b.rect[2] > 0.0 && b.rect[3] > 0.0)
        .ok_or_else(|| CaptureError::NotDrawn(id.into()))?;
    let scale = (1_200.0 / laid.rect[2].max(laid.rect[3])).min(1.0);
    let single = Layout { boxes: vec![laid], by_node: Arc::default(), size: layout.size, page_size: layout.page_size };
    let device = gpu()?;
    let pixels = surface_stills(&device, doc, &styled, &single, images, scale, &[], None)
        .nodes.remove(id).ok_or_else(|| CaptureError::NotDrawn(id.into()))?;
    retain_gpu(&device);
    let (width, height) = pixels.size();
    let format = ImageFormat::Png;
    encode(&pixels.rgba(), width, height, format).map(|bytes| Captured { bytes, width, height, format, approximate: false, gpu_limited: false })
}

/// Capture an explicit page crop with optional review markup.
pub fn capture_region(doc: Arc<Document>, page: &PageId, region: [f32; 4], markup: &[Markup], images: &crate::Images) -> Result<Captured, CaptureError> {
    if region.iter().any(|v| !v.is_finite()) || region[2] <= 0.0 || region[3] <= 0.0 {
        return Err(CaptureError::NotDrawn("review crop".into()));
    }
    let (styled, layout) = lay_out_in(&doc, page, page_box(&doc, page), images);
    let background = doc.stage_color(page).and_then(parse_color).map(|c| color(c.resolve(sheet_css::Rgba::BLACK))).unwrap_or(Color::WHITE);
    let scene = Scene { doc, styled, layout, lists: Default::default(), record_page: false, preview_devices: false, region, background, screen: None, shaders: Frames::default(), images: images.clone(), markup: markup.to_vec() };
    let ratio = (1400.0 / region[2].max(region[3])).min(1.0);
    draw(scene, ratio, ImageFormat::Png)
}

fn draw(scene: Scene, ratio: f32, format: ImageFormat) -> Result<Captured, CaptureError> {
    draw_observed(scene, ratio, format, false, |_, _| ()).map(|(image, ())| image)
}

impl Scene {
    fn prepare_output(&mut self, ratio: f32) -> Result<(u32, u32), CaptureError> {
        let [_, _, w, h] = self.region;
        let (pw, ph) = ((w * ratio).ceil() as u32, (h * ratio).ceil() as u32);
        if pw > MAX_SIDE || ph > MAX_SIDE {
            return Err(CaptureError::TooLarge { width: pw, height: ph });
        }
        if self.record_page && let Some(scope) = self.layout.boxes.first()
            && let Some(parts) = crate::workers::record_frames(&self.layout, &scope.children, |roots| {
                DisplayLists::record(&self.doc, &self.styled, &self.layout, roots, None)
            })
        {
            let lists = self.lists.get_mut().unwrap_or_else(|e| e.into_inner());
            for part in parts {
                lists.append(part, 0);
            }
            lists.bind(&self.doc, &self.styled, &self.layout);
        }
        Ok((pw.max(1), ph.max(1)))
    }
}

/// `inspect` sees the scene and what each image drew as in the painted frame.
#[cfg(not(target_arch = "wasm32"))]
fn draw_observed<T>(scene: Scene, ratio: f32, format: ImageFormat, transparent: bool, inspect: impl FnOnce(&Scene, &crate::images::Painted) -> T) -> Result<(Captured, T), CaptureError> {
    draw_with(gpu(), scene, ratio, format, transparent, inspect)
}

/// Draws `scene` with the adapter [`gpu`] found, or on the CPU when the machine has none, the way
/// a window without an adapter draws itself. `gpu` is a parameter so a test can hand over the
/// answer a GPU-less machine gets without needing one.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn draw_with<T>(gpu: Result<Arc<Gpu>, CaptureError>, mut scene: Scene, ratio: f32, format: ImageFormat, transparent: bool, inspect: impl FnOnce(&Scene, &crate::images::Painted) -> T) -> Result<(Captured, T), CaptureError> {
    let (pw, ph) = scene.prepare_output(ratio)?;
    let (w, h) = (scene.region[2], scene.region[3]);
    // A shader's still frame is rendered by its GPU player; without one the box paints empty,
    // as it does in a window without an adapter.
    // The pictures it samples are read here, not in the frame, so what they gave is kept too.
    let (adapter, sampled) = crate::Images::painted(|| gpu.ok().inspect(|adapter| {
        if scene.shaders.is_empty() {
            scene.shaders = surface_stills(adapter, &scene.doc, &scene.styled, &scene.layout, &scene.images, ratio.max(2.0), scene.screen.as_slice(), Some(scene.region));
        }
    }));
    let shader_missing = preview::shader_missing(&scene);
    let mut rt = Runtime::new(scene, view, (w, h), rune::Env::new(false, ratio));
    rt.set_transparent(transparent);
    // Huge readbacks (48+ MiB RGBA) serialize end-to-end; normal pages overlap
    // GPU rendering (bounded by DrawSlots) with CPU encoding across workers.
    static LARGE: Mutex<()> = Mutex::new(());
    let _large = (pw * ph > 12_000_000).then(|| LARGE.lock().unwrap_or_else(|e| e.into_inner()));
    let opaque_bg = rt.state.background.a >= 1.0;
    let (drawn, mut painted) = crate::Images::painted(|| draw_pixels(adapter.as_ref(), pw, ph, &mut rt, transparent));
    for (src, reason) in sampled.sources {
        let slot = painted.sources.entry(src).or_insert(reason);
        if reason.is_some() { *slot = reason; }
    }
    let Drawn { mut rgba, approximate, .. } = match drawn {
        Ok(drawn) => drawn,
        Err(error) => {
            drop(rt);
            #[cfg(target_os = "macos")]
            sheet_appkit::reclaim_memory();
            return Err(error);
        }
    };
    let gpu_limited = approximate || shader_missing;
    if transparent && !opaque_bg { straight_alpha(&mut rgba); }
    let evidence = inspect(&rt.state, &painted);
    drop(rt);
    let encoded = encode(&rgba, pw, ph, format);
    drop(rgba);
    #[cfg(target_os = "macos")]
    sheet_appkit::reclaim_memory();
    encoded.map(|bytes| (Captured::painted(bytes, pw, ph, format, gpu_limited, &painted), evidence))
}

/// The frame's pixels in straight RGBA, painted by Rune's software painter the way a window
/// without an adapter paints itself: a frame it cannot draw exactly is painted degraded — without
/// the effect only a GPU can draw — when Rune allows that, so the capture keeps its content.
fn draw_cpu_pixels<S: 'static>(rt: &mut Runtime<S>, width: u32, height: u32, transparent: bool) -> Result<Drawn, CaptureError> {
    use rune_host::render::cpu_boot::{CpuPainter, Scene as CpuScene, Target};
    rt.frame(0.0);
    let core = rt.core_mut();
    #[cfg(not(target_arch = "wasm32"))]
    let threads = rune_host::window::cpu_first::painter_threads();
    #[cfg(target_arch = "wasm32")]
    let threads = 1;
    let mut painter = CpuPainter::new(threads);
    painter.fill_masks(&mut core.text.atlas);
    let mut scene = CpuScene::new(&core.instances, &core.text.atlas, &core.images, (width, height), core.clear_color_for([width as f32, height as f32]))
        .lcd(!transparent && core.text.atlas.lcd)
        .srgb_blend(core.srgb_blend())
        .fade_stops(core.fade_stops())
        .backdrop_filters(core.backdrop_filters())
        .native_surfaces(!core.surfaces.is_empty())
        .font_smoothing(core.font_smoothing());
    let spatial = core.spatial_nodes();
    if !spatial.is_empty() { scene = scene.spatial_nodes(spatial); }
    let stride = width as usize * 4;
    let mut bgra = vec![0u8; stride * height as usize];
    let approximate = match painter.paint(&scene, &mut Target::with_stride(&mut bgra, width, height, stride)) {
        Ok(_) => false,
        Err(why) if why.is_degradable() => {
            painter.paint(&scene.degraded(true), &mut Target::with_stride(&mut bgra, width, height, stride))
                .map_err(|blocker| CaptureError::Cpu(format!("the frame needs {blocker:?} to draw")))?;
            true
        }
        Err(why) => return Err(CaptureError::Cpu(format!("the frame needs {why:?} to draw"))),
    };
    let rgba = bgra.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    // The CPU painter keeps the tinted box and content but skips lens slots.
    Ok(Drawn { rgba, approximate: approximate || !core.effect_backdrops().is_empty(), on_gpu: false })
}

// Bound the combined targets, staging buffers and renderers while allowing
// independent small screenshots to keep the GPU busy during readback.
#[cfg(not(target_arch = "wasm32"))]
struct DrawSlots(u32);

#[cfg(not(target_arch = "wasm32"))]
const SLOTS: u32 = 4;
#[cfg(not(target_arch = "wasm32"))]
static IN_USE: Mutex<u32> = Mutex::new(0);
#[cfg(not(target_arch = "wasm32"))]
static FREED: Condvar = Condvar::new();

#[cfg(not(target_arch = "wasm32"))]
impl DrawSlots {
    fn acquire(width: u32, height: u32) -> Self {
        // Only the request at the front waits on the condition. A stream of
        // small screenshots cannot keep overtaking a waiting large export.
        static ADMIT: Mutex<()> = Mutex::new(());
        let _admit = ADMIT.lock().unwrap_or_else(|e| e.into_inner());
        let slots = width.saturating_mul(height).div_ceil(1_000_000).clamp(1, SLOTS);
        let used = IN_USE.lock().unwrap_or_else(|e| e.into_inner());
        let mut used = FREED.wait_while(used, |n| *n + slots > SLOTS).unwrap_or_else(|e| e.into_inner());
        *used += slots;
        Self(slots)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for DrawSlots {
    fn drop(&mut self) {
        *IN_USE.lock().unwrap_or_else(|e| e.into_inner()) -= self.0;
        FREED.notify_one();
    }
}

struct Drawn {
    rgba: Vec<u8>,
    /// The software painter left out an effect or a transform that only a GPU draws.
    approximate: bool,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    on_gpu: bool,
}

/// Whether `gpu` is WARP. Newer Windows' WARP draws shaders, but a page can crash it inside
/// `d3d10warp.dll`, so no page is drawn on it.
#[cfg(not(target_arch = "wasm32"))]
fn skip_warp(gpu: &Arc<Gpu>) -> bool {
    let warp = sheet_shaders::gpu::is_warp(gpu);
    // Keep it for the next capture's shaders. Polling starts wgpu's thread locals, which
    // `retain_gpu` needs first, and shows whether the device is still there.
    if warp && gpu.device.poll(wgpu::PollType::Poll).is_ok() && !gpu.is_lost() { retain_gpu(gpu); }
    warp
}

/// The frame's pixels from `gpu`, or painted on the CPU when there is none, it is WARP, or it was lost.
#[cfg(not(target_arch = "wasm32"))]
fn draw_pixels<S: 'static>(gpu: Option<&Arc<Gpu>>, width: u32, height: u32, rt: &mut Runtime<S>, transparent: bool) -> Result<Drawn, CaptureError> {
    if let Some(gpu) = gpu.filter(|gpu| !skip_warp(gpu)) {
        if let Some(rgba) = draw_gpu_pixels(gpu, width, height, rt) {
            let approximate = !rt.effect_backdrops().is_empty() && rune_fx::fx_support(&gpu.device.limits()).is_err();
            return Ok(Drawn { rgba, approximate, on_gpu: true });
        }
        eprintln!("[sheet] the GPU was lost during a capture; drawing it on the CPU");
    }
    draw_cpu_pixels(rt, width, height, transparent)
}

/// `None` when the device was lost before the pixels came back. `Offscreen::read` panics then,
/// which ends the process in release builds, so this reads through its own staging buffer.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn draw_gpu_pixels<S: 'static>(gpu: &Arc<Gpu>, width: u32, height: u32, rt: &mut Runtime<S>) -> Option<Vec<u8>> {
    draw_gpu_pixels_with(gpu, width, height, rt, crate::glass::GlassCompositor::default())
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn draw_gpu_pixels_with<S: 'static>(
    gpu: &Arc<Gpu>, width: u32, height: u32, rt: &mut Runtime<S>, mut compositor: impl rune::compose::Compositor<S>,
) -> Option<Vec<u8>> {
    // Resolve images and build the frame before reserving GPU capacity.
    rt.frame(0.0);
    let _draw = DrawSlots::acquire(width, height);
    if gpu.is_lost() { return None; }
    let mut render = || {
        let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        let target = Offscreen::from_texture(gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sheet capture"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        }));
        let readback = rune_staging::Readback::new(&gpu.device, "sheet capture readback", width, height, 4);
        if rt.effect_backdrops().is_empty() {
            renderer.render_runtime_to_offscreen_with(&gpu.device, &gpu.queue, &target, rt, |encoder| {
                readback.copy_from(encoder, target.texture());
            });
        } else {
            // The default offscreen draw skips custom effect slots. Give captures the
            // same lens pass as the editor, with shaders ready on the first frame.
            use rune_host::frame::compositor::{CompositorArgs, render};
            renderer.upload_images(&gpu.device, &gpu.queue, &mut rt.core_mut().images);
            renderer.set_sync_element_shaders(true);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            render(Some(&mut compositor), rt, CompositorArgs {
                device: &gpu.device, queue: &gpu.queue, encoder: &mut encoder, target: &target.view,
                format: OFFSCREEN_FORMAT, size: (width, height), dt: 0., update_ms: 0., ui: &mut renderer,
            });
            readback.copy_from(&mut encoder, target.texture());
            renderer.submit(&gpu.queue, encoder);
        }
        drop(renderer);
        drop(target);
        readback.try_read(&gpu.device)
    };
    #[cfg(target_os = "macos")]
    let rgba = objc2::rc::autoreleasepool(|_| render())?;
    #[cfg(not(target_os = "macos"))]
    let rgba = render()?;
    retain_gpu(gpu);
    Some(rgba)
}

/// A drawn thumbnail as PNG bytes, to keep between launches.
pub fn encode_png(pixels: &rune::Pixels) -> Result<Vec<u8>, CaptureError> {
    let (w, h, rgba) = pixels.to_rgba().ok_or_else(|| CaptureError::Encode("the image holds no pixels".into()))?;
    // Persisted thumbnails favor compact files over one-off encoding speed.
    png_bytes(&rgba, w, h, image::codecs::png::FilterType::Adaptive)
}

fn png_bytes(rgba: &[u8], w: u32, h: u32, filter: image::codecs::png::FilterType) -> Result<Vec<u8>, CaptureError> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, PngEncoder};
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, filter)
        .write_image(rgba, w, h, image::ExtendedColorType::Rgba8)
        .map_err(|e| CaptureError::Encode(e.to_string()))?;
    Ok(out)
}

/// PNG bytes from [`encode_png`] as pixels again.
pub fn decode_png(bytes: &[u8]) -> Result<rune::Pixels, CaptureError> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).map_err(|e| CaptureError::Encode(e.to_string()))?.into_rgba8();
    Ok(rune::Pixels::from_rgba(image.width(), image.height(), image.into_raw()))
}

pub(crate) fn encode(rgba: &[u8], w: u32, h: u32, format: ImageFormat) -> Result<Vec<u8>, CaptureError> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    let err = |e: image::ImageError| CaptureError::Encode(e.to_string());
    match format {
        // Sub filter is ~2x faster than Paeth per scanline on live tiles and screenshots.
        ImageFormat::Png => return png_bytes(rgba, w, h, image::codecs::png::FilterType::Sub),
        #[cfg(not(target_arch = "wasm32"))]
        ImageFormat::Webp => return webp_bytes(rgba, w, h, 88., 0),
        #[cfg(target_arch = "wasm32")]
        ImageFormat::Webp => image::codecs::webp::WebPEncoder::new_lossless(&mut out)
            .write_image(rgba, w, h, image::ExtendedColorType::Rgba8).map_err(err)?,
        ImageFormat::Jpeg => {
            // JPG has no alpha: flatten over white, as a browser export does.
            let rgb: Vec<u8> = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    let a = p[3] as u32;
                    let over = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
                    [over(p[0]), over(p[1]), over(p[2])]
                })
                .collect();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).write_image(&rgb, w, h, image::ExtendedColorType::Rgb8).map_err(err)?
        }
    }
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
fn webp_bytes(rgba: &[u8], w: u32, h: u32, quality: f32, method: i32) -> Result<Vec<u8>, CaptureError> {
    let mut config = webp::WebPConfig::new()
        .map_err(|_| CaptureError::Encode("Could not initialize WebP.".into()))?;
    config.quality = quality;
    config.method = method;
    config.thread_level = 1;
    webp::Encoder::from_rgba(rgba, w, h).encode_advanced(&config)
        .map(|bytes| bytes.to_vec()).map_err(|e| CaptureError::Encode(format!("WebP: {e:?}")))
}
