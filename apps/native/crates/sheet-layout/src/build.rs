//! Styled tree → Taffy tree → laid-out boxes in page coordinates.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use sheet_css::cascade::{Source, StyledTree};
use sheet_css::length::Length;
use sheet_css::paint::{FilterOp, Transform};
use sheet_css::style::{ComputedStyle, Display, Overflow, Position, TextAlign};
use taffy::prelude::*;
use taffy::style::{AlignContent, AlignItems};

use crate::style_map::{Outer, fixed_shift, map};
use crate::text::{RunBuilder, TextRun};
use crate::tree::Tree;

/// What layout asks of the platform: how big text and images are.
pub trait Host {
    /// `(width, height)` of `run` wrapped at `max_width` (`None`: no wrapping; `Some(0.0)`:
    /// the widest unbreakable piece).
    fn measure_text(&mut self, run: &TextRun, max_width: Option<f32>) -> (f32, f32);
    /// The run's text with line breaks where `text-wrap: balance` puts them, if it wraps at `width`.
    fn balance_text(&mut self, _run: &TextRun, _width: f32) -> Option<String> {
        None
    }
    /// How tall the first `lines` lines of a run `height` tall are, wrapped at `max_width`.
    fn limit_height(&mut self, run: &TextRun, _max_width: Option<f32>, lines: u32, height: f32) -> f32 {
        height.min(lines as f32 * run.base.line_height)
    }
    /// How many lines `run` takes, wrapped at `width` along them.
    fn line_count(&mut self, run: &TextRun, width: f32) -> u32 {
        (self.measure_text(run, Some(width)).1 / run.base.line_height.max(1.0)).round().max(1.0) as u32
    }
    fn image_size(&mut self, src: &str) -> Option<(f32, f32)>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Box,
    Text(Box<TextRun>),
    /// An inline `<svg>`, drawn from its subtree by the painter.
    Svg,
    Image { src: String },
    /// A form control's value or placeholder.
    Field(Box<TextRun>),
}

#[derive(Clone, Debug)]
pub struct LaidBox {
    /// The styled node whose style paints this box (an anonymous box borrows its parent's).
    pub styled: usize,
    pub anonymous: bool,
    /// True when this box or an unclipped descendant is an overflow-visible SVG leaf whose
    /// geometry can extend outside its viewBox.
    pub unclipped_svg: bool,
    pub content: Content,
    /// Border box `[x, y, w, h]` in page coordinates, with relative offsets applied.
    pub rect: [f32; 4],
    /// Conservative subtree AABB `[min_x, min_y, max_x, max_y]` in parent-local coordinates
    /// (after this box's own transform) for O(depth) hit-testing.
    pub hit_bounds: [f32; 4],
    /// Conservative subtree paint AABB `[min_x, min_y, max_x, max_y]` in parent-local
    /// coordinates (including shadows, blur, unclipped children, device chrome, and this
    /// box's transform) for universal viewport culling.
    pub paint_bounds: [f32; 4],
    /// The border box as it was before its edges were put on whole points, in page coordinates,
    /// with relative offsets applied.
    pub unrounded: [f32; 4],
    /// The padding on each side: top, right, bottom, left. Percentages are resolved.
    pub padding: [f32; 4],
    /// The margins, in the same order. What an `auto` one came to is included.
    pub margin: [f32; 4],
    /// The resolved `[column_gap, row_gap]` used by layout against this container's definite inner size.
    pub gap: [f32; 2],
    /// Dimensions inside the resolved padding, borders, and scrollbars.
    pub content_size: (f32, f32),
    pub children: Vec<usize>,
}

impl LaidBox {
    /// Whether everything in this box paints within its own rectangle. Rune checks a cold
    /// cache against that rectangle, and on an open page it can be offscreen while a child
    /// thousands of points away is in view.
    pub fn paints_inside(&self) -> bool {
        let [x, y, w, h] = self.rect;
        let [left, top, right, bottom] = self.paint_bounds;
        !self.unclipped_svg && left >= x && top >= y && right <= x + w && bottom <= y + h
    }
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub boxes: Vec<Arc<LaidBox>>,
    /// The box of each document node that produced one.
    pub by_node: Arc<HashMap<String, usize>>,
    /// The page's laid-out size: at least the page box, grown to fit content.
    pub size: (f32, f32),
    /// The page box passed into layout, before content grew it to `size`. Percentages on the page
    /// are of `size`.
    pub page_size: (f32, f32),
}

enum Ctx {
    Text(usize),
    Replaced { w: f32, h: f32 },
}

struct Meta {
    styled: usize,
    anonymous: bool,
    content: Content,
}

struct Builder<'a> {
    st: &'a StyledTree,
    tree: Tree<Ctx>,
    runs: Vec<TextRun>,
    meta: Vec<Meta>,
    /// The texts and rows of each block whose line limit they share.
    limits: Vec<(Vec<NodeId>, u32)>,
    host: &'a mut dyn Host,
}

fn num_attr(attrs: &sheet_model::Props, k: &str) -> Option<f32> {
    attrs.get(k).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0)
}

fn view_box(attrs: &sheet_model::Props) -> Option<(f32, f32)> {
    let vb = attrs.get("viewBox").or_else(|| attrs.get("viewbox"))?;
    let n: Vec<f32> = vb.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.parse().ok()).collect();
    if n.len() == 4 && n[2] > 0.0 && n[3] > 0.0 { Some((n[2], n[3])) } else { None }
}

