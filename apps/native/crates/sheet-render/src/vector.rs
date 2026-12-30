//! Vector exports: SVG drawn from the same layout the canvas paints, and PDF.
//!
//! The SVG is strict SVG 1.1 that keeps boxes, borders, radii, shadows, gradients, filters, inline
//! SVG, images and text as vector elements, with text broken into the lines Rune shapes, so the
//! file opens in browsers and design tools. It has the shapes CSS describes, worked out by
//! [`crate::css_geom`] for the canvas and the file alike. What SVG 1.1 has no way to draw (shaders,
//! smooth conic gradients, blended backgrounds, some repeating patterns) is embedded as a picture,
//! and [`VectorExport::notes`] says which.
//!
//! Each PDF page holds one JPEG capture at the chosen scale, with no editable vectors.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use sheet_css::cascade::Source;
use sheet_css::paint::{BackgroundClip, Blend, BoxArea, FilterOp};
use sheet_css::style::{ComputedStyle, Display, EffectsStyle, Position};
use sheet_layout::Content;
use sheet_model::{Document, Node};

use crate::capture::{CaptureError, CaptureOptions, ImageFormat, Scene, Selection, SkippedImage, scene_for_roots};
use crate::css_geom::{Radii, area_box, area_insets, border_widths, corners_elliptical, fit_radii, inner_radii, inset, padding_box, shadow_spread_radii};
use crate::paint::{blends, border_hides, effect, has_layers, in_paint_order, own_fill};
use crate::path::num;

mod border;
mod effects;
mod fill;
pub(crate) mod ink;
mod lettering;
pub(crate) mod media;
mod space;
mod svg11;
mod text;
mod typeset;
mod xml;

use border::Stroke;
use fill::{Area, Paint, painted};
use space::{Affine, Bounds, between, shape};
use xml::{Element, Ids, XmlWriter};

/// An SVG document, with what it could not draw as vectors.
#[derive(Clone, Debug)]
pub struct VectorExport {
    pub svg: String,
    pub width: f32,
    pub height: f32,
    /// One line per kind of thing left out or flattened, for the export panel to show.
    pub notes: Vec<String>,
}

/// What an SVG export holds, and how it draws text.
#[derive(Clone, Debug)]
pub struct SvgOptions<'a> {
    /// Explicit node ids to export. Empty falls back to `CaptureOptions::root` (or Page 1).
    pub roots: &'a [&'a str],
    /// Whether to emit the page's stage background `<rect>`.
    /// `false` for layer/selection exports & copies; `true` for full-page exports.
    pub include_stage_background: bool,
    /// Emit shaped glyph `<path>` outlines instead of editable `<text>`/`<tspan>` when true.
    pub outline_text: bool,
}

impl Default for SvgOptions<'_> {
    fn default() -> Self {
        Self { roots: &[], include_stage_background: true, outline_text: false }
    }
}

/// How many pixels to a point the pictures in an SVG have, and its lines of text are placed for.
pub(crate) fn density(opts: &CaptureOptions<'_>) -> f32 {
    opts.pixel_ratio.clamp(1.0, 3.0).max(2.0)
}

/// `opts.root` (or Page 1) as an SVG. `opts.pixel_ratio` only affects how fine the pictures in it
/// are and which part of a point its lines of text stand on, and `opts.format` nothing.
pub fn svg(doc: Arc<Document>, opts: &CaptureOptions<'_>) -> Result<VectorExport, CaptureError> {
    svg_with(doc, opts, &SvgOptions::default())
}

/// The layers in `svg_opts.roots` as an SVG that holds everything they draw and nothing else, each
/// in the place and order it has on the page.
pub fn svg_with(doc: Arc<Document>, opts: &CaptureOptions<'_>, svg_opts: &SvgOptions<'_>) -> Result<VectorExport, CaptureError> {
    export(doc, opts, svg_opts, None).map(|(file, _)| file)
}

/// [`svg`] for a file that leaves the person's hands. Callers can decline an inline SVG before any of
/// it is copied, and what it says about itself without drawing it stays: labels and custom
/// properties. Missing images are reported from this same layout, without a second render.
pub fn svg_filtered(
    doc: Arc<Document>,
    opts: &CaptureOptions<'_>,
    allow: Option<fn(&Document, &str) -> bool>,
) -> Result<(VectorExport, Vec<SkippedImage>), CaptureError> {
    export(doc, opts, &SvgOptions::default(), allow)
}

