//! Text: a `<text>` for each line that stays editable, or the outlines of its letters.

use std::borrow::Cow;
use std::ops::Range;

use rune::text::DecoPattern;
use sheet_css::paint::BackgroundClip;
use sheet_css::{Rgba, StyledTree};
use sheet_css::style::{ComputedStyle, DecorationLine, TextDetail, Writing};
use sheet_layout::TextRun;
use sheet_layout::text::TextSpan;

use super::Writer;
use super::border::border;
use super::fill::{Area, Layers, Paint, painted, stroked};
use super::ink::sides;
use super::space::{Affine, Bounds, between, shape, union};
use super::typeset::{Line, Mark, Paragraph, Shape};
use super::xml::{Element, nums};
use crate::capture::decode_png;
use crate::css_geom::{border_widths, corners_elliptical, inner_radii, inset};
use crate::paint::effect::{self, Placement, letters_mix};
use crate::paint::record::{Apart, Chip, Fill, Stroke, apart_from, strokes};
use crate::paint::{has_layers, own_fill};
use crate::text_host;

/// A paragraph and where its lines start.
pub(super) struct Placed {
    pub text: Paragraph,
    pub origin: [f32; 2],
    /// The boxes of its inline elements that the text can't draw itself, on the page.
    apart: Apart,
    /// What turns the lines of vertical text on their side.
    turn: Affine,
}

impl Placed {
    /// `run` in a box at `rect`, drawn with `ratio` pixels to a point, or `None` when it shows
    /// nothing.
    pub fn of(run: &TextRun, styled: &StyledTree, rect: [f32; 4], ratio: f32) -> Option<Self> {
        let [x, y, w, h] = rect;
        let apart = |text: &Paragraph| {
            let mut apart = Apart::of(&text.run, styled, [w, h]);
            let place = |[left, top, w, h]: [f32; 4]| [x + left, y + top, w, h];
            for chip in apart.chips.iter_mut().chain(apart.fills.iter_mut().map(|fill| &mut fill.chip)) {
                chip.rect = place(chip.rect);
            }
            apart.fills.iter_mut().for_each(|fill| fill.rect = place(fill.rect));
            apart
        };
        let Some(detail) = run.detail.as_deref().filter(|d| d.is_vertical()) else {
            let text = Paragraph::of(run, w, ratio)?.standing(y);
            return Some(Self { apart: apart(&text), text, origin: [x, y], turn: Affine::IDENTITY });
        };
        // The lines run along the height of the box, around the middle of the room they take.
        let slack = text_host::slack(run, [w, h]);
        let middle = [x + w / 2.0 - slack, y + h / 2.0];
        let quarter = if detail.writing == Writing::SidewaysLr { [0.0, -1.0, 1.0, 0.0, 0.0, 0.0] } else { [0.0, 1.0, -1.0, 0.0, 0.0, 0.0] };
        let origin = [middle[0] - h / 2.0, middle[1] - w / 2.0];
        let text = Paragraph::of(run, h, ratio)?.standing(origin[1]);
        Some(Self { apart: apart(&text), text, origin, turn: Affine::about(quarter, middle.map(f64::from)) })
    }

    /// The backgrounds and borders of inline elements that the text draws itself.
    fn boxes(&self) -> Vec<Mark> {
        if self.apart.boxes { Vec::new() } else { self.text.boxes(self.origin) }
    }

    /// The bytes of the letters that `fill` colors.
    fn filled_by(&self, fill: &Fill) -> Option<Range<usize>> {
        // A range on one line can be in several places, with text in the other direction between.
        let near: Vec<&Fill> = self.apart.fills.iter().filter(|other| other.range == fill.range).collect();
        let lines = self.text.lines.iter().flat_map(|line| line.clusters.iter().map(move |cluster| (line.baseline, cluster)));
        lines.filter(|(_, cluster)| fill.range.contains(&cluster.bytes.start)).filter(|(baseline, cluster)| {
            let middle = [(cluster.left + cluster.right) / 2.0 + self.origin[0], baseline + self.origin[1]].map(f64::from);
            let [x, y] = self.turn.point(middle).map(|v| v as f32);
            let from = |rect: [f32; 4]| apart_from(rect, [x, y, 0.0, 0.0]);
            near.iter().min_by(|a, b| from(a.rect).total_cmp(&from(b.rect))).is_some_and(|nearest| nearest.rect == fill.rect)
        }).map(|(_, cluster)| cluster.bytes.clone()).reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
    }

