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

use crate::style_map::{CalcField, Outer, fix_calc, is_vertical, map};
use crate::text::{RunBuilder, TextRun};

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
    /// The padding on each side: top, right, bottom, left. Percentages are resolved.
    pub padding: [f32; 4],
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
    /// The page-box containing-block size passed into layout before content growth.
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
    taffy: TaffyTree<Ctx>,
    runs: Vec<TextRun>,
    meta: HashMap<NodeId, Meta>,
    calcs: Vec<(NodeId, CalcField, f32, f32)>,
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
        let id = self.taffy.new_leaf_with_context(style, Ctx::Text(idx)).ok()?;
        self.meta.insert(id, Meta { styled: owner, anonymous: true, content: Content::Text(Box::new(run)) });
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
        let percent = |i: usize| matches!(self.style(i).height, sheet_css::Length::Calc { pct, .. } if pct != 0.0);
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
        if let Ok(id) = self.taffy.new_with_children(style, &kids) {
            self.meta.insert(id, Meta { styled: container, anonymous: true, content: Content::Box });
            out.push(id);
        }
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
            let parts: Vec<_> = out.iter().copied().filter(|id| self.meta.get(id).is_some_and(|m| m.anonymous)).collect();
            // One text alone keeps to the limit as it is measured.
            if parts.len() > 1 || parts.iter().any(|id| self.meta.get(id).is_some_and(|m| matches!(m.content, Content::Box))) {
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
        let mut mapped = map(s, outer, in_flex_or_grid);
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
                if mapped.style.aspect_ratio.is_none() && w > 0.0 && h > 0.0 {
                    mapped.style.aspect_ratio = Some(w / h);
                }
                let content = match tag {
                    "svg" => Content::Svg,
                    "img" => Content::Image { src: attrs.get("src").cloned().unwrap_or_default() },
                    _ => Content::Box,
                };
                (self.taffy.new_leaf_with_context(mapped.style, Ctx::Replaced { w, h }).ok()?, content)
            }
            "input" | "textarea" | "select" => {
                let mut b = RunBuilder::new(s);
                let value = attrs.get("value").cloned().filter(|v| !v.is_empty());
                let placeholder = attrs.get("placeholder").cloned();
                let mut run = match (value, placeholder) {
                    (Some(v), _) => {
                        b.push(&v, s, None);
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
                if mapped.style.size.width.is_auto() && !in_flex_or_grid {
                    mapped.style.size.width = Dimension::length(150.0 + s.padding.left.fixed().unwrap_or(0.0) + s.padding.right.fixed().unwrap_or(0.0));
                }
                let idx = self.runs.len();
                self.runs.push(run.clone());
                (self.taffy.new_leaf_with_context(mapped.style, Ctx::Text(idx)).ok()?, Content::Field(Box::new(run)))
            }
            "hr" => {
                (self.taffy.new_leaf(mapped.style).ok()?, Content::Box)
            }
            _ => {
                let kids = self.children(i);
                (self.taffy.new_with_children(mapped.style, &kids).ok()?, Content::Box)
            }
        };
        for (f, px, pct) in mapped.calcs {
            self.calcs.push((id, f, px, pct));
        }
        self.meta.insert(id, Meta { styled: i, anonymous: false, content });
        Some(id)
    }
}

fn relative_offset(s: &ComputedStyle) -> (f32, f32) {
    if s.position != Position::Relative {
        return (0.0, 0.0);
    }
    let fixed = |l: Length| l.fixed();
    let dx = fixed(s.inset.left).or_else(|| fixed(s.inset.right).map(|r| -r)).unwrap_or(0.0);
    let dy = fixed(s.inset.top).or_else(|| fixed(s.inset.bottom).map(|b| -b)).unwrap_or(0.0);
    (dx, dy)
}

