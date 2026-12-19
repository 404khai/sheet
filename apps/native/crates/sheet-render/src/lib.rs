//! Drawing a design: the cascade and layout of a page, its boxes painted as Rune elements, and
//! offscreen captures of those elements as PNG or JPG for screenshots and exports.

#![forbid(unsafe_code)]

pub mod annotations;
pub mod capture;
pub mod fonts;
pub mod images;
pub mod paint;
pub mod restyle;
pub mod text_host;

use std::collections::HashMap;
use std::sync::Arc;

use sheet_css::{Env, StyledTree};
use sheet_layout::Layout;
use sheet_model::{Document, Node, PageId};

pub use capture::{CaptureError, CaptureOptions, Captured, Frames, ImageFormat, capture, thumbnail};
pub mod vector;
pub use images::{AssetSource, Images, asset_ids_in};
pub use paint::{Media, NoMedia, Paint, SvgPaintKind, content_bounds, icon_el, icon_el_in, shape_d, svg_paints};
pub use restyle::{paint_only, restyle_paint_only};
pub use text_host::{RuneHost, color};

/// The layer panel and the read-only browser viewer use the same Glyphwork masters.
pub fn layer_glyph(node: &Node, depth: usize) -> &'static str {
    match node {
        Node::Text(_) => "type",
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
    lay_out_roots(doc, &doc.visible_roots(page), size, images)
}

/// Lay out an independent set of roots at the original viewport. Callers must
/// rule out flow and cross-root selector dependencies before taking a subset.
pub fn lay_out_roots(doc: &Document, roots: &[String], size: (f32, f32), images: &Images) -> (StyledTree, Layout) {
    fonts::register();
    if let Some(merged) = lay_out_roots_parallel(doc, roots, size, images) {
        return merged;
    }
    let natural = |src: &str| images.get(src).map(|(_, s)| s);
    let mut host = RuneHost { images: &natural };
    style_and_lay_out(doc, roots, size, &mut host, Default::default())
}

/// Runs `work` over batches of `roots` on every core, each worker taking the next batch as it
/// finishes one so a few heavy frames don't leave the other cores idle. Results come back in
/// root order. One core, or too little work, runs inline.
fn on_cores<T: Send>(roots: &[String], work: impl Fn(&[String]) -> T + Sync) -> Vec<T> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16);
    // Small batches balance the load across cores even when a page has 2–3 heavy frames.
    let batch = roots.len().div_ceil(cores * 4).max(1);
    let batches: Vec<&[String]> = roots.chunks(batch).collect();
    let workers = cores.min(batches.len());
    if workers < 2 {
        return batches.into_iter().map(&work).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut done: Vec<(usize, T)> = std::thread::scope(|scope| {
        let run = || {
            let mut mine = Vec::new();
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(&chunk) = batches.get(i) else { break };
                mine.push((i, work(chunk)));
            }
            mine
        };
        let helpers: Vec<_> = (1..workers).map(|_| scope.spawn(run)).collect();
        // The calling thread works too instead of waiting.
        let mut all = run();
        for h in helpers {
            match h.join() {
                Ok(part) => all.extend(part),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        all
    });
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, t)| t).collect()
}

/// Whether every root is free-placed in its own styles, so each can be styled and laid out
/// alone: the precondition for splitting a page across cores.
fn independent_roots(doc: &Document, roots: &[String]) -> bool {
    roots.len() >= 2
        && roots.iter().all(|id| {
            doc.element(id).is_some_and(|e| {
                e.styles.get("position").is_some_and(|p| {
                    let p = p.trim();
                    p.eq_ignore_ascii_case("absolute") || p.eq_ignore_ascii_case("fixed")
                })
            })
        })
}

