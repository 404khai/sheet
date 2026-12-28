//! Images an export would leave out, found from the layout on screen.

use std::collections::{HashMap, HashSet};

use sheet_css::paint::Image;
use sheet_layout::Content;

use crate::paint::picture;

#[derive(Debug, PartialEq, Eq)]
pub struct SkippedImage {
    pub node_id: String,
    pub reason: &'static str,
}

pub fn export_image_issues(styled: &sheet_css::StyledTree, layout: &sheet_layout::Layout, images: &crate::Images, root: Option<&str>) -> Vec<SkippedImage> {
    image_issues(styled, layout, None, |src| images.skipped(src), |id, _| {
        for i in std::iter::successors(Some(id), |&i| styled.nodes[i].parent) {
            let node = &styled.nodes[i];
            if (i == id && !node.style.visible) || node.style.opacity <= 0.001 { return false; }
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
            nested_svg_images(doc, styled, b, id, &mut skipped);
        }
        let image = match &b.content {
            Content::Image { src } => Some(src),
            _ => None,
        };
        let masks = picture::mask_layers(&node.style).iter().filter(|layer| picture::own_mask(styled, b, layer).is_none());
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

fn nested_svg_images(doc: &sheet_model::Document, styled: &sheet_css::StyledTree, b: &sheet_layout::LaidBox, id: &str, skipped: &mut Vec<SkippedImage>) {
    let root = b.styled;
    let mut pending = vec![(root, true, false, [None; 2])];
    let (index, restored, elements) = svg_references(doc, styled, root);
    if !elements.values().any(|e| matches!(e.tag, "image" | "feImage")) { return; }
    // CSS on the SVG masks its whole box with elements inside it, whatever hides those there.
    let masks = picture::mask_layers(&styled.nodes[root].style).iter().filter_map(|layer| picture::own_mask(styled, b, layer));
    pending.extend(masks.filter_map(|name| index.get(name)).map(|&j| (j, true, true, inherited_inks(styled, &elements, &index, root, j))));
    let mut visited = HashSet::new();
    let mut reported = HashSet::new();
    while let Some((i, inherited, referenced, above)) = pending.pop() {
        let child = &styled.nodes[i];
        let Some(element) = elements.get(&i) else { continue };
        let tag = element.tag;
        // Resources are instantiated by references, not drawn at their definition site.
        let resource = matches!(tag, "pattern" | "mask" | "filter" | "marker" | "clipPath" | "symbol");
        if child.style.display == sheet_css::style::Display::None || tag == "defs" { continue; }
        if resource && !referenced { continue; }
        // Paint servers and filter primitives are evaluated independently
        // of the visibility of the element that references them.
        let paint = (resource && tag != "symbol") || tag == "feImage";
        let visible = paint || element.visibility.unwrap_or(inherited);
        if !paint && element.suppressed { continue; }
        let inks = element.inks(above, &index);
        if !visited.insert((i, visible, inks)) { continue; }
        if matches!(tag, "image" | "feImage") && visible && reported.insert(i) {
            skipped.push(SkippedImage { node_id: child.node_id().unwrap_or(id).to_owned(), reason: "unverified" });
        }
        // Local references can instantiate descendants of hidden groups.
        if let Some(&j) = element.target.and_then(|name| index.get(name)) {
            let inks = if tag == "use" { inks } else { inherited_inks(styled, &elements, &index, root, j) };
            pending.push((j, tag != "use" || visible, true, inks));
        }
        for (property, target) in &element.paints {
            if !visible && property.as_str() != "filter" && !restored.contains(&i) { continue; }
            if let Some(&j) = index.get(target.as_str()) {
                pending.push((j, true, true, inherited_inks(styled, &elements, &index, root, j)));
            }
        }
        // A group's fill and stroke only draw where a shape or text below it takes them.
        if visible {
            let drawn = drawn_inks(styled, i, tag);
            for j in inks.into_iter().zip(drawn).filter_map(|(ink, drawn)| ink.filter(|_| drawn)) {
                pending.push((j, true, true, inherited_inks(styled, &elements, &index, root, j)));
            }
        }
        pending.extend(child.children.iter().map(|&i| (i, visible, false, inks)));
    }
}

/// The elements that fill and stroke refer to, in that order.
type Inks = [Option<usize>; 2];

/// What a paint server inherits: its content follows its own ancestors, not the shape using it.
fn inherited_inks(styled: &sheet_css::StyledTree, elements: &HashMap<usize, SvgElement<'_>>, index: &HashMap<&str, usize>, root: usize, i: usize) -> Inks {
    // Clip paths use only the geometry of their content.
    if i == root || elements.get(&i).is_some_and(|e| e.tag == "clipPath") { return [None; 2]; }
    let mut above = Vec::new();
    let mut at = styled.nodes[i].parent;
    while let Some(j) = at {
        above.extend(elements.get(&j));
        if j == root { break; }
        at = styled.nodes[j].parent;
    }
    above.iter().rev().fold([None; 2], |inks, e| e.inks(inks, index))
}

/// Whether an element itself draws a fill and a stroke.
fn drawn_inks(styled: &sheet_css::StyledTree, i: usize, tag: &str) -> [bool; 2] {
    match tag {
        "path" | "rect" | "circle" | "ellipse" | "polyline" | "polygon" | "tref" => [true; 2],
        "line" => [false, true],
        "text" | "tspan" | "textPath" | "a" => [styled.nodes[i].children.iter().any(|&c| {
            matches!(&styled.nodes[c].source, sheet_css::cascade::Source::Text { text, .. } if !text.trim().is_empty())
        }); 2],
        _ => [false; 2],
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
fn svg_references<'a>(doc: &'a sheet_model::Document, styled: &'a sheet_css::StyledTree, root: usize) -> (HashMap<&'a str, usize>, HashSet<usize>, HashMap<usize, SvgElement<'a>>) {
    let mut elements = HashMap::new();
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
        let element = svg_element(styled, root, i, tag);
        if let Some(name) = element.id { index.insert(name, i); }
        if tag == "use" && let Some(target) = element.target { uses.entry(target).or_default().push(i); }
        if element.visibility == Some(true) { visible.push(i); }
        elements.insert(i, element);
    }
    let mut restored = HashSet::new();
    while let Some(i) = visible.pop() {
        if !restored.insert(i) || i == root { continue; }
        let node = &styled.nodes[i];
        let Some(element) = elements.get(&i) else { continue };
        if element.suppressed { continue; }
        if let Some(name) = element.id && index.get(name) == Some(&i) && let Some(refs) = uses.remove(name) {
            visible.extend(refs);
        }
        if !matches!(element.tag, "defs" | "symbol" | "pattern" | "marker" | "filter" | "mask" | "clipPath")
            && let Some(parent) = node.parent { visible.push(parent); }
    }
    (index, restored, elements)
}

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

fn namespace<'a>(styled: &'a sheet_css::StyledTree, root: usize, i: usize, prefix: &str) -> Option<&'a str> {
    let key = format!("xmlns:{prefix}");
    for j in std::iter::successors(Some(i), |&j| styled.nodes[j].parent) {
        if j == root && prefix == "xlink" { return Some(XLINK_NS); }
        if let Some(uri) = styled.nodes[j].attributes.get(key.as_str()) { return Some(uri); }
        if j == root { break; }
    }
    None
}

struct SvgElement<'a> {
    tag: &'a str,
    id: Option<&'a str>,
    target: Option<&'a str>,
    /// Its own fill and stroke, `None` where inherited.
    inks: [Option<Ink>; 2],
    paints: Vec<(String, String)>,
    visibility: Option<bool>,
    suppressed: bool,
}