impl<'a> Builder<'a> {
    // Tree::add returns consecutive IDs, including for anonymous boxes.
    fn push_meta(&mut self, id: NodeId, meta: Meta) {
        debug_assert_eq!(usize::from(id), self.meta.len());
        self.meta.push(meta);
    }

    fn style(&self, i: usize) -> &'a ComputedStyle {
        &self.st.nodes[i].style
    }

    /// Children with `display: contents` spliced in and `display: none` dropped.
    fn flat_children(&self, i: usize) -> Cow<'a, [usize]> {
        let raw = &self.st.nodes[i].children;
        let needs_filter = raw.iter().any(|&c| {
            matches!(
                (&self.st.nodes[c].source, self.style(c).display),
                (Source::Element { .. }, Display::None | Display::Contents)
            )
        });
        if !needs_filter {
            return Cow::Borrowed(raw.as_slice());
        }
        let mut out = Vec::with_capacity(raw.len());
        for &c in raw {
            let s = self.style(c);
            match (&self.st.nodes[c].source, s.display) {
                (Source::Element { .. }, Display::None) => {}
                (Source::Element { .. }, Display::Contents) => out.extend_from_slice(&self.flat_children(c)),
                _ => out.push(c),
            }
        }
        Cow::Owned(out)
    }

    fn is_text(&self, i: usize) -> bool {
        matches!(self.st.nodes[i].source, Source::Text { .. })
    }

    fn tag(&self, i: usize) -> &'a str {
        self.st.nodes[i].tag().unwrap_or("")
    }

    fn out_of_flow(&self, i: usize) -> bool {
        !self.is_text(i) && matches!(self.style(i).position, Position::Absolute | Position::Fixed)
    }

    fn replaced(&self, i: usize) -> bool {
        matches!(self.tag(i), "img" | "svg" | "input" | "textarea" | "select" | "canvas" | "video" | "iframe" | "hr")
    }

    /// Text, or an inline element whose whole subtree is text and other such elements.
    fn flat_inline(&self, i: usize) -> bool {
        if self.is_text(i) {
            return true;
        }
        if self.tag(i) == "br" {
            return true;
        }
        let s = self.style(i);
        s.display == Display::Inline && !self.replaced(i) && !self.out_of_flow(i) && self.flat_children(i).iter().all(|&c| self.flat_inline(c))
    }

    fn inline_level(&self, i: usize) -> bool {
        self.is_text(i) || (!self.out_of_flow(i) && (self.style(i).display.is_inline_level() || self.tag(i) == "br"))
    }

    fn push_inline(&self, b: &mut RunBuilder, i: usize) {
        match &self.st.nodes[i].source {
            Source::Text { text, .. } => {
                let parent = self.st.nodes[i].parent.unwrap_or(0);
                let owner = self.st.nodes[parent].node_id();
                b.push(text, self.style(parent), owner);
            }
            Source::Element { .. } if self.tag(i) == "br" => b.line_break(),
            Source::Element { .. } => {
                let start = b.open_box();
                let style = self.style(i);
                let closer = b.open_bidi(style.unicode_bidi, style.direction);
                for &c in self.flat_children(i).iter() {
                    self.push_inline(b, c);
                }
                b.close_bidi(closer);
                if let Some(boxed) = crate::text::InlineBox::from_style(self.style(i)) {
                    b.close_box(start, boxed, self.st.nodes[i].node_id());
                }
            }
            Source::Scope => {}
        }
    }

    fn text_leaf(&mut self, owner: usize, run: TextRun) -> Option<NodeId> {
        if run.is_blank() {
            return None;
        }
        self.text_leaf_kept(owner, run)
    }

    /// A text leaf even when blank: an empty paragraph still takes its line.
    fn text_leaf_kept(&mut self, owner: usize, run: TextRun) -> Option<NodeId> {
        let idx = self.runs.len();
        self.runs.push(run.clone());
        let mut style = Style { display: taffy::style::Display::Block, ..Style::default() };
        if run.is_vertical() {
            // Its lines run down the box, so they wrap at the box's height.
            style.size.height = Dimension::percent(1.0);
        }
        let id = self.tree.add(style, Some(Ctx::Text(idx)), Vec::new());
        if run.boxes.iter().any(|b| b.pad_left.fixed().is_none() || b.pad_right.fixed().is_none()) {
            self.tree.takes_percentages(id);
        }
        self.push_meta(id, Meta { styled: owner, anonymous: true, content: Content::Text(Box::new(run)) });
        Some(id)
    }

    /// One inline run inside block flow: a paragraph, or a wrapping row when atomics sit in it.
    fn flush_run(&mut self, container: usize, items: &mut Vec<usize>, out: &mut Vec<NodeId>) {
        if items.is_empty() {
            return;
        }
        let taken = std::mem::take(items);
        let cs = self.style(container);
        if taken.iter().all(|&i| self.flat_inline(i)) {
            let mut b = RunBuilder::new(cs);
            for &i in &taken {
                self.push_inline(&mut b, i);
            }
            let run = b.finish();
            if cs.unicode_bidi == sheet_css::style::UnicodeBidi::Plaintext && run.text.contains('\n') && !run.is_blank() {
                // Each paragraph takes its own direction: one block-level line box each.
                for part in run.paragraphs() {
                    if let Some(id) = self.text_leaf_kept(container, part) {
                        out.push(id);
                    }
                }
            } else if let Some(id) = self.text_leaf(container, run) {
                out.push(id);
            }
            return;
        }
        // Atomic inlines among text: a wrapping row aligned as the text would be.
        let mut kids = Vec::new();
        let mut group: Vec<usize> = Vec::new();
        let flush_group = |this: &mut Self, group: &mut Vec<usize>, kids: &mut Vec<NodeId>| {
            if group.is_empty() {
                return;
            }
            let mut b = RunBuilder::new(cs);
            for &i in group.iter() {
                this.push_inline(&mut b, i);
            }
            group.clear();
            let mut run = b.finish();
            run.wrap = false;
            if let Some(id) = this.text_leaf(container, run) {
                kids.push(id);
            }
        };
        for &i in &taken {
            if self.flat_inline(i) {
                group.push(i);
            } else {
                flush_group(self, &mut group, &mut kids);
                if let Some(id) = self.element(i, Outer::InlineAtomic, true) {
                    kids.push(id);
                }
            }
        }
        flush_group(self, &mut group, &mut kids);
        if kids.is_empty() {
            return;
        }
        let percent = |i: usize| self.style(i).height.is_size() && self.style(i).height.fixed().is_none();
        let fills = taken.iter().any(|&i| !self.flat_inline(i) && percent(i))
            && self.flat_children(container).iter().all(|&i| self.inline_level(i) || self.out_of_flow(i));
        let justify = match cs.text_align.logical(cs.direction) {
            TextAlign::Center => AlignContent::CENTER,
            TextAlign::End => AlignContent::FLEX_END,
            _ => AlignContent::FLEX_START,
        };
        let style = Style {
            display: taffy::style::Display::Flex,
            direction: if cs.direction.is_rtl() { taffy::style::Direction::Rtl } else { taffy::style::Direction::Ltr },
            flex_wrap: FlexWrap::Wrap,
            align_items: AlignItems::BASELINE,
            justify_content: justify,
            // The row is ours, so a percentage height inside it means the container's. Only when
            // the row is all the container holds: it would push anything below it down.
            size: Size { width: Dimension::auto(), height: if fills { Dimension::percent(1.0) } else { Dimension::auto() } },
            align_content: if fills { AlignContent::FLEX_START } else { AlignContent::NORMAL },
            ..Style::default()
        };
        let id = self.tree.add(style, None, kids);
        self.push_meta(id, Meta { styled: container, anonymous: true, content: Content::Box });
        out.push(id);
    }

    fn children(&mut self, i: usize) -> Vec<NodeId> {
        let kids = self.flat_children(i);
        let s = self.style(i);
        let mut out = Vec::new();
        if s.display.is_flex() || s.display.is_grid() {
            // Flex and grid items lay out and paint in order-modified document order (Flexbox
            // §4.3 and §5.4, Grid §6.4): the lowest `order` first, ties in document order, which
            // a stable sort by `order` gives. The sort also orders the boxes the painter draws.
            let kids: Cow<'a, [usize]> = if kids.iter().all(|&k| self.style(k).order == 0) {
                kids
            } else {
                let mut ordered = kids.into_owned();
                ordered.sort_by_key(|&k| self.style(k).order);
                Cow::Owned(ordered)
            };
            for &k in kids.iter() {
                if self.is_text(k) {
                    let mut b = RunBuilder::new(s);
                    self.push_inline(&mut b, k);
                    if let Some(id) = self.text_leaf(i, b.finish()) {
                        out.push(id);
                    }
                } else if let Some(id) = self.element(k, Outer::Block, true) {
                    out.push(id);
                }
            }
            return out;
        }
        let mut run = Vec::new();
        for &k in kids.iter() {
            if self.inline_level(k) {
                run.push(k);
            } else if self.out_of_flow(k) {
                // Out of flow: it doesn't break the run it sits in.
                if let Some(id) = self.element(k, Outer::Block, false) {
                    out.push(id);
                }
            } else {
                self.flush_run(i, &mut run, &mut out);
                if let Some(id) = self.element(k, Outer::Block, false) {
                    out.push(id);
                }
            }
        }
        self.flush_run(i, &mut run, &mut out);
        if let Some(limit) = s.line_clamp.filter(|&n| n > 0) {
            let parts: Vec<_> = out.iter().copied().filter(|id| self.meta[usize::from(*id)].anonymous).collect();
            // One text alone keeps to the limit as it is measured.
            if parts.len() > 1 || parts.iter().any(|id| matches!(self.meta[usize::from(*id)].content, Content::Box)) {
                self.limits.push((parts, limit));
            }
        }
        out
    }

    fn element(&mut self, i: usize, outer: Outer, in_flex_or_grid: bool) -> Option<NodeId> {
        let node = &self.st.nodes[i];
        let s = &node.style;
        if s.display == Display::None {
            return None;
        }
        let mut style = map(s, outer, in_flex_or_grid, &mut self.tree.lengths);
        if let Some(area) = s.grid.as_ref().and_then(|grid| grid.area.as_deref()) {
            let mut container = node.parent;
            while let Some(parent) = container {
                if self.style(parent).display == Display::Contents {
                    container = self.st.nodes[parent].parent;
                } else {
                    break;
                }
            }
            let bounds = container
                .and_then(|parent| self.st.nodes[parent].style.grid.as_ref())
                .and_then(|grid| grid.area_bounds(area));
            if let Some((r0, c0, r1, c1)) = bounds
                && let Some(grid) = s.grid.as_ref()
            {
                if !grid.row_set.0 {
                    style.grid_row.start = line((r0 + 1) as i16);
                }
                if !grid.row_set.1 {
                    style.grid_row.end = line((r1 + 1) as i16);
                }
                if !grid.column_set.0 {
                    style.grid_column.start = line((c0 + 1) as i16);
                }
                if !grid.column_set.1 {
                    style.grid_column.end = line((c1 + 1) as i16);
                }
            }
        }
        let tag = self.tag(i);
        let attrs = &node.attributes;
        let (id, content) = match tag {
            "svg" | "img" | "canvas" | "video" | "iframe" => {
                let natural = match tag {
                    "img" => attrs.get("src").and_then(|src| self.host.image_size(src)),
                    "svg" => view_box(attrs),
                    _ => None,
                };
                let w = num_attr(attrs, "width").or(natural.map(|n| n.0));
                let h = num_attr(attrs, "height").or(natural.map(|n| n.1));
                let (w, h) = match (w, h, natural) {
                    (Some(w), Some(h), _) => (w, h),
                    (Some(w), None, Some((nw, nh))) if nw > 0.0 => (w, w * nh / nw),
                    (None, Some(h), Some((nw, nh))) if nh > 0.0 => (h * nw / nh, h),
                    (Some(w), None, _) => (w, 150.0),
                    (None, Some(h), _) => (300.0, h),
                    _ => if tag == "img" { (0.0, 0.0) } else { (300.0, 150.0) },
                };
                if style.aspect_ratio.is_none() && w > 0.0 && h > 0.0 {
                    style.aspect_ratio = Some(w / h);
                }
                let content = match tag {
                    "svg" => Content::Svg,
                    "img" => Content::Image { src: attrs.get("src").cloned().unwrap_or_default() },
                    _ => Content::Box,
                };
                (self.tree.add(style, Some(Ctx::Replaced { w, h }), Vec::new()), content)
            }
            "input" | "textarea" | "select" => {
                let mut b = RunBuilder::new(s);
                // A range or toggle's submitted value is not its visible label.
                let field = sheet_model::controls::Input::of(tag, attrs).is_none();
                let value = attrs.get("value").filter(|v| field && !v.is_empty()).cloned();
                let placeholder = attrs.get("placeholder").filter(|_| field).cloned();
                let mut run = match (value, placeholder) {
                    (Some(v), _) => {
                        if attrs.get("type").is_some_and(|kind| kind == "password") {
                            b.push(&"•".repeat(v.chars().count()), s, None);
                        } else {
                            b.push(&v, s, None);
                        }
                        b.finish()
                    }
                    (None, Some(p)) => {
                        let mut ps = (**s).clone();
                        ps.color = s.color.with_alpha(s.color.a * 0.5);
                        b.push(&p, &ps, None);
                        b.finish()
                    }
                    (None, None) => b.finish(),
                };
                run.wrap = tag == "textarea";
                if style.size.width.is_auto() && !in_flex_or_grid {
                    let room = Length::room([Length::px(150.0), s.padding.left.clone(), s.padding.right.clone()]);
                    style.size.width = self.tree.lengths.natural_width(room);
                }
                let idx = self.runs.len();
                self.runs.push(run.clone());
                (self.tree.add(style, Some(Ctx::Text(idx)), Vec::new()), Content::Field(Box::new(run)))
            }
            "hr" => {
                (self.tree.add(style, None, Vec::new()), Content::Box)
            }
            _ => {
                let kids = self.children(i);
                (self.tree.add(style, None, kids), Content::Box)
            }
        };
        self.push_meta(id, Meta { styled: i, anonymous: false, content });
        Some(id)
    }
}

