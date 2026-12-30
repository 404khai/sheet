//! A paragraph as Rune lays it out, copied out of the shaper: its lines, where each letter is, the
//! lines under and through them, and the outlines of the letters themselves.

use std::collections::BTreeMap;
use std::ops::Range;

use rune::text::engine::ShapedFace;
use rune::text::{DecoPattern, PaintedDeco, SpanBoxRun};
use rune_font::{BitmapData, BitmapFormat, BitmapOrigin, F2Dot14, FontRef, GlyphId, GlyphScratch, OutlineSink};
use sheet_css::Rgba;
use sheet_layout::TextRun;

use super::space::Bounds;
use super::xml::num;
use crate::css_geom::Radii;
use crate::text_host;

/// How far Rune leans letters of a face without an italic one: the tangent of 12 degrees.
const LEAN: f32 = 0.212_556_57;

pub(crate) struct Paragraph {
    /// The text that shows, with its ellipsis if it is cut off.
    pub run: TextRun,
    pub lines: Vec<Line>,
    faces: Vec<Face>,
    /// How long its lines can get.
    length: f32,
    /// Pixels to a point where it is drawn.
    ratio: f32,
}

pub(crate) struct Line {
    pub bytes: Range<usize>,
    pub baseline: f32,
    /// What justifying the line adds to each of its spaces.
    pub stretch: f32,
    /// In the order they stand, from the left.
    pub clusters: Vec<Cluster>,
}

/// The letters that belong together, such as those of a ligature.
#[derive(Clone)]
pub(crate) struct Cluster {
    pub bytes: Range<usize>,
    pub left: f32,
    pub right: f32,
    pub face: usize,
    /// Each glyph of the face, and where it is drawn from.
    glyphs: Vec<(u32, [f32; 2])>,
}

struct Face {
    font: ShapedFace,
    size: f32,
    coords: Vec<F2Dot14>,
    bold: bool,
}

/// A background, a border or a line that belongs to some of the text.
pub(crate) struct Mark {
    pub rect: [f32; 4],
    pub radii: Radii,
    pub ink: Rgba,
    /// The widths of a border inside its edge, from the top around to the left. Without one it is
    /// filled.
    pub ring: Option<[f32; 4]>,
    pub pattern: Option<DecoPattern>,
    /// True for line-through decorations painted after glyphs; false for underlines and overlines.
    pub over: bool,
}

/// What one glyph draws.
pub(crate) enum Shape {
    /// Path data to fill, in its own color when the font gives it one, and how much thicker a
    /// made-up bold draws it.
    Path { d: String, color: Option<Rgba>, thicker: f32 },
    /// A PNG file and where it goes.
    Picture { png: Vec<u8>, rect: [f32; 4] },
}

impl Paragraph {
    /// `run` with lines `length` long, for a picture with `ratio` pixels to a point, or `None` when
    /// it shows nothing.
    pub fn of(run: &TextRun, length: f32, ratio: f32) -> Option<Self> {
        if run.is_blank() && run.boxes.is_empty() {
            return None;
        }
        Some(Self::shaped(text_host::shown_run(run, length).into_owned(), length, ratio))
    }

    /// `run` as it is, even if it is only spaces.
    pub fn shaped(run: TextRun, length: f32, ratio: f32) -> Self {
        let mut faces: Vec<Face> = Vec::new();
        let lines = text_host::with_scaled_text(&run, length, ratio, |layout, visible| {
            let mut known: BTreeMap<u32, usize> = BTreeMap::new();
            (0..visible).filter_map(|i| layout.get(i)).map(|line| {
                let mut clusters = Vec::new();
                for glyphs in line.glyph_runs() {
                    let face = *known.entry(glyphs.raw_run_index()).or_insert_with(|| {
                        faces.push(Face {
                            font: glyphs.face().clone(), size: glyphs.font_size() / ratio, bold: glyphs.synth_bold(),
                            coords: glyphs.normalized_coords().iter().map(|&at| F2Dot14::from_raw(at)).collect(),
                        });
                        faces.len() - 1
                    });
                    let mut placed = glyphs.positioned_glyphs();
                    let shift = glyphs.mono_shift_px();
                    let mut x = glyphs.offset();
                    clusters.extend(glyphs.visual_clusters().map(|cluster| {
                        let left = x / ratio;
                        x += cluster.advance();
                        Cluster {
                            bytes: cluster.text_range(), left, right: x / ratio, face,
                            glyphs: placed.by_ref().take(cluster.glyphs().count()).map(|g| (g.id, [(g.x + shift) / ratio, g.y / ratio])).collect(),
                        }
                    }));
                }
                clusters.sort_by(|a, b| a.left.total_cmp(&b.left));
                let stretch = line.extra().map_or(0.0, |extra| extra.justify_per_gap / ratio);
                Line { bytes: line.text_range(), baseline: line.baseline() / ratio, stretch, clusters }
            }).collect()
        });
        Self { run, lines, faces, length, ratio }
    }