/// Concatenates styled trees (and their layouts) of disjoint root sets in order, renumbering
/// indices as one page's tree.
fn merge_parts(parts: Vec<(StyledTree, Option<Layout>)>, size: (f32, f32)) -> (StyledTree, Option<Layout>) {
    let total_styled: usize = 1 + parts.iter().map(|(st, _)| st.nodes.len().saturating_sub(1)).sum::<usize>();
    let total_boxes: usize = 1 + parts.iter().map(|(_, lay)| lay.as_ref().map_or(0, |l| l.boxes.len().saturating_sub(1))).sum::<usize>();
    let with_layout = parts.first().is_some_and(|(_, l)| l.is_some());
    let mut styled_nodes = Vec::with_capacity(total_styled);
    let mut styled_by_id = HashMap::with_capacity(total_styled);
    let mut root_styled_children = Vec::new();
    let mut lay_boxes = Vec::with_capacity(total_boxes);
    let mut lay_by_node = HashMap::with_capacity(total_boxes);
    let mut root_box_children = Vec::new();
    styled_nodes.push(parts[0].0.nodes[0].clone());
    if let Some(l) = &parts[0].1 {
        lay_boxes.push(l.boxes[0].clone());
    }
    for (mut st, lay) in parts {
        let s_off = styled_nodes.len() - 1;
        root_styled_children.extend(st.nodes[0].children.iter().map(|&c| c + s_off));
        for (idx, mut node) in st.nodes.drain(1..).enumerate() {
            if s_off != 0 {
                let n = Arc::make_mut(&mut node);
                if let Some(p) = n.parent.as_mut().filter(|p| **p != 0) {
                    *p += s_off;
                }
                for c in &mut n.children {
                    *c += s_off;
                }
            }
            if let Some(id) = node.node_id() {
                styled_by_id.insert(id.to_owned(), s_off + 1 + idx);
            }
            styled_nodes.push(node);
        }
        let Some(mut lay) = lay else { continue };
        let b_off = lay_boxes.len() - 1;
        root_box_children.extend(lay.boxes[0].children.iter().map(|&c| c + b_off));
        for (idx, mut item) in lay.boxes.drain(1..).enumerate() {
            if s_off != 0 || b_off != 0 {
                let b = Arc::make_mut(&mut item);
                b.styled += s_off;
                for c in &mut b.children {
                    *c += b_off;
                }
            }
            if !item.anonymous
                && let Some(id) = styled_nodes[item.styled].node_id()
            {
                lay_by_node.insert(id.to_owned(), b_off + 1 + idx);
            }
            lay_boxes.push(item);
        }
    }
    Arc::make_mut(&mut styled_nodes[0]).children = root_styled_children;
    let styled = StyledTree { nodes: styled_nodes, by_id: Arc::new(styled_by_id), container_queries: false, sibling_selectors: false };
    let layout = with_layout.then(|| {
        Arc::make_mut(&mut lay_boxes[0]).children = root_box_children;
        let mut layout = Layout { boxes: lay_boxes, by_node: Arc::new(lay_by_node), size, page_size: size };
        layout.recompute_root_bounds();
        layout
    });
    (styled, layout)
}

/// Whether a part styled alone is independent of the others: no container queries or
/// sibling selectors, and every top-level box placed by its own insets.
fn independent_part(st: &StyledTree) -> bool {
    !st.container_queries && !st.sibling_selectors && st.nodes[0].children.iter().all(|&top| anchored_root(&st.nodes[top].style))
}

/// Parallelizes CSS cascade + Taffy layout across CPU cores when a page's top-level frames
/// are all free-placed (multi-frame canvases of thousands of layers). Falls back to one
/// thread when any root is in normal flow or container queries / sibling selectors couple roots.
fn lay_out_roots_parallel(doc: &Document, roots: &[String], size: (f32, f32), images: &Images) -> Option<(StyledTree, Layout)> {
    if doc.nodes.len() < 400
        || !independent_roots(doc, roots)
        || sheet_css::cascade::Sheets::compile_cached(doc, size).uses_siblings()
    {
        return None;
    }
    // Warm the shared node index once on the calling thread before the workers read it.
    let _ = doc.index();
    let parts = on_cores(roots, |chunk| {
        Images::observe(|| {
            let natural = |src: &str| images.get(src).map(|(_, s)| s);
            let mut host = RuneHost { images: &natural };
            style_and_lay_out(doc, chunk, size, &mut host, Default::default())
        })
    });
    if parts.len() < 2 || !parts.iter().all(|((st, lay), _)| independent_part(st) && lay.size == size) {
        return None;
    }
    let obs = parts.iter().fold((false, false, false), |(a, f, e), (_, (pa, pf, pe))| (a | pa, f | pf, e | pe));
    let (styled, layout) = merge_parts(parts.into_iter().map(|((st, l), _)| (st, Some(l))).collect(), size);
    let layout = layout?;
    Images::note_observations(obs);
    Some((styled, layout))
}

/// The cascade alone of a page, on every core when its frames are independent.
pub fn style_page(doc: &Document, roots: &[String], viewport: (f32, f32)) -> StyledTree {
    let env = Env { viewport };
    let single = || StyledTree::build_live(doc, roots, env, &Default::default(), Default::default());
    if doc.nodes.len() < 400
        || !independent_roots(doc, roots)
        || sheet_css::cascade::Sheets::compile_cached(doc, viewport).uses_siblings()
    {
        return single();
    }
    let _ = doc.index();
    let parts = on_cores(roots, |chunk| StyledTree::build_live(doc, chunk, env, &Default::default(), Default::default()));
    if parts.len() < 2 || !parts.iter().all(independent_part) {
        return single();
    }
    merge_parts(parts.into_iter().map(|st| (st, None)).collect(), viewport).0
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
    style_and_lay_out_in(doc, &doc.visible_roots(page), page_box(doc, page), viewport, &mut host, state)
}

fn style_and_lay_out(doc: &Document, roots: &[String], size: (f32, f32), host: &mut dyn sheet_layout::Host, state: sheet_css::cascade::DynamicState<'_>) -> (StyledTree, Layout) {
    style_and_lay_out_in(doc, roots, size, size, host, state)
}

