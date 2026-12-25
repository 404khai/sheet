//! Images an export would leave out, found from the layout on screen.

use std::collections::{HashMap, HashSet};

use sheet_css::paint::Image;
use sheet_layout::Content;

#[derive(Debug, PartialEq, Eq)]
pub struct SkippedImage {
    pub node_id: String,
    pub reason: &'static str,
}

pub fn export_image_issues(styled: &sheet_css::StyledTree, layout: &sheet_layout::Layout, images: &crate::Images, root: Option<&str>) -> Vec<SkippedImage> {
    image_issues(styled, layout, None, |src| images.skipped(src), |id, _| {
        for i in std::iter::successors(Some(id), |&i| styled.nodes[i].parent) {
            let node = &styled.nodes[i];
            if !node.style.visible || node.style.opacity <= 0.001 { return false; }
            if root.is_some() && node.node_id() == root { return true; }
        }
        root.is_none()
    })
}

pub(crate) fn image_issues(styled: &sheet_css::StyledTree, layout: &sheet_layout::Layout, svg_doc: Option<&sheet_model::Document>, reason_for: impl Fn(&str) -> Option<&'static str>, visible: impl Fn(usize, [f32; 4]) -> bool) -> Vec<SkippedImage> {
    let mut skipped = Vec::new();
    for b in layout.boxes.iter().filter(|b| !b.anonymous) {
        let node = &styled.nodes[b.styled];
        let Some(id) = node.node_id() else { continue };
        // SVG is drawn as one picture. Its nested image references bypass
        // the ordinary image loader, so it cannot vouch for their pixels.
        if let Some(doc) = svg_doc && matches!(b.content, Content::Svg) && visible(b.styled, b.rect) {
            nested_svg_images(doc, styled, b.styled, id, &mut skipped);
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

fn nested_svg_images(doc: &sheet_model::Document, styled: &sheet_css::StyledTree, root: usize, id: &str, skipped: &mut Vec<SkippedImage>) {
    let mut pending = vec![(root, true, false)];
    let (index, restored, tags) = svg_references(doc, styled, root);
    if !tags.values().any(|&tag| matches!(tag, "image" | "feImage")) { return; }
    let mut visited = HashSet::new();
    while let Some((i, inherited, referenced)) = pending.pop() {
        let child = &styled.nodes[i];
        let tag = tags.get(&i).copied();
        if tag.is_none() { continue; }
        // picture::write serializes only changes from the original parent.
        // A reused subtree inherits visibility from its use instead.
        let parent_visible = child.parent.is_none_or(|p| styled.nodes[p].style.visible);
        let inherited_visible = if child.style.visible == parent_visible { inherited } else { child.style.visible };
        // Resources are instantiated by references, not drawn at their definition site.
        let resource = matches!(tag, Some("pattern" | "mask" | "filter" | "marker" | "clipPath" | "symbol"));
        if child.style.display == sheet_css::style::Display::None || tag == Some("defs") { continue; }
        if resource && !referenced { continue; }
        // Paint servers and filter primitives are evaluated independently
        // of the visibility of the element that references them.
        let paint = (resource && tag != Some("symbol")) || tag == Some("feImage");
        let visible = paint || inherited_visible;
        if !paint && suppressed(child) { continue; }
        if !visited.insert((i, visible)) { continue; }
        if matches!(tag, Some("image" | "feImage")) && visible {
            skipped.push(SkippedImage { node_id: child.node_id().unwrap_or(id).to_owned(), reason: "unverified" });
        }
        // Local references can instantiate descendants of hidden groups.
        for (key, value) in &child.attributes {
            // A hidden use or group can have descendants that restore visibility.
            let target = match key.as_str() {
                "xlink:href" if child.attributes.contains_key("href") => None,
                "href" | "xlink:href" if matches!(tag, Some("use" | "pattern" | "filter")) => value.trim().strip_prefix('#'),
                "fill" | "stroke" | "mask" | "filter" | "clip-path" | "marker" | "marker-start" | "marker-mid" | "marker-end" =>
                    paint_target(value),
                _ => None,
            };
            let Some(target) = target else { continue };
            let link = matches!(key.as_str(), "href" | "xlink:href");
            if !visible && !link && key.as_str() != "filter" && !restored.contains(&i) { continue; }
            if let Some(&j) = index.get(target) {
                let inherit = !link || tag != Some("use") || visible;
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
fn svg_references<'a>(doc: &'a sheet_model::Document, styled: &'a sheet_css::StyledTree, root: usize) -> (HashMap<&'a str, usize>, HashSet<usize>, HashMap<usize, &'a str>) {
    let mut tags = HashMap::new();
    let mut index = HashMap::new();
    let mut uses: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut nodes = vec![(root, true)];
    let mut visible = Vec::new();
    while let Some((i, namespace)) = nodes.pop() {
        let node = &styled.nodes[i];
        // picture::write omits CSS display:none subtrees entirely.
        if node.style.display == sheet_css::style::Display::None { continue; }
        // picture::write forces the root namespace and preserves authored tag case.
        let svg = i == root || node.attributes.get("xmlns").map_or(namespace, |v| v == SVG_NS);
        // Rune resolves duplicate ids to the last element in document order.
        nodes.extend(node.children.iter().rev().map(|&j| (j, svg)));
        let Some(element) = node.node_id().and_then(|id| doc.element(id)) else { continue };
        let Some(tag) = svg_tag(styled, root, i, &element.tag, svg) else { continue };
        tags.insert(i, tag);
        if let Some(name) = svg_id(node) { index.insert(name, i); }
        if tag == "use"
            && let Some(target) = node.attributes.get("href").or_else(|| node.attributes.get("xlink:href"))
                .and_then(|v| v.trim().strip_prefix('#'))
        {
            uses.entry(target).or_default().push(i);
        }
        if node.style.visible && node.parent.is_some_and(|p| !styled.nodes[p].style.visible) {
            visible.push(i);
        }
    }
    let mut restored = HashSet::new();
    while let Some(i) = visible.pop() {
        if !restored.insert(i) || i == root { continue; }
        let node = &styled.nodes[i];
        if suppressed(node) { continue; }
        if let Some(name) = svg_id(node) && index.get(name) == Some(&i) && let Some(refs) = uses.remove(name) {
            visible.extend(refs);
        }
        if !matches!(tags.get(&i).copied(), Some("defs" | "symbol" | "pattern" | "marker" | "filter" | "mask" | "clipPath"))
            && let Some(parent) = node.parent { visible.push(parent); }
    }
    (index, restored, tags)
}

fn suppressed(node: &sheet_css::Styled) -> bool {
    node.attributes.get("display").is_some_and(|v| v.trim().eq_ignore_ascii_case("none")) || node.style.opacity <= 0.001
}

const SVG_NS: &str = "http://www.w3.org/2000/svg";

fn svg_id(node: &sheet_css::Styled) -> Option<&str> {
    node.attributes.get("id").map(|s| s.trim()).filter(|s| !s.is_empty())
}

// Match Rune's SVG definition table. Unknown elements must not shadow a valid target.
fn svg_tag<'a>(styled: &sheet_css::StyledTree, root: usize, i: usize, tag: &'a str, svg: bool) -> Option<&'a str> {
    let local = if let Some((prefix, local)) = tag.split_once(':') {
        let key = format!("xmlns:{prefix}");
        let namespace = std::iter::successors(Some(i), |&j| (j != root).then_some(styled.nodes[j].parent).flatten())
            .find_map(|j| styled.nodes[j].attributes.get(key.as_str()));
        if !namespace.is_some_and(|v| v == SVG_NS) { return None; }
        local
    } else if svg {
        tag
    } else {
        return None;
    };
    matches!(local,
        "svg" | "g" | "defs" | "symbol" | "use" | "switch" | "a" | "path" | "rect" | "circle"
        | "ellipse" | "line" | "polyline" | "polygon" | "image" | "text" | "tspan" | "tref"
        | "textPath" | "foreignObject" | "linearGradient" | "radialGradient" | "stop" | "pattern"
        | "clipPath" | "mask" | "marker" | "filter" | "feGaussianBlur" | "feDropShadow" | "feOffset"
        | "feFlood" | "feColorMatrix" | "feBlend" | "feComposite" | "feMerge" | "feMergeNode"
        | "feImage" | "feComponentTransfer" | "feFuncR" | "feFuncG" | "feFuncB" | "feFuncA"
        | "feMorphology" | "feConvolveMatrix" | "feTile" | "feTurbulence" | "feDisplacementMap"
        | "feDiffuseLighting" | "feSpecularLighting" | "style" | "title" | "desc" | "metadata"
    ).then_some(local)
}