    /// Moves each line of text that starts at `top` to the whole pixel the canvas puts it on.
    pub fn standing(mut self, top: f32) -> Self {
        for line in &mut self.lines {
            let at = top + line.baseline;
            let off = (at * self.ratio).round() / self.ratio - at;
            line.baseline += off;
            for [_, y] in line.clusters.iter_mut().flat_map(|cluster| &mut cluster.glyphs).map(|(_, place)| place) {
                *y += off;
            }
        }
        self
    }

    /// The backgrounds and borders of inline elements, for text whose top left is at `origin`.
    /// Their edges are on whole pixels.
    pub fn boxes(&self, origin: [f32; 2]) -> Vec<Mark> {
        let ratio = self.ratio;
        let boxes: Vec<SpanBoxRun> = text_host::span_boxes(&self.run, true).into_iter()
            .map(|(bytes, style)| SpanBoxRun { start: bytes.start as u32, end: bytes.end as u32, style }).collect();
        if boxes.is_empty() {
            return Vec::new();
        }
        let mut out = text_host::with_scaled_text(&self.run, self.length, ratio, |layout, visible| {
            let mut found = Vec::new();
            rune::text::span_box_decorations_in_lines(layout, 0..visible, &boxes, self.run.base.size, ratio, origin.map(|v| v * ratio), &mut found);
            found.iter().flat_map(|deco| marks(deco, false, ratio)).collect::<Vec<_>>()
        });
        out.extend(text_host::nested_borders(&self.run, self.length).into_iter().map(|([x, y, w, h], radii, ink, widths)| Mark {
            rect: [origin[0] + x, origin[1] + y, w, h], radii: radii.map(|r| [r; 2]), ink: css(ink), ring: Some(widths), pattern: None, over: false,
        }));
        out
    }

    /// The lines under and through the text, measured like [`Self::boxes`].
    pub fn rules(&self, origin: [f32; 2]) -> Vec<Mark> {
        let ratio = self.ratio;
        text_host::rules(&self.run, self.length, origin.map(|v| v * ratio), ratio).iter().flat_map(|(deco, over)| marks(deco, *over, ratio)).collect()
    }

    /// What `cluster` draws, its line starting at `origin`.
    pub fn shapes(&self, cluster: &Cluster, origin: [f32; 2]) -> Option<Vec<Shape>> {
        let face = &self.faces[cluster.face];
        let font = FontRef::from_index(face.font.blob.as_ref(), face.font.index).ok()?;
        let mut out = Vec::new();
        for &(id, [x, y]) in &cluster.glyphs {
            out.extend(face.glyph(&font, id, [origin[0] + x, origin[1] + y])?);
        }
        Some(out)
    }

    /// Everything the letters touch whose first byte `shows`, their lines starting at `origin`.
    pub fn ink(&self, origin: [f32; 2], shows: impl Fn(usize) -> bool) -> Option<[f32; 4]> {
        let mut all: Option<Bounds> = None;
        for cluster in self.lines.iter().flat_map(|line| &line.clusters).filter(|cluster| shows(cluster.bytes.start)) {
            let face = &self.faces[cluster.face];
            let Ok(font) = FontRef::from_index(face.font.blob.as_ref(), face.font.index) else { continue };
            for &(id, [x, y]) in &cluster.glyphs {
                all = super::space::union(all, face.reach(&font, id, [origin[0] + x, origin[1] + y]));
            }
        }
        all.map(|Bounds([left, top, right, bottom])| [left as f32, top as f32, (right - left) as f32, (bottom - top) as f32])
    }
}