    /// Everything the text draws, seen through `m`, without its shadows.
    pub fn ink(&self, m: Affine) -> Option<Bounds> {
        let chips = self.apart.chips.iter().filter(|chip| {
            let s = &chip.style;
            own_fill(s, chip.padding).is_some() || has_layers(s, chip.padding) || border_widths(s) != [0.0; 4] && s.border.top.color.is_visible()
        }).map(|chip| Bounds::of(chip.rect, m)).fold(None, union);
        let m = m.after(self.turn);
        let run = &self.text.run;
        let thick = strokes(run).iter().filter(|s| s.ink.is_visible()).map(|s| s.width / 2.0).fold(0.0, f32::max);
        let letters = self.text.ink(self.origin, |at| visible(run, span_at(run, at))).and_then(|ink| Bounds::of(inset(ink, [-thick; 4]), m));
        let marks = self.boxes().into_iter().chain(self.text.rules(self.origin));
        marks.filter(|mark| mark.ink.is_visible()).map(|mark| Bounds::of(mark.rect, m)).fold(union(chips, letters), union)
    }

    /// The part of that which casts the shadows of the text: the letters in a color that shows, and
    /// the lines under and through them.
    pub fn casts(&self, m: Affine) -> Option<Bounds> {
        let run = &self.text.run;
        let m = m.after(self.turn);
        let letters = self.text.ink(self.origin, |at| {
            let span = span_at(run, at);
            visible(run, span) && color_of(run, span).is_visible()
        }).and_then(|ink| Bounds::of(ink, m));
        self.text.rules(self.origin).iter().filter(|rule| rule.ink.is_visible()).map(|rule| Bounds::of(rule.rect, m)).fold(letters, union)
    }

    /// `content` turned the way the letters are.
    fn turned(&self, content: Vec<Element>) -> Vec<Element> {
        moved(content, Some(self.turn))
    }

    /// `content` upright, among letters that are turned.
    fn unturned(&self, content: Vec<Element>) -> Vec<Element> {
        moved(content, self.turn.inverse())
    }
}

fn moved(content: Vec<Element>, m: Option<Affine>) -> Vec<Element> {
    match m.and_then(Affine::written) {
        Some(m) if !content.is_empty() => Element::new("g").with("transform", m).children(content).flattened(),
        _ => content,
    }
}

/// How the letters of a piece of text look.
#[derive(Clone, PartialEq)]
struct Look<'a> {
    size: f32,
    weight: f32,
    italic: bool,
    family: Cow<'a, str>,
    letters: f32,
    words: f32,
    features: Option<Cow<'a, str>>,
}

impl<'a> Look<'a> {
    fn of(run: &'a TextRun, span: Option<&'a TextSpan>) -> Self {
        let base = &run.base;
        let words = |detail: Option<&TextDetail>| detail.map_or(0.0, |d| d.word_spacing);
        let mut look = Self {
            size: base.size, weight: base.weight, italic: base.italic, family: Cow::Borrowed(&base.family), letters: base.letter_spacing,
            words: words(run.detail.as_deref()), features: base.features.as_deref().map(Cow::Borrowed),
        };
        let Some(span) = span else { return look };
        look.size = span.size.unwrap_or(look.size);
        look.weight = span.weight.unwrap_or(look.weight);
        look.italic |= span.italic;
        look.letters = span.letter_spacing.unwrap_or(look.letters);
        if let Some(family) = &span.family {
            look.family = Cow::Borrowed(family);
        }
        if let Some(detail) = span.detail.as_deref() {
            look.words = detail.word_spacing;
        }
        if let Some(own) = span.features.as_deref() {
            // CSS takes one list for the other, and the canvas adds the span's to the paragraph's.
            look.features = Some(match look.features {
                Some(base) if base != own => Cow::Owned(format!("{base}, {own}")),
                _ => Cow::Borrowed(own),
            });
        }
        look
    }