/// Lays out `styled` (built for one page) in a page box of `page` points.
pub fn layout(styled: &StyledTree, page: (f32, f32), host: &mut dyn Host) -> Layout {
    let cap = styled.nodes.len();
    let mut b = Builder { st: styled, taffy: TaffyTree::with_capacity(cap), runs: Vec::new(), meta: HashMap::with_capacity(cap), calcs: Vec::new(), limits: Vec::new(), host };
    let kids = b.children(0);
    let root_style = Style {
        display: taffy::style::Display::Block,
        size: Size { width: Dimension::length(page.0), height: Dimension::auto() },
        min_size: Size { width: LengthPercentageAuto::auto(), height: LengthPercentageAuto::length(page.1) },
        ..Style::default()
    };
    let Ok(root) = b.taffy.new_with_children(root_style, &kids) else {
        return Layout { boxes: Vec::new(), by_node: Arc::default(), size: page, page_size: page };
    };
    b.meta.insert(root, Meta { styled: 0, anonymous: false, content: Content::Box });

    let avail = Size { width: AvailableSpace::Definite(page.0), height: AvailableSpace::Definite(page.1) };
    let mut runs = std::mem::take(&mut b.runs);
    let host = &mut *b.host;
    let run_layout = |taffy: &mut TaffyTree<Ctx>, runs: &[TextRun], host: &mut dyn Host| {
        let _ = taffy.compute_layout_with_measure(root, avail, |inputs, _id, ctx, style| {
            taffy::compute_leaf_layout(inputs, style, |_, _| 0.0, |known, space| {
                if let Size { width: Some(w), height: Some(h) } = known {
                    return Size { width: w, height: h };
                }
                match ctx {
                    Some(Ctx::Text(i)) => {
                        let run = &runs[*i];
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
            })
        });
    };
    run_layout(&mut b.taffy, &runs, host);

    // Pass two: calc() sums against what pass one measured for each parent.
    if !b.calcs.is_empty() {
        let calcs = std::mem::take(&mut b.calcs);
        for (id, field, px, pct) in calcs {
            let Some(parent) = b.taffy.parent(id) else { continue };
            let Ok(pl) = b.taffy.layout(parent) else { continue };
            let content_w = pl.size.width - pl.padding.left - pl.padding.right - pl.border.left - pl.border.right;
            let content_h = pl.size.height - pl.padding.top - pl.padding.bottom - pl.border.top - pl.border.bottom;
            let reference = if is_vertical(field) { content_h } else { content_w };
            let Ok(mut style) = b.taffy.style(id).cloned() else { continue };
            fix_calc(&mut style, field, px + pct / 100.0 * reference.max(0.0));
            let _ = b.taffy.set_style(id, style);
        }
        run_layout(&mut b.taffy, &runs, host);
    }

    // A line limit counts every line of its block, wherever they come from. How many there are
    // is known only now.
    let limits = std::mem::take(&mut b.limits);
    for (parts, limit) in &limits {
        spend_lines(&mut b.taffy, &mut b.meta, &mut runs, styled, host, parts, *limit);
    }
    if !limits.is_empty() {
        run_layout(&mut b.taffy, &runs, host);
    }

    let mut boxes = Vec::with_capacity(cap);
    let mut by_node = HashMap::with_capacity(cap);
    for (id, meta) in &mut b.meta {
        if let Content::Text(run) = &mut meta.content
            && run.wrap && run.detail.as_deref().is_some_and(|d| d.balance)
            && let Ok(l) = b.taffy.layout(*id)
        {
            let width = if run.is_vertical() { l.size.height } else { l.size.width };
            if let Some(text) = b.host.balance_text(run, width) {
                run.text = text;
            }
        }
    }
    collect(&b.taffy, &mut b.meta, styled, root, (0.0, 0.0), &mut boxes, &mut by_node);
    let size = boxes.first().map_or(page, |first| (first.rect[2], first.rect[3]));
    compute_bounds(&mut boxes, styled);
    Layout {
        boxes: boxes.into_iter().map(Arc::new).collect(),
        by_node: Arc::new(by_node),
        size,
        page_size: page,
    }
}

/// Shares `limit` lines among the texts and rows of one block, and drops what is past it.
fn spend_lines(taffy: &mut TaffyTree<Ctx>, meta: &mut HashMap<NodeId, Meta>, runs: &mut [TextRun], styled: &StyledTree, host: &mut dyn Host, parts: &[NodeId], limit: u32) {
    let mut left = limit;
    let drop_node = |taffy: &mut TaffyTree<Ctx>, id: NodeId| {
        if let Some(parent) = taffy.parent(id) {
            let _ = taffy.remove_child(parent, id);
        }
    };
    for &part in parts {
        if left == 0 {
            drop_node(taffy, part);
            continue;
        }
        if let Some(&Ctx::Text(i)) = taffy.get_node_context(part) {
            let Ok(size) = taffy.layout(part).map(|l| l.size) else { continue };
            let lines = host.line_count(&runs[i], if runs[i].is_vertical() { size.height } else { size.width });
            runs[i].line_clamp = Some(left);
            if let Some(Meta { content: Content::Text(run), .. }) = meta.get_mut(&part) {
                run.line_clamp = Some(left);
            }
            let _ = taffy.mark_dirty(part);
            left -= lines.min(left);
            continue;
        }
        let rtl = meta.get(&part).is_some_and(|m| styled.nodes[m.styled].style.direction.is_rtl());
        let mut last: Option<(f32, f32)> = None;
        let mut lines = 1;
        for kid in taffy.children(part).unwrap_or_default() {
            let Ok((x, w)) = taffy.layout(kid).map(|l| (l.location.x, l.size.width)) else { continue };
            // A row goes on along its line, and goes back to start the next one.
            if last.is_some_and(|(at, width)| if rtl { x + w > at + 0.5 } else { x < at + width - 0.5 }) {
                lines += 1;
            }
            last = Some((x, w));
            if lines > left {
                drop_node(taffy, kid);
            }
        }
        left -= lines.min(left);
    }
}

fn union_aabb(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn transform_aabb(rect: [f32; 4], aabb: [f32; 4], transforms: &[Transform], origin: [Length; 2]) -> [f32; 4] {
    let [rx, ry, rw, rh] = rect;
    let mut m = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
    for t in transforms {
        let n = match *t {
            Transform::Translate(tx, ty) => [1.0, 0.0, 0.0, 1.0, tx.resolve(rw).unwrap_or(0.0), ty.resolve(rh).unwrap_or(0.0)],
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
        let pad = (device.outset * device.scale(w.into(), h.into())) as f32 + 64.0;
        paint = union_aabb(paint, [own[0] - pad, own[1] - pad, own[2] + pad, own[3] + pad]);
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
                hit = transform_aabb(b.rect, hit, &fx.transforms, fx.transform_origin);
                paint = transform_aabb(b.rect, paint, &fx.transforms, fx.transform_origin);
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
    taffy: &TaffyTree<Ctx>,
    meta: &mut HashMap<NodeId, Meta>,
    st: &StyledTree,
    id: NodeId,
    origin: (f32, f32),
    boxes: &mut Vec<LaidBox>,
    by_node: &mut HashMap<String, usize>,
) -> Option<usize> {
    let m = meta.remove(&id)?;
    // Rounding both edges of a flex item can lose almost a pixel. Reflowing at that
    // width would wrap a label whose measured max-content width fitted on one line.
    let l = if matches!(m.content, Content::Text(_)) { taffy.unrounded_layout(id) } else { taffy.layout(id).ok()? };
    let (dx, dy) = if m.anonymous { (0.0, 0.0) } else { relative_offset(&st.nodes[m.styled].style) };
    let x = origin.0 + l.location.x + dx;
    let y = origin.1 + l.location.y + dy;
    let index = boxes.len();
    if !m.anonymous
        && let Some(node) = st.nodes[m.styled].node_id()
    {
        by_node.insert(node.to_owned(), index);
    }
    let content_size = (
        (l.size.width - l.padding.left - l.padding.right - l.border.left - l.border.right - l.scrollbar_size.width).max(0.0),
        (l.size.height - l.padding.top - l.padding.bottom - l.border.top - l.border.bottom - l.scrollbar_size.height).max(0.0),
    );
    // Borders are drawn at the width they are authored with, and so is the padding inside them.
    let padding = taffy.unrounded_layout(id).padding;
    let padding = [padding.top, padding.right, padding.bottom, padding.left];
    let rect = [x, y, l.size.width, l.size.height];
    let own = [x, y, x + l.size.width.max(0.0), y + l.size.height.max(0.0)];
    boxes.push(LaidBox { padding, content_size, styled: m.styled, anonymous: m.anonymous, unclipped_svg: false, content: m.content, rect, hit_bounds: own, paint_bounds: own, children: Vec::new() });
    let kids: Vec<NodeId> = taffy.children(id).unwrap_or_default();
    let mut child_indices = Vec::with_capacity(kids.len());
    for k in kids {
        if let Some(c) = collect(taffy, meta, st, k, (x, y), boxes, by_node) {
            child_indices.push(c);
        }
    }
    boxes[index].children = child_indices;
    Some(index)
}
