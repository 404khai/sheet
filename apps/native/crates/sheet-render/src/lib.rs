//! Drawing a design: the cascade and layout of a page, its boxes painted as Rune elements, and
//! offscreen captures of those elements as PNG, JPG, or WebP for screenshots and exports.

#![forbid(unsafe_code)]

pub mod annotations;
pub mod capture;
mod comparison;
pub mod css_geom;
pub mod device;
pub mod fonts;
pub mod form;
pub mod glass;
mod image_issues;
pub mod images;
pub mod outline;
pub mod paint;
mod path;
pub mod restyle;
pub mod text_host;
pub mod three;
#[cfg(not(target_arch = "wasm32"))]
pub mod workers;
#[cfg(target_arch = "wasm32")]
#[path = "workers_web.rs"]
pub mod workers;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use sheet_css::{Env, StyledTree};
use sheet_layout::Layout;
use sheet_model::{Document, Node, PageId};

pub use capture::{CaptureError, CaptureOptions, Captured, ImageFormat, capture, thumbnail};
pub mod vector;
pub use images::{AssetSource, Images, asset_ids_in};
pub use paint::{DisplayLists, Media, MediaFrame, NoMedia, Paint, Skip, SvgPaintKind, content_bounds, icon_el, icon_el_in, shape_d, svg_paints};
pub use sheet_shaders::Frames;
pub use restyle::{paint_only, restyle_paint_only};
pub use text_host::{RuneHost, color};

/// The layer panel and the read-only browser viewer use the same Glyphwork masters.
pub fn layer_glyph(node: &Node, depth: usize) -> &'static str {
    match node {
        Node::Text(_) => "type",
        Node::Element(e) if e.attributes.contains_key(sheet_model::three::ATTRIBUTE) => "shapes",
        Node::Element(e) => match e.tag.as_str() {
            "svg" | "path" | "rect" | "circle" => "shapes",
            "img" => "image",
            "a" => "link",
            "span" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "label" | "strong" | "em" => "type",
            "button" => "toggle",
            _ if depth == 0 => "hash",
            _ => "app-window",
        },
    }
}

/// The styled tree and layout of everything drawn on `page`; images size from `images`.
pub fn lay_out(doc: &Document, page: &PageId, images: &Images) -> (StyledTree, Layout) {
    lay_out_in(doc, page, page_box(doc, page), images)
}

/// [`lay_out`] in a viewport of `size`, as a capture at a chosen width lays Page 1 out.
pub fn lay_out_in(doc: &Document, page: &PageId, size: (f32, f32), images: &Images) -> (StyledTree, Layout) {
    lay_out_roots(doc, &doc.visible_root_ids(page), size, images)
}

/// Lay out an independent set of roots at the original viewport. Callers must
/// rule out flow and cross-root selector dependencies before taking a subset.
pub fn lay_out_roots(doc: &Document, roots: &[String], size: (f32, f32), images: &Images) -> (StyledTree, Layout) {
    let (styled, layout, _) = prepare(doc, roots, size, images, Recording::Skip);
    (styled, layout)
}

pub fn lay_out_recorded(doc: &Document, page: &PageId, images: &Images) -> (StyledTree, Layout, DisplayLists) {
    lay_out_visible(doc, page, images, None)
}

pub fn lay_out_visible(doc: &Document, page: &PageId, images: &Images, bounds: Option<[f32; 4]>) -> (StyledTree, Layout, DisplayLists) {
    prepare(doc, &doc.visible_root_ids(page), page_box(doc, page), images, Recording::Paint(bounds))
}

enum Recording {
    Skip,
    Paint(Option<[f32; 4]>),
}

fn prepare(doc: &Document, roots: &[String], size: (f32, f32), images: &Images, record: Recording) -> (StyledTree, Layout, DisplayLists) {
    fonts::register();
    if let Some(merged) = lay_out_roots_parallel(doc, roots, size, images, record) {
        return merged;
    }
    let natural = |src: &str| images.get(src).map(|(_, s)| s);
    let mut host = RuneHost { images: &natural };
    let (styled, layout) = style_and_lay_out(doc, roots, size, &mut host, Default::default());
    (styled, layout, DisplayLists::default())
}

/// A page as frames that style and lay out alone: Page 1's roots, or the
/// children of an added page's node.
struct Split<'a> {
    page: Option<&'a [String]>,
    frames: &'a [String],
}