fn export(doc: Arc<Document>, opts: &CaptureOptions<'_>, svg_opts: &SvgOptions<'_>, allow: Option<fn(&Document, &str) -> bool>) -> Result<(VectorExport, Vec<SkippedImage>), CaptureError> {
    let mut selection = scene_for_roots(doc, opts, svg_opts.roots)?;
    let ratio = density(opts);
    selection.draw_shaders(ratio);
    let [x, y, w, h] = selection.scene.region;
    let scene = &selection.scene;
    let mut writer = Writer {
        scene, images: opts.images, three: Default::default(), origin: [exact(x), exact(y)], ratio, outline_text: svg_opts.outline_text, allow,
        declared: &selection.declared, picked: selection.boxes.iter().copied().collect(), holds: HashSet::new(),
        ids: Ids::default(), defs: Vec::new(), made: HashMap::new(), notes: Vec::new(), skipped: Vec::new(), inlined: 0, own_masks: HashMap::new(),
    };
    for id in &selection.hidden {
        writer.note(&format!("\"{}\" shows nothing and was left out.", scene.doc.layer_name(id)));
    }
    let around = ink::Ink::new(scene, &selection.declared, ratio);
    writer.holds = selection.boxes.iter().flat_map(|&i| around.around(i)).collect();
    let mut body = Vec::new();
    if svg_opts.include_stage_background && scene.background.a > 0.001 {
        let ground = Paint::Color(typeset::css(scene.background));
        body.push(painted(shape([0.0, 0.0, w, h], [[0.0; 2]; 4]), Some(&ground)));
    }
    if let Some(page) = scene.layout.boxes.first() {
        for &i in in_paint_order(&scene.layout, &scene.styled, &page.children).iter() {
            body.extend(writer.scoped(i));
        }
    }
    let mut root = Element::new("svg").with("xmlns", "http://www.w3.org/2000/svg").with("xmlns:xlink", "http://www.w3.org/1999/xlink")
        .with("version", "1.1").with("width", w).with("height", h).with("viewBox", format!("0 0 {} {}", xml::num(w), xml::num(h)));
    if let Some(title) = title(&selection) {
        root.push(Element::new("title").text(&title));
    }
    if !writer.defs.is_empty() {
        root.push(Element::new("defs").children(std::mem::take(&mut writer.defs)));
    }
    let root = root.children(body);
    if root.replaces_characters() {
        writer.note("Characters unsupported in XML were replaced.");
    }
    let mut notes = writer.notes;
    notes.sort();
    let mut skipped = writer.skipped;
    if allow.is_some() {
        skipped.extend(crate::capture::export_image_issues(&scene.styled, &scene.layout, opts.images, opts.root));
    }
    Ok((VectorExport { svg: XmlWriter::document(&root), width: w, height: h, notes }, skipped))
}

/// What the file is called inside: the design's name, or its page's.
fn title(selection: &Selection) -> Option<String> {
    let doc = &selection.scene.doc;
    let page = || {
        let id = selection.boxes.first().and_then(|&i| selection.scene.styled.nodes[selection.scene.layout.boxes[i].styled].node_id())?;
        match crate::page_of(doc, id) {
            Some(page) => Some(doc.layer_name(&page)),
            None => doc.metadata.page_one_name.clone(),
        }
    };
    [Some(doc.name.clone()), page()].into_iter().flatten().map(|name| name.trim().to_owned()).find(|name| !name.is_empty())
}

/// `opts.root` (or Page 1) as a one-page PDF holding the capture as a JPEG. The page is the
/// region's size in points (1 CSS px = 0.75 pt).
pub fn pdf(doc: Arc<Document>, opts: &CaptureOptions<'_>) -> Result<Vec<u8>, CaptureError> {
    let shot = crate::capture::capture(doc, &CaptureOptions { format: ImageFormat::Jpeg, ..opts.clone() })?;
    Ok(pdf_from_jpeg(&shot, opts.pixel_ratio))
}

/// Wrap a JPEG capture, letting callers keep diagnostics from the same draw.
pub fn pdf_from_jpeg(shot: &crate::Captured, pixel_ratio: f32) -> Vec<u8> {
    pdf_from_jpegs(std::slice::from_ref(shot), pixel_ratio)
}

