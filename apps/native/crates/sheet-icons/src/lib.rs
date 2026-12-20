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

    fn raw_json(self) -> &'static [u8] {
        static HUGE_RAW: OnceLock<Box<[u8]>> = OnceLock::new();
        static LUCIDE_RAW: OnceLock<Box<[u8]>> = OnceLock::new();
        let cell = match self {
            Library::Hugeicons => &HUGE_RAW,
            Library::Lucide => &LUCIDE_RAW,
        };
        cell.get_or_init(|| {
            miniz_oxide::inflate::decompress_to_vec_zlib(self.packed())
                .map(Vec::into_boxed_slice)
                .unwrap_or_default()
        })
    }
}

/// One shape of an icon: an svg tag and its attributes.
pub type Shape = (String, sheet_model::Props);

#[derive(Debug)]
pub struct Icon {
    pub name: String,
    pub shapes: Vec<Shape>,
}

#[derive(Clone, Copy)]
struct Entry {
    norm_start: u32,
    norm_len: u16,
    name_start: u32,
    name_len: u16,
    shapes_start: u32,
    shapes_end: u32,
}

#[derive(Default)]
struct Index {
    norm_buf: Box<str>,
    name_buf: Box<str>,
    /// Sorted by normalized name.
    entries: Box<[Entry]>,
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Scans a JSON string starting at `b[i] == b'"'`, returning `(end_exclusive, has_escape)`.
fn scan_json_str(b: &[u8], i: usize) -> Option<(usize, bool)> {
    if b.get(i) != Some(&b'"') {
        return None;
    }
    let mut j = i + 1;
    let mut escaped = false;
    while j < b.len() {
        match b[j] {
            b'\\' => {
                escaped = true;
                j += 2;
            }
            b'"' => return Some((j + 1, escaped)),
            _ => j += 1,
        }
    }
    None
}

/// Scans a balanced JSON array starting at `b[i] == b'['`, returning `end_exclusive`.
fn scan_json_array(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'[') {
        return None;
    }
    let mut depth = 0usize;
    let mut j = i;
    while j < b.len() {
        match b[j] {
            b'"' => {
                let (end, _) = scan_json_str(b, j)?;
                j = end;
            }
            b'[' => {
                depth += 1;
                j += 1;
            }
            b']' => {
                depth -= 1;
                j += 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => j += 1,
        }
    }
    None
}

impl Index {
    fn unpack(bytes: &[u8]) -> Index {
        // The data ships inside the binary; if it cannot be read the build is broken, and an
        // empty library (every search empty) is the honest result rather than a crash.
        let Ok(raw) = miniz_oxide::inflate::decompress_to_vec_zlib(bytes) else { return Index::default() };
        let b = raw.as_slice();
        let mut i = skip_ws(b, 0);
        if b.get(i) != Some(&b'[') {
            return Index::default();
        }
        i += 1;

        let mut norm_buf = String::with_capacity(raw.len() / 24);
        let mut name_buf = String::with_capacity(raw.len() / 20);
        let mut entries: Vec<Entry> = Vec::with_capacity(1024);

        loop {
            i = skip_ws(b, i);
            match b.get(i) {
                Some(&b']') | None => break,
                Some(&b',') => {
                    i += 1;
                    continue;
                }
                Some(&b'[') => i += 1,
                _ => return Index::default(),
            }
            i = skip_ws(b, i);
            let Some((str_end, escaped)) = scan_json_str(b, i) else { return Index::default() };
            let name_owned: String;
            let name: &str = if escaped {
                let Ok(s) = serde_json::from_slice::<String>(&b[i..str_end]) else { return Index::default() };
                name_owned = s;
                &name_owned
            } else {
                let Ok(s) = std::str::from_utf8(&b[i + 1..str_end - 1]) else { return Index::default() };
                s
            };
            i = skip_ws(b, str_end);
            if b.get(i) != Some(&b',') {
                return Index::default();
            }
            i = skip_ws(b, i + 1);
            let shapes_start = i;
            let Some(shapes_end) = scan_json_array(b, i) else { return Index::default() };
            i = skip_ws(b, shapes_end);
            if b.get(i) != Some(&b']') {
                return Index::default();
            }
            i += 1;

            let name_start = name_buf.len() as u32;
            name_buf.push_str(name);
            let name_len = (name_buf.len() as u32 - name_start) as u16;

            let norm_start = norm_buf.len() as u32;
            for c in name.chars().filter(char::is_ascii_alphanumeric) {
                norm_buf.push(c.to_ascii_lowercase());
            }
            let norm_len = (norm_buf.len() as u32 - norm_start) as u16;

            entries.push(Entry {
                norm_start,
                norm_len,
                name_start,
                name_len,
                shapes_start: shapes_start as u32,
                shapes_end: shapes_end as u32,
            });
        }

        // Drop the inflated JSON buffer before returning so search-only workloads keep ~300 KiB
        // instead of ~30 MiB of eagerly parsed shapes.
        drop(raw);

        entries.sort_unstable_by(|a, b| {
            let ka = &norm_buf[a.norm_start as usize..a.norm_start as usize + a.norm_len as usize];
            let kb = &norm_buf[b.norm_start as usize..b.norm_start as usize + b.norm_len as usize];
            ka.cmp(kb)
        });
        entries.dedup_by(|a, b| {
            let ka = &norm_buf[a.norm_start as usize..a.norm_start as usize + a.norm_len as usize];
            let kb = &norm_buf[b.norm_start as usize..b.norm_start as usize + b.norm_len as usize];
            ka == kb
        });

        Index {
            norm_buf: norm_buf.into_boxed_str(),
            name_buf: name_buf.into_boxed_str(),
            entries: entries.into_boxed_slice(),
        }
    }