    /// Sets on `e` what is unlike `around`, or everything without it.
    fn set(&self, e: &mut Element, around: Option<&Look>, stretch: f32) {
        let differs = |same: fn(&Look, &Look) -> bool| around.is_none_or(|around| !same(self, around));
        if differs(|a, b| a.family == b.family) {
            e.set("font-family", families(&self.family));
        }
        if differs(|a, b| a.size == b.size) {
            e.set("font-size", self.size);
        }
        if differs(|a, b| a.weight == b.weight) {
            e.set("font-weight", self.weight);
        }
        if differs(|a, b| a.italic == b.italic) && (self.italic || around.is_some()) {
            e.set("font-style", if self.italic { "italic" } else { "normal" });
        }
        if differs(|a, b| a.letters == b.letters) && (self.letters != 0.0 || around.is_some()) {
            e.set("letter-spacing", self.letters);
        }
        let words = self.words + stretch;
        if differs(|a, b| a.words == b.words) && (words != 0.0 || around.is_some()) {
            e.set("word-spacing", words);
        }
        if differs(|a, b| a.features == b.features) {
            // SVG has no attribute for these, only the CSS property.
            match &self.features {
                Some(features) => e.set("style", format!("font-feature-settings:{}", features.replace('"', "'"))),
                None if around.is_some() => e.set("style", "font-feature-settings:normal"),
                None => {}
            }
        }
    }
}

/// A `font-family` list with every name that needs quotes in them.
pub(super) fn families(css: &str) -> String {
    let names: Vec<String> = sheet_css::tokens::split_top(css, ',').into_iter().filter_map(|name| {
        let name = name.trim();
        let quoted = name.starts_with(['"', '\'']);
        let name = name.trim_matches(['"', '\'']).trim();
        // A keyword or a plain word is the same without them.
        let plain = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '-') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        (!name.is_empty()).then(|| if plain && !quoted { name.to_owned() } else { format!("'{}'", name.replace('\\', "\\\\").replace('\'', "\\'")) })
    }).collect();
    if names.is_empty() { "sans-serif".to_owned() } else { names.join(", ") }
}

/// What the letters of a span, or those outside of any, are drawn with.
#[derive(Clone, Default, PartialEq)]
struct Coat {
    fill: Option<Paint>,
    stroke: Option<(Rgba, f32)>,
    /// Whether letters with colors of their own only keep how much they cover.
    over: bool,
}

impl Coat {
    fn shows(&self) -> bool {
        self.stroke.is_some() || match &self.fill {
            Some(Paint::Color(c)) => c.is_visible(),
            Some(Paint::Server(_)) => true,
            None => false,
        }
    }

    fn on(&self, e: Element) -> Element {
        let e = painted(e, self.fill.as_ref());
        match self.stroke {
            Some((ink, width)) => stroked(e, ink, width).with("stroke-linejoin", "round"),
            None => e,
        }
    }

    /// Sets what is unlike `around`, whose opacities would show through what doesn't name its own.
    fn within(&self, mut e: Element, around: &Self) -> Element {
        if self == around {
            return e;
        }
        let (own, around) = (self.on(Element::new("tspan")), around.on(Element::new("tspan")));
        for (name, plain) in [("fill", "none"), ("fill-opacity", "1"), ("stroke", "none"), ("stroke-opacity", "1"), ("stroke-width", ""), ("stroke-linejoin", "")] {
            match (own.get(name), around.get(name)) {
                (Some(value), before) if before != Some(value) => e.set(name, value),
                // How a line looks doesn't matter once there is none.
                (None, Some(_)) if !plain.is_empty() => e.set(name, plain),
                _ => {}
            }
        }
        e
    }
}

/// The span a byte is in. Every byte is in one at most.
fn span_at(run: &TextRun, at: usize) -> Option<&TextSpan> {
    run.spans.get(run.spans.partition_point(|s| s.end <= at)).filter(|s| s.start <= at)
}