/// Wrap a nonempty slice of JPEG captures in order. Each page uses its own dimensions
/// at 0.75 points per CSS pixel. Callers bound the total capture size.
pub fn pdf_from_jpegs(shots: &[crate::Captured], pixel_ratio: f32) -> Vec<u8> {
    let ratio = pixel_ratio.clamp(1.0, 3.0);
    let count = shots.len();
    // Reserve room for the page dictionaries and xref to avoid growing a large JPEG buffer.
    let image_bytes: usize = shots.iter().map(|shot| shot.bytes.len()).sum();
    let mut out = Vec::with_capacity(image_bytes + 512 + 640 * count);
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets = Vec::with_capacity(2 + 3 * count);
    let mut object = |out: &mut Vec<u8>, head: String, stream: Option<&[u8]>| {
        offsets.push(out.len());
        out.extend_from_slice(head.as_bytes());
        if let Some(bytes) = stream {
            out.extend_from_slice(b"stream\n");
            out.extend_from_slice(bytes);
            out.extend_from_slice(b"\nendstream");
        }
        out.extend_from_slice(b"\nendobj\n");
    };
    object(&mut out, "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\n".into(), None);
    // After the catalog and page tree, each page owns three consecutive objects.
    let page_id = |i: usize| 3 + 3 * i;
    let kids = (0..count).map(|i| format!("{} 0 R", page_id(i))).collect::<Vec<_>>().join(" ");
    object(&mut out, format!("2 0 obj\n<< /Type /Pages /Kids [{kids}] /Count {count} >>\n"), None);
    for (i, shot) in shots.iter().enumerate() {
        let page = page_id(i);
        let (image, contents) = (page + 1, page + 2);
        let (w, h) = (shot.width, shot.height);
        let pw = num(w as f32 / ratio * 0.75);
        let ph = num(h as f32 / ratio * 0.75);
        let content = format!("q {pw} 0 0 {ph} 0 0 cm /Im0 Do Q");
        object(
            &mut out,
            format!("{page} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Resources << /XObject << /Im0 {image} 0 R >> >> /Contents {contents} 0 R >>\n"),
            None,
        );
        object(
            &mut out,
            format!("{image} 0 obj\n<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\n", shot.bytes.len()),
            Some(&shot.bytes),
        );
        object(&mut out, format!("{contents} 0 obj\n<< /Length {} >>\n", content.len()), Some(content.as_bytes()));
    }
    let xref = out.len();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1);
    for o in &offsets {
        let _ = writeln!(table, "{o:010} 00000 n ");
    }
    let _ = write!(table, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1);
    out.extend_from_slice(table.as_bytes());
    out
}

/// The number `v` was written as: `0.1` and not the closest one with 24 bits to it.
fn exact(v: f32) -> f64 {
    v.to_string().parse().unwrap_or(f64::from(v))
}

const BLENDED: &str = "Blended backgrounds were flattened to pictures: SVG 1.1 can't mix the layers of one box.";

struct Writer<'a> {
    scene: &'a Scene,
    images: &'a crate::Images,
    three: crate::three::StillBudget,
    /// Where the top left of the file is on the page.
    origin: [f64; 2],
    /// Pixels to a point in the pictures it holds.
    ratio: f32,
    outline_text: bool,
    /// Whether an inline SVG may go out, for the node it is.
    allow: Option<fn(&Document, &str) -> bool>,
    /// What CSS declares inside inline SVGs, by node.
    declared: &'a media::Declared,
    /// The boxes to draw, and all the boxes around them.
    picked: HashSet<usize>,
    holds: HashSet<usize>,
    ids: Ids,
    defs: Vec<Element>,
    /// The id of each definition, by what it holds, so that equal ones are there once.
    made: HashMap<String, String>,
    notes: Vec<String>,
    skipped: Vec<SkippedImage>,
    /// How many inline SVGs went out.
    inlined: usize,
    /// What each `<mask>` in an inline SVG that masks its own box is drawn as, by that box and the
    /// name CSS has for it. Only those that went out with their SVG are here.
    own_masks: HashMap<(usize, String), Element>,
}