impl<'a> Split<'a> {
    fn new(doc: &'a Document, index: &'a sheet_model::Index, roots: &'a [String]) -> Option<Self> {
        let split = match roots {
            [page] if doc.is_page_node(page) => Self { page: Some(roots), frames: index.children(page) },
            _ => Self { page: None, frames: roots },
        };
        let placed = |id: &String| doc.element(id).is_some_and(|e| {
            e.styles.get("position").is_some_and(|p| {
                let p = p.trim();
                p.eq_ignore_ascii_case("absolute") || p.eq_ignore_ascii_case("fixed")
            })
        });
        (split.frames.len() >= 2 && split.frames.iter().all(placed)).then_some(split)
    }

    fn style(&self, doc: &Document, chunk: &[String], env: Env, sheets: &sheet_css::cascade::Sheets, sizes: &sheet_css::ContainerSizes) -> StyledTree {
        let (roots, only) = self.page.map_or((chunk, None), |page| (page, Some(chunk)));
        StyledTree::build_part(doc, roots, only, env, sheets, sizes)
    }

    /// The nodes every part has before its frames: the scope, and an added page's own.
    fn shared(&self) -> usize {
        1 + usize::from(self.page.is_some())
    }

    /// Whether every frame in a part is placed by its own insets, in document order.
    fn alone(&self, st: &StyledTree) -> bool {
        st.nodes.get(self.shared() - 1).is_some_and(|n| n.children.iter().all(|&top| {
            let style = &st.nodes[top].style;
            style.order == 0 && anchored_root(style)
        }))
    }

    /// Whether a part starts with the boxes every part shares. A page that is
    /// `display: contents` has none.
    fn boxed(&self, layout: &Layout) -> bool {
        layout.boxes.get(..self.shared()).is_some_and(|boxes| {
            boxes.iter().enumerate().all(|(i, b)| b.styled == i && (i == 0 || !b.anonymous))
        })
    }
}

/// Concatenates styled trees (and their layouts) of disjoint frames in order, renumbering
/// indices as one page's tree. Every part starts with the same `shared` nodes and boxes.
fn merge_parts(parts: Vec<(StyledTree, Option<Layout>)>, shared: usize, size: (f32, f32)) -> (StyledTree, Option<Layout>) {
    let total_styled: usize = shared + parts.iter().map(|(st, _)| st.nodes.len() - shared).sum::<usize>();
    let total_boxes: usize = shared + parts.iter().map(|(_, lay)| lay.as_ref().map_or(0, |l| l.boxes.len() - shared)).sum::<usize>();
    let with_layout = parts.first().is_some_and(|(_, l)| l.is_some());
    let last = shared - 1;
    let shared_index = with_layout && parts.iter().all(|(st, lay)| lay.as_ref().is_some_and(|lay| {
        st.nodes.len() == lay.boxes.len() && Arc::ptr_eq(&st.by_id, &lay.by_node)
    }));
    let mut styled_nodes = Vec::with_capacity(total_styled);
    let mut styled_by_id = HashMap::with_capacity(total_styled);
    let mut styled_children = Vec::new();
    let mut lay_boxes = Vec::with_capacity(total_boxes);
    let mut lay_by_node = HashMap::with_capacity(if shared_index { 0 } else { total_boxes });
    let mut box_children = Vec::new();
    let container_queries = parts.iter().any(|(st, _)| st.container_queries);
    styled_nodes.extend_from_slice(&parts[0].0.nodes[..shared]);
    if let Some(l) = &parts[0].1 {
        lay_boxes.extend_from_slice(&l.boxes[..shared]);
    }
    for (mut st, lay) in parts {
        let s_off = styled_nodes.len() - shared;
        // Consume the layout first so a shared map has a single owner
        // when we move its keys into the merged style index.
        if let Some(mut lay) = lay {
            let b_off = lay_boxes.len() - shared;
            box_children.extend(lay.boxes[last].children.iter().map(|&c| c + b_off));
            if !shared_index {
                lay_by_node.extend(Arc::unwrap_or_clone(lay.by_node).into_iter().map(|(id, i)| (id, if i < shared { i } else { i + b_off })));
            }
            for mut item in lay.boxes.drain(shared..) {
                if s_off != 0 || b_off != 0 {
                    let b = Arc::make_mut(&mut item);
                    b.styled += s_off;
                    for c in &mut b.children {
                        *c += b_off;
                    }
                }
                lay_boxes.push(item);
            }
        }
        styled_children.extend(st.nodes[last].children.iter().map(|&c| c + s_off));
        styled_by_id.extend(Arc::unwrap_or_clone(st.by_id).into_iter().map(|(id, i)| (id, if i < shared { i } else { i + s_off })));
        for mut node in st.nodes.drain(shared..) {
            if s_off != 0 {
                let n = Arc::make_mut(&mut node);
                if let Some(p) = n.parent.as_mut().filter(|p| **p >= shared) {
                    *p += s_off;
                }
                for c in &mut n.children {
                    *c += s_off;
                }
            }
            styled_nodes.push(node);
        }
    }
    Arc::make_mut(&mut styled_nodes[last]).children = styled_children;
    let styled = StyledTree { nodes: styled_nodes, by_id: Arc::new(styled_by_id), container_queries, sibling_selectors: false };
    let layout = with_layout.then(|| {
        Arc::make_mut(&mut lay_boxes[last]).children = box_children;
        let by_node = if shared_index { styled.by_id.clone() } else { Arc::new(lay_by_node) };
        let mut layout = Layout { boxes: lay_boxes, by_node, size, page_size: size };
        if last != 0 {
            layout.recompute_box_bounds(last, &styled);
        }
        layout.recompute_root_bounds();
        layout
    });
    (styled, layout)
}

