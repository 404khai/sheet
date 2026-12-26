//! One layer drawn twice: by the canvas, and by resvg from the exported SVG.

use std::path::PathBuf;
use std::sync::{Arc, Once, OnceLock};

use resvg::{tiny_skia, usvg};
use sheet_model::html::Target;
use sheet_model::{Document, Transaction};
use sheet_render::vector::{SvgOptions, VectorExport, svg_with};
use sheet_render::{CaptureOptions, ImageFormat, Images, capture};
use sheet_shaders::gpu;

/// Pixels to a point in both pictures.
pub const SCALE: f32 = 2.0;

pub fn images() -> &'static Images {
    static IMAGES: OnceLock<Images> = OnceLock::new();
    IMAGES.get_or_init(Images::default)
}

/// Makes "Sheet Test Glyphs" known: an outline, a glyph of colored layers and a picture, whatever fonts
/// this machine has. `glyphs.py` says what each letter looks like.
pub fn glyphs() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| assert_eq!(rune::text::add_static_font(include_bytes!("glyphs.ttf")), ["Sheet Test Glyphs"]));
}

/// A design holding `html`.
pub fn document(html: &str) -> Arc<Document> {
    let doc = Document::empty("parity", "Parity", 0.0);
    let plan = doc.import_html(html, Target::Append { parent: None }).expect("markup");
    Arc::new(doc.apply(&Transaction::new("Parity", plan.operations)).expect("insert").document)
}

/// The id of the layer with `data-t="name"`.
pub fn node(doc: &Document, name: &str) -> String {
    let found = doc.nodes.iter().find(|(_, node)| match node {
        sheet_model::Node::Element(e) => e.attributes.get("data-t").is_some_and(|t| t == name),
        _ => false,
    });
    found.unwrap_or_else(|| panic!("no layer {name}")).0.clone()
}

pub fn options(root: Option<&str>) -> CaptureOptions<'_> {
    CaptureOptions { root, width: 800.0, pixel_ratio: SCALE, format: ImageFormat::Png, images: images() }
}

pub fn export(doc: &Arc<Document>, roots: &[&str], outline_text: bool) -> VectorExport {
    let options = SvgOptions { roots, include_stage_background: false, outline_text };
    svg_with(doc.clone(), &self::options(None), &options).expect("export")
}

/// An opaque picture.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<[u8; 3]>,
}

impl Picture {
    /// Straight RGBA pixels on white.
    fn on_white(width: u32, height: u32, rgba: impl Iterator<Item = [u8; 4]>) -> Self {
        let rgb = rgba.map(|[r, g, b, a]| {
            let a = u32::from(a);
            [r, g, b].map(|c| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8)
        }).collect();
        Self { width, height, rgb }
    }

    pub fn at(&self, x: u32, y: u32) -> [u8; 3] {
        self.rgb[(y * self.width + x) as usize]
    }

    /// A quarter to the left, which sets letters that run down upright.
    pub fn turned(&self) -> Self {
        let (width, height) = (self.height, self.width);
        let rgb = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| self.at(self.width - 1 - y, x)).collect();
        Self { width, height, rgb }
    }

    pub fn save(&self, name: &str) -> PathBuf {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.png"));
        let bytes: Vec<u8> = self.rgb.iter().flatten().copied().collect();
        image::RgbImage::from_raw(self.width, self.height, bytes).expect("size").save(&path).expect("write");
        path
    }
}

/// Whether a GPU draws the canvas here. Without one this fails, unless the machine says that is fine.
fn has_gpu() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let found = if gpu::cpu_only() { Err("this machine skips it".to_owned()) } else { gpu::offscreen_gpu().map(drop).map_err(|e| e.to_string()) };
        match found {
            Ok(()) => true,
            Err(e) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => {
                eprintln!("skipping: no GPU ({e})");
                false
            }
            Err(e) => panic!("no GPU to draw the canvas with ({e}); set RUNE_ALLOW_NO_GPU to skip these"),
        }
    })
}

/// The canvas's own picture of layer `id`, or `None` where no GPU can draw it.
pub fn canvas(doc: &Arc<Document>, id: &str) -> Option<Picture> {
    if !has_gpu() {
        return None;
    }
    let shot = capture(doc.clone(), &options(Some(id))).unwrap_or_else(|e| panic!("capture: {e}"));
    assert!(!shot.approximate, "the software painter drew this, so it proves nothing");
    let picture = image::load_from_memory(&shot.bytes).expect("PNG").to_rgba8();
    Some(Picture::on_white(shot.width, shot.height, picture.pixels().map(|p| p.0)))
}

/// The exported file as resvg draws it: at the canvas's size, and larger and averaged.
///
/// resvg tells apart only a few levels of how much of a pixel an edge covers, and like the canvas
/// it lets a bit of a shape show along the edge of another right on top of it. The averaged
/// picture has neither. An edge is right when it is like either one.
pub fn drawn(svg: &str) -> [Picture; 2] {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap_or_else(|e| panic!("{e}\n{svg}"));
    [rasterized(&tree, 1), rasterized(&tree, 4)]
}

