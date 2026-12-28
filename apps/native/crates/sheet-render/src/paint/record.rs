use std::collections::HashMap;
use std::sync::{Arc, Weak};

use super::*;
use crate::css_geom::inline_padding;
use crate::text_host::{Fragment, fixed_radii};
use rune::text::{Span, SpanBox, SpanStyle, TextDecoration};
use sheet_css::style::Edges;

#[derive(Default)]
pub struct DisplayLists {
    frames: HashMap<usize, Recorded>,
    source: Option<sheet_model::Nodes>,
}

#[derive(Default)]
struct Recorded {
    commands: Vec<Command>,
    boxes: Box<[Weak<LaidBox>]>,
    nodes: Box<[Weak<sheet_css::Styled>]>,
}

impl Recorded {
    fn matches(&self, paint: &Paint<'_>, root: usize) -> bool {
        fn unchanged<T>(saved: &[Weak<T>], current: &[Arc<T>], start: usize) -> bool {
            current.get(start..start + saved.len()).is_some_and(|items| {
                saved.iter().zip(items).all(|(old, new)| old.as_ptr() == Arc::as_ptr(new))
            })
        }
        unchanged(&self.boxes, &paint.layout.boxes, root)
            && unchanged(&self.nodes, &paint.styled.nodes, paint.layout.boxes[root].styled)
    }
}

impl DisplayLists {
    pub(crate) fn record(doc: &Document, styled: &StyledTree, layout: &Layout, roots: &[usize], bounds: Option<[f32; 4]>) -> Self {
        let mut lists = Self::default();
        let all = &layout.boxes[0].children;
        for &root in roots {
            if bounds.is_some_and(|view| outside(&layout.boxes[root], view)) {
                continue;
            }
            let end = all.get(all.partition_point(|&i| i <= root)).copied().unwrap_or(layout.boxes.len());
            let mut commands = Vec::with_capacity(end - root);
            record(doc, styled, layout, root, root, &mut commands);
            lists.frames.insert(root, Recorded { commands, ..Default::default() });
        }
        lists
    }

    pub(crate) fn append(&mut self, lists: Self, offset: usize) {
        self.frames.extend(lists.frames.into_iter().map(|(i, frame)| (i + offset, frame)));
    }

    pub(crate) fn bind(&mut self, doc: &Document, styled: &StyledTree, layout: &Layout) {
        if self.frames.is_empty() { return; }
        self.source = Some(doc.nodes.clone());
        let roots = &layout.boxes[0].children;
        for (i, &root) in roots.iter().enumerate() {
            let Some(frame) = self.frames.get_mut(&root) else { continue };
            let end = roots.get(i + 1).copied().unwrap_or(layout.boxes.len());
            frame.boxes = layout.boxes[root..end].iter().map(Arc::downgrade).collect();
            let first = layout.boxes[root].styled;
            let mut last = first;
            while let Some(&child) = styled.nodes[last].children.last() {
                last = child;
            }
            frame.nodes = styled.nodes[first..=last].iter().map(Arc::downgrade).collect();
        }
    }

    pub fn paint(
        &mut self, paint: &Paint<'_>, root: usize, parent: [f32; 2], live: &dyn Fn(&str) -> Option<El>,
        wrap: &impl Fn(&str, [f32; 4], bool, El) -> El,
    ) -> Option<El> {
        let Some(recorded) = self.frames.remove(&root).filter(|frame| {
            paint.skip.is_none()
                && self.source.as_ref().is_some_and(|nodes| nodes.shares_storage(&paint.doc.nodes))
                && frame.matches(paint, root)
        }) else {
            return paint.boxed_with(root, parent, live, wrap);
        };
        let mut frame = Frame { root, commands: recorded.commands.into_iter() };
        let result = paint.draw(root, parent, live, wrap, Children::Recorded(&mut frame));
        debug_assert!(frame.commands.len() == 0);
        result
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.frames.len()
    }
}

pub(super) struct Frame {
    root: usize,
    commands: std::vec::IntoIter<Command>,
}

impl Frame {
    pub(super) fn next_index(&self) -> Option<usize> {
        Some(self.root + self.commands.as_slice().first()?.offset)
    }

    pub(super) fn next(&mut self, i: usize) -> Option<Op> {
        debug_assert_eq!(self.next_index(), Some(i));
        Some(self.commands.next()?.op)
    }
}

struct Command {
    offset: usize,
    op: Op,
}

