//! The icon libraries (Hugeicons free, Lucide) agents and the Icons panel insert from: search
//! by name, the svg nodes an icon becomes, and the patch that restyles one.
//!
//! `data/<library>.json.z` is zlib-compressed JSON, `[[name, [[tag, {attr: value}], …]], …]`,
//! taken from `@hugeicons/core-free-icons` 4.3.5 (MIT) and `lucide` 1.48.0 (ISC); their
//! licences sit beside the data.

#![forbid(unsafe_code)]

pub mod svg;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use sheet_model::ops::NodePatch;
use sheet_model::{ElementNode, Namespace, Node, NodeId, Operation};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Library {
    Hugeicons,
    Lucide,
}

impl Library {
    pub const ALL: [Library; 2] = [Library::Hugeicons, Library::Lucide];

    pub fn id(self) -> &'static str {
        match self {
            Library::Hugeicons => "hugeicons",
            Library::Lucide => "lucide",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Library::Hugeicons => "Hugeicons",
            Library::Lucide => "Lucide",
        }
    }

    pub fn parse(id: &str) -> Option<Library> {
        Library::ALL.into_iter().find(|l| l.id() == id)
    }

    /// The outline weight an icon is inserted with when none is asked for.
    pub fn default_stroke(self) -> f64 {
        match self {
            Library::Hugeicons => 1.5,
            Library::Lucide => 2.0,
        }
    }

    fn packed(self) -> &'static [u8] {
        match self {
            Library::Hugeicons => include_bytes!("../data/hugeicons.json.z"),
            Library::Lucide => include_bytes!("../data/lucide.json.z"),
        }
    }

    fn index(self) -> &'static Index {
        static HUGE: OnceLock<Index> = OnceLock::new();
        static LUCIDE: OnceLock<Index> = OnceLock::new();
        let cell = match self {
            Library::Hugeicons => &HUGE,
            Library::Lucide => &LUCIDE,
        };
        cell.get_or_init(|| Index::unpack(self.packed()))
    }
}

/// One shape of an icon: an svg tag and its attributes.
pub type Shape = (String, BTreeMap<String, String>);

#[derive(Debug)]
pub struct Icon {
    pub name: String,
    pub shapes: Vec<Shape>,
}

#[derive(Default)]
struct Index {
    /// Sorted by name; the key is the normalized name.
    icons: Vec<(String, Icon)>,
}

impl Index {
    fn unpack(bytes: &[u8]) -> Index {
        // The data ships inside the binary; if it cannot be read the build is broken, and an
        // empty library (every search empty) is the honest result rather than a crash.
        let Ok(raw) = miniz_oxide::inflate::decompress_to_vec_zlib(bytes) else { return Index::default() };
        let Ok(list) = serde_json::from_slice::<Vec<(String, Vec<Shape>)>>(&raw) else { return Index::default() };
        let mut icons: Vec<(String, Icon)> = list.into_iter().map(|(name, shapes)| (normalize(&name), Icon { name, shapes })).collect();
        icons.sort_by(|a, b| a.0.cmp(&b.0));
        icons.dedup_by(|a, b| a.0 == b.0);
        Index { icons }
    }

    fn get(&self, key: &str) -> Option<&Icon> {
        self.icons.binary_search_by(|(k, _)| k.as_str().cmp(key)).ok().map(|i| &self.icons[i].1)
    }
}

/// Lowercase letters and digits only, so `arrow-right`, `ArrowRight` and `arrow right` match.
pub fn normalize(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub library: Library,
    pub name: String,
}

/// Names containing `query`, shortest first, then alphabetical; every library when `library`
/// is `None`.
pub fn search(query: &str, library: Option<Library>, limit: usize) -> Vec<Match> {
    let needle = normalize(query);
    let libs: Vec<Library> = library.map(|l| vec![l]).unwrap_or_else(|| Library::ALL.to_vec());
    let mut out: Vec<Match> = libs
        .into_iter()
        .flat_map(|l| l.index().icons.iter().filter(|(k, _)| k.contains(&needle)).map(move |(_, i)| Match { library: l, name: i.name.clone() }))
        .collect();
    let cmp = |a: &Match, b: &Match| a.name.len().cmp(&b.name.len()).then_with(|| a.name.cmp(&b.name));
    if limit == 0 {
        out.clear();
    } else if out.len() > limit {
        out.select_nth_unstable_by(limit - 1, cmp);
        out.truncate(limit);
        out.sort_unstable_by(cmp);
    } else {
        out.sort_unstable_by(cmp);
    }
    out
}