/// A Rune color as CSS has it.
pub(super) fn css(c: rune::Color) -> Rgba {
    use rune::color::srgb_encode;
    let [r, g, b] = [c.r, c.g, c.b].map(srgb_encode);
    Rgba { r, g, b, a: c.a }
}

fn marks(deco: &PaintedDeco, over: bool, ratio: f32) -> Vec<Mark> {
    let rect = deco.deco.rect.map(|v| v / ratio);
    let radii = deco.corners.unwrap_or([deco.deco.radius; 4]).map(|r| [r / ratio; 2]);
    let pattern = deco.pattern.map(|p| DecoPattern { thickness: p.thickness / ratio, period: p.period / ratio, aux: p.aux / ratio, phase: p.phase / ratio, ..p });
    let fill = (deco.deco.color.a > 0.0).then(|| Mark { rect, radii, ink: css(deco.deco.color), ring: None, pattern, over });
    let ring = deco.ring.map(|(ink, width)| Mark { rect, radii, ink: css(ink), ring: Some([width / ratio; 4]), pattern: None, over });
    fill.into_iter().chain(ring).collect()
}

/// Turns the outline of a glyph, whose y points up, into path data at its place.
struct Pen {
    d: String,
    at: [f32; 2],
    scale: f32,
    lean: f32,
    bounds: Option<Bounds>,
}

impl Pen {
    fn new(at: [f32; 2], scale: f32, lean: f32) -> Self {
        Self { d: String::new(), at, scale, lean, bounds: None }
    }

    fn to(&mut self, command: char, points: &[[f32; 2]]) {
        self.d.push(command);
        for (i, [x, y]) in points.iter().enumerate() {
            let p = [self.at[0] + (x + y * self.lean) * self.scale, self.at[1] - y * self.scale];
            if i > 0 {
                self.d.push(' ');
            }
            self.d.push_str(&num(p[0]));
            self.d.push(' ');
            self.d.push_str(&num(p[1]));
            // A curve stays inside its control points.
            let p = p.map(f64::from);
            self.bounds = super::space::union(self.bounds, Bounds::around([p]));
        }
    }
}

impl OutlineSink for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.to('M', &[[x, y]]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.to('L', &[[x, y]]);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.to('Q', &[[cx, cy], [x, y]]);
    }
    fn curve_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        self.to('C', &[[c1x, c1y], [c2x, c2y], [x, y]]);
    }
    fn close(&mut self) {
        self.d.push('Z');
    }
}

impl Face {
    fn lean(&self) -> f32 {
        if self.font.synthesis.skew().is_some() { LEAN } else { 0.0 }
    }

    /// How much wider the strokes of a made-up bold are, as Rune draws them.
    fn thicker(&self) -> f32 {
        if !self.bold {
            return 0.0;
        }
        let large = ((self.size - 9.0) / 27.0).clamp(0.0, 1.0);
        self.size * (1.0 / 24.0 + large * (1.0 / 32.0 - 1.0 / 24.0))
    }

    fn outline(&self, font: &FontRef<'_>, id: GlyphId, at: [f32; 2]) -> Option<Pen> {
        let em = f32::from(font.head().ok()?.units_per_em).max(1.0);
        let mut pen = Pen::new(at, self.size / em, self.lean());
        rune_font::outline_glyph(font, id, &self.coords, &mut GlyphScratch::default(), &mut pen).ok()?;
        Some(pen)
    }

