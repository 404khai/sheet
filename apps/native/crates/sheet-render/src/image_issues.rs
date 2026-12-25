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
            nested_svg_images(styled, b.styled, id, &mut skipped);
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

fn nested_svg_images(styled: &sheet_css::StyledTree, root: usize, id: &str, skipped: &mut Vec<SkippedImage>) {
    let mut pending = vec![(root, true, false)];
    let mut references = None;
    let mut visited = std::collections::HashSet::new();
    while let Some((i, inherited, referenced)) = pending.pop() {
        let child = &styled.nodes[i];
        // picture::write serializes only changes from the original parent.
        // A reused subtree inherits visibility from its use instead.
        let parent_visible = child.parent.is_none_or(|p| styled.nodes[p].style.visible);
        let inherited_visible = if child.style.visible == parent_visible { inherited } else { child.style.visible };
        // Resources are instantiated by references, not drawn at their definition site.
        let resource = matches!(child.tag(), Some("pattern" | "mask" | "filter" | "marker" | "clippath" | "symbol"));
        if child.style.display == sheet_css::style::Display::None || child.tag() == Some("defs") { continue; }
        if resource && !referenced { continue; }
        // Paint servers and filter primitives are evaluated independently
        // of the visibility of the element that references them.
        let paint = (resource && child.tag() != Some("symbol")) || child.tag() == Some("feimage");
        let visible = paint || inherited_visible;
        if !paint && suppressed(child) { continue; }
        if !visited.insert((i, visible)) { continue; }
        if matches!(child.tag(), Some("image" | "feimage")) && visible {
            skipped.push(SkippedImage { node_id: child.node_id().unwrap_or(id).to_owned(), reason: "unverified" });
        }
        // Local references can instantiate descendants of hidden groups.
        // Build the index only for an SVG that actually uses references.
        for (key, value) in &child.attributes {
            // A hidden use or group can have descendants that restore visibility.
            let target = match key.as_str() {
                "xlink:href" if child.attributes.contains_key("href") => None,
                "href" | "xlink:href" if matches!(child.tag(), Some("use" | "pattern" | "filter")) => value.trim().strip_prefix('#'),
                "fill" | "stroke" | "mask" | "filter" | "clip-path" | "marker" | "marker-start" | "marker-mid" | "marker-end" =>
                    paint_target(value),
                _ => None,
            };
            let Some(target) = target else { continue };
            let link = matches!(key.as_str(), "href" | "xlink:href");
            let (index, restored) = references.get_or_insert_with(|| svg_references(styled, root));
            if !visible && !link && key.as_str() != "filter" && !restored.contains(&i) { continue; }
            if let Some(&j) = index.get(target) {
                let inherit = !link || child.tag() != Some("use") || visible;
                pending.push((j, inherit, true));
            }
        }
        pending.extend(child.children.iter().map(|&i| (i, visible, false)));
    }
}

fn paint_target(value: &str) -> Option<&str> {
    let value = value.trim();
    if !value.get(..4)?.eq_ignore_ascii_case("url(") { return None; }
    let (name, _) = value[4..].split_once(')')?;
    name.trim().trim_matches(['\'', '"']).trim().strip_prefix('#')
}

// A descendant may restore visibility through any number of local use links.
// Walk the reverse links once, so cyclic references are bounded too.
fn svg_references(styled: &sheet_css::StyledTree, root: usize) -> (std::collections::HashMap<&str, usize>, std::collections::HashSet<usize>) {
    use std::collections::{HashMap, HashSet};
    let mut index = HashMap::new();
    let mut uses: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut nodes = vec![(root, true)];
    let mut visible = Vec::new();
    while let Some((i, namespace)) = nodes.pop() {
        let node = &styled.nodes[i];
        // picture::write omits CSS display:none subtrees entirely.
        if node.style.display == sheet_css::style::Display::None { continue; }
        let svg = node.attributes.get("xmlns").map_or(namespace, |v| v == "http://www.w3.org/2000/svg");
        if svg && let Some(name) = svg_id(node) { index.insert(name, i); }
        if node.tag() == Some("use")
            && let Some(target) = node.attributes.get("href").or_else(|| node.attributes.get("xlink:href"))
                .and_then(|v| v.trim().strip_prefix('#'))
        {
            uses.entry(target).or_default().push(i);
        }
        if node.style.visible && node.parent.is_some_and(|p| !styled.nodes[p].style.visible) {
            visible.push(i);
        }
        // Rune resolves duplicate ids to the last element in document order.
        nodes.extend(node.children.iter().rev().map(|&j| (j, svg)));
    }
    let mut restored = HashSet::new();
    while let Some(i) = visible.pop() {
        if !restored.insert(i) || i == root { continue; }
        let node = &styled.nodes[i];
        if suppressed(node) { continue; }
        if let Some(name) = svg_id(node) && index.get(name) == Some(&i) && let Some(refs) = uses.remove(name) {
            visible.extend(refs);
        }
        if !matches!(node.tag(), Some("defs" | "symbol" | "pattern" | "marker" | "filter" | "mask" | "clippath"))
            && let Some(parent) = node.parent { visible.push(parent); }
    }
    (index, restored)
}

fn suppressed(node: &sheet_css::Styled) -> bool {
    node.attributes.get("display").is_some_and(|v| v.trim().eq_ignore_ascii_case("none")) || node.style.opacity <= 0.001
}

// Match Rune's SVG definition table. Unknown elements must not shadow a valid target.
fn svg_id(node: &sheet_css::Styled) -> Option<&str> {
    let id = node.attributes.get("id")?.trim();
    if id.is_empty() { return None; }
    matches!(node.tag()?,
        "svg" | "g" | "defs" | "symbol" | "use" | "switch" | "a" | "path" | "rect" | "circle"
        | "ellipse" | "line" | "polyline" | "polygon" | "image" | "text" | "tspan" | "tref"
        | "textpath" | "foreignobject" | "lineargradient" | "radialgradient" | "stop" | "pattern"
        | "clippath" | "mask" | "marker" | "filter" | "fegaussianblur" | "fedropshadow" | "feoffset"
        | "feflood" | "fecolormatrix" | "feblend" | "fecomposite" | "femerge" | "femergenode"
        | "feimage" | "fecomponenttransfer" | "fefuncr" | "fefuncg" | "fefuncb" | "fefunca"
        | "femorphology" | "feconvolvematrix" | "fetile" | "feturbulence" | "fedisplacementmap"
        | "fediffuselighting" | "fespecularlighting" | "style" | "title" | "desc" | "metadata"
    ).then_some(id)
}