/// Whether nothing in a styled page depends on what stands beside it: no container queries
/// or sibling selectors, and every top-level box placed by its own insets.
fn independent_part(st: &StyledTree) -> bool {
    !st.container_queries && !st.sibling_selectors && st.nodes[0].children.iter().all(|&top| anchored_root(&st.nodes[top].style))
}

const PARALLEL_NODES: usize = 400;

/// The page's rules, when none of them reads what stands beside one of `split`'s frames.
fn independent_sheets(doc: &Document, split: &Split<'_>, viewport: (f32, f32)) -> Option<Arc<sheet_css::cascade::Sheets>> {
    if doc.nodes.len() < PARALLEL_NODES || !workers::can_split_frames() {
        return None;
    }
    let sheets = sheet_css::cascade::Sheets::compile_cached(doc, viewport);
    if sheets.uses_siblings() && split.frames.iter().any(|id| doc.element(id).is_some_and(|e| sheets.reads_siblings_of(e))) {
        return None;
    }
    Some(sheets)
}

fn lay_out_roots_parallel(
    doc: &Document, roots: &[String], size: (f32, f32), images: &Images, record: Recording,
) -> Option<(StyledTree, Layout, DisplayLists)> {
    let index = doc.index();
    let split = Split::new(doc, &index, roots)?;
    let sheets = independent_sheets(doc, &split, size)?;
    let shared = split.shared();
    let parts = workers::layout_frames(doc, split.frames, |chunk| {
        let env = Env { viewport: size };
        let first = split.style(doc, chunk, env, &sheets, &Default::default());
        if !split.alone(&first) {
            return None;
        }
        let needs_network = std::cell::Cell::new(false);
        let ((styled, layout), observed) = Images::observe(|| {
            let natural = |src: &str| {
                if images.fetches_inline(src) {
                    needs_network.set(true);
                    return None;
                }
                images.get(src).map(|(_, s)| s)
            };
            let mut host = RuneHost { images: &natural };
            settle_containers(first, size, &mut host, |sizes| split.style(doc, chunk, env, &sheets, sizes))
        });
        if needs_network.get() || layout.size != size || !split.boxed(&layout) || !split.alone(&styled) {
            return None;
        }
        let lists = match record {
            Recording::Paint(bounds) if shared == 1 => DisplayLists::record(doc, &styled, &layout, &layout.boxes[0].children, bounds),
            _ => DisplayLists::default(),
        };
        Some((styled, layout, lists, observed))
    })?;
    let mut lists = DisplayLists::default();
    let mut offset = 0;
    let mut observations = (false, false, false);
    let mut trees = Vec::with_capacity(parts.len());
    for part in parts {
        let (styled, layout, commands, (awaited, failed, external)) = part?;
        lists.append(commands, offset);
        offset += layout.boxes.len() - shared;
        observations.0 |= awaited;
        observations.1 |= failed;
        observations.2 |= external;
        trees.push((styled, Some(layout)));
    }
    let (styled, layout) = merge_parts(trees, shared, size);
    let layout = layout?;
    lists.bind(doc, &styled, &layout);
    Images::note_observations(observations);
    Some((styled, layout, lists))
}