fn style_and_lay_out_in(doc: &Document, roots: &[String], size: (f32, f32), viewport: (f32, f32), host: &mut dyn sheet_layout::Host, state: sheet_css::cascade::DynamicState<'_>) -> (StyledTree, Layout) {
    let env = Env { viewport };
    let mut styled = StyledTree::build_live(doc, roots, env, &Default::default(), state);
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
            styled = StyledTree::build_live(doc, roots, env, &sizes, state);
            layout = sheet_layout::layout(&styled, size, host);
        }
    }
    (styled, layout)
}

/// Isolating an absolute box with both insets auto on either axis would
/// discard its static position, which can depend on preceding siblings.
pub fn anchored_root(s: &sheet_css::ComputedStyle) -> bool {
    use sheet_css::style::Position;
    let set = |v| matches!(v, sheet_css::Length::Calc { .. });
    matches!(s.position, Position::Absolute | Position::Fixed)
        && (set(s.inset.left) || set(s.inset.right))
        && (set(s.inset.top) || set(s.inset.bottom))
}

fn mixed_vertical_calc(s: &sheet_css::ComputedStyle) -> bool {
    let mixed = |l: sheet_css::Length| matches!(l, sheet_css::Length::Calc { px, pct } if px != 0.0 && pct != 0.0);
    mixed(s.inset.top) || mixed(s.inset.bottom) || mixed(s.height) || mixed(s.min_height) || mixed(s.max_height)
}

/// Lays out again only the top-level box `root` and splices it into `styled`/`layout`, which
/// lay out the same page of an earlier `doc`: a live resize redoes one frame, not the page.
///
/// Only an absolutely placed top-level root is independent of its siblings, so anything else
/// returns `None` and the caller lays the page out in full. The result is compact, in the
/// preorder a full layout has, so indices of other roots move but nothing stale stays: an
/// editor can splice commit after commit. Container queries and selectors that need sibling
/// context use full layout.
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
    if styled.container_queries || styled.sibling_selectors {
        return false;
    }
    let Some(&old_box) = layout.by_node.get(root) else { return false };
    let Some(page_root) = layout.boxes.first() else { return false };
    if !page_root.children.contains(&old_box) {
        return false;
    }
    let Some(&old_styled) = styled.by_id.get(root) else { return false };
    if !anchored_root(&styled.nodes[old_styled].style) {
        return false;
    }
    let size = layout.size;
    let viewport = page_box(doc, page);
    if size != viewport && mixed_vertical_calc(&styled.nodes[old_styled].style) {
        return false;
    }
    let natural = |src: &str| images.get(src).map(|(_, s)| s);
    let mut host = RuneHost { images: &natural };
    let (mut one_styled, mut one) = style_and_lay_out_in(doc, &[root.to_owned()], size, viewport, &mut host, Default::default());
    let Some(&new_box) = one.by_node.get(root) else { return false };
    let Some(&new_styled) = one_styled.by_id.get(root) else { return false };
    if !anchored_root(&one_styled.nodes[new_styled].style)
        || (size != viewport && mixed_vertical_calc(&one_styled.nodes[new_styled].style))
    {
        return false;
    }
    let same_span = |siblings: &[usize], start: usize, len: usize, fresh_len: usize| {
        siblings.iter().position(|&i| i == start).is_some_and(|pos| {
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

pub fn relayout_root_live(doc: &Document, _page: &PageId, images: &Images, styled: &StyledTree, layout: &Layout, root: &str, viewport: (f32, f32), state: sheet_css::cascade::DynamicState<'_>) -> Option<(StyledTree, Layout)> {
    if styled.container_queries || styled.sibling_selectors {
        return None;
    }
    let old_box = *layout.by_node.get(root)?;
    let page_root = layout.boxes.first()?;
    if !page_root.children.contains(&old_box) {
        return None;
    }
    let old_styled = *styled.by_id.get(root)?;
    if !anchored_root(&styled.nodes[old_styled].style) {
        return None;
    }
    // Use the existing containing block size so an anchored absolute root still
    // splices cleanly even when in-flow siblings expanded the page height.
    let size = layout.size;
    let page_size = page_box(doc, _page);
    if size != page_size && mixed_vertical_calc(&styled.nodes[old_styled].style) {
        return None;
    }
    let natural = |src: &str| images.get(src).map(|(_, s)| s);
    let mut host = RuneHost { images: &natural };
    let (mut one_styled, mut one) = style_and_lay_out_in(doc, &[root.to_owned()], size, viewport, &mut host, state);
    let new_box = *one.by_node.get(root)?;
    let new_styled = *one_styled.by_id.get(root)?;
    // An edit can remove an inset or put the root back into normal flow.
    if !anchored_root(&one_styled.nodes[new_styled].style)
        || (size != page_size && mixed_vertical_calc(&one_styled.nodes[new_styled].style))
    {
        return None;
    }

    // A resize or text edit usually leaves every id at the same index.
    // Replace just that range. Comparing sizes alone would miss a reorder or a
    // formerly hidden box taking another's place.
    let same_span = |siblings: &[usize], start: usize, len: usize, fresh_len: usize| {
        siblings.iter().position(|&i| i == start).is_some_and(|pos| {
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