impl Writer<'_> {
    /// The SVG at `root` as the canvas shows it, for `allow` to judge: hidden elements gone, and paints
    /// and visibility from stylesheets written on the elements.
    fn resolved_svg(&self, root: usize) -> Document {
        let scene = self.scene;
        let mut out = Document::empty("svg", "SVG", 0.0);
        let mut pending = vec![root];
        while let Some(i) = pending.pop() {
            let node = &scene.styled.nodes[i];
            let id = match &node.source {
                Source::Element { id, .. } | Source::Text { id, .. } => id,
                Source::Scope => continue,
            };
            let Some(mut source) = scene.doc.nodes.get(id).cloned() else { continue };
            if let Node::Element(e) = &mut source {
                if node.style.display == Display::None { continue; }
                // An authored `none` lost to a stylesheet, which the file can't repeat.
                if let Some(display) = e.styles.get_mut("display") { *display = "inline".into(); }
                for &name in sheet_model::variables::SVG_PAINT_ATTRIBUTES {
                    if let Some(value) = node.attributes.get(name) {
                        e.styles.remove(name);
                        e.attributes.insert(name.into(), value.clone());
                    }
                }
                if i == root {
                    e.parent_id = None;
                    // The group around the SVG already has its opacity.
                    e.attributes.remove("opacity");
                    e.styles.remove("opacity");
                }
            }
            out.nodes.insert(id.clone(), source);
            pending.extend(&node.children);
        }
        out
    }

    fn note(&mut self, text: &str) {
        if !self.notes.iter().any(|note| note == text) {
            self.notes.push(text.to_owned());
        }
    }

    /// Puts `e` in `<defs>` and returns its id.
    fn define(&mut self, kind: &str, e: Element) -> String {
        let key = XmlWriter::document(&e);
        if let Some(id) = self.made.get(&key) {
            return id.clone();
        }
        let id = self.ids.made(kind);
        self.defs.push(e.with("id", &id));
        self.made.insert(key, id.clone());
        id
    }

    /// The value that cuts something off at a box.
    fn clip(&mut self, rect: [f32; 4], radii: Radii) -> String {
        let id = self.define("clip", Element::new("clipPath").child(shape(rect, radii)));
        format!("url(#{id})")
    }

    /// Where a box of the page is in the file.
    fn place(&self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        [(exact(x) - self.origin[0]) as f32, (exact(y) - self.origin[1]) as f32, w, h]
    }

    /// Box `i` if it was picked, or else the picked ones inside it, seen through the transforms,
    /// clips and opacity around them.
    fn scoped(&mut self, i: usize) -> Vec<Element> {
        if self.picked.contains(&i) {
            return self.boxed(i);
        }
        if !self.holds.contains(&i) {
            return Vec::new();
        }
        let scene = self.scene;
        let b = &scene.layout.boxes[i];
        let mut inside = Vec::new();
        for &child in in_paint_order(&scene.layout, &scene.styled, &b.children).iter() {
            inside.extend(self.scoped(child));
        }
        if b.anonymous || inside.is_empty() {
            return inside;
        }
        let s = &scene.styled.nodes[b.styled].style;
        let rect = self.place(b.rect);
        if ink::clips(s) {
            inside = self.cut(s, rect, inside);
        }
        // Its shadow is of all it holds, and that isn't all here.
        let casts = |op: &FilterOp| !matches!(op, FilterOp::DropShadow(_));
        self.group(s, rect, i, casts).children(inside).flattened()
    }

    /// `content` cut off along the inside of a border.
    fn cut(&mut self, s: &ComputedStyle, rect: [f32; 4], content: Vec<Element>) -> Vec<Element> {
        if content.is_empty() {
            return content;
        }
        let radii = inner_radii(corners_elliptical(s, rect[2], rect[3]), border_widths(s));
        let clip = self.clip(padding_box(rect, s), radii);
        Element::new("g").with("clip-path", clip).children(content).flattened()
    }

    /// Box `i` and everything in it.
    fn boxed(&mut self, i: usize) -> Vec<Element> {
        let scene = self.scene;
        let b = &scene.layout.boxes[i];
        let node = &scene.styled.nodes[b.styled];
        let s = &node.style;
        let rect = self.place(b.rect);
        if let Content::Text(run) = &b.content {
            // Anonymous text belongs to the box around it, whose background may fill it.
            let owner = node.node_id().and_then(|id| scene.layout.by_node.get(id)).map_or(b, |&owner| &scene.layout.boxes[owner]);
            return self.text(run, rect, s, (self.place(owner.rect), owner.padding), true);
        }
        if b.anonymous {
            return self.children(i);
        }
        if !crate::paint::visible_subtree(&scene.styled, &scene.layout, i) {
            return Vec::new();
        }
        let id = node.node_id().map(|id| self.ids.layer(&scene.doc.layer_name(id)));
        let radii = corners_elliptical(s, rect[2], rect[3]);
        let mut inside = Vec::new();
        let mut content = Vec::new();
        if s.visible {
            let mut paint = Vec::new();
            if let Some(own) = node.node_id().filter(|_| node.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE)) {
                if !node.attributes.contains_key(sheet_shaders::HIDDEN_ATTRIBUTE) {
                    paint = self.still(own, rect, &radii);
                    let alpha = sheet_shaders::opacity(&node.attributes);
                    if alpha < 1. { for image in &mut paint { image.set("opacity", alpha); } }
                }
            } else if let Some(data) = node.attributes.get(sheet_model::three::ATTRIBUTE)
                && let Some(own) = node.node_id()
                && scene.shows_layer(b.styled, b.rect, |slot| !self.holds.contains(&slot))
            {
                let size = crate::three::still_size(rect[2], rect[3], self.ratio);
                match self.three.get(self.images, own, data, size) {
                    Ok(frame) => content.extend(self.still_pixels(frame, rect, &radii)),
                    Err(reason) => {
                        self.skipped.push(SkippedImage { node_id: own.to_owned(), reason });
                        if reason == crate::three::CAPTURE_LIMIT {
                            self.note("Some Three.js layers exceeded the capture budget. Export fewer layers at a time.");
                        } else {
                            self.note("A Three.js scene could not be rendered and was left out.");
                        }
                    }
                }
            }
            inside = self.shell(s, rect, b.padding, &radii, paint);
            match &b.content {
                Content::Svg => content.extend(self.svg(i, rect)),
                Content::Image { src } => content.extend(self.img(src, s, rect, b.padding, &radii)),
                Content::Field(run) => {
                    if let Some(control) = crate::form::control(node, rect[2], rect[3]) {
                        let mut group = Vec::new();
                        for part in control.parts {
                            let [x, y, w, h] = part.rect;
                            let (at, round) = ([rect[0] + x, rect[1] + y, w, h], [[part.radius; 2]; 4]);
                            let black = |a| Paint::Color(sheet_css::Rgba::BLACK.with_alpha(a));
                            if part.thumb {
                                let below = [at[0], at[1] + crate::form::THUMB_DROP, w, h];
                                let mut shadow = painted(shape(below, round), Some(&black(crate::form::THUMB_SHADOW)));
                                if let Some(blur) = self.blur(Bounds::of(below, Affine::IDENTITY), crate::css_geom::box_shadow_sigma(crate::form::THUMB_BLUR)) {
                                    shadow.set("filter", blur);
                                }
                                group.push(shadow);
                            }
                            group.push(painted(shape(at, round), Some(&Paint::Color(part.fill))));
                            if part.thumb {
                                let line = crate::form::THUMB_LINE;
                                let inner = (crate::css_geom::inset(at, [line; 4]), [[(part.radius - line).max(0.); 2]; 4]);
                                group.push(painted(between((at, round), inner), Some(&black(crate::form::THUMB_EDGE))));
                            }
                        }
                        if let Some([x, y, size]) = control.check
                            && let Some((_, rest)) = crate::form::CHECK.split_once(" d=\"")
                            && let Some((d, _)) = rest.split_once('"')
                        {
                            group.push(Element::new("path").with("d", d).with("fill", "#ffffff")
                                .with("transform", format!("translate({} {}) scale({})", rect[0] + x, rect[1] + y, size / 16.)));
                        }
                        // One opacity for the control, so what is under a part never shows through it.
                        let mut whole = Element::new("g");
                        if control.opacity < 1. { whole.set("opacity", control.opacity); }
                        content.push(whole.children(group));
                    } else {
                        content.extend(self.text(run, ink::field(run, s, rect, b.padding), s, (rect, b.padding), false));
                    }
                }
                Content::Box | Content::Text(_) => {}
            }
        }
        content.extend(self.children(i));
        // An inline SVG on its own already ends at its box.
        let whole = matches!(b.content, Content::Svg) && b.children.is_empty() && border_widths(s) == [0.0; 4] && radii == [[0.0; 2]; 4];
        inside.extend(if ink::clips(s) && !whole { self.cut(s, rect, content) } else { content });
        if inside.is_empty() {
            return inside;
        }
        let mut group = self.group(s, rect, i, |_| true);
        if let Some(id) = id {
            group.set("id", id);
        }
        group.children(inside).flattened()
    }

    fn children(&mut self, i: usize) -> Vec<Element> {
        let scene = self.scene;
        let mut out = Vec::new();
        for &child in in_paint_order(&scene.layout, &scene.styled, &scene.layout.boxes[i].children).iter() {
            out.extend(self.boxed(child));
        }
        out
    }

    /// Whether anything in box `i` mixes with what is behind it.
    fn mixes(&self, i: usize) -> bool {
        self.scene.layout.boxes[i].children.iter().any(|&child| {
            let b = &self.scene.layout.boxes[child];
            let own = !b.anonymous && self.scene.styled.nodes[b.styled].style.effects.as_deref().is_some_and(|fx| fx.blend != Blend::Normal);
            own || self.mixes(child)
        })
    }

    /// Whether CSS keeps what mixes inside box `i` from reaching past it, where a group in SVG
    /// would let it.
    fn isolates(&self, i: usize, s: &ComputedStyle) -> bool {
        let stacks = !s.transforms().is_empty() || s.position != Position::Static && s.z_index.is_some();
        stacks && self.mixes(i)
    }

    /// What a box draws besides its content: its shadows, backgrounds, border and outline.
    fn shell(&mut self, s: &ComputedStyle, rect: [f32; 4], padding: [f32; 4], radii: &Radii, paint: Vec<Element>) -> Vec<Element> {
        let sides = ink::sides(s);
        let widths = border_widths(s);
        let fill = own_fill(s, padding);
        let mut out = self.outer_shadows(s, rect, radii, fill.is_none_or(|c| c.a < 0.999));
        let fill = fill.map(Paint::Color);
        let sinks = s.shadows().iter().any(|shadow| shadow.inset && shadow.color.resolve(s.color).is_visible());
        let stroke = Stroke::of(&sides, rect, radii).filter(Stroke::opaque);
        if let Some(stroke) = stroke && !has_layers(s, padding) && paint.is_empty() && !sinks {
            // A border that hides what is under it and the fill are one shape.
            out.push(stroke.draw(fill.as_ref()));
        } else {
            out.extend(self.coat(s, rect, padding, radii));
            out.extend(paint);
            out.extend(self.inner_shadows(s, padding_box(rect, s), &inner_radii(*radii, widths)));
            out.extend(border::border(&sides, rect, radii));
        }
        if let Some(line) = s.effects.as_deref().map(|fx| fx.outline).filter(|line| line.used_width() > 0.0 && line.color.is_visible()) {
            let reach = line.width + s.effects.as_deref().map_or(0.0, |fx| fx.outline_offset);
            let around = inset(rect, [-reach; 4]);
            if around[2] > 0.0 && around[3] > 0.0 {
                out.extend(border::border(&[line; 4], around, &fit_radii(shadow_spread_radii(*radii, reach), around[2], around[3])));
            }
        }
        out
    }

    /// What a box paints below its content and border: its fill, then its backgrounds.
    fn coat(&mut self, s: &ComputedStyle, rect: [f32; 4], padding: [f32; 4], radii: &Radii) -> Vec<Element> {
        // Two edges in the same place would both show in the pixels they cross. So what is
        // under a border that hides it ends halfway in, but goes on under the seams between
        // sides of their own colors: to the outer edge, or almost to a round one.
        let widths = border_widths(s);
        let hides = widths.iter().any(|w| *w > 0.0) && border_hides(s);
        let half = match effect::seams(&ink::sides(s)) {
            _ if !hides => [0.0; 4],
            true if *radii == [[0.0; 2]; 4] => [0.0; 4],
            true => widths.map(|w| (w / 2.0).min(1.0)),
            false => widths.map(|w| w / 2.0),
        };
        let under = Area { rect: inset(rect, half), radii: inner_radii(*radii, half), seen: if hides { padding_box(rect, s) } else { rect } };
        let mut out: Vec<Element> = own_fill(s, padding).map(|fill| painted(under.shape(), Some(&Paint::Color(fill)))).into_iter().collect();
        if let Some(fx) = s.effects.as_deref().filter(|_| has_layers(s, padding)) {
            out.extend(self.backdrop(s, fx, rect, padding, radii, under));
        }
        out
    }

    /// The backgrounds of a box beyond its plain fill. Those in its letters come with the text.
    fn backdrop(&mut self, s: &ComputedStyle, fx: &EffectsStyle, rect: [f32; 4], padding: [f32; 4], radii: &Radii, under: Area) -> Vec<Element> {
        if blends(fx) {
            self.note(BLENDED);
            let Some(pixels) = effect::blended(s, rect[2], rect[3], padding, self.images) else { return Vec::new() };
            let (w, h) = pixels.size();
            let Some(data) = self.png(&pixels.rgba(), w, h) else { return Vec::new() };
            let e = media::image(rect, data);
            let whole = under.rect == rect && *radii == [[0.0; 2]; 4];
            return vec![if whole { e } else { e.with("clip-path", self.clip(under.rect, under.radii)) }];
        }
        let within = |area: BoxArea| match area {
            BoxArea::Border => under,
            area => {
                let rect = area_box(area, rect, s, padding);
                Area { rect, radii: inner_radii(*radii, area_insets(area, s, padding)), seen: rect }
            }
        };
        let mut out = Vec::new();
        if own_fill(s, padding).is_none() && let (Some(color), BackgroundClip::Box(area)) = (s.box_color(), fx.color_clip()) {
            out.push(painted(within(area).shape(), Some(&Paint::Color(color))));
        }
        out.extend(self.backgrounds(s, fx, rect, padding, within));
        out
    }
}