fn visible(run: &TextRun, span: Option<&TextSpan>) -> bool {
    span.map_or(run.base.visible, |s| text_host::span_visible(run, s))
}

/// The color of the letters in a span, or of those outside of any.
fn color_of(run: &TextRun, span: Option<&TextSpan>) -> Rgba {
    span.and_then(|s| s.color).unwrap_or(run.base.color)
}

/// A piece of a line that looks the same all along.
struct Piece {
    bytes: Range<usize>,
    /// Where it starts, when that isn't where the piece before it ends.
    left: Option<f32>,
}

/// Text that isn't all the same: a line as the pieces it is made of, without the spaces that end it.
fn pieces(run: &TextRun, line: &Line, only: &Range<usize>) -> Vec<Piece> {
    let start = line.bytes.start.max(only.start);
    let shown = run.text.get(line.bytes.clone()).unwrap_or_default().trim_end();
    let end = (line.bytes.start + shown.len()).min(only.end);
    if start >= end {
        return Vec::new();
    }
    let mut cuts: Vec<usize> = run.spans.iter().flat_map(|s| [s.start, s.end]).chain(run.boxes.iter().flat_map(|b| [b.start, b.end])).collect();
    let tabs: Vec<usize> = run.text.get(start..end).unwrap_or_default().match_indices('\t').map(|(at, _)| start + at).collect();
    cuts.extend(tabs.iter().flat_map(|&at| [at, at + 1]));
    cuts.retain(|&at| at > start && at < end);
    cuts.push(end);
    cuts.sort_unstable();
    cuts.dedup();
    // Missing letters leave a gap too. Place the next visible piece at its shaped position.
    let gaps = !run.boxes.is_empty() || !tabs.is_empty() || run.spans.iter().any(|s| s.visible.is_some());
    let whole = line.clusters.iter().filter(|c| (start..end).contains(&c.bytes.start)).map(|c| c.left).fold(f32::INFINITY, f32::min);
    let (mut out, mut at, mut after): (Vec<Piece>, usize, Option<f32>) = (Vec::new(), start, None);
    for cut in cuts {
        let bytes = at..cut;
        at = cut;
        if tabs.contains(&bytes.start) || !visible(run, span_at(run, bytes.start)) {
            after = None;
            continue;
        }
        let clusters = || line.clusters.iter().filter(|c| bytes.contains(&c.bytes.start));
        let left = clusters().map(|c| c.left).fold(f32::INFINITY, f32::min);
        let right = clusters().map(|c| c.right).fold(f32::NEG_INFINITY, f32::max);
        if left > right {
            continue;
        }
        let joins = after.is_some_and(|after| !gaps || !run.direction.is_rtl() && (left - after).abs() < 0.01);
        after = Some(right);
        // The first letters of a line needn't be the ones on the left.
        out.push(Piece { bytes, left: (!joins).then_some(if gaps { left } else { whole }) });
    }
    out
}