fn record(doc: &Document, styled: &StyledTree, layout: &Layout, root: usize, i: usize, out: &mut Vec<Command>) {
    let op = Op::new(doc, styled, layout, i);
    let group = matches!(op, Op::Group(_));
    out.push(Command { offset: i - root, op });
    if group {
        for &child in in_paint_order(layout, styled, &layout.boxes[i].children).iter() {
            record(doc, styled, layout, root, child, out);
        }
    }
}

pub(super) enum Op {
    Hidden,
    Text(Text, Vec<(f32, f32, f32, Text)>),
    Label(Text),
    Group(Group),
}

pub(super) struct Group {
    pub radii: Radii,
    pub clips: bool,
    pub fill: Option<Color>,
    pub border: Option<([f32; 4], Color, Option<[f32; 2]>)>,
    /// The border's sides differ, so each is drawn on its own.
    pub sides: bool,
    pub shadows: Vec<Shadow>,
    pub layers: Vec<Layer>,
    pub transform: Option<BoxTransform>,
    pub leaf: Option<Box<Leaf>>,
    /// The box itself is invisible; only its visible descendants paint.
    pub hidden: bool,
}

pub(super) enum Leaf {
    Svg(Shape),
    /// An SVG drawn whole.
    Picture(rune::Pixels),
    Field([f32; 4], Text),
}

#[derive(Debug)]
pub(crate) enum Layer {
    Linear(f32, Vec<(f32, Color)>, Option<(f32, f32)>, Spot),
    Radial([f32; 2], [f32; 2], Vec<(f32, Color)>, Option<(f32, f32)>, Spot),
    Conic([f32; 2], f32, Vec<(f32, Color)>, Option<(f32, f32)>, Spot),
    Image(usize),
    /// Every background with its color, mixed by `background-blend-mode`.
    Blended,
    /// The background color, where it ends before the box does.
    Fill,
    /// A layer that only shows in one part of the box.
    Within(BoxArea, Box<Layer>),
}

pub(super) struct Text {
    pub font: rune::TextStyle,
    pub ink: Color,
    pub spans: Vec<Span>,
    pub styles: Vec<SpanStyle>,
    pub boxes: Vec<(std::ops::Range<usize>, SpanBox)>,
    pub rings: Vec<([f32; 4], [f32; 4], Color, [f32; 4])>,
    pub lines: Vec<TextDecoration>,
    /// What it can't draw of its inline elements itself.
    pub apart: Apart,
    /// The whole paragraph's letters are filled by its box's background.
    pub filled: bool,
    /// The text as its line limit cuts it, drawn instead of the whole.
    pub cut: Option<Box<TextRun>>,
}

/// One line's part of an inline element, with a style that draws it there. Frames are recorded
/// before their nodes get the places they have in the page, so it keeps that style itself.
#[derive(Clone)]
pub(crate) struct Chip {
    pub rect: [f32; 4],
    pub padding: [f32; 4],
    pub style: Arc<ComputedStyle>,
}

impl Chip {
    fn new(part: &Fragment<'_>, s: &ComputedStyle) -> Self {
        let ink = part.inline.border.map_or(sheet_css::Rgba::TRANSPARENT, |(ink, _)| ink);
        let [top, right, bottom, left] = part.border.map(|width| Border { width, style: BorderStyle::Solid, color: ink });
        let mut style = s.clone();
        style.border = Edges { top, right, bottom, left };
        style.radius = part.corners.map(|[x, y]| [Length::px(x), Length::px(y)]);
        // Lines leave room for the padding alone, and the border lies over it.
        let padding = std::array::from_fn(|i| (part.padding[i] - part.border[i]).max(0.0));
        Self { rect: part.rect, padding, style: Arc::new(style) }
    }
}

/// Letters of an inline element that its background fills: what of `range` is in `rect`, and the
/// part of the element they are in.
#[derive(Clone)]
pub(crate) struct Fill {
    pub range: std::ops::Range<usize>,
    pub rect: [f32; 4],
    pub chip: Chip,
}

/// What the text can't draw of its inline elements, in the coordinates of its box.
#[derive(Clone, Default)]
pub(crate) struct Apart {
    /// Whether the text leaves all boxes of inline elements to `chips`.
    pub boxes: bool,
    /// Those boxes, the lowest first.
    pub chips: Vec<Chip>,
    pub fills: Vec<Fill>,
}