#[cfg(test)]
mod pdf_tests {
    use super::*;
    use crate::capture::encode;

    fn jpeg(width: u32, height: u32) -> crate::Captured {
        let format = ImageFormat::Jpeg;
        let pixels = vec![255; (width * height * 4) as usize];
        let bytes = encode(&pixels, width, height, format).unwrap();
        crate::Captured { bytes, width, height, format, approximate: false, gpu_limited: false }
    }

    #[test]
    fn single_page_keeps_the_capture_scale_and_object_numbers() {
        let shot = jpeg(16, 8);
        let pdf = pdf_from_jpeg(&shot, 4.0);
        assert_eq!(pdf, pdf_from_jpegs(&[shot], 3.0));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Kids [3 0 R] /Count 1"));
        assert!(text.contains("/MediaBox [0 0 4 2]"));
        assert!(text.contains("/Im0 4 0 R >> >> /Contents 5 0 R"));
        assert!(text.contains("xref\n0 6\n"));
    }

    #[test]
    fn pages_link_to_their_own_images_and_contents_at_the_recorded_offsets() {
        let shots = [jpeg(12, 8), jpeg(8, 16)];
        let pdf = pdf_from_jpegs(&shots, 2.0);
        let text = String::from_utf8_lossy(&pdf);
        let xref: usize = text.lines().rev().nth(1).unwrap().parse().unwrap();
        let mut lines = std::str::from_utf8(&pdf[xref..]).unwrap().lines();
        assert_eq!(lines.next(), Some("xref"));
        assert_eq!(lines.next(), Some("0 9"));
        assert_eq!(lines.next(), Some("0000000000 65535 f "));
        let mut offsets = vec![0];
        for id in 1..=8 {
            let offset: usize = lines.next().unwrap()[..10].parse().unwrap();
            assert!(pdf[offset..].starts_with(format!("{id} 0 obj\n").as_bytes()));
            offsets.push(offset);
        }
        offsets.push(xref);
        assert_eq!(lines.next(), Some("trailer"));
        assert_eq!(lines.next(), Some("<< /Size 9 /Root 1 0 R >>"));
        let object = |id: usize| &pdf[offsets[id]..offsets[id + 1]];
        assert!(std::str::from_utf8(object(2)).unwrap().contains("/Kids [3 0 R 6 0 R] /Count 2"));
        for (page, shot, w, h) in [(3, &shots[0], "4.5", "3"), (6, &shots[1], "3", "6")] {
            let dict = std::str::from_utf8(object(page)).unwrap();
            assert!(dict.contains(&format!("/MediaBox [0 0 {w} {h}]")));
            assert!(dict.contains(&format!("/Im0 {} 0 R >> >> /Contents {} 0 R", page + 1, page + 2)));
            let image = object(page + 1);
            assert!(image.windows(shot.bytes.len()).any(|window| window == shot.bytes));
            let content = std::str::from_utf8(object(page + 2)).unwrap();
            assert!(content.contains(&format!("q {w} 0 0 {h} 0 0 cm /Im0 Do Q")));
        }
    }
}