pub fn style_page(doc: &Document, roots: &[String], viewport: (f32, f32)) -> StyledTree {
    let env = Env { viewport };
    let index = doc.index();
    if let Some(split) = Split::new(doc, &index, roots)
        && let Some(sheets) = independent_sheets(doc, &split, viewport).filter(|s| !s.uses_containers())
        && let Some(parts) = workers::layout_frames(doc, split.frames, |chunk| split.style(doc, chunk, env, &sheets, &Default::default()))
        && parts.iter().all(|st| split.alone(st))
    {
        return merge_parts(parts.into_iter().map(|st| (st, None)).collect(), split.shared(), viewport).0;
    }
    StyledTree::build_live(doc, roots, env, &Default::default(), Default::default())
}

pub fn style_with_containers(doc: &Document, roots: &[String], viewport: (f32, f32), images: &dyn Fn(&str) -> Option<(f32, f32)>) -> StyledTree {
    fonts::register();
    style_and_lay_out(doc, roots, viewport, &mut RuneHost { images }, Default::default()).0
}

/// Resolve container queries against the same content boxes that layout produced.
pub fn container_sizes(styled: &StyledTree, layout: &Layout) -> sheet_css::ContainerSizes {
    styled.container_sizes(|id| {
        let b = layout.boxes.get(*layout.by_node.get(id)?)?;
        Some(b.content_size)
    })
}

pub fn lay_out_live_in(doc: &Document, page: &PageId, viewport: (f32, f32), images: &Images, state: sheet_css::cascade::DynamicState<'_>) -> (StyledTree, Layout) {
    let natural = |src: &str| images.get(src).map(|(_, s)| s);
    let mut host = RuneHost { images: &natural };
    style_and_lay_out_in(doc, &doc.visible_root_ids(page), page_box(doc, page), viewport, &mut host, state)
}

fn style_and_lay_out(doc: &Document, roots: &[String], size: (f32, f32), host: &mut dyn sheet_layout::Host, state: sheet_css::cascade::DynamicState<'_>) -> (StyledTree, Layout) {
    style_and_lay_out_in(doc, roots, size, size, host, state)
}

fn style_and_lay_out_in(doc: &Document, roots: &[String], size: (f32, f32), viewport: (f32, f32), host: &mut dyn sheet_layout::Host, state: sheet_css::cascade::DynamicState<'_>) -> (StyledTree, Layout) {
    let env = Env { viewport };
    let styled = StyledTree::build_live(doc, roots, env, &Default::default(), state);
    settle_containers(styled, size, host, |sizes| StyledTree::build_live(doc, roots, env, sizes, state))
}

/// Lays out `styled`, styling again until container queries agree with the layout they produce.
fn settle_containers(mut styled: StyledTree, size: (f32, f32), host: &mut dyn sheet_layout::Host, style: impl Fn(&sheet_css::ContainerSizes) -> StyledTree) -> (StyledTree, Layout) {
    let mut layout = sheet_layout::layout(&styled, size, host);
    if styled.container_queries {
        let mut sizes = sheet_css::ContainerSizes::new();
        // An ancestor rule can resize a nested query container. Stop once measurements
        // agree, and cap the work for cyclic or unusually deep author styles.
        for _ in 0..32 {
            let next = container_sizes(&styled, &layout);
            if next == sizes {
                break;
            }
            sizes = next;
            styled = style(&sizes);
            layout = sheet_layout::layout(&styled, size, host);
        }
    }
    (styled, layout)
}

/// Whether a rule looks at what stands beside top-level `root`, now that it has been edited.
fn reads_beside(doc: &Document, page: &PageId, root: &str) -> bool {
    let sheets = sheet_css::cascade::Sheets::compile_cached(doc, page_box(doc, page));
    doc.element(root).is_some_and(|e| sheets.reads_siblings_of(e))
}