impl Writer<'_> {
    /// A paragraph in a box at `rect`: what is behind its letters, the letters, and the lines
    /// through them. `owner` is the box whose background fills letters.
    pub(super) fn text(&mut self, run: &TextRun, rect: [f32; 4], s: &ComputedStyle, owner: ([f32; 4], [f32; 4]), shadows: bool) -> Vec<Element> {
        let Some(placed) = Placed::of(run, &self.scene.styled, rect, self.ratio) else { return Vec::new() };
        let run = &placed.text.run;
        let mut out: Vec<Element> = Vec::new();
        for mark in placed.boxes() {
            out.extend(self.drawn(&mark));
        }
        let outlines = strokes(run);
        let whole = 0..run.text.len();
        // Everything outside of the spans has one outline, so any byte there tells which.
        let bare = (0..run.text.len()).find(|&at| span_at(run, at).is_none()).unwrap_or(run.text.len());
        let outlined = |span: Option<&TextSpan>, under: bool| {
            let at = span.map_or(bare, |s| s.start);
            outlines.iter().find(|s| s.under == under && s.ink.is_visible() && s.ranges.iter().any(|range| range.contains(&at))).map(|s: &Stroke| (s.ink, s.width))
        };
        if outlines.iter().any(|s| s.under) {
            out.extend(self.letters(&placed, &whole, false, &|span| Coat { fill: None, stroke: outlined(span, true), over: false }));
        }
        if s.clips_to_text() && s.visible {
            out.extend(self.filled(&placed, &whole, s, owner.0, owner.1));
        }
        out.extend(self.chips(&placed));
        for fill in &placed.apart.fills {
            let Some(bytes) = placed.filled_by(fill) else { continue };
            let chip = &fill.chip;
            out.extend(self.filled(&placed, &bytes, &chip.style, chip.rect, chip.padding));
        }
        let filled = s.clips_to_text() || run.spans.iter().any(|span| span.clip_text);
        let rules = self.rules(&placed, filled || self.outline_text);
        let lines = rules.is_none();
        // What goes through letters is drawn over them, and the rest under them.
        let (below, above): (Vec<Mark>, Vec<Mark>) = rules.into_iter().flatten().partition(|rule| {
            placed.text.lines.get(rule.line).is_none_or(|line| rule.rect[1] + rule.rect[3] / 2.0 > placed.origin[1] + line.baseline)
        });
        let words = |writer: &mut Self, outline: bool| {
            let mut out: Vec<Element> = below.iter().filter_map(|mark| writer.drawn(mark)).collect();
            out.extend(writer.letters(&placed, &whole, lines, &|span| Coat { fill: Some(Paint::Color(color_of(run, span))), stroke: outlined(span, false).filter(|_| outline), over: false }));
            out.extend(above.iter().filter_map(|mark| writer.drawn(mark)));
            out
        };
        // Only the letters and their lines cast shadows, below everything else. Where there is
        // nothing else, what casts them is also what is seen.
        let cast = if shadows && !s.text_shadows().is_empty() { words(self, false) } else { Vec::new() };
        let alone = out.is_empty() && outlines.is_empty();
        let mut all = Vec::new();
        if !cast.is_empty() && let Some(filter) = self.text_shadows(s.text_shadows(), run.base.color, placed.ink(Affine::IDENTITY), alone) {
            all = Element::new("g").with("filter", filter).children(placed.turned(cast)).flattened();
            if alone {
                return all;
            }
        }
        out.extend(words(self, true));
        all.extend(placed.turned(out));
        all
    }

    /// The lines under and through the text as shapes, when `text-decoration` on the letters
    /// themselves would draw them differently.
    fn rules(&self, placed: &Placed, always: bool) -> Option<Vec<Mark>> {
        let run = &placed.text.run;
        let plain = |detail: Option<&TextDetail>| detail.is_none_or(|d| d.line == DecorationLine::default());
        let own = run.spans.iter().any(|s| {
            let ink = s.color.unwrap_or(run.base.color);
            s.visible.is_some() || !plain(s.detail.as_deref()) || s.overline || s.underline.is_some_and(|line| line != ink)
        });
        (always || own || run.overline || !plain(run.detail.as_deref())).then(|| placed.text.rules(placed.origin))
    }

    /// The boxes of inline elements below the letters. CSS puts their borders around the lines, so a
    /// box in another never covers the border of that.
    fn chips(&mut self, placed: &Placed) -> Vec<Element> {
        let mut out = Vec::new();
        let mut borders = Vec::new();
        for Chip { rect, padding, style } in &placed.apart.chips {
            let radii = corners_elliptical(style, rect[2], rect[3]);
            out.extend(self.coat(style, *rect, *padding, &radii));
            borders.extend(border(&sides(style), *rect, &radii));
        }
        out.extend(borders);
        placed.unturned(out)
    }

    /// The letters in `only`, filled with what a box at `rect` shows only in them.
    fn filled(&mut self, placed: &Placed, only: &Range<usize>, s: &ComputedStyle, rect: [f32; 4], padding: [f32; 4]) -> Vec<Element> {
        let Some(fx) = s.effects.as_deref() else { return Vec::new() };
        if letters_mix(fx) {
            self.note(super::BLENDED);
            let Some(pixels) = effect::lettered(s, rect[2], rect[3], padding, self.images) else { return Vec::new() };
            let (w, h) = pixels.size();
            let Some(data) = self.png(&pixels.rgba(), w, h) else { return Vec::new() };
            let (cuts, letters) = self.stenciled(placed, only, rect);
            return vec![Element::new("g").with(cuts, letters).children(placed.unturned(vec![super::media::image(rect, data)]))];
        }
        let mut out = Vec::new();
        if s.background_color.is_visible() && fx.color_clip() == BackgroundClip::Text {
            out.extend(self.letters(placed, only, false, &|_| Coat { fill: Some(Paint::Color(s.background_color)), stroke: None, over: false }));
        }
        let layers = Layers { placement: Placement::background(s, fx, padding), s, rect, white: false };
        let area = Area { rect, radii: [[0.0; 2]; 4], seen: rect };
        let mut stencil = None;
        for (k, img) in fx.background_images.iter().enumerate().filter(|(k, _)| fx.image_clip(*k) == BackgroundClip::Text).rev() {
            // One gradient over the whole box paints the letters. Anything else is cut to them.
            let tile = layers.placement.tiles(k, rect[2], rect[3], None).rect;
            let whole = tile.iter().zip([0.0, 0.0, rect[2], rect[3]]).all(|(a, b)| (a - b).abs() < 0.01);
            // Turned letters would turn their paint as well.
            let upright = placed.turn == Affine::IDENTITY;
            if whole && upright && let Some(fill) = self.gradient(&layers, img, rect, rect) {
                out.extend(self.letters(placed, only, false, &|_| Coat { fill: Some(fill.clone()), stroke: None, over: false }));
                continue;
            }
            let drawn = self.layer(&layers, img, k, &area);
            if drawn.is_empty() {
                continue;
            }
            let (cuts, letters) = stencil.get_or_insert_with(|| self.stenciled(placed, only, rect)).clone();
            out.push(Element::new("g").with(cuts, letters).children(placed.unturned(drawn)));
        }
        out
    }

    /// The attribute that cuts what is in `rect` off along the letters in `only`, and its value.
    fn stenciled(&mut self, placed: &Placed, only: &Range<usize>, rect: [f32; 4]) -> (&'static str, String) {
        let letters = self.letters(placed, only, false, &|_| Coat { fill: Some(Paint::Color(Rgba::WHITE)), stroke: None, over: true });
        if !letters.iter().any(|e| e.is("image")) {
            let id = self.define("clip", Element::new("clipPath").children(letters));
            return ("clip-path", format!("url(#{id})"));
        }
        // SVG 1.1 has no pictures in a clip path. A mask shows as much as is white in it.
        let [x, y, w, h] = placed.turn.inverse().and_then(|m| Bounds::of(rect, m)).map_or(rect, Bounds::whole);
        let mask = Element::new("mask").with("maskUnits", "userSpaceOnUse").with("x", x).with("y", y).with("width", w).with("height", h);
        let id = self.define("mask", mask.children(letters));
        ("mask", format!("url(#{id})"))
    }

    /// The letters in `only`, each in the coat of the span they are in, with `lines` those under
    /// and through them.
    fn letters(&mut self, placed: &Placed, only: &Range<usize>, lines: bool, coat: &dyn Fn(Option<&TextSpan>) -> Coat) -> Vec<Element> {
        let mut out = Vec::new();
        for line in &placed.text.lines {
            if self.outline_text {
                out.extend(self.outlines(placed, line, only, coat));
            } else {
                out.extend(set(placed, line, only, lines, coat));
            }
        }
        out
    }

    /// The letters of a line as paths, one for each coat in a row.
    fn outlines(&mut self, placed: &Placed, line: &Line, only: &Range<usize>, coat: &dyn Fn(Option<&TextSpan>) -> Coat) -> Vec<Element> {
        let run = &placed.text.run;
        // Path data that shares a paint, and what else there is to draw.
        let mut out: Vec<(Option<(Coat, f32)>, String, Option<Element>)> = Vec::new();
        for cluster in line.clusters.iter().filter(|c| only.contains(&c.bytes.start)) {
            let span = span_at(run, cluster.bytes.start);
            if !visible(run, span) { continue; }
            let own = coat(span);
            if !own.shows() {
                continue;
            }
            let Some(shapes) = placed.text.shapes(cluster, placed.origin) else {
                self.note("Some letters were kept as text: their font draws them in a way that has no outline.");
                out.extend(set(placed, line, &cluster.bytes, false, coat).map(|e| (None, String::new(), Some(e))));
                continue;
            };
            for shape in shapes {
                match shape {
                    Shape::Path { d, color, thicker } => {
                        let mut own = own.clone();
                        if let (Some(color), Some(Paint::Color(ink))) = (color, &own.fill) {
                            let shade = if own.over { *ink } else { color };
                            own.fill = Some(Paint::Color(shade.with_alpha(color.a * ink.a)));
                        }
                        let kind = Some((own, thicker));
                        match out.last_mut() {
                            Some((last, all, _)) if *last == kind => all.push_str(&d),
                            _ => out.push((kind, d, None)),
                        }
                    }
                    Shape::Picture { png, rect } if own.over => match decode_png(&png) {
                        Ok(pixels) => out.extend(self.whitened(&pixels, rect).map(|e| (None, String::new(), Some(e)))),
                        Err(_) => self.note("Images that were still loading or broken were left out."),
                    },
                    Shape::Picture { png, rect } if own.fill.is_some() => {
                        let mut e = super::media::image(rect, format!("data:image/png;base64,{}", sheet_db::b64::encode(&png)));
                        if let Some(Paint::Color(ink)) = &own.fill && ink.a < 1.0 {
                            e.set("opacity", ink.a);
                        }
                        out.push((None, String::new(), Some(e)));
                    }
                    Shape::Picture { .. } => {}
                }
            }
        }
        out.into_iter().filter_map(|(kind, d, other)| {
            let Some((coat, thicker)) = kind else { return other };
            let mut e = coat.on(Element::new("path").with("d", d));
            // A made-up bold is the same letter with a line around it.
            if thicker > 0.0 {
                match (&coat.fill, coat.stroke) {
                    (Some(Paint::Color(ink)), None) => e = stroked(e, *ink, thicker),
                    (Some(Paint::Server(id)), None) => e = e.with("stroke", format!("url(#{id})")).with("stroke-width", thicker),
                    (_, Some((ink, width))) => e = stroked(e, ink, width + thicker),
                    (None, None) => {}
                }
            }
            Some(e)
        }).collect()
    }

    /// The shape of a mark.
    fn drawn(&mut self, mark: &Mark) -> Option<Element> {
        let Mark { rect, radii, ink, ring, pattern, .. } = mark;
        let [x, y, w, h] = *rect;
        if !ink.is_visible() || w <= 0.0 || h <= 0.0 {
            return None;
        }
        let paint = Paint::Color(*ink);
        if let Some(widths) = ring {
            let inner = (inset(*rect, *widths), inner_radii(*radii, *widths));
            return Some(painted(between((*rect, *radii), inner), Some(&paint)));
        }
        let Some(pattern) = pattern else { return Some(painted(shape(*rect, *radii), Some(&paint))) };
        let middle = y + h / 2.0;
        let line = |d: String| stroked(painted(Element::new("path").with("d", d), None), *ink, pattern.thickness);
        let period = pattern.period.max(0.01);
        Some(if pattern.mode == DecoPattern::DOTTED {
            let first = x + period / 2.0 - pattern.phase;
            let last = first + ((x + w - first) / period).floor().max(0.0) * period;
            // The line ends just past its last dot.
            line(format!("M{}L{}", nums(&[first, middle]), nums(&[last + period / 4.0, middle])))
                .with("stroke-linecap", "round").with("stroke-dasharray", nums(&[0.0, period]))
        } else if pattern.mode == DecoPattern::DASHED {
            line(format!("M{}L{}", nums(&[x, middle]), nums(&[x + w, middle]))).with("stroke-dasharray", nums(&[pattern.aux, period - pattern.aux]))
        } else {
            // Its ends are upright however steep the wave is there.
            let clip = self.clip(*rect, *radii);
            line(wave([x, middle], w, period, pattern.aux)).with("clip-path", clip)
        })
    }
}