impl Apart {
    /// For `run` as its line limit cuts it, in a box of `size`.
    pub fn of(run: &TextRun, styled: &StyledTree, size: [f32; 2]) -> Self {
        let filled = || run.spans.iter().filter(|s| s.clip_text && crate::text_host::span_visible(run, s));
        if run.boxes.is_empty() && filled().next().is_none() {
            return Self::default();
        }
        let style_of = |node: &Option<String>| Some(&styled.nodes[*styled.by_id.get(node.as_deref()?)?].style);
        // The text draws a box in one color, below all letters. A box with pictures needs more, and
        // one whose background fills its letters has to lie below those. Then the others are drawn
        // apart as well, since they can hold that box or be in it.
        let boxes = !run.boxes.is_empty() && (filled().next().is_some()
            || run.boxes.iter().any(|b| fixed_radii(b).is_none_or(|radii| radii.iter().any(|&[x, y]| (x - y).abs() > 0.01)))
            || run.boxes.iter().filter_map(|b| style_of(&b.node)?.effects.as_deref()).any(EffectsStyle::has_box_image));
        let parts = if boxes { crate::text_host::box_fragments(run, size) } else { Vec::new() };
        let parts: Vec<_> = parts.iter().filter(|part| part.inline.visible).filter_map(|part| Some((part, Chip::new(part, style_of(&part.inline.node)?)))).collect();
        let fills = filled().flat_map(|s| {
            let letters = |range: std::ops::Range<usize>| {
                let rects = crate::text_host::review_text_boxes(run, size, range.start, range.end);
                rects.into_iter().map(move |rect| (range.clone(), rect))
            };
            let own: Vec<_> = parts.iter().filter(|(part, _)| part.inline.node == s.node).collect();
            let boxed: Vec<_> = own.chunk_by(|(a, _), (b, _)| a.range == b.range).flat_map(|line| {
                let range = &line[0].0.range;
                letters(s.start.max(range.start)..s.end.min(range.end)).filter_map(move |(range, rect)| {
                    let (_, chip) = line.iter().min_by(|(a, _), (b, _)| apart_from(a.rect, rect).total_cmp(&apart_from(b.rect, rect)))?;
                    Some(Fill { range, rect, chip: chip.clone() })
                })
            }).collect();
            match style_of(&s.node) {
                Some(style) if boxed.is_empty() => letters(s.start..s.end)
                    .map(|(range, rect)| Fill { range, rect, chip: Chip { rect, padding: inline_padding(style, run.block_width), style: style.clone() } }).collect(),
                _ => boxed,
            }
        }).collect();
        Self { boxes, chips: parts.into_iter().map(|(_, chip)| chip).collect(), fills }
    }
}

/// How far the middle of `inside` is from the rectangle `[x, y, w, h]`.
pub(crate) fn apart_from([x, y, w, h]: [f32; 4], inside: [f32; 4]) -> f32 {
    let beyond = |from: f32, side: f32, at: f32| (from - at).max(at - from - side).max(0.0);
    beyond(x, w, inside[0] + inside[2] / 2.0) + beyond(y, h, inside[1] + inside[3] / 2.0)
}

impl Text {
    /// Opaque letters alone, for a shader to color.
    pub fn plain(run: &TextRun) -> Self {
        let mut spans: Vec<Span> = run
            .spans
            .iter()
            .filter(|s| s.visible.is_some())
            .map(|s| {
                let mut span = Span::new(s.start, s.end);
                let shown = crate::text_host::span_visible(run, s);
                span.color = Some(if shown { Color::BLACK } else { color(sheet_css::Rgba::TRANSPARENT) });
                span
            })
            .collect();
        spans.sort_by_key(|span| span.start);
        Self {
            font: style(run),
            ink: if run.base.visible { Color::BLACK } else { color(sheet_css::Rgba::TRANSPARENT) },
            spans, styles: crate::text_host::span_styles(run), boxes: span_boxes(run, false),
            rings: Vec::new(), lines: Vec::new(), apart: Apart::default(), filled: false, cut: None,
        }
    }

    /// [`Text::plain`] with letters in `ranges` alone.
    pub fn part(run: &TextRun, ranges: &[std::ops::Range<usize>]) -> Self {
        let mut text = Self::plain(run);
        if matches!(ranges, [all] if *all == (0..run.text.len())) {
            return text;
        }
        text.ink = Color::BLACK.alpha(0.0);
        for range in ranges {
            // Rune takes one span for each letter, so the gaps between spans get their own.
            let mut at = range.start;
            let mut gaps = Vec::new();
            for span in &mut text.spans {
                let (start, end) = (span.start as usize, span.end as usize);
                if start < range.start || end > range.end {
                    continue;
                }
                if span.color.is_some_and(|c| c.a <= 0.0) {
                    continue;
                }
                span.color = Some(Color::BLACK);
                gaps.push(at..start);
                at = end;
            }
            gaps.push(at..range.end);
            text.spans.extend(gaps.into_iter().filter(|gap| gap.start < gap.end).map(|gap| {
                let mut span = Span::new(gap.start, gap.end);
                span.color = Some(Color::BLACK);
                span
            }));
        }
        text.spans.sort_by_key(|span| span.start);
        text
    }