fn relative_offset(s: &ComputedStyle) -> (f32, f32) {
    if s.position != Position::Relative {
        return (0.0, 0.0);
    }
    (fixed_shift(&s.inset.left, &s.inset.right).unwrap_or(0.0), fixed_shift(&s.inset.top, &s.inset.bottom).unwrap_or(0.0))
}

/// Lays out `styled` (built for one page) in a page box of `page` points.
pub fn layout(styled: &StyledTree, page: (f32, f32), host: &mut dyn Host) -> Layout {
    let cap = styled.nodes.len();
    let mut b = Builder { st: styled, tree: Tree::with_capacity(cap), runs: Vec::new(), meta: Vec::with_capacity(cap), limits: Vec::new(), host };
    let kids = b.children(0);
    let root_style = Style {
        display: taffy::style::Display::Block,
        // Frames on the page are placed in the page as it is laid out, grown to its content.
        position: taffy::style::Position::Relative,
        size: Size { width: Dimension::length(page.0), height: Dimension::auto() },
        min_size: Size { width: LengthPercentageAuto::auto(), height: LengthPercentageAuto::length(page.1) },
        ..Style::default()
    };
    let root = b.tree.add(root_style, None, kids);
    b.push_meta(root, Meta { styled: 0, anonymous: false, content: Content::Box });

    let avail = Size { width: AvailableSpace::Definite(page.0), height: AvailableSpace::Definite(page.1) };
    let mut runs = std::mem::take(&mut b.runs);
    let host = &mut *b.host;
    let run_layout = |tree: &mut Tree<Ctx>, runs: &mut [TextRun], host: &mut dyn Host| {
        tree.compute(root, avail, &mut |ctx, known, space, around| {
                if let Size { width: Some(w), height: Some(h) } = known {
                    return Size { width: w, height: h };
                }
                match ctx {
                    Some(Ctx::Text(i)) => {
                        let run = &mut runs[*i];
                        run.block_width = if run.is_vertical() { around.height } else { around.width }.unwrap_or(0.0);
                        if run.is_vertical() {
                            let max = known.height.or(match space.height {
                                AvailableSpace::Definite(h) => Some(h.max(0.0)),
                                _ => None,
                            }).filter(|_| run.wrap);
                            let (length, mut depth) = host.measure_text(run, max);
                            if let Some(lines) = run.line_clamp.filter(|&n| run.wrap && n > 0) {
                                depth = host.limit_height(run, max, lines, depth);
                            }
                            return Size { width: known.width.unwrap_or(depth), height: known.height.unwrap_or(length) };
                        }
                        let max = if !run.wrap {
                            None
                        } else if let Some(w) = known.width {
                            Some(w)
                        } else {
                            match space.width {
                                AvailableSpace::Definite(w) => Some(w.max(0.0)),
                                AvailableSpace::MinContent => Some(0.0),
                                AvailableSpace::MaxContent => None,
                            }
                        };
                        let (w, mut h) = host.measure_text(run, max);
                        if let Some(lines) = run.line_clamp.filter(|&n| run.wrap && n > 0) {
                            h = host.limit_height(run, max, lines, h);
                        }
                        Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) }
                    }
                    Some(Ctx::Replaced { w, h }) => {
                        let ratio = if *h > 0.0 { *w / *h } else { 1.0 };
                        match (known.width, known.height) {
                            (Some(kw), None) => Size { width: kw, height: kw / ratio.max(1e-6) },
                            (None, Some(kh)) => Size { width: kh * ratio, height: kh },
                            _ => Size { width: *w, height: *h },
                        }
                    }
                    None => Size::ZERO,
                }
        });
    };
    run_layout(&mut b.tree, &mut runs, host);

    // A line limit counts every line of its block, wherever they come from. How many there are
    // is known only now.
    let limits = std::mem::take(&mut b.limits);
    for (parts, limit) in &limits {
        spend_lines(&mut b.tree, &mut b.meta, &mut runs, styled, host, parts, *limit);
    }
    if !limits.is_empty() {
        run_layout(&mut b.tree, &mut runs, host);
    }
    drop(runs);
    drop(limits);

    let mut boxes = Vec::with_capacity(cap);
    for (i, meta) in b.meta.iter_mut().enumerate() {
        let Content::Text(run) = &mut meta.content else { continue };
        let id = NodeId::from(i);
        run.block_width = block_width(&b.tree, id, run);
        if run.wrap && run.detail.as_deref().is_some_and(|d| d.balance) {
            let l = b.tree.rounded(id);
            let width = if run.is_vertical() { l.size.height } else { l.size.width };
            if let Some(text) = b.host.balance_text(run, width) {
                run.text = text;
            }
        }
    }
    collect(&b.tree, &mut b.meta, styled, root, (0.0, 0.0), (0.0, 0.0), (false, false), (0.0, 0.0), &mut boxes);
    // Free Taffy's scratch tree before allocating the shared boxes. On a
    // large page the two trees can overlap by hundreds of megabytes.
    drop(b);
    // Free-positioned boards often map one-for-one to styles. Share that
    // index until text runs, hidden boxes, or a reorder break the match.
    let by_node = if boxes.len() == styled.nodes.len()
        && boxes.iter().enumerate().all(|(i, b)| b.styled == i && !b.anonymous)
    {
        styled.by_id.clone()
    } else {
        let mut index = HashMap::with_capacity(boxes.len());
        for (i, b) in boxes.iter().enumerate() {
            if !b.anonymous && let Some(id) = styled.nodes[b.styled].node_id() {
                index.insert(id.to_owned(), i);
            }
        }
        Arc::new(index)
    };
    let size = boxes.first().map_or(page, |first| (first.rect[2], first.rect[3]));
    compute_bounds(&mut boxes, styled);
    Layout {
        boxes: boxes.into_iter().map(Arc::new).collect(),
        by_node,
        size,
        page_size: page,
    }
}