/// Isolating an absolute box with both insets auto on either axis would
/// discard its static position, which can depend on preceding siblings.
pub fn anchored_root(s: &sheet_css::ComputedStyle) -> bool {
    use sheet_css::style::Position;
    let set = sheet_css::Length::is_size;
    matches!(s.position, Position::Absolute | Position::Fixed)
        && (set(&s.inset.left) || set(&s.inset.right))
        && (set(&s.inset.top) || set(&s.inset.bottom))
}

/// Lays out again only the top-level box `root` and splices it into `styled`/`layout`, which
/// lay out the same page of an earlier `doc`: a live resize redoes one frame, not the page.
///
/// Only an absolutely placed top-level root is independent of its siblings, so anything else
/// returns `None` and the caller lays the page out in full. The result is compact, in the
/// preorder a full layout has, so indices of other roots move but nothing stale stays: an
/// editor can splice commit after commit. A frame that selectors place among its siblings
/// uses full layout.
pub fn relayout_root(doc: &Document, page: &PageId, images: &Images, styled: &StyledTree, layout: &Layout, root: &str) -> Option<(StyledTree, Layout)> {
    relayout_root_live(doc, page, images, styled, layout, root, page_box(doc, page), Default::default())
}

/// Like [`relayout_root`], but splices in place when `styled` and `layout` are uniquely
/// owned (moves 2..N of a continuous 4-corner resize drag), avoiding O(N) Vec<Arc> clones
/// on large canvases.
pub fn relayout_root_mut(
    doc: &Document,
    page: &PageId,
    images: &Images,
    styled: &mut Arc<StyledTree>,
    layout: &mut Arc<Layout>,
    root: &str,
) -> bool {
    if styled.sibling_selectors || reads_beside(doc, page, root) {
        return false;
    }
    let Some(&old_box) = layout.by_node.get(root) else { return false };
    let Some(page_root) = layout.boxes.first() else { return false };
    if page_root.children.binary_search(&old_box).is_err() {
        return false;
    }
    let Some(&old_styled) = styled.by_id.get(root) else { return false };
    if !anchored_root(&styled.nodes[old_styled].style) {
        return false;
    }
    let size = layout.size;
    let viewport = page_box(doc, page);
    let natural = |src: &str| images.get(src).map(|(_, s)| s);
    let mut host = RuneHost { images: &natural };
    let (mut one_styled, mut one) = style_and_lay_out_in(doc, &[root.to_owned()], size, viewport, &mut host, Default::default());
    let Some(&new_box) = one.by_node.get(root) else { return false };
    let Some(&new_styled) = one_styled.by_id.get(root) else { return false };
    if !anchored_root(&one_styled.nodes[new_styled].style) {
        return false;
    }
    let same_span = |siblings: &[usize], start: usize, len: usize, fresh_len: usize| {
        siblings.binary_search(&start).is_ok_and(|pos| {
            let end = siblings.get(pos + 1).copied().unwrap_or(len);
            end - start == fresh_len - 1
        })
    };
    if new_styled == 1 && new_box == 1 && one.boxes[0].children == [1]
        && same_span(&styled.nodes[0].children, old_styled, styled.nodes.len(), one_styled.nodes.len())
        && same_span(&page_root.children, old_box, layout.boxes.len(), one.boxes.len())
        && styled.nodes[old_styled..].iter().zip(&one_styled.nodes[1..]).all(|(a, b)| a.node_id() == b.node_id())
        && layout.boxes[old_box..].iter().zip(&one.boxes[1..]).all(|(a, b)| {
            a.anonymous == b.anonymous && b.styled > 0 && a.styled == b.styled + old_styled - 1
        })
    {
        let st = Arc::make_mut(styled);
        let lay = Arc::make_mut(layout);
        for (dst, mut node) in st.nodes[old_styled..].iter_mut().zip(one_styled.nodes.drain(1..)) {
            if old_styled != 1 {
                let n = Arc::make_mut(&mut node);
                if let Some(p) = n.parent.as_mut().filter(|p| **p != 0) { *p += old_styled - 1; }
                for child in &mut n.children { *child += old_styled - 1; }
            }
            *dst = node;
        }
        for (dst, mut item) in lay.boxes[old_box..].iter_mut().zip(one.boxes.drain(1..)) {
            let b = Arc::make_mut(&mut item);
            b.styled += old_styled - 1;
            for child in &mut b.children { *child += old_box - 1; }
            *dst = item;
        }
        lay.recompute_root_bounds();
        return true;
    }
    if let Some((st, lay)) = relayout_root_live(doc, page, images, styled, layout, root, viewport, Default::default()) {
        *styled = Arc::new(st);
        *layout = Arc::new(lay);
        true
    } else {
        false
    }
}

