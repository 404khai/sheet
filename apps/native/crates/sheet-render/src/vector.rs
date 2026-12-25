//! Vector exports: SVG drawn from the same layout the canvas paints, and PDF.
//!
//! The SVG keeps boxes, borders, radii, shadows, gradients, inline SVG, images and text as
//! vector elements, with text broken into the lines Rune shapes, so the file opens in browsers
//! and design tools. Live surfaces (shaders) and blur filters have no SVG
//! equivalent; they are drawn as their still frame or skipped, and [`VectorExport::notes`]
//! says which.
//!
//! Each PDF page holds one JPEG capture at the chosen scale, with no editable vectors.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use sheet_css::Rgba;
use sheet_css::cascade::Source;
use sheet_css::paint::Image;
use sheet_css::style::{BorderStyle, ComputedStyle, Display};
use sheet_layout::{Content, TextRun};
use sheet_model::{Document, Node};

use crate::path::num;
use crate::capture::{CaptureError, CaptureOptions, ImageFormat, Scene, encode, scene};
use crate::css_geom::{Radii, corners_elliptical, inner_radii, linear_gradient_line, object_fit_rect, rounded_rect_path, shadow_spread_radii};
use crate::paint::{BoxTransform, gradient_stops, in_paint_order};

/// An SVG document, with what it could not draw as vectors.
#[derive(Clone, Debug)]
pub struct VectorExport {
    pub svg: String,
    pub width: f32,
    pub height: f32,
    /// One line per kind of thing left out or flattened, for the export panel to show.
    pub notes: Vec<String>,
}

/// `opts.root` (or Page 1) as an SVG. `opts.format` and `opts.pixel_ratio` only affect the
/// images embedded in it.
pub fn svg(doc: Arc<Document>, opts: &CaptureOptions<'_>) -> Result<VectorExport, CaptureError> {
    svg_filtered(doc, opts, None).map(|(file, _)| file)
}

/// Allow callers to decline authored SVG subtrees before copying them into the file.
/// Report missing images from this same layout without a second render.
pub fn svg_filtered(
    doc: Arc<Document>,
    opts: &CaptureOptions<'_>,
    allow: Option<fn(&Document, &str) -> bool>,
) -> Result<(VectorExport, Vec<crate::capture::SkippedImage>), CaptureError> {
    let scene = scene(doc, opts, false)?;
    let [rx, ry, w, h] = scene.region;
    if w <= 0.0 || h <= 0.0 {
        return Err(CaptureError::NotDrawn(opts.root.unwrap_or("Page 1").to_owned()));
    }
    let authored = scene.doc.nodes.values().filter_map(Node::as_element)
        .filter_map(|e| e.attributes.get("id")).map(|id| id.trim().to_owned()).collect();
    let mut out = Writer { authored, claimed: HashSet::new(), allow, scene: &scene, images: opts.images, defs: String::new(), body: String::new(), next_id: 0, notes: Vec::new() };
    let bg = scene.background;
    if bg.a > 0.001 {
        let encode = |linear: f32| {
            if linear <= 0.0031308 { linear * 12.92 } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 }
        };
        let _ = write!(out.body, r#"<rect width="{}" height="{}" fill="{}"/>"#, num(w), num(h), rgb(encode(bg.r), encode(bg.g), encode(bg.b), bg.a));
    }
    let roots: Vec<usize> = match opts.root.and_then(|id| scene.layout.by_node.get(id).copied()) {
        Some(i) => vec![i],
        None => top_boxes(&scene),
    };
    let _ = write!(out.body, r#"<g transform="translate({} {})">"#, num(-rx), num(-ry));
    for &i in in_paint_order(&scene.layout, &scene.styled, &roots).iter() {
        out.boxed(i);
    }
    out.body.push_str("</g>");
    let mut svg = String::new();
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#,
        w = num(w),
        h = num(h)
    );
    if !out.defs.is_empty() {
        let _ = write!(svg, "<defs>{}</defs>", out.defs);
    }
    svg.push_str(&out.body);
    svg.push_str("</svg>");
    let mut notes = out.notes;
    notes.sort();
    notes.dedup();
    let skipped = if allow.is_some() {
        crate::capture::export_image_issues(&scene.styled, &scene.layout, opts.images, opts.root)
    } else {
        Vec::new()
    };
    Ok((VectorExport { svg, width: w, height: h, notes }, skipped))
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

/// Boxes with no parent box: the page's top level.
fn top_boxes(scene: &Scene) -> Vec<usize> {
    let mut child = vec![false; scene.layout.boxes.len()];
    for b in &scene.layout.boxes {
        for &c in &b.children {
            if let Some(slot) = child.get_mut(c) {
                *slot = true;
            }
        }
    }
    (0..scene.layout.boxes.len()).filter(|&i| !child[i]).collect()
}

struct Writer<'a> {
    /// Ids the design's elements carry, which generated ones avoid.
    authored: HashSet<String>,
    /// Authored ids an SVG already in the file defines.
    claimed: HashSet<String>,
    allow: Option<fn(&Document, &str) -> bool>,
    scene: &'a Scene,
    images: &'a crate::Images,
    defs: String,
    body: String,
    next_id: usize,
    notes: Vec<String>,
}