fn rasterized(tree: &usvg::Tree, finer: u32) -> Picture {
    let size = tree.size();
    let (width, height) = ((size.width() * SCALE).round() as u32, (size.height() * SCALE).round() as u32);
    let mut map = tiny_skia::Pixmap::new(width * finer, height * finer).expect("size");
    map.fill(tiny_skia::Color::WHITE);
    let scale = SCALE * finer as f32;
    resvg::render(tree, tiny_skia::Transform::from_scale(scale, scale), &mut map.as_mut());
    let fine = map.pixels();
    let rgb = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| {
        let mut sum = [0u32; 3];
        for dy in 0..finer {
            let row = ((y * finer + dy) * width * finer + x * finer) as usize;
            for p in &fine[row..row + finer as usize] {
                sum = [sum[0] + u32::from(p.red()), sum[1] + u32::from(p.green()), sum[2] + u32::from(p.blue())];
            }
        }
        sum.map(|c| ((c + finer * finer / 2) / (finer * finer)) as u8)
    }).collect();
    Picture { width, height, rgb }
}

/// How two pictures differ.
#[derive(Debug, Default)]
pub struct Gap {
    /// Pixels more than 8/255 off.
    pub over: usize,
    /// The ones of those with no edge next to them.
    pub inside: usize,
    /// The most any of those is off, past the 8/255, as a part of the contrast around it: how much
    /// of a pixel an edge is off by.
    pub edge: f32,
    pub at: (u32, u32),
    /// The most any pixel is off.
    pub most: u8,
}

pub const NEAR: u8 = 8;
/// Where pixels next to each other differ by more than this, something ends.
pub const EDGE: u8 = 32;

/// The least and most of a channel around a pixel.
fn around(p: &Picture, x: u32, y: u32, c: usize) -> (u8, u8) {
    let mut found = (255, 0);
    for y in y.saturating_sub(1)..=(y + 1).min(p.height - 1) {
        for x in x.saturating_sub(1)..=(x + 1).min(p.width - 1) {
            let v = p.at(x, y)[c];
            found = (v.min(found.0), v.max(found.1));
        }
    }
    found
}

/// Compares the canvas with both of resvg's pictures.
pub fn gap(canvas: &Picture, [plain, fine]: &[Picture; 2]) -> Gap {
    assert_eq!((canvas.width, canvas.height), (fine.width, fine.height), "the sizes differ");
    let mut gap = Gap::default();
    for y in 0..canvas.height {
        for x in 0..canvas.width {
            for c in 0..3 {
                let (v, a, b) = (canvas.at(x, y)[c], plain.at(x, y)[c], fine.at(x, y)[c]);
                let off = a.min(b).saturating_sub(v).max(v.saturating_sub(a.max(b)));
                gap.most = gap.most.max(off);
                if off <= NEAR {
                    continue;
                }
                gap.over += 1;
                let (low, high) = [around(canvas, x, y, c), around(fine, x, y, c)].into_iter().reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).expect("two");
                gap.inside += usize::from(high - low <= EDGE);
                let edge = f32::from(off - NEAR) / f32::from(high - low).max(1.0);
                if edge > gap.edge {
                    (gap.edge, gap.at) = (edge, (x, y));
                }
            }
        }
    }
    gap
}

/// Compares dark letters on white. The canvas draws them like macOS does: each up to a pixel left of
/// its place, and thicker on its sides and twice as much on top. So the file may have ink only in
/// rows and next to columns where the canvas does, and the canvas only right above or beside ink of
/// the file. A line of text that is a pixel too high or low breaks one or the other.
pub fn text_gap(canvas: &Picture, [plain, fine]: &[Picture; 2]) -> Gap {
    assert_eq!((canvas.width, canvas.height), (fine.width, fine.height), "the sizes differ");
    let darkest = |p: &Picture, xs: std::ops::RangeInclusive<u32>, ys: std::ops::RangeInclusive<u32>, c: usize| {
        let (right, bottom) = (p.width - 1, p.height - 1);
        ys.take_while(|y| *y <= bottom).flat_map(|y| xs.clone().take_while(move |x| *x <= right).map(move |x| (x, y)))
            .map(|(x, y)| p.at(x, y)[c]).min().unwrap_or(255)
    };
    let mut gap = Gap::default();
    for y in 0..canvas.height {
        for x in 0..canvas.width {
            for c in 0..3 {
                let left = x.saturating_sub(1);
                let own = plain.at(x, y)[c].max(fine.at(x, y)[c]);
                let missing = darkest(fine, left..=x + 2, y..=y + 2, c).saturating_sub(canvas.at(x, y)[c]);
                let off = darkest(canvas, left..=x + 1, y..=y, c).saturating_sub(own).max(missing);
                gap.most = gap.most.max(off);
                if off > NEAR {
                    gap.over += 1;
                    let edge = f32::from(off - NEAR) / 255.0;
                    if edge > gap.edge {
                        (gap.edge, gap.at) = (edge, (x, y));
                    }
                }
            }
        }
    }
    gap
}