pub fn relayout_root_live(doc: &Document, page: &PageId, images: &Images, styled: &StyledTree, layout: &Layout, root: &str, viewport: (f32, f32), state: sheet_css::cascade::DynamicState<'_>) -> Option<(StyledTree, Layout)> {
    if styled.sibling_selectors || reads_beside(doc, page, root) {
        return None;
    }
    let old_box = *layout.by_node.get(root)?;
    let page_root = layout.boxes.first()?;
    if page_root.children.binary_search(&old_box).is_err() {
        return None;
    }
    let old_styled = *styled.by_id.get(root)?;
    if !anchored_root(&styled.nodes[old_styled].style) {
        return None;
    }
    // Use the existing containing block size so an anchored absolute root still
    // splices cleanly even when in-flow siblings expanded the page height.
    let size = layout.size;
    let natural = |src: &str| images.get(src).map(|(_, s)| s);
    let mut host = RuneHost { images: &natural };
    let (mut one_styled, mut one) = style_and_lay_out_in(doc, &[root.to_owned()], size, viewport, &mut host, state);
    let new_box = *one.by_node.get(root)?;
    let new_styled = *one_styled.by_id.get(root)?;
    // An edit can remove an inset or put the root back into normal flow.
    if !anchored_root(&one_styled.nodes[new_styled].style) {
        return None;
    }

    // A resize or text edit usually leaves every id at the same index.
    // Replace just that range. Comparing sizes alone would miss a reorder or a
    // formerly hidden box taking another's place.
    let same_span = |siblings: &[usize], start: usize, len: usize, fresh_len: usize| {
        siblings.binary_search(&start).is_ok_and(|pos| {
            let end = siblings.get(pos + 1).copied().unwrap_or(len);
            end - start == fresh_len - 1
        })
    };
    if new_styled == 1 && new_box == 1 && one.boxes[0].children == [1]
        && same_span(&styled.nodes[0].children, old_styled, styled.nodes.len(), one_styled.nodes.len())
        && same_span(&page_root.children, old_box, layout.boxes.len(), one.boxes.len())
        && styled.nodes[old_styled..].iter().zip(&one_styled.nodes[1..]).all(|(a, b)| a.node_id() == b.node_id())
        && layout.boxes[old_box..].iter().zip(&one.boxes[1..]).all(|(a, b)| {
            a.anonymous == b.anonymous && b.styled > 0 && a.styled == b.styled + old_styled - 1
        })
    {
        let mut st = styled.clone();
        let mut lay = layout.clone();
        for (dst, mut node) in st.nodes[old_styled..].iter_mut().zip(one_styled.nodes.drain(1..)) {
            if old_styled != 1 {
                let n = Arc::make_mut(&mut node);
                if let Some(p) = n.parent.as_mut().filter(|p| **p != 0) { *p += old_styled - 1; }
                for child in &mut n.children { *child += old_styled - 1; }
            }
            *dst = node;
        }
        for (dst, mut item) in lay.boxes[old_box..].iter_mut().zip(one.boxes.drain(1..)) {
            let b = Arc::make_mut(&mut item);
            b.styled += old_styled - 1;
            for child in &mut b.children { *child += old_box - 1; }
            *dst = item;
        }
        lay.recompute_root_bounds();
        return Some((st, lay));
    }

    // Both trees keep preorder, so copying the old ones in order with the new subtree in place
    // of the old one leaves nothing of the old subtree behind: every index stays reachable.
    let mut st = StyledTree {
        nodes: Vec::with_capacity(styled.nodes.len()),
        by_id: Arc::new(HashMap::with_capacity(styled.by_id.len())),
        container_queries: styled.container_queries,
        sibling_selectors: styled.sibling_selectors,
    };
    let (mut old_s, mut new_s) = (vec![usize::MAX; styled.nodes.len()], vec![usize::MAX; one_styled.nodes.len()]);
    old_s[0] = 0;
    new_s[0] = 0;
    let mut from_new_s = vec![false];
    st.nodes.push(styled.nodes[0].clone());
    for &top in &styled.nodes[0].children {
        let (src, start, map, fresh) = if top == old_styled { (&one_styled.nodes, new_styled, &mut new_s, true) } else { (&styled.nodes, top, &mut old_s, false) };
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            map[i] = st.nodes.len();
            st.nodes.push(src[i].clone());
            from_new_s.push(fresh);
            stack.extend(src[i].children.iter().rev());
        }
    }
    // The scope still lists the old root among its children: it now means the new one.
    old_s[old_styled] = new_s[new_styled];
    for (n, &fresh) in st.nodes.iter_mut().zip(&from_new_s) {
        let map = if fresh { &new_s } else { &old_s };
        if n.parent.is_none_or(|p| p == map[p]) && n.children.iter().all(|&c| c == map[c]) {
            continue;
        }
        let n = Arc::make_mut(n);
        n.parent = n.parent.map(|p| map[p]);
        n.children.iter_mut().for_each(|c| *c = map[*c]);
    }
    Arc::make_mut(&mut st.by_id).extend(styled.by_id.iter().filter(|&(_, &i)| old_s[i] != usize::MAX).map(|(id, &i)| (id.clone(), old_s[i])));
    Arc::make_mut(&mut st.by_id).extend(one_styled.by_id.iter().filter(|&(_, &i)| i != 0 && new_s[i] != usize::MAX).map(|(id, &i)| (id.clone(), new_s[i])));

    // Boxes likewise; the page box (0) stays the old one.
    let mut lay = Layout { boxes: Vec::with_capacity(layout.boxes.len()), by_node: Arc::new(HashMap::with_capacity(layout.by_node.len())), size: layout.size, page_size: layout.page_size };
    let (mut old_b, mut new_b) = (vec![usize::MAX; layout.boxes.len()], vec![usize::MAX; one.boxes.len()]);
    old_b[0] = 0;
    new_b[0] = 0;
    let mut from_new_b = vec![false];
    lay.boxes.push(layout.boxes[0].clone());
    for &top in &layout.boxes[0].children {
        let (src, start, map, fresh) = if top == old_box { (&one.boxes, new_box, &mut new_b, true) } else { (&layout.boxes, top, &mut old_b, false) };
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            map[i] = lay.boxes.len();
            lay.boxes.push(src[i].clone());
            from_new_b.push(fresh);
            stack.extend(src[i].children.iter().rev());
        }
    }
    old_b[old_box] = new_b[new_box];
    for (b, &fresh) in lay.boxes.iter_mut().zip(&from_new_b) {
        let (boxes, styles) = if fresh { (&new_b, &new_s) } else { (&old_b, &old_s) };
        if b.styled == styles[b.styled] && b.children.iter().all(|&c| c == boxes[c]) {
            continue;
        }
        let b = Arc::make_mut(b);
        b.styled = styles[b.styled];
        b.children.iter_mut().for_each(|c| *c = boxes[*c]);
    }
    Arc::make_mut(&mut lay.by_node).extend(layout.by_node.iter().filter(|&(_, &j)| old_b[j] != usize::MAX).map(|(id, &j)| (id.clone(), old_b[j])));
    Arc::make_mut(&mut lay.by_node).extend(one.by_node.iter().filter(|&(_, &j)| j != 0 && new_b[j] != usize::MAX).map(|(id, &j)| (id.clone(), new_b[j])));
    lay.recompute_root_bounds();
    Some((st, lay))
}