pub fn count(library: Library) -> usize {
    library.index().icons.len()
}

pub fn icon(library: Library, name: &str) -> Option<&'static Icon> {
    library.index().get(&normalize(name))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub parent: Option<NodeId>,
    pub order: f64,
    /// Width and height in px (24 when unset).
    pub size: Option<f64>,
    /// Any CSS colour; icons draw in `currentColor`.
    pub color: Option<String>,
    pub stroke_width: Option<f64>,
    /// Free-positioned at this point of its parent; in the parent's flow when `None`.
    pub at: Option<(f64, f64)>,
}

fn num(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r.fract() == 0.0 { format!("{}", r as i64) } else { format!("{r}") }
}

/// The svg node followed by one child per shape, in `node.insert` order.
pub fn nodes(library: Library, name: &str, opts: &Options) -> Option<Vec<Node>> {
    let icon = icon(library, name)?;
    let size = opts.size.unwrap_or(24.0);
    let mut attributes = BTreeMap::new();
    for (k, v) in [
        ("viewBox", "0 0 24 24".to_owned()),
        ("fill", "none".to_owned()),
        ("stroke", "currentColor".to_owned()),
        ("stroke-width", num(opts.stroke_width.unwrap_or(library.default_stroke()))),
        ("stroke-linecap", "round".to_owned()),
        ("stroke-linejoin", "round".to_owned()),
        ("aria-label", icon.name.clone()),
        ("data-icon-library", library.id().to_owned()),
        ("data-icon-name", icon.name.clone()),
    ] {
        attributes.insert(k.to_owned(), v);
    }
    let mut styles = BTreeMap::new();
    if let Some((x, y)) = opts.at {
        styles.insert("position".to_owned(), "absolute".to_owned());
        styles.insert("left".to_owned(), format!("{}px", num(x)));
        styles.insert("top".to_owned(), format!("{}px", num(y)));
    }
    styles.insert("width".to_owned(), format!("{}px", num(size)));
    styles.insert("height".to_owned(), format!("{}px", num(size)));
    if let Some(c) = &opts.color {
        styles.insert("color".to_owned(), c.clone());
    }
    let svg_id = sheet_model::new_id("element");
    let mut out = vec![Node::Element(ElementNode { id: svg_id.clone(), parent_id: opts.parent.clone(), order: opts.order, namespace: Namespace::Svg, tag: "svg".into(), attributes, styles })];
    for (i, (tag, attrs)) in icon.shapes.iter().enumerate() {
        out.push(Node::Element(ElementNode {
            id: sheet_model::new_id("element"),
            parent_id: Some(svg_id.clone()),
            order: (i as f64 + 1.0) * 1024.0,
            namespace: Namespace::Svg,
            tag: tag.clone(),
            attributes: attrs.clone(),
            styles: BTreeMap::new(),
        }));
    }
    Some(out)
}

/// Whether `node` is an icon an insert made (an svg tagged with its name).
pub fn is_icon(node: Option<&Node>) -> bool {
    matches!(node, Some(Node::Element(e)) if e.tag == "svg" && e.attributes.contains_key("data-icon-name"))
}

/// The library and name of an icon node.
pub fn info(node: Option<&Node>) -> Option<(Library, String)> {
    match node {
        Some(Node::Element(e)) if is_icon(node) => {
            let lib = e.attributes.get("data-icon-library").and_then(|l| Library::parse(l)).unwrap_or(Library::Hugeicons);
            Some((lib, e.attributes.get("data-icon-name").cloned().unwrap_or_default()))
        }
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub color: Option<String>,
    pub size: Option<f64>,
    pub stroke_width: Option<f64>,
}

/// One `node.patch` restyling icon `id`; `None` when the style asks for nothing.
pub fn style_operation(id: &str, style: &Style) -> Option<Operation> {
    let mut styles = BTreeMap::new();
    let mut attributes = BTreeMap::new();
    if let Some(c) = &style.color {
        styles.insert("color".to_owned(), Some(c.clone()));
    }
    if let Some(s) = style.size {
        styles.insert("width".to_owned(), Some(format!("{}px", num(s))));
        styles.insert("height".to_owned(), Some(format!("{}px", num(s))));
    }
    if let Some(w) = style.stroke_width {
        attributes.insert("stroke-width".to_owned(), Some(num(w)));
    }
    if styles.is_empty() && attributes.is_empty() {
        return None;
    }
    Some(Operation::NodePatch { id: id.to_owned(), patch: NodePatch::Element { tag: None, attributes, styles } })
}

#[cfg(test)]
mod tests;
