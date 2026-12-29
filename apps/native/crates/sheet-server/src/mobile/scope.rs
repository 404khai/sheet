//! Both the Code panel and the exporter consult the measured page. A scope
//! check must never run the cascade, lay out a document, or decode a picture.

use sheet_css::StyledTree;
use sheet_layout::{Content, Layout};
use sheet_model::{Document, NAME_ATTRIBUTE, frames::{DEVICE_ATTRIBUTE, DeviceFrame, FRAME_PRESET_GROUPS, SCREEN_PRESET_ATTRIBUTE}};

/// Whether this layer is a top-level mobile screen, by device or geometry.
pub fn mobile_frame(doc: &Document, layout: &Layout, id: &str) -> bool {
    let Some(node) = doc.nodes.get(id) else { return false };
    let Some(element) = node.as_element() else { return false };
    let Some(&i) = layout.by_node.get(id) else { return false };
    let b = &layout.boxes[i];
    let [_, _, w, h] = b.rect;
    if !(w > 0. && h > 0.)
        || !matches!(b.content, Content::Box) || doc.is_page_node(id)
        || element.parent_id.as_deref().is_some_and(|p| !doc.is_page_node(p))
        || element.attributes.contains_key("hidden") || doc.hidden_by(id).is_some()
    {
        return false;
    }
    if element.attributes.contains_key(DEVICE_ATTRIBUTE) {
        return DeviceFrame::of(node).is_some_and(DeviceFrame::is_mobile);
    }
    // A picture, styled label or standalone button can be phone-sized too.
    if !matches!(element.tag.as_str(), "div" | "section" | "main" | "article" | "body" | "form") {
        return false;
    }
    if sheet_model::frames::phone_shaped(w, h) { return true; }
    // Older frames without casings retain only the original layer name.
    // Always check the size too, including after resizing a tablet.
    let name = element.attributes.get(SCREEN_PRESET_ATTRIBUTE).or_else(|| element.attributes.get(NAME_ATTRIBUTE));
    (w == 768. && h == 1024.) || FRAME_PRESET_GROUPS.iter()
        .filter(|group| matches!(group.id, "phone" | "tablet"))
        .flat_map(|group| group.presets)
        .any(|p| p.width as f32 == w && p.height as f32 == h && (h > w || name.is_some_and(|n| n == p.name)))
}

pub(super) fn frame(doc: &Document, styled: &StyledTree, layout: &Layout, id: &str) -> bool {
    if !mobile_frame(doc, layout, id) { return false; }
    let b = &layout.boxes[layout.by_node[id]];
    // On named pages the enclosing page can itself be invisible.
    std::iter::successors(Some(b.styled), |i| styled.nodes[*i].parent).all(|i| {
        let n = &styled.nodes[i];
        n.style.visible && n.style.opacity > 0.001 && !n.attributes.contains_key("hidden")
    })
}

/// A single top-level screen, or a page with at least one such screen.
pub fn available(doc: &Document, styled: &StyledTree, layout: &Layout, root: Option<&str>) -> bool {
    let eligible = |id: &String| frame(doc, styled, layout, id);
    match root {
        Some(id) if doc.is_page_node(id) => doc.index().children(id).iter().any(eligible),
        Some(id) => frame(doc, styled, layout, id),
        None => doc.roots.iter().any(eligible),
    }
}