enum Ink {
    Plain,
    Server(String),
}

impl SvgElement<'_> {
    fn inks(&self, above: Inks, index: &HashMap<&str, usize>) -> Inks {
        std::array::from_fn(|k| match &self.inks[k] {
            None => above[k],
            Some(Ink::Plain) => None,
            Some(Ink::Server(target)) => index.get(target.as_str()).copied(),
        })
    }
}

fn svg_element<'a>(styled: &'a sheet_css::StyledTree, root: usize, i: usize, tag: &'a str) -> SvgElement<'a> {
    let node = &styled.nodes[i];
    let (mut id, mut href, mut xlink) = (None, None, None);
    let mut inline = None;
    let mut visibility = None;
    let mut paints: Vec<(String, String)> = Vec::new();
    let mut inks = [None, None];
    let mut hidden = false;
    let mut transparent = node.style.opacity <= 0.001;
    let mut apply = |name: &str, value: &str| {
        let v = value.trim();
        match name {
            "display" => hidden = v.eq_ignore_ascii_case("none"),
            "visibility" => visibility = match v.to_ascii_lowercase().as_str() {
                "visible" | "initial" => Some(true),
                "hidden" | "collapse" => Some(false),
                _ => None,
            },
            "opacity" => {
                let alpha = v.strip_suffix('%').and_then(|s| s.trim().parse::<f32>().ok()).map(|p| p / 100.)
                    .or_else(|| v.parse::<f32>().ok());
                transparent = alpha.is_some_and(|a| a.is_finite() && a <= 0.001);
            }
            "fill" | "stroke" => {
                let ink = &mut inks[usize::from(name == "stroke")];
                if let Some(target) = paint_target(v) {
                    *ink = Some(Ink::Server(target.to_owned()));
                } else if matches!(v.to_ascii_lowercase().as_str(), "inherit" | "unset") {
                    *ink = None;
                } else if matches!(v.to_ascii_lowercase().as_str(), "none" | "initial") || sheet_css::color::parse_color(v).is_some() {
                    *ink = Some(Ink::Plain);
                }
            }
            "mask" | "filter" | "clip-path" | "marker" | "marker-start" | "marker-mid" | "marker-end" => {
                paints.retain(|(property, _)| property != name);
                if let Some(target) = paint_target(v) { paints.push((name.to_owned(), target.to_owned())); }
            }
            _ => {}
        }
    };
    for (key, value) in &node.attributes {
        // picture::write strips event and data attributes before namespace resolution.
        let raw = key.as_str();
        if raw.starts_with("on") || raw.starts_with("data-") { continue; }
        // It also leaves out the root's mask where CSS has one for the box.
        if i == root && raw == "mask" && !picture::mask_layers(&node.style).is_empty() { continue; }
        if matches!(raw, "fill" | "stroke") && value.trim() != "none"
            && !value.trim().starts_with("url(") && sheet_css::color::parse_color(value.trim()).is_none()
        {
            continue;
        }
        let name = match raw.split_once(':') {
            None => key.as_str(),
            Some(("xmlns", _)) => continue,
            Some((prefix, local)) => match namespace(styled, root, i, prefix) {
                Some(SVG_NS) => local,
                Some(XLINK_NS) if local == "href" => { xlink.get_or_insert(value.trim()); continue; }
                _ => continue,
            },
        };
        match name {
            "id" if id.is_none() => id = Some(value.trim()),
            "href" if href.is_none() => href = Some(value.trim()),
            "style" if raw != "style" && inline.is_none() => inline = Some(value.as_str()),
            _ if raw != "visibility" && (raw != "opacity" || i != root) => apply(name, value),
            _ => {}
        }
    }
    // picture::write emits computed visibility after authored attributes.
    let parent_visible = node.parent.filter(|_| i != root).is_none_or(|p| styled.nodes[p].style.visible);
    if node.style.visible != parent_visible {
        apply("visibility", if node.style.visible { "visible" } else { "hidden" });
    }
    if let Some(css) = inline { apply_inline_style(css, apply); }
    let target = match tag {
        "use" | "pattern" | "filter" => href.or(xlink).and_then(|v| v.strip_prefix('#')),
        _ => None,
    };
    SvgElement { tag, id: id.filter(|s| !s.is_empty()), target, inks, paints, visibility, suppressed: hidden || transparent }
}