    fn new(run: &TextRun, styled: &StyledTree, [w, h]: [f32; 2], tint: Option<Color>) -> Self {
        // Vertical text is laid out along the box's height.
        let length = if run.is_vertical() { h } else { w };
        let cut = crate::text_host::cut_to_limit(run, w);
        let run = cut.as_ref().unwrap_or(run);
        let mut spans = spans(run);
        let lines = crate::text_host::decorations(run, length, tint);
        if run.underline && lines.is_empty() {
            for range in crate::text_host::base_visible_ranges(run) {
                let mut span = Span::new(range.start, range.end);
                span.underline = Some(color(run.base.color));
                spans.push(span);
            }
        } else if !lines.is_empty() {
            // Those draw every line there is.
            spans.iter_mut().for_each(|span| span.underline = None);
        }
        if let Some(tint) = tint {
            for span in &mut spans {
                span.color = span.color.map(|color| tint.alpha(tint.a * color.a));
                span.underline = span.underline.map(|color| tint.alpha(tint.a * color.a));
            }
        }
        let apart = if tint.is_none() { Apart::of(run, styled, [w, h]) } else { Apart::default() };
        let base = if run.base.visible { run.base.color } else { sheet_css::Rgba::TRANSPARENT };
        Self {
            font: style(run),
            ink: tint.map_or_else(|| color(base), |tint| tint.alpha(tint.a * base.a)),
            spans,
            styles: crate::text_host::span_styles(run),
            boxes: span_boxes(run, tint.is_none() && !apart.boxes),
            rings: if tint.is_none() && !apart.boxes { crate::text_host::nested_borders(run, length) } else { Vec::new() },
            lines,
            apart,
            filled: false,
            cut: cut.clone().map(Box::new),
        }
    }
}

/// An outline around the letters in `ranges`.
pub(crate) struct Stroke {
    pub width: f32,
    pub ink: sheet_css::Rgba,
    /// The letters cover its inner half.
    pub under: bool,
    pub ranges: Vec<std::ops::Range<usize>>,
}

/// The outlines of a paragraph's letters. Inline elements can have their own, or none.
pub(crate) fn strokes(run: &TextRun) -> Vec<Stroke> {
    let mut out: Vec<Stroke> = Vec::new();
    let mut add = |range: std::ops::Range<usize>, detail: Option<&sheet_css::style::TextDetail>, text: sheet_css::Rgba| {
        let Some(detail) = detail.filter(|d| d.stroke_width > 0.0 && range.start < range.end) else { return };
        let (width, ink, under) = (detail.stroke_width, detail.stroke_color.unwrap_or(text), detail.stroke_under);
        match out.iter_mut().find(|s| s.width == width && s.ink == ink && s.under == under) {
            Some(same) => match same.ranges.last_mut() {
                Some(last) if last.end == range.start => last.end = range.end,
                _ => same.ranges.push(range),
            },
            None => out.push(Stroke { width, ink, under, ranges: vec![range] }),
        }
    };
    let whole = run.detail.as_deref();
    let mut at = 0;
    for span in &run.spans {
        if run.base.visible {
            add(at..span.start, whole, run.base.color);
        }
        if crate::text_host::span_visible(run, span) {
            add(span.start.max(at)..span.end, span.detail.as_deref().or(whole), span.color.unwrap_or(run.base.color));
        }
        at = at.max(span.end);
    }
    if run.base.visible {
        add(at..run.text.len(), whole, run.base.color);
    }
    out
}

/// A plain label can paint its text directly without a separate container.
pub(super) fn plain_label(doc: &Document, id: &str, s: &ComputedStyle, clips: bool, widths: [f32; 4]) -> bool {
    !clips && s.opacity == 1.0 && !s.background_color.is_visible() && widths == [0.0; 4]
        && s.effects.as_deref().is_none_or(|fx| *fx == EffectsStyle::default())
        && doc.nodes.get(id).and_then(sheet_model::frames::DeviceFrame::of).is_none()
}

