//! Edits that only change how boxes paint (colours, opacity, radii, shadows, filters,
//! transforms) keep every box where it was: restyle the page and reuse its layout.

use sheet_css::{ComputedStyle, Source, StyledTree};
use sheet_layout::{Content, Layout};
use sheet_model::{Document, PageId};

use crate::page_box;

/// Whether `new` differs from `old` only in properties that paint, never in ones that lay out.
pub fn paint_only(old: &ComputedStyle, new: &ComputedStyle) -> bool {
    let mut paint = old.clone();
    paint.opacity = new.opacity;
    paint.color = new.color;
    paint.accent_color = new.accent_color;
    paint.background_color = new.background_color;
    paint.radius = new.radius.clone();
    let old_text_shadows = paint.text_shadows().to_vec();
    paint.effects.clone_from(&new.effects);
    if paint.text_shadows() != old_text_shadows.as_slice() {
        paint.effects_mut().text_shadows = old_text_shadows;
    }
    paint.border.top.color = new.border.top.color;
    paint.border.bottom.color = new.border.bottom.color;
    paint.border.left.color = new.border.left.color;
    paint.border.right.color = new.border.right.color;
    paint == *new
}

/// Restyles `page` of `doc` against the layout of an earlier document. When every styled node
/// keeps its place, attributes and layout-affecting style, the earlier boxes are reused with
/// fresh text colours and bounds: a recolour across many frames, or a token change in a
/// stylesheet, costs a cascade instead of a layout. `None` asks for a full layout.
pub fn restyle_paint_only(doc: &Document, page: &PageId, styled: &StyledTree, layout: &Layout) -> Option<(StyledTree, Layout)> {
    if styled.container_queries {
        return None;
    }
    let size = page_box(doc, page);
    if layout.page_size != size || layout.boxes.first().is_none_or(|root| root.rect[2] != size.0 || root.rect[3] < size.1) {
        return None;
    }
    let fresh = crate::style_page(doc, &doc.visible_roots(page), size);
    if fresh.container_queries || fresh.sibling_selectors != styled.sibling_selectors || fresh.nodes.len() != styled.nodes.len() {
        return None;
    }
    let mut recoloured = Vec::new();
    for (i, (old, new)) in styled.nodes.iter().zip(&fresh.nodes).enumerate() {
        if std::sync::Arc::ptr_eq(old, new) {
            continue;
        }
        if old.source != new.source || old.parent != new.parent || old.children != new.children
            || old.attributes != new.attributes || old.container != new.container
        {
            return None;
        }
        if old.style == new.style {
            continue;
        }
        if !paint_only(&old.style, &new.style) {
            return None;
        }
        // Inline elements have no box of their own: their background, border colours and radii
        // are baked into their enclosing paragraph's TextRun, so fall back to layout.
        if let Source::Element { id, .. } = &new.source && !layout.by_node.contains_key(id.as_str()) {
            return None;
        }
        if old.style.color != new.style.color {
            recoloured.push(i);
        }
    }
    fn recolour_runs(next: &mut Layout, layout: &Layout, parent: usize, styled_idx: usize, id: &str, color: sheet_css::Rgba) -> Option<()> {
        for &child in &layout.boxes[parent].children {
            let cbox = &layout.boxes[child];
            if !cbox.anonymous || cbox.styled != styled_idx {
                continue;
            }
            match &cbox.content {
                Content::Text(run) => {
                    if !run.boxes.is_empty() || run.spans.iter().any(|span| span.node.as_deref() != Some(id)) {
                        return None;
                    }
                    let entry = std::sync::Arc::make_mut(&mut next.boxes[child]);
                    if let Content::Text(run) = &mut entry.content {
                        run.base.color = color;
                    }
                }
                Content::Box => recolour_runs(next, layout, child, styled_idx, id, color)?,
                _ => {}
            }
        }
        Some(())
    }
    let mut next = layout.clone();
    for i in recoloured {
        let node = &fresh.nodes[i];
        // Text nodes take their colour from the paragraph their element owns.
        let Some(id) = (match &node.source {
            Source::Element { id, .. } => Some(id),
            Source::Text { .. } => None,
            Source::Scope => return None,
        }) else {
            continue;
        };
        let &b = layout.by_node.get(id.as_str())?;
        if matches!(layout.boxes[b].content, Content::Field(_)) {
            return None;
        }
        recolour_runs(&mut next, layout, b, i, id.as_str(), node.style.color)?;
    }
    next.recompute_bounds(&fresh);
    Some((fresh, next))
}