/// The part of a line in `only` as a `<text>`, with a `<tspan>` for each piece that looks
/// different.
fn set(placed: &Placed, line: &Line, only: &Range<usize>, lines: bool, coat: &dyn Fn(Option<&TextSpan>) -> Coat) -> Option<Element> {
    let run = &placed.text.run;
    let pieces = pieces(run, line, only);
    let first = pieces.first()?;
    let ink = |bytes: &Range<usize>| run.text.get(bytes.clone()).unwrap_or_default();
    if pieces.iter().all(|piece| ink(&piece.bytes).trim().is_empty() || !coat(span_at(run, piece.bytes.start)).shows()) {
        return None;
    }
    let look = Look::of(run, None);
    let around = if run.base.visible { coat(None) } else { Coat::default() };
    let left = |piece: &Piece| piece.left.map(|left| placed.origin[0] + left);
    let mut e = Element::new("text").with("x", left(first).unwrap_or(placed.origin[0])).with("y", placed.origin[1] + line.baseline);
    if run.direction.is_rtl() {
        // Right to left, the line's end is its left edge, where layout put it.
        e = e.with("direction", "rtl").with("unicode-bidi", "embed").with("text-anchor", "end");
    }
    look.set(&mut e, None, line.stretch);
    e = around.on(e);
    if let Some(lines) = drawn_lines(lines, run.underline, run.overline, run.line_through) {
        e.set("text-decoration", lines.as_str());
    }
    e.set("xml:space", "preserve");
    for (k, piece) in pieces.iter().enumerate() {
        let span = span_at(run, piece.bytes.start);
        let mut part = Element::new("tspan");
        if k > 0 && let Some(left) = left(piece) {
            part.set("x", left);
        }
        Look::of(run, span).set(&mut part, Some(&look), line.stretch);
        part = coat(span).within(part, &around);
        if let Some(lines) = span.and_then(|s| drawn_lines(lines, s.underline.is_some(), s.overline, s.line_through)) {
            part.set("text-decoration", lines.as_str());
        }
        if part == Element::new("tspan") {
            e.push_text(ink(&piece.bytes));
        } else {
            e.push(part.text(ink(&piece.bytes)));
        }
    }
    Some(e)
}

