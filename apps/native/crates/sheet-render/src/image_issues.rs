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
            nested_svg_images(styled, &node.children, id, &mut skipped);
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

fn nested_svg_images(styled: &sheet_css::StyledTree, roots: &[usize], id: &str, skipped: &mut Vec<SkippedImage>) {
    let mut pending: Vec<_> = roots.iter().map(|&i| (i, true)).collect();
    let mut ids = None;
    let mut visited = std::collections::HashSet::new();
    while let Some((i, inherited)) = pending.pop() {
        let child = &styled.nodes[i];
        // picture::write serializes only changes from the original parent.
        // A reused subtree inherits visibility from its use instead.
        let parent_visible = child.parent.is_none_or(|p| styled.nodes[p].style.visible);
        let visible = if child.style.visible == parent_visible { inherited } else { child.style.visible };
        if !visited.insert((i, visible)) || child.style.display == sheet_css::style::Display::None
            || child.attributes.get("display").is_some_and(|v| v.trim() == "none")
            || (child.tag() != Some("defs") && child.style.opacity <= 0.001)
        {
            continue;
        }
        if matches!(child.tag(), Some("image" | "feimage")) && visible {
            skipped.push(SkippedImage { node_id: child.node_id().unwrap_or(id).to_owned(), reason: "unverified" });
        }
        // Local references can instantiate descendants of hidden groups.
        // Build the index only for an SVG that actually uses references.
        for (key, value) in &child.attributes {
            if !visible { break; }
            let target = match key.as_str() {
                "href" | "xlink:href" if matches!(child.tag(), Some("use" | "pattern" | "filter")) => value.trim().strip_prefix('#'),
                "fill" | "stroke" | "mask" | "filter" | "clip-path" | "marker" | "marker-start" | "marker-mid" | "marker-end" =>
                    value.trim().strip_prefix("url(").and_then(|v| v.split_once(')'))
                        .and_then(|(v, _)| v.trim().trim_matches(['\'', '"']).strip_prefix('#')),
                _ => None,
            };
            let Some(target) = target else { continue };
            let index = ids.get_or_insert_with(|| {
                let mut index = std::collections::HashMap::new();
                let mut nodes = roots.to_vec();
                while let Some(j) = nodes.pop() {
                    let node = &styled.nodes[j];
                    if let Some(name) = node.attributes.get("id") { index.insert(name.as_str(), j); }
                    nodes.extend_from_slice(&node.children);
                }
                index
            });
            if let Some(&j) = index.get(target) { pending.push((j, visible)); }
        }
        pending.extend(child.children.iter().map(|&i| (i, visible)));
    }
}