impl Writer<'_> {
    fn id(&mut self, kind: &str) -> String {
        loop {
            self.next_id += 1;
            let id = format!("{kind}{}", self.next_id);
            if !self.authored.contains(&id) { return id; }
        }
    }

    /// The SVG at `root` as the canvas shows it: hidden elements gone, and paints and visibility
    /// from stylesheets written on the elements, since the file has no stylesheet.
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

    /// Keeps each SVG's ids and references its own: the canvas draws every SVG alone, but the
    /// file holds them all in one document.
    fn own_ids(&mut self, svg: &mut Document) {
        let mut ids: Vec<String> = svg.nodes.values().filter_map(Node::as_element)
            .filter_map(|e| e.attributes.get("id")).map(|id| id.trim().to_owned()).filter(|id| !id.is_empty()).collect();
        ids.sort();
        ids.dedup();
        let mut names: HashMap<String, String> = ids.into_iter().map(|id| {
            let name = if self.claimed.insert(id.clone()) { id.clone() } else { self.id(&format!("{id}-")) };
            (id, name)
        }).collect();
        // A reference this SVG doesn't define draws nothing, so it gets a name nothing has.
        let mut rename = |id: &str| names.entry(id.to_owned()).or_insert_with(|| self.id("missing")).clone();
        let mut order: Vec<_> = svg.nodes.keys().cloned().collect();
        order.sort();
        for id in order {
            let Some(Node::Element(e)) = svg.nodes.get_mut(&id) else { continue };
            for (name, value) in e.attributes.iter_mut() {
                match name.as_str() {
                    "id" if !value.trim().is_empty() => *value = rename(value.trim()),
                    "href" | "xlink:href" => if let Some(target) = value.trim().strip_prefix('#').filter(|t| !t.is_empty()) {
                        *value = format!("#{}", rename(target));
                    },
                    _ => rename_urls(value, &mut rename),
                }
            }
            for value in e.styles.values_mut() { rename_urls(value, &mut rename); }
        }
    }

    fn boxed(&mut self, i: usize) {
        let scene = self.scene;
        let b = &scene.layout.boxes[i];
        let node = &scene.styled.nodes[b.styled];
        let s = &node.style;
        let [x, y, w, h] = b.rect;
        if let Content::Text(run) = &b.content {
            self.text(run, s, [x, y, w, h]);
            return;
        }
        if !b.anonymous && (!s.visible || s.opacity <= 0.001) {
            return;
        }
        let mut group = String::from("<g");
        if !b.anonymous {
            if s.opacity < 0.999 {
                let _ = write!(group, r#" opacity="{}""#, num(s.opacity));
            }
            if !s.transforms().is_empty() {
                let t = BoxTransform::new(b.rect, s);
                let [px, py] = t.pivot;
                let [a, b, c, d, e, f] = t.matrix;
                let _ = write!(
                    group,
                    r#" transform="translate({} {}) matrix({} {} {} {} {} {}) translate({} {})""#,
                    num(px), num(py), num(a), num(b), num(c), num(d), num(e), num(f), num(-px), num(-py)
                );
            }
            if s.filter_blur() > 0.0 || s.backdrop_blur() > 0.0 || (s.brightness() - 1.0).abs() > 0.001 {
                self.notes.push("Blur and brightness filters were left out (SVG viewers draw them differently).".into());
            }
        }
        group.push('>');
        self.body.push_str(&group);
        let radii = if b.anonymous { [[0.0; 2]; 4] } else { corners_elliptical(s, w, h) };
        if !b.anonymous {
            self.decorate(s, [x, y, w, h], radii);
        }
        let clips = s.overflow_x != sheet_css::style::Overflow::Visible || s.overflow_y != sheet_css::style::Overflow::Visible;
        let clip = (!b.anonymous && clips).then(|| {
            let id = self.id("clip");
            let _ = write!(self.defs, r#"<clipPath id="{id}"><path d="{}"/></clipPath>"#, rounded_rect_path([x, y, w, h], radii));
            id
        });
        if let Some(id) = &clip {
            let _ = write!(self.body, r#"<g clip-path="url(#{id})">"#);
        }
        if !b.anonymous && let Some(id) = node.node_id() {
            self.content(id, &b.content, s, [x, y, w, h], radii);
        }
        for &c in in_paint_order(&scene.layout, &scene.styled, &b.children).iter() {
            self.boxed(c);
        }
        if clip.is_some() {
            self.body.push_str("</g>");
        }
        self.body.push_str("</g>");
    }

    /// Shadows, background colour and images, and borders.
    fn decorate(&mut self, s: &ComputedStyle, rect: [f32; 4], radii: Radii) {
        let shape = rounded_rect_path(rect, radii);
        for sh in s.shadows().iter().filter(|sh| !sh.inset).rev() {
            let c = sh.color.resolve(s.color);
            if !c.is_visible() {
                continue;
            }
            let id = self.id("shadow");
            let _ = write!(
                self.defs,
                r#"<filter id="{id}" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="{}"/></filter>"#,
                num(sh.blur / 2.0)
            );
            let [x, y, w, h] = rect;
            let grown = [x + sh.x - sh.spread, y + sh.y - sh.spread, w + sh.spread * 2.0, h + sh.spread * 2.0];
            let grown_radii = shadow_spread_radii(radii, sh.spread);
            let _ = write!(self.body, r#"<path d="{}" fill="{}" filter="url(#{id})"/>"#, rounded_rect_path(grown, grown_radii), paint(c));
        }
        if s.background_color.is_visible() {
            let _ = write!(self.body, r#"<path d="{shape}" fill="{}"/>"#, paint(s.background_color));
        }
        for img in s.background_images().iter().rev() {
            match self.gradient(img, s, rect) {
                Some(fill) => {
                    let _ = write!(self.body, r#"<path d="{shape}" fill="{fill}"/>"#);
                }
                None => {
                    if let Image::Url(src) = img {
                        self.image(src, rect, &shape, sheet_css::style::ObjectFit::Cover, [sheet_css::Length::pct(50.0); 2]);
                    }
                }
            }
        }
        let sides = [s.border.top, s.border.right, s.border.bottom, s.border.left];
        let widths = sides.map(|b| b.used_width());
        let Some(side) = sides.iter().find(|b| b.used_width() > 0.0 && b.color.is_visible()) else { return };
        let dash = match side.style {
            BorderStyle::Dashed => format!(r#" stroke-dasharray="{} {}""#, num(side.width * 3.0), num(side.width * 3.0)),
            BorderStyle::Dotted => format!(r#" stroke-dasharray="{} {}""#, num(side.width), num(side.width)),
            _ => String::new(),
        };
        let [x, y, w, h] = rect;
        if widths.iter().all(|w| (*w - widths[0]).abs() < 0.01) {
            let bw = widths[0];
            let inset = [x + bw / 2.0, y + bw / 2.0, (w - bw).max(0.0), (h - bw).max(0.0)];
            let inner = inner_radii(radii, [bw / 2.0; 4]);
            let _ = write!(self.body, r#"<path d="{}" fill="none" stroke="{}" stroke-width="{}"{dash}/>"#, rounded_rect_path(inset, inner), paint(side.color), num(bw));
        } else {
            // Uneven sides: one straight stroke per side, as most borders of this kind are square.
            let ink = paint(side.color);
            let [t, r, bo, l] = widths;
            for (on, x1, y1, x2, y2, sw) in [
                (t, x, y + t / 2.0, x + w, y + t / 2.0, t),
                (r, x + w - r / 2.0, y, x + w - r / 2.0, y + h, r),
                (bo, x, y + h - bo / 2.0, x + w, y + h - bo / 2.0, bo),
                (l, x + l / 2.0, y, x + l / 2.0, y + h, l),
            ] {
                if on > 0.0 {
                    let _ = write!(self.body, r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{ink}" stroke-width="{}"{dash}/>"#, num(x1), num(y1), num(x2), num(y2), num(sw));
                }
            }
        }
    }

    /// A gradient fill reference, or `None` for a `url()` image.
    fn gradient(&mut self, img: &Image, s: &ComputedStyle, [x, y, w, h]: [f32; 4]) -> Option<String> {
        // SVG repeats the whole gradient vector, so a repeating gradient's is one period long.
        let period = |list: &sheet_css::paint::Stops, len: f32, repeating: bool| {
            if repeating { crate::paint::period(list, s.color, len) } else { None }
        };
        let stops = |stops: &sheet_css::paint::Stops, len: f32, period: Option<f32>| {
            let mut out = String::new();
            let ramp = match period {
                Some(period) => crate::paint::repeated(stops, s.color, len, 0.0, period),
                None => gradient_stops(stops, s.color, len),
            };
            for (at, c) in ramp {
                let _ = write!(out, r#"<stop offset="{}" stop-color="{}" stop-opacity="{}"/>"#, num(at), rgb_hex(c), num(c.a));
            }
            out
        };
        match img {
            Image::Linear { direction, stops: list, repeating } => {
                let id = self.id("grad");
                let (dx, dy, line) = linear_gradient_line(*direction, w, h);
                let half = line / 2.0;
                let (cx, cy) = (x + w / 2.0, y + h / 2.0);
                let spread = if *repeating { r#" spreadMethod="repeat""# } else { "" };
                let period = period(list, half * 2.0, *repeating);
                let end = period.unwrap_or(half * 2.0) - half;
                let _ = write!(
                    self.defs,
                    r#"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}"{spread}>{}</linearGradient>"#,
                    num(cx - dx * half), num(cy - dy * half), num(cx + dx * end), num(cy + dy * end), stops(list, half * 2.0, period)
                );
                Some(format!("url(#{id})"))
            }
            Image::Radial { center, circle, reach, stops: list, repeating } => {
                let id = self.id("grad");
                let (cx, cy) = (x + w * center[0], y + h * center[1]);
                let [r, ry] = reach.radii(*center, *circle, w, h);
                let scale_y = if r > 0.0 { ry / r } else { 1.0 };
                let spread = if *repeating { r#" spreadMethod="repeat""# } else { "" };
                let period = period(list, r, *repeating);
                let _ = write!(
                    self.defs,
                    r#"<radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="{}" cy="{}" r="{}" gradientTransform="translate({} {}) scale(1 {}) translate({} {})"{spread}>{}</radialGradient>"#,
                    num(cx), num(cy), num(period.unwrap_or(r)), num(cx), num(cy), num(scale_y), num(-cx), num(-cy), stops(list, r, period)
                );
                Some(format!("url(#{id})"))
            }
            Image::Conic { stops: list, .. } => {
                // SVG has no conic gradient: the first stop's colour stands in.
                self.notes.push("Conic gradients were replaced by their first colour.".into());
                list.list.first().map(|stop| paint(stop.color.resolve(s.color)))
            }
            Image::Url(_) => None,
        }
    }

    fn content(&mut self, id: &str, content: &Content, s: &ComputedStyle, rect: [f32; 4], radii: Radii) {
        let [x, y, w, h] = rect;
        match content {
            Content::Svg => {
                let Some(root) = self.scene.layout.by_node.get(id).map(|&i| self.scene.layout.boxes[i].styled) else { return };
                let mut svg = self.resolved_svg(root);
                if self.allow.is_some_and(|allow| !allow(&svg, id)) {
                    self.notes.push("Inline SVG with unsupported content or references was omitted.".into());
                    return;
                }
                self.own_ids(&mut svg);
                let inner = svg.portable_node_html(id);
                let _ = write!(self.body, r#"<svg x="{}" y="{}" width="{}" height="{}" overflow="visible" color="{}">{}</svg>"#, num(x), num(y), num(w), num(h), paint(s.color), strip_outer_svg(&inner));
            }
            Content::Image { src } => {
                self.image(src, rect, &rounded_rect_path(rect, radii), s.object_fit, s.object_position);
            }
            Content::Field(run) => {
                let pl = s.padding.left.fixed().unwrap_or(0.0) + s.border.left.used_width();
                let pt = s.padding.top.fixed().unwrap_or(0.0) + s.border.top.used_width();
                let pr = s.padding.right.fixed().unwrap_or(0.0) + s.border.right.used_width();
                let line = run.base.line_height;
                let top = if run.wrap { pt } else { ((h - line) / 2.0).max(0.0) };
                self.text(run, s, [x + pl, y + top, (w - pl - pr).max(0.0), line]);
            }
            Content::Box | Content::Text(_) => {}
        }
        if self.scene.doc.element(id).is_some_and(|e| e.attributes.contains_key(sheet_shaders::NAME_ATTRIBUTE)) {
            self.notes.push("Shaders were left out; export PNG to see them.".into());
        }
    }

    /// An `<image>` with the decoded pixels inlined as PNG, clipped to `shape`.
    fn image(&mut self, src: &str, [x, y, w, h]: [f32; 4], shape: &str, fit: sheet_css::style::ObjectFit, pos: [sheet_css::Length; 2]) {
        let Some((px, natural)) = self.images.get(src) else {
            self.notes.push("Images that were still loading or broken were left out.".into());
            return;
        };
        let (pw, ph) = px.size();
        let Ok(png) = encode(&px.rgba(), pw, ph, ImageFormat::Png) else {
            self.notes.push("An image could not be encoded and was left out.".into());
            return;
        };
        let clip = self.id("clip");
        let [dx, dy, w, h] = object_fit_rect(fit, pos, natural, w, h);
        let (x, y) = (x + dx, y + dy);
        let _ = write!(self.defs, r#"<clipPath id="{clip}"><path d="{shape}"/></clipPath>"#);
        let _ = write!(
            self.body,
            r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" clip-path="url(#{clip})" href="data:image/png;base64,{}"/>"#,
            num(x), num(y), num(w), num(h), sheet_db::b64::encode(&png)
        );
    }

    /// A text run broken into the lines Rune shapes, one `<text>` per line with a `<tspan>` per
    /// styled span.
    fn text(&mut self, run: &TextRun, s: &ComputedStyle, [x, y, w, _]: [f32; 4]) {
        if run.is_blank() {
            return;
        }
        let lines: Vec<(std::ops::Range<usize>, f32, f32)> = crate::text_host::with_review_text(run, w, |layout, visible| {
            (0..visible)
                .filter_map(|i| layout.get(i))
                .map(|line| {
                    let m = line.metrics();
                    (line.text_range(), m.offset + m.indent, m.baseline)
                })
                .collect()
        });
        let base = &run.base;
        let family = xml(&base.family);
        let mut shadow = String::new();
        if let Some(sh) = s.text_shadows().first() {
            let c = sh.color.resolve(base.color);
            let id = self.id("tshadow");
            let _ = write!(
                self.defs,
                r#"<filter id="{id}" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="{}" dy="{}" stdDeviation="{}" flood-color="{}" flood-opacity="{}"/></filter>"#,
                num(sh.x), num(sh.y), num(sh.blur / 2.0), rgb_hex(c), num(c.a)
            );
            shadow = format!(r#" filter="url(#{id})""#);
        }
        for (range, left, baseline) in lines {
            let Some(line_text) = run.text.get(range.clone()) else { continue };
            let line_text = line_text.trim_end_matches(['\n', '\r']);
            if line_text.trim().is_empty() {
                continue;
            }
            let _ = write!(
                self.body,
                r#"<text x="{}" y="{}"{} font-family="{family}" font-size="{}" font-weight="{}"{}{}{} fill="{}" xml:space="preserve"{shadow}{}>"#,
                num(x + left),
                num(y + baseline),
                // Right to left, the line's end is its left edge, where layout put it.
                if run.direction.is_rtl() { r#" direction="rtl" unicode-bidi="embed" text-anchor="end""# } else { "" },
                num(base.size),
                num(base.weight),
                if base.italic { r#" font-style="italic""# } else { "" },
                if base.letter_spacing.abs() > 0.001 { format!(r#" letter-spacing="{}""#, num(base.letter_spacing)) } else { String::new() },
                base.features.as_deref().map(features).unwrap_or_default(),
                paint(base.color),
                decoration(run),
            );
            let mut at = range.start;
            let end = range.start + line_text.len();
            while at < end {
                let span = run.spans.iter().find(|sp| sp.start <= at && sp.end > at);
                let next = span.map_or_else(
                    || run.spans.iter().filter(|sp| sp.start > at).map(|sp| sp.start).min().unwrap_or(end),
                    |sp| sp.end,
                ).min(end);
                let next = if next <= at { end } else { next };
                let piece = run.text.get(at..next).unwrap_or("");
                match span {
                    Some(sp) => {
                        let mut attrs = String::new();
                        if let Some(c) = sp.color {
                            let _ = write!(attrs, r#" fill="{}""#, paint(c));
                        }
                        if let Some(size) = sp.size {
                            let _ = write!(attrs, r#" font-size="{}""#, num(size));
                        }
                        if let Some(weight) = sp.weight {
                            let _ = write!(attrs, r#" font-weight="{}""#, num(weight));
                        }
                        if sp.italic {
                            attrs.push_str(r#" font-style="italic""#);
                        }
                        if let Some(family) = &sp.family {
                            let _ = write!(attrs, r#" font-family="{}""#, xml(family));
                        }
                        if let Some(spacing) = sp.letter_spacing {
                            let _ = write!(attrs, r#" letter-spacing="{}""#, num(spacing));
                        }
                        if let Some(css) = &sp.features {
                            attrs.push_str(&features(css));
                        }
                        if sp.underline.is_some() {
                            attrs.push_str(r#" text-decoration="underline""#);
                        }
                        let _ = write!(self.body, "<tspan{attrs}>{}</tspan>", xml(piece));
                    }
                    None => self.body.push_str(&xml(piece)),
                }
                at = next;
            }
            self.body.push_str("</text>");
        }
    }
}

/// SVG has no attribute for OpenType features, only the CSS property.
fn features(css: &str) -> String {
    format!(r#" style="font-feature-settings:{}""#, xml(css))
}

fn decoration(run: &TextRun) -> &'static str {
    match (run.underline, run.line_through) {
        (true, true) => r#" text-decoration="underline line-through""#,
        (true, false) => r#" text-decoration="underline""#,
        (false, true) => r#" text-decoration="line-through""#,
        (false, false) => "",
    }
}

/// Renames the target of every local `url(#…)` in a CSS value.
fn rename_urls(value: &mut String, rename: &mut impl FnMut(&str) -> String) {
    let mut at = 0;
    while let Some(open) = value.get(at..).and_then(|rest| rest.to_ascii_lowercase().find("url(")) {
        let start = at + open + 4;
        let Some(end) = value[start..].find(')').map(|n| start + n) else { return };
        at = end;
        let target = value[start..end].trim().trim_matches(['\'', '"']).trim();
        if let Some(id) = target.strip_prefix('#').filter(|id| !id.is_empty()) {
            let name = format!("#{}", rename(id));
            value.replace_range(start..end, &name);
            at = start + name.len();
        }
    }
}

/// Places a serialized SVG inside the layout box while preserving its root presentation.
fn strip_outer_svg(html: &str) -> String {
    let Some(mut rest) = html.strip_prefix("<svg") else { return String::new() };
    let mut svg = String::from(r#"<svg width="100%" height="100%""#);
    loop {
        rest = rest.trim_start();
        if rest.starts_with('>') || rest.starts_with("/>") {
            svg.push_str(rest);
            return svg;
        }
        // The document serializer double-quotes and escapes each attribute value.
        let Some((name, value)) = rest.split_once("=\"") else { return String::new() };
        let Some(end) = value.find('"') else { return String::new() };
        if !matches!(name, "x" | "y" | "width" | "height") {
            let _ = write!(svg, r#" {name}="{}""#, &value[..end]);
        }
        rest = &value[end + 1..];
    }
}

fn paint(c: Rgba) -> String {
    rgb(c.r, c.g, c.b, c.a)
}

fn rgb(r: f32, g: f32, b: f32, a: f32) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if a >= 0.999 {
        format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
    } else {
        format!("rgba({},{},{},{})", byte(r), byte(g), byte(b), num(a.clamp(0.0, 1.0)))
    }
}

fn rgb_hex(c: Rgba) -> String {
    rgb(c.r, c.g, c.b, 1.0)
}

fn xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod pdf_tests {
    use super::*;

    fn jpeg(width: u32, height: u32) -> crate::Captured {
        let format = ImageFormat::Jpeg;
        let pixels = vec![255; (width * height * 4) as usize];
        let bytes = encode(&pixels, width, height, format).unwrap();
        crate::Captured { bytes, width, height, format, approximate: false }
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