/// How much room the block around text `id` came out with along its lines.
fn block_width(tree: &Tree<Ctx>, id: NodeId, run: &TextRun) -> f32 {
    tree.around(id).map_or(0.0, |room| if run.is_vertical() { room.height } else { room.width })
}

/// Shares `limit` lines among the texts and rows of one block, and drops what is past it.
fn spend_lines(tree: &mut Tree<Ctx>, meta: &mut [Meta], runs: &mut [TextRun], styled: &StyledTree, host: &mut dyn Host, parts: &[NodeId], limit: u32) {
    let mut left = limit;
    for &part in parts {
        if left == 0 {
            tree.detach(part);
            continue;
        }
        if let Some(&Ctx::Text(i)) = tree.context(part) {
            let size = tree.rounded(part).size;
            runs[i].block_width = block_width(tree, part, &runs[i]);
            let lines = host.line_count(&runs[i], if runs[i].is_vertical() { size.height } else { size.width });
            runs[i].line_clamp = Some(left);
            if let Content::Text(run) = &mut meta[usize::from(part)].content {
                run.line_clamp = Some(left);
            }
            tree.changed(part);
            left -= lines.min(left);
            continue;
        }
        let rtl = styled.nodes[meta[usize::from(part)].styled].style.direction.is_rtl();
        let mut last: Option<(f32, f32)> = None;
        let mut lines = 1;
        for kid in tree.children(part).to_vec() {
            let (x, w) = (tree.rounded(kid).location.x, tree.rounded(kid).size.width);
            // A row goes on along its line, and goes back to start the next one.
            if last.is_some_and(|(at, width)| if rtl { x + w > at + 0.5 } else { x < at + width - 0.5 }) {
                lines += 1;
            }
            last = Some((x, w));
            if lines > left {
                tree.detach(kid);
            }
        }
        left -= lines.min(left);
    }
}