fn drawn_lines(any: bool, under: bool, over: bool, through: bool) -> Option<String> {
    let mut lines = Vec::new();
    if any && under { lines.push("underline"); }
    if any && over { lines.push("overline"); }
    if any && through { lines.push("line-through"); }
    (!lines.is_empty()).then(|| lines.join(" "))
}

/// A sine wave from `x` on, a curve to each quarter of its period, that goes on past both ends of
/// `length`.
fn wave([x, y]: [f32; 2], length: f32, period: f32, height: f32) -> String {
    let quarter = period / 4.0;
    // Where the tangents at the ends of a quarter lead a third of the way in.
    let rise = std::f32::consts::FRAC_PI_2 / 3.0 * height;
    let mut d = String::new();
    for k in -2..=(length / quarter).ceil() as i32 {
        let down = if k.rem_euclid(4) < 2 { 1.0 } else { -1.0 };
        let at = x + quarter * k as f32;
        if d.is_empty() {
            d = format!("M{}", nums(&[at, y]));
        }
        let (third, end) = (quarter / 3.0, at + quarter);
        let points = if k.rem_euclid(2) == 0 {
            [at + third, y + rise * down, at + third * 2.0, y + height * down, end, y + height * down]
        } else {
            [at + third, y + height * down, at + third * 2.0, y + rise * down, end, y]
        };
        d.push_str(&format!("C{}", nums(&points)));
    }
    d
}
