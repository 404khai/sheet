//! A guest animates a built-in shader locally. Two solid-colour passes isolate
//! its visible pixels, including rounded clips, text and overlapping artwork.
//! No document nodes or authored shader source go to the guest.
use super::{BoxTransform, CaptureError, PagePreview, PreviewOptions, Scene, in_frame, intersection};
use crate::capture::{draw_pixels, gpu, png_bytes, view};

pub struct ShaderSurface {
    /// Bounds in the page image, used to request only on-screen shaders.
    pub bounds: [f32; 4],
    /// The three corners defining the transformed unit square, in page coordinates.
    pub corners: [[f32; 2]; 3],
    pub size: [f32; 2],
    pub program: &'static sheet_shaders::Shader,
    pub params: sheet_shaders::Params,
    node: String,
}

pub(super) fn surfaces(scene: &Scene) -> (Vec<ShaderSurface>, f32) {
    let [left, top, width, height] = scene.region;
    let mut pixels = 0.;
    let mut out = Vec::new();
    for b in scene.layout.boxes.iter().filter(|b| !b.anonymous) {
        let node = &scene.styled.nodes[b.styled];
        if !node.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE) { continue; }
        let Some(id) = node.node_id() else { continue };
        let Some((program, params)) = sheet_shaders::info(scene.doc.nodes.get(id)) else { continue };
        let [x, y, w, h] = b.rect;
        if w <= 0. || h <= 0. { continue; }
        pixels += w * h;
        if params.number("speed") == 0. || !in_frame(scene, b.styled, b.rect) { continue; }
        let mut points = [[x, y], [x + w, y], [x, y + h], [x + w, y + h]];
        for i in std::iter::successors(Some(b.styled), |&i| scene.styled.nodes[i].parent) {
            let ancestor = &scene.styled.nodes[i];
            if ancestor.style.transforms().is_empty() { continue; }
            let Some(&slot) = ancestor.node_id().and_then(|id| scene.layout.by_node.get(id)) else { continue };
            let transform = BoxTransform::new(scene.layout.boxes[slot].rect, &ancestor.style);
            points = points.map(|p| transform.project(p));
        }
        let [a, b, c, d] = points.map(|[x, y]| [x - left, y - top]);
        let extent = |axis: usize| {
            let min = a[axis].min(b[axis]).min(c[axis]).min(d[axis]);
            let max = a[axis].max(b[axis]).max(c[axis]).max(d[axis]);
            (min, max - min)
        };
        let (l, w2) = extent(0);
        let (t, h2) = extent(1);
        let Some(bounds) = intersection([0., 0., width, height], [l, t, w2, h2]) else { continue };
        out.push(ShaderSurface { bounds, corners: [a, b, c], size: [w, h], program, params, node: id.to_owned() });
    }
    (out, pixels)
}

impl PagePreview {
    /// None means fully covered. An empty image means the entire quad is visible.
    pub fn shader_mask(&self, surface: &ShaderSurface) -> Result<Option<Vec<u8>>, CaptureError> {
        let [left, top, ..] = self.region();
        let [x, y, w, h] = surface.bounds;
        let region = [x + left, y + top, w, h];
        let (_, scale) = PreviewOptions::new(1., Some(1_048_576), None)?.fit(w, h, 2.)?;
        let gpu = gpu().ok();
        let pass = |value: u8| -> Result<_, CaptureError> {
            let mut scene = self.crop(region)?;
            let (width, height) = scene.prepare_output(scale)?;
            let flat = rune::Pixels::from_rgba(1, 1, vec![value, value, value, 255]);
            scene.shaders.nodes.insert(surface.node.clone(), flat);
            let mut rt = rune::Runtime::new(scene, view, (w, h), rune::Env::new(false, scale));
            rt.set_transparent(true);
            Ok((width, height, draw_pixels(gpu.as_ref(), width, height, &mut rt, true)?))
        };
        let (width, height, mut ink) = pass(0)?;
        let (_, _, paper) = pass(255)?;
        let mut visible = false;
        let mut clear = true;
        for (black, white) in ink.chunks_exact_mut(4).zip(paper.chunks_exact(4)) {
            // In premultiplied colour the composite is foreground + coverage × shader.
            // Keep only the contribution in front of the shader and its coverage.
            let coverage = white[0].saturating_sub(black[0]);
            visible |= coverage > 0;
            clear &= coverage == 255;
            if coverage == 0 { black.fill(0); }
            black[3] = coverage;
        }
        if !visible { return Ok(None); }
        if clear { return Ok(Some(Vec::new())); }
        png_bytes(&ink, width, height, image::codecs::png::FilterType::Sub).map(Some)
    }
}