/// The top-level frames an edit touched, when each is placed by its own insets and so lays
/// out alone; `None` when the edit reaches beyond frames (roots, rules, components) or
/// touches more than half of them, where one parallel layout of the page wins.
pub fn changed_frames(old: &Document, new: &Document, page: &PageId, layout: &Layout) -> Option<Vec<sheet_model::NodeId>> {
    // Of the metadata only the page size lays anything out; `updated_at` moves on every save.
    if old.roots != new.roots
        || old.metadata.layer_states != new.metadata.layer_states
        || old.stylesheet_order != new.stylesheet_order
        || old.metadata.page != new.metadata.page
        || old.components != new.components
        || old.instances != new.instances
        || old.stylesheets != new.stylesheets
    {
        return None;
    }
    let tops = &layout.boxes.first()?.children;
    // Both trees store children in preorder. Changed layers only need
    // root membership, not a second sorted, owned copy of the entire page.
    let roots = std::cell::OnceCell::new();
    let visible = |id: &str| match page {
        Some(page) => id == page && new.is_page_node(id),
        None => new.nodes.contains_key(id) && !new.is_page_node(id) && roots.get_or_init(|| {
            new.roots.iter().map(String::as_str).collect::<HashSet<_>>()
        }).contains(id),
    };
    let top_of = |doc: &Document, id: &str| -> Option<sheet_model::NodeId> {
        let mut at = id;
        loop {
            if layout.by_node.get(at).is_some_and(|b| tops.binary_search(b).is_ok()) {
                return visible(at).then(|| at.to_owned());
            }
            at = doc.nodes.get(at)?.parent_id()?;
        }
    };
    let most = (tops.len() / 2).max(1);
    let mut frames: Vec<sheet_model::NodeId> = Vec::new();
    let mut seen = HashSet::new();
    let mut note = |top: Option<sheet_model::NodeId>| -> Option<()> {
        let top = top?;
        if seen.insert(top.clone()) {
            if frames.len() == most {
                return None;
            }
            frames.push(top);
        }
        Some(())
    };
    for (id, node) in new.nodes.iter() {
        match old.nodes.get(id) {
            Some(before) if std::ptr::eq(before, node) || before == node => {}
            Some(_) => {
                note(top_of(old, id))?;
                note(top_of(new, id))?;
            }
            None => note(top_of(new, id))?,
        }
    }
    if !Arc::ptr_eq(&old.index(), &new.index()) {
        for id in old.nodes.keys().filter(|id| !new.nodes.contains_key(*id)) {
            note(top_of(old, id))?;
        }
    }
    // A frame without an inset on each axis takes its static position from the siblings
    // before it, which a layout of the frame alone doesn't have.
    (!frames.is_empty() && frames.iter().all(|f| placed(old, f) && placed(new, f))).then_some(frames)
}