    fn norm(&self, e: &Entry) -> &str {
        &self.norm_buf[e.norm_start as usize..e.norm_start as usize + e.norm_len as usize]
    }

    fn name(&self, e: &Entry) -> &str {
        &self.name_buf[e.name_start as usize..e.name_start as usize + e.name_len as usize]
    }

    fn get(&self, key: &str) -> Option<Entry> {
        self.entries
            .binary_search_by(|e| self.norm(e).cmp(key))
            .ok()
            .map(|i| self.entries[i])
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
        .flat_map(|l| {
            let idx = l.index();
            idx.entries
                .iter()
                .filter(|e| idx.norm(e).contains(&needle))
                .map(move |e| Match { library: l, name: idx.name(e).to_owned() })
        })
        .collect();
    let lib_rank = |l: Library| Library::ALL.iter().position(|&x| x == l).unwrap_or(usize::MAX);
    let cmp = |a: &Match, b: &Match| {
        a.name
            .len()
            .cmp(&b.name.len())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| lib_rank(a.library).cmp(&lib_rank(b.library)))
    };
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
    library.index().entries.len()
}

pub fn icon(library: Library, name: &str) -> Option<Icon> {
    let idx = library.index();
    let entry = idx.get(&normalize(name))?;
    let raw = library.raw_json();
    let slice = raw.get(entry.shapes_start as usize..entry.shapes_end as usize)?;
    let shapes = serde_json::from_slice::<Vec<Shape>>(slice).ok()?;
    Some(Icon { name: idx.name(&entry).to_owned(), shapes })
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

/// Resolve an inline icon to the same editable SVG as the editor's icon picker.
pub fn inline_icon(library: &str, name: &str) -> Option<sheet_model::html::InlineIcon> {
    let library = Library::parse(library)?;
    let icon = icon(library, name)?;
    let attributes = svg_attributes(library, &icon, library.default_stroke());
    Some(sheet_model::html::InlineIcon { attributes, shapes: icon.shapes })
}

fn svg_attributes(library: Library, icon: &Icon, stroke: f64) -> sheet_model::Props {
    let mut attributes = sheet_model::Props::new();
    for (k, v) in [
        ("viewBox", "0 0 24 24".to_owned()),
        ("fill", "none".to_owned()),
        ("stroke", "currentColor".to_owned()),
        ("stroke-width", num(stroke)),
        ("stroke-linecap", "round".to_owned()),
        ("stroke-linejoin", "round".to_owned()),
        ("aria-label", icon.name.clone()),
        ("data-icon-library", library.id().to_owned()),
        ("data-icon-name", icon.name.clone()),
    ] {
        attributes.insert(k.into(), v);
    }
    attributes
}

/// The svg node followed by one child per shape, in `node.insert` order.
pub fn nodes(library: Library, name: &str, opts: &Options) -> Option<Vec<Node>> {
    let icon = icon(library, name)?;
    let size = opts.size.unwrap_or(24.0);
    let attributes = svg_attributes(library, &icon, opts.stroke_width.unwrap_or(library.default_stroke()));
    let mut styles = sheet_model::Props::new();
    if let Some((x, y)) = opts.at {
        styles.insert("position".into(), "absolute".to_owned());
        styles.insert("left".into(), format!("{}px", num(x)));
        styles.insert("top".into(), format!("{}px", num(y)));
    }
    styles.insert("width".into(), format!("{}px", num(size)));
    styles.insert("height".into(), format!("{}px", num(size)));
    if let Some(c) = &opts.color {
        styles.insert("color".into(), c.clone());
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
        styles.insert("color".into(), Some(c.clone()));
    }
    if let Some(s) = style.size {
        styles.insert("width".into(), Some(format!("{}px", num(s))));
        styles.insert("height".into(), Some(format!("{}px", num(s))));
    }
    if let Some(w) = style.stroke_width {
        attributes.insert("stroke-width".into(), Some(num(w)));
    }
    if styles.is_empty() && attributes.is_empty() {
        return None;
    }
    Some(Operation::NodePatch { id: id.to_owned(), patch: NodePatch::Element { tag: None, attributes, styles } })
}

#[cfg(test)]
mod tests;
