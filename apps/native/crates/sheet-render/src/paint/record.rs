use std::collections::HashMap;
use std::sync::{Arc, Weak};

use super::*;
use rune::text::{Span, SpanBox, SpanStyle, TextDecoration};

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
        let result = paint.draw(root, parent, live, wrap, Some(&mut frame));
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
    pub radii: [f32; 4],
    pub clips: bool,
    pub fill: Option<Color>,
    pub border: Option<([f32; 4], Color, Option<[f32; 2]>)>,
    /// The border's sides differ, so each is drawn on its own.
    pub sides: bool,
    pub shadows: Vec<Shadow>,
    pub layers: Vec<Layer>,
    pub transform: Option<BoxTransform>,
    pub leaf: Option<Box<Leaf>>,
}

pub(super) enum Leaf {
    Svg(Shape, Vec<(f32, f32, f32, f32, Shape)>),
    /// An SVG drawn whole, over its shadows: offset, opacity, blur and shape.
    Picture(rune::Pixels, Vec<(f32, f32, f32, f32, rune::Pixels)>),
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
}

pub(super) struct Text {
    pub font: rune::TextStyle,
    pub ink: Color,
    pub spans: Vec<Span>,
    pub styles: Vec<SpanStyle>,
    pub boxes: Vec<(std::ops::Range<usize>, SpanBox)>,
    pub rings: Vec<([f32; 4], [f32; 4], Color, f32)>,
    pub lines: Vec<TextDecoration>,
    /// Inline elements whose background fills their letters: each line's part of one, and the
    /// element's node.
    pub fills: Vec<([f32; 4], usize)>,
    /// The whole paragraph's letters are filled by its box's background.
    pub filled: bool,
    /// The text as its line limit cuts it, drawn instead of the whole.
    pub cut: Option<Box<TextRun>>,
}

impl Text {
    /// Opaque letters alone, for a shader to color.
    pub fn plain(run: &TextRun) -> Self {
        let mut spans = spans(run);
        for span in &mut spans {
            (span.color, span.underline) = (None, None);
        }
        Self {
            font: style(run), ink: Color::BLACK, spans, styles: crate::text_host::span_styles(run), boxes: span_boxes(run, false),
            rings: Vec::new(), lines: Vec::new(), fills: Vec::new(), filled: false, cut: None,
        }
    }

    fn new(run: &TextRun, styled: &StyledTree, w: f32, tint: Option<Color>) -> Self {
        let cut = crate::text_host::cut_to_limit(run, w);
        let run = cut.as_ref().unwrap_or(run);
        let mut spans = spans(run);
        let lines = crate::text_host::decorations(run, w, tint);
        if run.underline && lines.is_empty() {
            let mut span = Span::new(0, run.text.len());
            span.underline = Some(color(run.base.color));
            spans.push(span);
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
        Self {
            font: style(run),
            ink: tint.map_or_else(|| color(run.base.color), |tint| tint.alpha(tint.a * run.base.color.a)),
            spans,
            styles: crate::text_host::span_styles(run),
            boxes: span_boxes(run, tint.is_none()),
            rings: if tint.is_none() { crate::text_host::nested_borders(run, w) } else { Vec::new() },
            lines,
            fills: run.spans.iter().filter(|s| s.clip_text && tint.is_none()).filter_map(|s| {
                let node = *styled.by_id.get(s.node.as_deref()?)?;
                Some(crate::text_host::review_text_boxes(run, w, s.start, s.end).into_iter().map(move |rect| (rect, node)))
            }).flatten().collect(),
            filled: false,
            cut: cut.clone().map(Box::new),
        }
    }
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
                (shadow.x, shadow.y, shadow.blur, Text::new(run, styled, w, Some(ink)))
            }).collect();
            let mut text = Text::new(run, styled, w, None);
            text.filled = s.clips_to_text();
            return Self::Text(text, shadows);
        }
        if !b.anonymous && (!s.visible || s.opacity <= 0.001) {
            return Self::Hidden;
        }
        let clips = s.overflow_x != sheet_css::style::Overflow::Visible
            || s.overflow_y != sheet_css::style::Overflow::Visible;
        let sides = [s.border.top, s.border.right, s.border.bottom, s.border.left];
        let widths = sides.map(|side| side.used_width());
        if let [only] = b.children.as_slice()
            && !b.anonymous && matches!(b.content, Content::Box)
            && let child = &layout.boxes[*only]
            && child.anonymous && child.styled == b.styled
            && let Content::Text(run) = &child.content
            && let Some(id) = node.node_id()
            && !clips && s.opacity == 1.0 && !s.background_color.is_visible()
            && s.effects.as_deref().is_none_or(|fx| *fx == EffectsStyle::default())
            && widths == [0.0; 4]
            && doc.nodes.get(id).and_then(sheet_model::frames::DeviceFrame::of).is_none()
        {
            return Self::Label(Text::new(run, styled, child.rect[2], None));
        }
        let split = effect::split_border(&sides);
        let border = sides.iter().find(|side| !split && side.used_width() > 0.0 && side.color.is_visible())
            .map(|side| (widths, color(side.color), effect::dash(side)));
        let mut shadows = Vec::new();
        let mut layers = Vec::new();
        let fills_text = s.clips_to_text();
        if !b.anonymous && let Some(fx) = s.effects.as_deref() {
            shadows.extend(fx.shadows.iter().rev().map(|sh| Shadow {
                x: sh.x, y: sh.y, blur: sh.blur, spread: sh.spread, color: color(sh.color.resolve(s.color)), inset: sh.inset,
            }));
            if !fills_text {
                layers = background_layers(s, w, h, fx);
            }
        }
        let leaf = match &b.content {
            Content::Svg => Some(Box::new(svg(doc, styled, b))),
            Content::Field(run) => {
                let pl = s.padding.left.fixed().unwrap_or(0.0) + widths[3];
                let pt = s.padding.top.fixed().unwrap_or(0.0) + widths[0];
                let pr = s.padding.right.fixed().unwrap_or(0.0) + widths[1];
                let inner_w = (w - pl - pr).max(0.0);
                let line = run.base.line_height;
                let top = if run.wrap { pt } else { ((h - line) / 2.0).max(0.0) };
                Some(Box::new(Leaf::Field([pl, top, inner_w, line], Text::new(run, styled, inner_w, None))))
            }
            _ => None,
        };
        Self::Group(Group {
            radii: corners(s, w, h), clips, fill: own_fill(s).map(color),
            border, sides: split, shadows, layers, transform: (!s.transforms().is_empty()).then(|| BoxTransform::new(b.rect, s)), leaf,
        })
    }
}
