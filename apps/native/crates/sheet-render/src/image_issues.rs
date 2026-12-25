//! Images an export would leave out, found from the layout on screen.

use sheet_css::paint::Image;
use sheet_layout::Content;

#[derive(Debug, PartialEq, Eq)]
pub struct SkippedImage {
    pub node_id: String,
    pub reason: &'static str,
}

pub fn export_image_issues(styled: &sheet_css::StyledTree, layout: &sheet_layout::Layout, images: &crate::Images, root: Option<&str>) -> Vec<SkippedImage> {
    image_issues(styled, layout, false, |src| images.skipped(src), |id, _| {
        for i in std::iter::successors(Some(id), |&i| styled.nodes[i].parent) {
            let node = &styled.nodes[i];
            if !node.style.visible || node.style.opacity <= 0.001 { return false; }
            if root.is_some() && node.node_id() == root { return true; }
        }
        root.is_none()
    })
}

pub(crate) fn image_issues(styled: &sheet_css::StyledTree, layout: &sheet_layout::Layout, check_nested_svg: bool, reason_for: impl Fn(&str) -> Option<&'static str>, visible: impl Fn(usize, [f32; 4]) -> bool) -> Vec<SkippedImage> {
    let mut skipped = Vec::new();
    for b in layout.boxes.iter().filter(|b| !b.anonymous) {
        let node = &styled.nodes[b.styled];
        let Some(id) = node.node_id() else { continue };
        // SVG is drawn as one picture. Its nested image references bypass
        // the ordinary image loader, so it cannot vouch for their pixels.
        if check_nested_svg && matches!(b.content, Content::Svg) && visible(b.styled, b.rect) {
            let mut pending = node.children.clone();
            while let Some(i) = pending.pop() {
                let child = &styled.nodes[i];
                if child.style.display == sheet_css::style::Display::None
                    || child.attributes.get("display").is_some_and(|v| v.trim() == "none")
                    || (child.tag() != Some("defs") && child.style.opacity <= 0.001)
                {
                    continue;
                }
                if matches!(child.tag(), Some("image" | "feimage")) && child.style.visible {
                    skipped.push(SkippedImage { node_id: child.node_id().unwrap_or(id).to_owned(), reason: "unverified" });
                }
                pending.extend_from_slice(&child.children);
            }
        }
        let image = match &b.content {
            Content::Image { src } => Some(src),
            _ => None,
        };
        let masks = node.style.effects.as_deref().map_or(&[][..], |fx| &fx.mask_images);
        let backgrounds = node.style.background_images().iter().chain(masks).filter_map(|layer| match layer {
            Image::Url(src) => Some(src),
            _ => None,
        });
        let shader = sheet_shaders::read(&node.attributes).and_then(|(_, params)| params.image().map(str::to_owned));
        for src in image.into_iter().chain(backgrounds).chain(&shader) {
            if let Some(reason) = reason_for(src)
                && visible(b.styled, b.rect)
            {
                skipped.push(SkippedImage { node_id: id.to_owned(), reason });
            }
        }
    }
    skipped
}