/// The box shadows of an element. CSS puts the first on top, Rune the last.
pub(super) fn shadows(s: &ComputedStyle, fx: &EffectsStyle) -> Vec<Shadow> {
    let mut out = Vec::new();
    // A soft contact edge and reflected light keep glass visible on a flat
    // stage, including when a device can only draw the frosted fallback.
    if let Some(material) = fx.material.filter(|m| m.kind.glass()) {
        out.push(Shadow { x: 0., y: -1., blur: 3., spread: 0., color: Color::BLACK.alpha(0.13), inset: true });
        out.push(Shadow { x: 0., y: 1., blur: 0., spread: 0., color: Color::WHITE.alpha(if material.dark { 0.32 } else { 0.68 }), inset: true });
    }
    out.extend(fx.shadows.iter().rev().map(|sh| Shadow {
        x: sh.x, y: sh.y, blur: sh.blur, spread: sh.spread, color: color(sh.color.resolve(s.color)), inset: sh.inset,
    }));
    out
}

fn has_visible_descendant(styled: &StyledTree, layout: &Layout, i: usize) -> bool {
    layout.boxes[i].children.iter().any(|&child| {
        let b = &layout.boxes[child];
        styled.nodes[b.styled].style.visible
            || match &b.content {
                Content::Text(run) => run.spans.iter().any(|s| s.visible == Some(true)) || run.boxes.iter().any(|b| b.visible),
                Content::Field(run) => run.spans.iter().any(|s| s.visible == Some(true)) || run.boxes.iter().any(|b| b.visible),
                _ => false,
            }
            || has_visible_descendant(styled, layout, child)
    })
}

impl Op {
    pub(super) fn new(doc: &Document, styled: &StyledTree, layout: &Layout, i: usize) -> Self {
        let b = &layout.boxes[i];
        let node = &styled.nodes[b.styled];
        let s = &node.style;
        let [_, _, w, h] = b.rect;
        if let Content::Text(run) = &b.content {
            let shadows = s.text_shadows().iter().rev().map(|shadow| {
                let ink = color(shadow.color.resolve(run.base.color));
                (shadow.x, shadow.y, shadow.blur, Text::new(run, styled, [w, h], Some(ink)))
            }).collect();
            let mut text = Text::new(run, styled, [w, h], None);
            text.filled = s.clips_to_text() && s.visible;
            return Self::Text(text, shadows);
        }
        if !b.anonymous && s.opacity <= 0.001 {
            return Self::Hidden;
        }
        let clips = s.overflow_x != sheet_css::style::Overflow::Visible
            || s.overflow_y != sheet_css::style::Overflow::Visible;
        if !b.anonymous && !s.visible {
            if !has_visible_descendant(styled, layout, i) {
                return Self::Hidden;
            }
            return Self::Group(Group {
                radii: corners_elliptical(s, w, h),
                clips,
                fill: None,
                border: None,
                sides: false,
                shadows: Vec::new(),
                layers: Vec::new(),
                transform: (!s.transforms().is_empty()).then(|| BoxTransform::new(b.rect, s)),
                leaf: None,
                hidden: true,
            });
        }
        let sides = [s.border.top, s.border.right, s.border.bottom, s.border.left];
        let widths = border_widths(s);
        if let [only] = b.children.as_slice()
            && !b.anonymous && matches!(b.content, Content::Box)
            && let child = &layout.boxes[*only]
            && child.anonymous && child.styled == b.styled
            && let Content::Text(run) = &child.content
            && let Some(id) = node.node_id()
            && plain_label(doc, id, s, clips, widths)
        {
            return Self::Label(Text::new(run, styled, [child.rect[2], child.rect[3]], None));
        }
        let radii = corners_elliptical(s, w, h);
        let split = effect::split_border(&sides, &radii);
        let border = sides.iter().find(|side| !split && side.used_width() > 0.0 && side.color.is_visible())
            .map(|side| (widths, color(side.color), effect::dash(side)));
        let fx = s.effects.as_deref().filter(|_| !b.anonymous);
        let shadows = fx.map_or(Vec::new(), |fx| shadows(s, fx));
        let layers = fx.filter(|_| has_layers(s, b.padding)).map_or(Vec::new(), |fx| background_layers(s, w, h, b.padding, fx));
        let leaf = match &b.content {
            Content::Svg => Some(Box::new(svg(doc, styled, b))),
            Content::Field(run) => {
                let [pt, pr, _, pl] = content_insets(s, b.padding);
                let inner_w = (w - pl - pr).max(0.0);
                let line = run.base.line_height;
                let top = if run.wrap { pt } else { ((h - line) / 2.0).max(0.0) };
                Some(Box::new(Leaf::Field([pl, top, inner_w, line], Text::new(run, styled, [inner_w, line], None))))
            }
            _ => None,
        };
        Self::Group(Group {
            radii, clips, fill: own_fill(s, b.padding).map(color),
            border, sides: split, shadows, layers, transform: (!s.transforms().is_empty()).then(|| BoxTransform::new(b.rect, s)), leaf,
            hidden: false,
        })
    }
}
