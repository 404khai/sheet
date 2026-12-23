use std::collections::HashMap;
use std::sync::{Arc, Weak};

use super::*;
use rune::text::{Span, SpanBox, SpanStyle};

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
    pub border: Option<([f32; 4], Color, Option<f32>)>,
    pub shadows: Vec<Shadow>,
    pub layers: Vec<Layer>,
    pub transform: Option<BoxTransform>,
    pub leaf: Option<Box<Leaf>>,
}

pub(super) enum Leaf {
    Svg(Drawn),
    Field([f32; 4], Text),
}

/// An inline SVG's paint: its shapes, the `<text>` lines their author placed, and the drop
/// shadows drawn from the shapes.
pub(super) struct Drawn {
    pub shape: Shape,
    pub labels: Vec<SvgLabel>,
    pub shadows: Vec<(f32, f32, f32, f32, Shape)>,
    /// The `viewBox` the shapes' coordinates span, which stretches them to the element's size.
    pub view_box: [f32; 2],
}

/// One `<text>` line, its coordinates in the SVG's user units like the shapes'.
pub(super) struct SvgLabel {
    pub text: String,
    /// The baseline's start and the top of its line box, in user units.
    pub x: f32,
    pub top: f32,
    /// The width Rune shapes it to, which the line box must hold without wrapping.
    pub width: f32,
    pub size: f32,
    pub family: String,
    pub weight: f32,
    pub italic: bool,
    pub ink: Color,
    /// The transforms between the text's own coordinates and the SVG's.
    pub matrix: [f32; 6],
}

#[derive(Debug)]
pub(crate) enum Layer {
    Linear(f32, Vec<(f32, Color)>, Option<(f32, f32)>, BackgroundRepeat),
    Radial([f32; 2], [f32; 2], Vec<(f32, Color)>, Option<(f32, f32)>, BackgroundRepeat),
    Conic([f32; 2], f32, Vec<(f32, Color)>),
    Image(usize, BackgroundRepeat),
}

pub(super) struct Text {
    pub font: rune::TextStyle,
    pub ink: Color,
    pub spans: Vec<Span>,
    pub styles: Vec<SpanStyle>,
    pub boxes: Vec<(std::ops::Range<usize>, SpanBox)>,
    pub rings: Vec<([f32; 4], [f32; 4], Color, f32)>,
}

impl Text {
    fn new(run: &TextRun, w: f32, tint: Option<Color>) -> Self {
        let mut spans = spans(run);
        if run.underline {
            let mut span = Span::new(0, run.text.len());
            span.underline = Some(color(run.base.color));
            spans.push(span);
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
                (shadow.x, shadow.y, shadow.blur, Text::new(run, w, Some(ink)))
            }).collect();
            return Self::Text(Text::new(run, w, None), shadows);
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
            && s.effects.as_deref().is_none_or(|fx| {
                fx.background_images.is_empty() && fx.transforms.is_empty() && fx.shadows.is_empty()
                    && fx.drop_shadows.is_empty() && fx.text_shadows.is_empty() && fx.brightness == 1.0
                    && fx.filter_blur == 0.0 && fx.backdrop_blur == 0.0
            })
            && widths == [0.0; 4]
            && doc.nodes.get(id).and_then(sheet_model::frames::DeviceFrame::of).is_none()
        {
            return Self::Label(Text::new(run, child.rect[2], None));
        }
        let border = sides.iter().find(|side| side.used_width() > 0.0 && side.color.is_visible()).map(|side| {
            let dash = match side.style {
                BorderStyle::Dashed => Some(side.width.max(1.0) * 3.0),
                BorderStyle::Dotted => Some(side.width.max(1.0)),
                _ => None,
            };
            (widths, color(side.color), dash)
        });
        let mut shadows = Vec::new();
        let mut layers = Vec::new();
        if !b.anonymous && let Some(fx) = s.effects.as_deref() {
            shadows.extend(fx.shadows.iter().map(|sh| Shadow {
                x: sh.x, y: sh.y, blur: sh.blur, spread: sh.spread, color: color(sh.color.resolve(s.color)), inset: sh.inset,
            }));
            layers.extend(fx.background_images.iter().enumerate().rev().flat_map(|(k, img)| {
                background_layer(img, s, w, h, fx.background_size_for(k), fx.background_repeat_for(k), k)
            }));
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
                Some(Box::new(Leaf::Field([pl, top, inner_w, line], Text::new(run, inner_w, None))))
            }
            _ => None,
        };
        Self::Group(Group {
            radii: corners(s, w, h), clips, fill: s.background_color.is_visible().then(|| color(s.background_color)),
            border, shadows, layers, transform: (!s.transforms().is_empty()).then(|| BoxTransform::new(b.rect, s)), leaf,
        })
    }
}