// The model's declaration map loses duplicate keys before priority is resolved.
fn apply_inline_style(css: &str, mut apply: impl FnMut(&str, &str)) {
    let mut clean = String::with_capacity(css.len());
    let (mut parens, mut brackets) = (0usize, 0usize);
    let mut boundaries = Vec::new();
    let mut chars = css.chars().peekable();
    let mut quote = None;
    while let Some(c) = chars.next() {
        if c == '/' && quote.is_none() && chars.next_if_eq(&'*').is_some() {
            while let Some(c) = chars.next() {
                if c == '*' && chars.next_if_eq(&'/').is_some() { break; }
            }
            clean.push(' ');
            continue;
        }
        clean.push(c);
        if quote.is_some() && c == '\\' {
            if let Some(next) = chars.next() { clean.push(next); }
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if quote.is_none() {
            match c {
                '(' => parens += 1,
                ')' => parens = parens.saturating_sub(1),
                '[' => brackets += 1,
                ']' => brackets = brackets.saturating_sub(1),
                ';' if parens == 0 && brackets == 0 => boundaries.push(clean.len() - 1),
                _ => {}
            }
        }
    }
    let mut important = Vec::new();
    let mut start = 0;
    for end in boundaries.into_iter().chain([clean.len()]) {
        let declaration = &clean[start..end];
        start = end + 1;
        let Some((name, value)) = declaration.split_once(':') else { continue };
        let name = name.trim();
        let name = name.strip_prefix('*').unwrap_or(name).to_ascii_lowercase();
        let value = value.trim();
        if let Some((v, priority)) = value.rsplit_once('!') && priority.trim().eq_ignore_ascii_case("important") {
            if !v.trim().is_empty() { important.push((name, v.trim())); }
        } else if !value.is_empty() {
            apply(&name, value);
        }
    }
    for (name, value) in important { apply(&name, value); }
}

// Match Rune's SVG definition table. Unknown elements must not shadow a valid target.
fn svg_tag<'a>(styled: &sheet_css::StyledTree, root: usize, i: usize, tag: &'a str, svg: bool) -> Option<&'a str> {
    let local = if let Some((prefix, local)) = tag.split_once(':') {
        if namespace(styled, root, i, prefix) != Some(SVG_NS) { return None; }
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