    /// Where the picture of a glyph goes, for a font made of pictures.
    fn picture<'a>(&self, font: &FontRef<'a>, id: GlyphId, [x, y]: [f32; 2]) -> Option<(&'a [u8], [f32; 4])> {
        let strike = [BitmapFormat::Sbix, BitmapFormat::Cbdt].into_iter().find_map(|format| rune_font::select_bitmap_glyph(font, format, Some(self.size * 2.0), id))?;
        let BitmapData::Png(png) = strike.data else { return None };
        if strike.ppem_x <= 0.0 || strike.ppem_y <= 0.0 {
            return None;
        }
        let [w, h] = crate::images::natural_size(png).map(|(w, h)| [w as f32, h as f32]).ok()?;
        let [sx, sy] = [self.size / strike.ppem_x, self.size / strike.ppem_y];
        let (left, top) = match strike.placement_origin {
            BitmapOrigin::TopLeft => (strike.inner_bearing_x, strike.inner_bearing_y),
            BitmapOrigin::BottomLeft => {
                let em = f32::from(font.head().ok()?.units_per_em).max(1.0);
                let mut bottom = strike.bearing_y * strike.ppem_y / em + strike.inner_bearing_y;
                // Apple's emoji hang below the line by a tenth of their size without saying so.
                if bottom == 0.0 && self.apple_emoji(font) {
                    bottom = (-100.0 * strike.ppem_y / em).round();
                }
                (strike.bearing_x * strike.ppem_x / em + strike.inner_bearing_x, bottom + h)
            }
        };
        Some((png, [x + left * sx, y - top * sy, w * sx, h * sy]))
    }

    fn apple_emoji(&self, font: &FontRef<'_>) -> bool {
        font.name().ok().is_some_and(|name| name.localized_strings(rune_font::name_id::FAMILY).any(|s| s.chars().eq("Apple Color Emoji".chars())))
    }

    /// `None` when the glyph is drawn in a way there is no path or picture for.
    fn glyph(&self, font: &FontRef<'_>, id: u32, at: [f32; 2]) -> Option<Vec<Shape>> {
        let id = GlyphId::new(u16::try_from(id).ok()?);
        let path = |id: GlyphId, color: Option<Rgba>| {
            let d = self.outline(font, id, at)?.d;
            Some((!d.is_empty()).then(|| Shape::Path { d, color, thicker: self.thicker() }))
        };
        if let Ok(Some(colors)) = font.colr() {
            if let Some(layers) = colors.v0_layers(id) {
                let palette = font.cpal().ok().flatten()?;
                let mut out = Vec::new();
                for layer in layers {
                    // The last entry stands for the color of the text.
                    let color = match layer.palette_index {
                        rune_font::FOREGROUND_PALETTE_INDEX => None,
                        entry => palette.color(0, entry).map(|c| Rgba { r: f32::from(c.r) / 255.0, g: f32::from(c.g) / 255.0, b: f32::from(c.b) / 255.0, a: f32::from(c.a) / 255.0 }),
                    };
                    out.extend(path(layer.glyph, color)?);
                }
                return Some(out);
            }
            if colors.v1_paint_ref(id).is_some() {
                return None;
            }
        }
        if let Some((png, rect)) = self.picture(font, id, at) {
            return Some(vec![Shape::Picture { png: png.to_vec(), rect }]);
        }
        Some(path(id, None)?.into_iter().collect())
    }

    /// What a glyph touches.
    fn reach(&self, font: &FontRef<'_>, id: u32, at: [f32; 2]) -> Option<Bounds> {
        let id = GlyphId::new(u16::try_from(id).ok()?);
        let outlined = |id: GlyphId| self.outline(font, id, at).and_then(|pen| pen.bounds);
        // Match `glyph`: COLR v0 layers take priority over bitmap strikes, then base outlines.
        if let (Ok(Some(colors)), Ok(Some(_))) = (font.colr(), font.cpal())
            && let Some(layers) = colors.v0_layers(id)
        {
            let own = layers.map(|layer| outlined(layer.glyph)).fold(None, super::space::union)?;
            return Some(own.spread(f64::from(self.thicker()) / 2.0, [0.0; 2], super::space::Affine::IDENTITY));
        }
        if let Some((_, rect)) = self.picture(font, id, at) {
            return Bounds::of(rect, super::space::Affine::IDENTITY);
        }
        let own = outlined(id)?;
        Some(own.spread(f64::from(self.thicker()) / 2.0, [0.0; 2], super::space::Affine::IDENTITY))
    }
}