fn union_aabb(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn transform_aabb(rect: [f32; 4], aabb: [f32; 4], transforms: &[Transform], origin: &[Length; 2]) -> [f32; 4] {
    let [rx, ry, rw, rh] = rect;
    let mut m = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
    for t in transforms {
        let n = match *t {
            Transform::Translate(ref tx, ref ty) => [1.0, 0.0, 0.0, 1.0, tx.resolve(rw).unwrap_or(0.0), ty.resolve(rh).unwrap_or(0.0)],
            Transform::Scale(sx, sy) => [sx, 0.0, 0.0, sy, 0.0, 0.0],
            Transform::Rotate(r) => {
                let (sin, cos) = r.sin_cos();
                [cos, sin, -sin, cos, 0.0, 0.0]
            }
            Transform::Skew(ax, ay) => [1.0, ay.tan(), ax.tan(), 1.0, 0.0, 0.0],
            Transform::Matrix(matrix) => matrix,
        };
        m = [
            m[0] * n[0] + m[2] * n[1],
            m[1] * n[0] + m[3] * n[1],
            m[0] * n[2] + m[2] * n[3],
            m[1] * n[2] + m[3] * n[3],
            m[0] * n[4] + m[2] * n[5] + m[4],
            m[1] * n[4] + m[3] * n[5] + m[5],
        ];
    }
    if !m.iter().all(|v| v.is_finite()) {
        return aabb;
    }
    let px = rx + origin[0].resolve(rw).unwrap_or(rw * 0.5);
    let py = ry + origin[1].resolve(rh).unwrap_or(rh * 0.5);
    let proj = |[x, y]: [f32; 2]| {
        let (dx, dy) = (x - px, y - py);
        [px + m[0] * dx + m[2] * dy + m[4], py + m[1] * dx + m[3] * dy + m[5]]
    };
    let [p0, p1, p2, p3] = [
        proj([aabb[0], aabb[1]]),
        proj([aabb[2], aabb[1]]),
        proj([aabb[0], aabb[3]]),
        proj([aabb[2], aabb[3]]),
    ];
    [
        p0[0].min(p1[0]).min(p2[0]).min(p3[0]),
        p0[1].min(p1[1]).min(p2[1]).min(p3[1]),
        p0[0].max(p1[0]).max(p2[0]).max(p3[0]),
        p0[1].max(p1[1]).max(p2[1]).max(p3[1]),
    ]
}

fn box_bounds(
    i: usize,
    b: &LaidBox,
    st: &StyledTree,
    child_bounds: impl Fn(usize) -> ([f32; 4], [f32; 4], bool),
) -> ([f32; 4], [f32; 4], bool) {
    let [x, y, w, h] = b.rect;
    let own = [x, y, x + w.max(0.0), y + h.max(0.0)];
    let node = &st.nodes[b.styled];
    let s = &node.style;
    let clips = !b.anonymous
        && (s.overflow_x != Overflow::Visible || s.overflow_y != Overflow::Visible);
    let mut hit = own;
    let mut paint = own;
    let mut unclipped_svg = !b.anonymous && !clips && matches!(b.content, Content::Svg);
    if !clips {
        if let Content::Field(run) = &b.content {
            let [pt, pr, _, pl] = b.padding;
            let (pl, pt, pr) = (pl + s.border.left.used_width(), pt + s.border.top.used_width(), pr + s.border.right.used_width());
            let inner_w = (w - pl - pr).max(0.0);
            let line = run.base.line_height;
            let top = if run.wrap { pt } else { ((h - line) / 2.0).max(0.0) };
            paint = union_aabb(paint, [x + pl, y + top, x + pl + inner_w, y + top + line]);
        }
        for &c in &b.children {
            let (ch, cp, csvg) = child_bounds(c);
            hit = union_aabb(hit, ch);
            paint = union_aabb(paint, cp);
            unclipped_svg |= csvg;
        }
    }
    if !b.anonymous
        && let Some(device) = node
            .attributes
            .get(sheet_model::frames::DEVICE_ATTRIBUTE)
            .and_then(|id| sheet_model::frames::DeviceFrame::by_id(id))
    {
        let [side, top, bottom] = device.outsets(w.into(), h.into()).map(|v| v as f32 + 64.);
        paint = union_aabb(paint, [own[0] - side, own[1] - top, own[2] + side, own[3] + bottom]);
    }
    if let Some(fx) = s.effects.as_deref() {
        if !b.anonymous {
            for sh in &fx.shadows {
                if !sh.inset {
                    let outset = sh.blur.max(0.0) * 3.0 + sh.spread.max(0.0);
                    paint = union_aabb(paint, [
                        own[0] + sh.x - outset,
                        own[1] + sh.y - outset,
                        own[2] + sh.x + outset,
                        own[3] + sh.y + outset,
                    ]);
                }
            }
            let ring = fx.outline.used_width() + fx.outline_offset;
            if fx.outline.used_width() > 0.0 && ring > 0.0 {
                paint = union_aabb(paint, [own[0] - ring, own[1] - ring, own[2] + ring, own[3] + ring]);
            }
            for op in &fx.filter {
                let grown = |by: f32, [x, y]: [f32; 2]| [paint[0] + x - by, paint[1] + y - by, paint[2] + x + by, paint[3] + y + by];
                paint = match op {
                    FilterOp::Blur(blur) => grown(blur * 3.0, [0.0; 2]),
                    FilterOp::DropShadow(sh) => union_aabb(paint, grown(sh.blur * 3.0, [sh.x, sh.y])),
                    FilterOp::Color(_) => paint,
                };
            }
            if i != 0 && !fx.transforms.is_empty() {
                hit = transform_aabb(b.rect, hit, &fx.transforms, &fx.transform_origin);
                paint = transform_aabb(b.rect, paint, &fx.transforms, &fx.transform_origin);
            }
        } else {
            for sh in &fx.text_shadows {
                let outset = sh.blur.max(0.0) * 3.0;
                paint = union_aabb(paint, [
                    own[0] + sh.x - outset,
                    own[1] + sh.y - outset,
                    own[2] + sh.x + outset,
                    own[3] + sh.y + outset,
                ]);
            }
        }
    }
    (hit, paint, unclipped_svg)
}

fn compute_bounds(boxes: &mut [LaidBox], st: &StyledTree) {
    // Preorder guarantees children have indices > parent.
    for i in (0..boxes.len()).rev() {
        let (hit, paint, unclipped_svg) = box_bounds(i, &boxes[i], st, |c| {
            (boxes[c].hit_bounds, boxes[c].paint_bounds, boxes[c].unclipped_svg)
        });
        boxes[i].hit_bounds = hit;
        boxes[i].paint_bounds = paint;
        boxes[i].unclipped_svg = unclipped_svg;
    }
}

impl Layout {
    /// Recomputes every box's subtree bounds after styles that only paint (shadows, filters,
    /// transforms) or scroll offsets changed; boxes whose bounds hold stay shared.
    pub fn recompute_bounds(&mut self, st: &StyledTree) {
        let n = self.boxes.len();
        let mut fresh = vec![([0.0f32; 4], [0.0f32; 4], false); n];
        for i in (0..n).rev() {
            fresh[i] = box_bounds(i, &self.boxes[i], st, |c| fresh[c]);
        }
        for (b, (hit, paint, unclipped_svg)) in self.boxes.iter_mut().zip(fresh) {
            if b.hit_bounds != hit || b.paint_bounds != paint || b.unclipped_svg != unclipped_svg {
                let b = Arc::make_mut(b);
                b.hit_bounds = hit;
                b.paint_bounds = paint;
                b.unclipped_svg = unclipped_svg;
            }
        }
    }

    /// Updates box `i` after its children changed.
    pub fn recompute_box_bounds(&mut self, i: usize, st: &StyledTree) {
        let (hit, paint, unclipped_svg) = box_bounds(i, &self.boxes[i], st, |c| {
            (self.boxes[c].hit_bounds, self.boxes[c].paint_bounds, self.boxes[c].unclipped_svg)
        });
        let b = Arc::make_mut(&mut self.boxes[i]);
        b.hit_bounds = hit;
        b.paint_bounds = paint;
        b.unclipped_svg = unclipped_svg;
    }

    /// Updates root box 0's conservative subtree bounds after a single top-level root is spliced.
    pub fn recompute_root_bounds(&mut self) {
        let Some(root) = self.boxes.first() else { return };
        let [x, y, w, h] = root.rect;
        let mut hit = [x, y, x + w.max(0.0), y + h.max(0.0)];
        let mut paint = hit;
        let mut unclipped_svg = false;
        for &c in &root.children {
            let child = &self.boxes[c];
            hit = union_aabb(hit, child.hit_bounds);
            paint = union_aabb(paint, child.paint_bounds);
            unclipped_svg |= child.unclipped_svg;
        }
        let root_mut = Arc::make_mut(&mut self.boxes[0]);
        root_mut.hit_bounds = hit;
        root_mut.paint_bounds = paint;
        root_mut.unclipped_svg = unclipped_svg;
    }
}

fn collect(
    tree: &Tree<Ctx>,
    meta: &mut [Meta],
    st: &StyledTree,
    id: NodeId,
    origin: (f32, f32),
    exact_origin: (f32, f32),
    parent_exact: (bool, bool),
    parent_delta: (f32, f32),
    boxes: &mut Vec<LaidBox>,
) -> Option<usize> {
    let m = meta.get_mut(usize::from(id))?;
    let style = &st.nodes[m.styled].style;
    let positioned = !m.anonymous && matches!(style.position, Position::Absolute | Position::Fixed);
    let exact = tree.unrounded(id);
    let rounded = tree.rounded(id);
    let (dx, dy) = if m.anonymous { (0.0, 0.0) } else { relative_offset(style) };
    // A whole-point snap can erase a hairline or make measured text wrap. Keep
    // direct pixel geometry while preserving the grid for boards and margin pins.
    let text = matches!(m.content, Content::Text(_));
    let board = style.position == Position::Absolute && st.nodes[m.styled].parent == Some(0);
    let inset = &style.inset;
    let margin = &style.margin;
    let mismatched_x = exact.size.width != rounded.size.width
        || exact.padding.left != rounded.padding.left
        || exact.padding.right != rounded.padding.right
        || exact.border.left != rounded.border.left
        || exact.border.right != rounded.border.right;
    let mismatched_y = exact.size.height != rounded.size.height
        || exact.padding.top != rounded.padding.top
        || exact.padding.bottom != rounded.padding.bottom
        || exact.border.top != rounded.border.top
        || exact.border.bottom != rounded.border.bottom;
    let axis = |size: &Length, start: &Length, end: &Length, before: &Length, after: &Length, parent_exact: bool, parent_delta: f32, mismatched: bool| {
        let direct = positioned && before.fixed() == Some(0.0) && after.fixed() == Some(0.0);
        let stretched = size.is_auto() && start.fixed().is_some() && end.fixed().is_some();
        let fixed = size.fixed().is_some() || stretched;
        let exact_extent = text || parent_exact || (direct && !board && fixed);
        let trailing = direct && !board && start.is_auto() && end.fixed().is_some() && exact_extent;
        let exact_offset = text || parent_exact || (direct && !board && if start.is_auto() {
            trailing
        } else {
            start.fixed().is_some()
        });
        let offset = if exact_offset { exact } else { rounded };
        let extent = if exact_extent { exact } else { rounded };
        // Keep exact trailing/stretched children aligned when their containing box was rounded.
        let offset_adjust = if !parent_exact && trailing { parent_delta } else { 0.0 };
        let extent_adjust = if !parent_exact && direct && !board && stretched { parent_delta } else { 0.0 };
        let child_exact = exact_extent && extent_adjust == 0.0 && (parent_exact || mismatched);
        (offset, extent, offset_adjust, extent_adjust, child_exact)
    };
    let (left, horizontal, offset_adjust_x, extent_adjust_x, child_exact_x) = axis(&style.width, &inset.left, &inset.right, &margin.left, &margin.right, parent_exact.0, parent_delta.0, mismatched_x);
    let (top, vertical, offset_adjust_y, extent_adjust_y, child_exact_y) = axis(&style.height, &inset.top, &inset.bottom, &margin.top, &margin.bottom, parent_exact.1, parent_delta.1, mismatched_y);
    let x = origin.0 + left.location.x + offset_adjust_x + dx;
    let y = origin.1 + top.location.y + offset_adjust_y + dy;
    let w = (horizontal.size.width + extent_adjust_x).max(0.0);
    let h = (vertical.size.height + extent_adjust_y).max(0.0);
    let child_delta_x = (w - horizontal.border.right) - (exact.size.width - exact.border.right);
    let child_delta_y = (h - vertical.border.bottom) - (exact.size.height - exact.border.bottom);
    let index = boxes.len();
    let content_size = (
        (w - horizontal.padding.left - horizontal.padding.right - horizontal.border.left - horizontal.border.right - horizontal.scrollbar_size.width).max(0.0),
        (h - vertical.padding.top - vertical.padding.bottom - vertical.border.top - vertical.border.bottom - vertical.scrollbar_size.height).max(0.0),
    );
    let [padding, margin] = [exact.padding, exact.margin].map(|sides| [sides.top, sides.right, sides.bottom, sides.left]);
    let gap = tree.gap(id);
    let ex = exact_origin.0 + exact.location.x + dx;
    let ey = exact_origin.1 + exact.location.y + dy;
    let unrounded = [ex, ey, exact.size.width, exact.size.height];
    let rect = [x, y, w, h];
    let own = [x, y, x + w.max(0.0), y + h.max(0.0)];
    let content = std::mem::replace(&mut m.content, Content::Box);
    boxes.push(LaidBox { unrounded, padding, margin, gap, content_size, styled: m.styled, anonymous: m.anonymous, unclipped_svg: false, content, rect, hit_bounds: own, paint_bounds: own, children: Vec::new() });
    let kids = tree.children(id);
    let mut child_indices = Vec::with_capacity(kids.len());
    for &k in kids {
        if let Some(c) = collect(tree, meta, st, k, (x, y), (ex, ey), (child_exact_x, child_exact_y), (child_delta_x, child_delta_y), boxes) {
            child_indices.push(c);
        }
    }
    boxes[index].children = child_indices;
    Some(index)
}