/// Whether `id` has an inset on both axes in its own styles, so it sits where they say
/// whatever its siblings are. Insets from rules aren't read: such frames lay the page out.
fn placed(doc: &Document, id: &str) -> bool {
    let Some(Node::Element(e)) = doc.nodes.get(id) else { return false };
    let set = |k: &str| e.styles.get(k).is_some_and(|v| !v.trim().is_empty() && v.trim() != "auto");
    set("inset") || ((set("top") || set("bottom")) && (set("left") || set("right")))
}

/// Below this zoom the canvas paints an overview.
pub const DETAIL_ZOOM: f32 = 0.45;

const OVERVIEW_ZOOM: f32 = 1. / 128.;

/// Quantize camera zoom into coarse LOD tiers so `memo` keys only invalidate when
/// crossing a detail threshold, never on every continuous pinch/wheel tick.
pub fn canvas_lod(zoom: f32, visible_roots: usize) -> Option<f32> {
    if zoom >= DETAIL_ZOOM || visible_roots <= 8 {
        None
    } else if zoom >= 0.22 {
        Some(0.25)
    } else if zoom >= 0.11 {
        Some(0.12)
    } else if zoom >= 0.08 {
        // A 14 px heading at this scale is under the 1.5 pt text-hint
        // threshold. Keep large headings and controls, skip those tiny bars.
        Some(0.09)
    } else if zoom >= 0.01 {
        Some(0.06)
    } else {
        Some(OVERVIEW_ZOOM)
    }
}

/// The box a page's roots lay out in: a bounded page's own size, else the document's page box.
pub fn page_box(doc: &Document, page: &PageId) -> (f32, f32) {
    let (w, h) = doc.page_box();
    match page {
        Some(id) => {
            let e = doc.element(id);
            let px = |k: &str| e.and_then(|e| e.styles.get(k)).and_then(|v| v.trim_end_matches("px").parse::<f32>().ok());
            (px("width").unwrap_or(w as f32), px("height").unwrap_or(h as f32))
        }
        None => (w as f32, h as f32),
    }
}

/// The page `id` is drawn on: the page node at the top of its ancestors, or Page 1.
pub fn page_of(doc: &Document, id: &str) -> PageId {
    let mut at = id;
    while let Some(parent) = doc.nodes.get(at).and_then(|n| n.parent_id()) {
        at = parent;
    }
    doc.is_page_node(at).then(|| at.to_owned())
}

#[cfg(test)]
mod tests;
