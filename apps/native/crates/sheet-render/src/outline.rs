//! What a page holds: where its artwork is and its top-level layers, as a guest sees them.
use sheet_css::StyledTree;
use sheet_layout::Layout;
use sheet_model::{Document, Node, NodeId, PageId};

use crate::paint::BoxTransform;

pub struct Outline {
    /// The artwork's bounds, or a bounded page's own box, in page points.
    pub region: [f32; 4],
    pub layers: Vec<OutlineLayer>,
}

pub struct OutlineLayer {
    pub id: NodeId,
    pub name: String,
    pub rect: [f32; 4],
    pub glyph: &'static str,
}

/// An open page is a coordinate system. Its layout box is not an output edge.
pub fn page_region(doc: &Document, page: &PageId, layout: &Layout, size: (f32, f32)) -> [f32; 4] {
    let root = page.as_ref().filter(|_| !doc.is_bounded_page(page))
        .and_then(|id| layout.by_node.get(id).copied()).unwrap_or(0);
    crate::paint::content_bounds_in(layout, root).unwrap_or([0., 0., size.0, size.1])
}

pub fn outline(doc: &Document, page: &PageId, styled: &StyledTree, layout: &Layout) -> Outline {
    let region = page_region(doc, page, layout, crate::page_box(doc, page));
    let root = page.as_ref().and_then(|id| layout.by_node.get(id).copied()).unwrap_or(0);
    let index = doc.index();
    let slots = doc.live_slots();
    let layers = layout.boxes.get(root).into_iter().flat_map(|b| b.children.iter()).filter_map(|&i| {
        let b = &layout.boxes[i];
        let node = &styled.nodes[b.styled];
        if b.anonymous || !node.style.visible || node.style.opacity <= 0. { return None; }
        let rect = intersection(region, BoxTransform::new(b.rect, &node.style).bounds(b.rect))?;
        let id = node.node_id()?;
        let item = doc.nodes.get(id)?;
        let glyph = if doc.instance_rooted_at(id).is_some() { "component" }
            else if slots.contains(id) { "viewfinder" }
            else if matches!(item, Node::Element(e) if e.tag == "div")
                && matches!(index.children(id), [only] if matches!(doc.nodes.get(only), Some(Node::Text(_)))) { "type" }
            else { crate::layer_glyph(item, 0) };
        Some(OutlineLayer { id: id.to_owned(), name: doc.layer_name(id).chars().take(100).collect(), rect, glyph })
    }).collect();
    Outline { region, layers }
}

pub(crate) fn intersection([x, y, w, h]: [f32; 4], [l, t, a, b]: [f32; 4]) -> Option<[f32; 4]> {
    let (left, top) = (x.max(l), y.max(t));
    let (width, height) = ((x + w).min(l + a) - left, (y + h).min(t + b) - top);
    (width > 0. && height > 0.).then_some([left, top, width, height])
}
