//! The icon libraries (Hugeicons free, Lucide, Phosphor) agents and the Icons panel insert from: search
//! by name, the svg nodes an icon becomes, and the patch that restyles one.
//!
//! `data/<library>.json.z` (`phosphor-<variant>.json.z` for Phosphor) is zlib-compressed JSON, `[[name, [[tag, {attr: value}], …]], …]`,
//! taken from `@hugeicons/core-free-icons` 4.3.5 (MIT), `lucide` 1.48.0 (ISC) and
//! `@phosphor-icons/core` 2.1.1 (MIT); their licences sit beside the data.

#![forbid(unsafe_code)]

pub mod svg;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use sheet_model::ops::NodePatch;
use sheet_model::{Document, ElementNode, Namespace, Node, NodeId, Operation};

/// How heavy an icon is drawn, or how it is filled. Every library has `Regular`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Variant {
    Thin,
    Light,
    #[default]
    Regular,
    Bold,
    Fill,
    Duotone,
}

impl Variant {
    pub const ALL: [Variant; 6] = [Variant::Thin, Variant::Light, Variant::Regular, Variant::Bold, Variant::Fill, Variant::Duotone];

    pub fn id(self) -> &'static str {
        match self {
            Variant::Thin => "thin",
            Variant::Light => "light",
            Variant::Regular => "regular",
            Variant::Bold => "bold",
            Variant::Fill => "fill",
            Variant::Duotone => "duotone",
        }
    }

    pub fn parse(id: &str) -> Option<Variant> {
        Variant::ALL.into_iter().find(|v| v.id() == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Library {
    Hugeicons,
    Lucide,
    Phosphor,
}

/// Every packed file: one for each outline library, then one for each Phosphor variant.
const PACKS: usize = 8;

impl Library {
    pub const ALL: [Library; 3] = [Library::Hugeicons, Library::Lucide, Library::Phosphor];

    pub fn id(self) -> &'static str {
        match self {
            Library::Hugeicons => "hugeicons",
            Library::Lucide => "lucide",
            Library::Phosphor => "phosphor",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Library::Hugeicons => "Hugeicons",
            Library::Lucide => "Lucide",
            Library::Phosphor => "Phosphor",
        }
    }

    pub fn parse(id: &str) -> Option<Library> {
        Library::ALL.into_iter().find(|l| l.id() == id)
    }

    /// Every library id, for messages: `hugeicons, lucide or phosphor`.
    pub fn choices() -> String {
        choices(&Library::ALL.map(Library::id))
    }

    /// The variants this library draws, lightest first.
    pub fn variants(self) -> &'static [Variant] {
        match self {
            Library::Hugeicons | Library::Lucide => &[Variant::Regular],
            Library::Phosphor => &Variant::ALL,
        }
    }

    pub fn has(self, variant: Variant) -> bool {
        self.variants().contains(&variant)
    }

    /// The outline weight an icon is inserted with when none is asked for; `None` when its
    /// shapes are filled and have no outline to widen.
    pub fn stroke(self) -> Option<f64> {
        match self {
            Library::Hugeicons => Some(1.5),
            Library::Lucide => Some(2.0),
            Library::Phosphor => None,
        }
    }

    /// The side of the square its shapes are drawn in.
    pub fn view_box(self) -> f32 {
        match self {
            Library::Hugeicons | Library::Lucide => 24.0,
            Library::Phosphor => 256.0,
        }
    }

    /// The place among [`FILES`] of the packed file holding `variant`.
    fn pack(self, variant: Variant) -> usize {
        match (self, variant) {
            (Library::Hugeicons, _) => 0,
            (Library::Lucide, _) => 1,
            (Library::Phosphor, Variant::Thin) => 2,
            (Library::Phosphor, Variant::Light) => 3,
            (Library::Phosphor, Variant::Regular) => 4,
            (Library::Phosphor, Variant::Bold) => 5,
            (Library::Phosphor, Variant::Fill) => 6,
            (Library::Phosphor, Variant::Duotone) => 7,
        }
    }

    fn index(self, variant: Variant) -> &'static Index {
        static INDEXES: [OnceLock<Index>; PACKS] = [const { OnceLock::new() }; PACKS];
        static NONE: OnceLock<Index> = OnceLock::new();
        let at = self.pack(variant);
        match packed(at) {
            Some(bytes) => INDEXES[at].get_or_init(|| Index::unpack(bytes)),
            None => NONE.get_or_init(Index::default),
        }
    }

    fn raw_json(self, variant: Variant) -> &'static [u8] {
        static RAW: [OnceLock<Box<[u8]>>; PACKS] = [const { OnceLock::new() }; PACKS];
        let at = self.pack(variant);
        let Some(bytes) = packed(at) else { return &[] };
        RAW[at].get_or_init(|| {
            miniz_oxide::inflate::decompress_to_vec_zlib(bytes)
                .map(Vec::into_boxed_slice)
                .unwrap_or_default()
        })
    }
}

/// The packed files in `data/`, which the web version is served by name.
pub const FILES: [&str; PACKS] = [
    "hugeicons.json.z", "lucide.json.z", "phosphor-thin.json.z", "phosphor-light.json.z",
    "phosphor-regular.json.z", "phosphor-bold.json.z", "phosphor-fill.json.z", "phosphor-duotone.json.z",
];

#[cfg(not(target_arch = "wasm32"))]
fn packed(at: usize) -> Option<&'static [u8]> {
    static DATA: [&[u8]; PACKS] = [
        include_bytes!("../data/hugeicons.json.z"),
        include_bytes!("../data/lucide.json.z"),
        include_bytes!("../data/phosphor-thin.json.z"),
        include_bytes!("../data/phosphor-light.json.z"),
        include_bytes!("../data/phosphor-regular.json.z"),
        include_bytes!("../data/phosphor-bold.json.z"),
        include_bytes!("../data/phosphor-fill.json.z"),
        include_bytes!("../data/phosphor-duotone.json.z"),
    ];
    DATA.get(at).copied()
}

/// One of [`FILES`], for the web version's page.
#[cfg(not(target_arch = "wasm32"))]
pub fn file(name: &str) -> Option<&'static [u8]> {
    packed(FILES.iter().position(|file| *file == name)?)
}

#[cfg(target_arch = "wasm32")]
pub use late::{arrived, failed, loading, on_missing, retry, supply, want_all};
#[cfg(target_arch = "wasm32")]
use late::packed;

#[cfg(not(target_arch = "wasm32"))]
pub const fn loading() -> bool { false }

#[cfg(not(target_arch = "wasm32"))]
pub const fn failed(_: Option<Library>, _: Variant) -> bool { false }

#[cfg(not(target_arch = "wasm32"))]
pub fn retry() {}

#[cfg(not(target_arch = "wasm32"))]
pub const fn arrived() -> usize { PACKS }

/// A page would wait for 2.6 MB of icons before it opened, so there they come once they are used.
#[cfg(any(test, target_arch = "wasm32"))]
mod late {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU8, Ordering};

    use super::{FILES, Library, PACKS, Variant};

    type Ask = Box<dyn Fn(&'static str) + Send + Sync>;

    static HELD: [OnceLock<Box<[u8]>>; PACKS] = [const { OnceLock::new() }; PACKS];
    const IDLE: u8 = 0;
    const LOADING: u8 = 1;
    const FAILED: u8 = 2;
    static REQUEST: [AtomicU8; PACKS] = [const { AtomicU8::new(IDLE) }; PACKS];
    static ASK: OnceLock<Ask> = OnceLock::new();

    /// Called with the name of each file as it is first needed.
    pub fn on_missing(ask: impl Fn(&'static str) + Send + Sync + 'static) { let _ = ASK.set(Box::new(ask)); }

    /// Keep a failure distinct from an unrequested file. Redrawing the search must not restart it.
    pub fn supply(name: &str, bytes: Option<Vec<u8>>) {
        let Some(at) = FILES.iter().position(|file| *file == name) else { return };
        let state = if let Some(bytes) = bytes { let _ = HELD[at].set(bytes.into()); IDLE } else { FAILED };
        REQUEST[at].store(state, Ordering::Relaxed);
    }

    pub fn want_all() { for at in 0..PACKS { packed(at); } }

    /// Whether icons are still on their way.
    pub fn loading() -> bool { REQUEST.iter().any(|r| r.load(Ordering::Relaxed) == LOADING) }

    pub fn failed(library: Option<Library>, variant: Variant) -> bool {
        Library::ALL.into_iter().any(|l| library.is_none_or(|only| only == l) && l.has(variant)
            && REQUEST[l.pack(variant)].load(Ordering::Relaxed) == FAILED)
    }

    pub fn retry() {
        for (at, request) in REQUEST.iter().enumerate() {
            if request.load(Ordering::Relaxed) == FAILED {
                request.store(IDLE, Ordering::Relaxed);
                packed(at);
            }
        }
    }

    /// How many files are here. What a search finds grows with it.
    pub fn arrived() -> usize { HELD.iter().filter(|held| held.get().is_some()).count() }

    pub(super) fn packed(at: usize) -> Option<&'static [u8]> {
        if let Some(bytes) = HELD[at].get() { return Some(bytes); }
        if let Some(ask) = ASK.get() && REQUEST[at].compare_exchange(IDLE, LOADING, Ordering::Relaxed, Ordering::Relaxed).is_ok() { ask(FILES[at]); }
        None
    }
}

/// `a, b or c`.
fn choices(ids: &[&str]) -> String {
    match ids {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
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
    search_variant(query, library, Variant::Regular, limit)
}

/// `search` over only the libraries that draw `variant`.
pub fn search_variant(query: &str, library: Option<Library>, variant: Variant, limit: usize) -> Vec<Match> {
    let needle = normalize(query);
    let mut out: Vec<Match> = Library::ALL
        .into_iter()
        .filter(|l| library.is_none_or(|only| only == *l) && l.has(variant))
        .flat_map(|l| {
            let idx = l.index(variant);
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
    library.index(Variant::Regular).entries.len()
}

/// Exact name lookup using the same index as `icon`, without decoding SVG paths.
pub fn contains(library: Library, name: &str, variant: Variant) -> bool {
    library.has(variant) && library.index(variant).get(&normalize(name)).is_some()
}

/// `None` when the library has no such icon or does not draw `variant`.
pub fn icon(library: Library, name: &str, variant: Variant) -> Option<Icon> {
    if !library.has(variant) {
        return None;
    }
    let idx = library.index(variant);
    let entry = idx.get(&normalize(name))?;
    let raw = library.raw_json(variant);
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
    pub variant: Variant,
    /// Free-positioned at this point of its parent; in the parent's flow when `None`.
    pub at: Option<(f64, f64)>,
}

fn num(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r.fract() == 0.0 { format!("{}", r as i64) } else { format!("{r}") }
}

/// Resolve an inline icon to the same editable SVG as the editor's icon picker.
pub fn inline_icon(library: &str, name: &str, variant: Option<&str>) -> Option<sheet_model::html::InlineIcon> {
    let library = Library::parse(library)?;
    let variant = variant.map_or(Some(Variant::Regular), Variant::parse)?;
    let icon = icon(library, name, variant)?;
    let attributes = svg_attributes(library, &icon, variant, None);
    Some(sheet_model::html::InlineIcon { attributes, shapes: icon.shapes })
}

fn svg_attributes(library: Library, icon: &Icon, variant: Variant, stroke: Option<f64>) -> sheet_model::Props {
    let side = library.view_box();
    let mut attributes = sheet_model::Props::new();
    let mut set = |k: &'static str, v: String| {
        attributes.insert(k.into(), v);
    };
    set("viewBox", format!("0 0 {side} {side}"));
    match library.stroke() {
        Some(default) => {
            set("fill", "none".into());
            set("stroke", "currentColor".into());
            set("stroke-width", num(stroke.unwrap_or(default)));
            set("stroke-linecap", "round".into());
            set("stroke-linejoin", "round".into());
        }
        None => set("fill", "currentColor".into()),
    }
    set("aria-label", icon.name.clone());
    set("data-icon-library", library.id().into());
    set("data-icon-name", icon.name.clone());
    if variant != Variant::Regular {
        set(VARIANT, variant.id().into());
    }
    attributes
}

/// The attribute naming an icon's variant; an icon without it is `Regular`.
const VARIANT: &str = "data-icon-variant";

fn shape_nodes<'a>(svg: &'a str, icon: &'a Icon) -> impl Iterator<Item = Node> + 'a {
    icon.shapes.iter().enumerate().map(|(i, (tag, attrs))| {
        Node::Element(ElementNode {
            id: sheet_model::new_id("element"),
            parent_id: Some(svg.to_owned()),
            order: (i as f64 + 1.0) * 1024.0,
            namespace: Namespace::Svg,
            tag: tag.clone(),
            attributes: attrs.clone(),
            styles: Default::default(),
        })
    })
}

/// The svg node followed by one child per shape, in `node.insert` order.
pub fn nodes(library: Library, name: &str, opts: &Options) -> Option<Vec<Node>> {
    let icon = icon(library, name, opts.variant)?;
    let size = opts.size.unwrap_or(24.0);
    let attributes = svg_attributes(library, &icon, opts.variant, opts.stroke_width);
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
    out.extend(shape_nodes(&svg_id, &icon));
    Some(out)
}

/// Whether `node` is an icon an insert made (an svg tagged with its name).
pub fn is_icon(node: Option<&Node>) -> bool {
    matches!(node, Some(Node::Element(e)) if e.tag == "svg" && e.attributes.contains_key("data-icon-name"))
}

/// The library and name of an icon node.
pub fn info(node: Option<&Node>) -> Option<(Library, String)> {
    let Node::Element(e) = node? else { return None };
    if e.namespace != Namespace::Svg || e.tag != "svg" {
        return None;
    }
    let library = Library::parse(e.attributes.get("data-icon-library")?)?;
    Some((library, e.attributes.get("data-icon-name")?.clone()))
}

/// The variant an icon node is drawn in.
pub fn variant(node: Option<&Node>) -> Variant {
    match node {
        Some(Node::Element(e)) => e.attributes.get(VARIANT).and_then(|v| Variant::parse(v)).unwrap_or_default(),
        _ => Variant::Regular,
    }
}

/// Redraws library icon `id` in `variant`, keeping its size, color and place. The error says
/// why it can't be.
pub fn variant_operations(doc: &Document, id: &str, variant: Variant) -> Result<Vec<Operation>, String> {
    let node = doc.nodes.get(id);
    let (library, name) = info(node).ok_or("Only icons from a library have variants. Nothing was changed.")?;
    let next = icon(library, &name, variant).ok_or_else(|| unavailable(library, &name, variant))?;
    let current = crate::variant(node);
    if current == variant {
        return Ok(Vec::new());
    }
    let index = doc.index();
    let children = index.children(id);
    let original = icon(library, &name, current).ok_or_else(|| unavailable(library, &name, current))?;
    if children.len() != original.shapes.len() || children.iter().zip(&original.shapes).any(|(child, (tag, attrs))| {
        !index.children(child).is_empty() || !doc.element(child).is_some_and(|e| e.tag == *tag && e.attributes.get("d") == attrs.get("d"))
    }) {
        return Err("This icon has edited paths. Insert another copy to choose a different style.".into());
    }
    let mut ops = Vec::new();
    let keep = children.len().min(next.shapes.len());
    for (child, (_, attrs)) in children.iter().rev().zip(next.shapes.iter().rev()) {
        let attributes = ["d", "opacity"].map(|key| (key.into(), attrs.get(key).cloned())).into();
        ops.push(Operation::NodePatch { id: child.clone(), patch: NodePatch::Element { tag: None, attributes, styles: Default::default() } });
    }
    for child in &children[..children.len() - keep] {
        ops.push(Operation::NodeDelete { id: child.clone() });
    }
    if let Some(first) = children.first().and_then(|child| doc.element(child)) {
        let extra = next.shapes.len() - keep;
        for (i, mut node) in shape_nodes(id, &next).take(extra).enumerate() {
            if let Node::Element(path) = &mut node {
                path.order = first.order - (extra - i) as f64;
                if let Some(fill) = first.styles.get("fill") {
                    path.styles.insert("fill".into(), fill.clone());
                }
            }
            ops.push(Operation::NodeInsert { node });
        }
    }
    let attributes = BTreeMap::from([(VARIANT.into(), (variant != Variant::Regular).then(|| variant.id().to_owned()))]);
    ops.push(Operation::NodePatch { id: id.to_owned(), patch: NodePatch::Element { tag: None, attributes, styles: Default::default() } });
    Ok(ops)
}

pub fn replace_operations(doc: &Document, id: &str, library: Library, name: &str, variant: Variant) -> Result<Vec<Operation>, String> {
    let node = doc.nodes.get(id);
    let (old_lib, old_name) = info(node).ok_or("Choose a bundled icon, not a custom SVG. Nothing was changed.")?;
    let next = icon(library, name, variant).ok_or_else(|| unavailable(library, name, variant))?;
    let root = doc.element(id).ok_or("The icon is missing. Read the selection again.")?;
    let old = icon(old_lib, &old_name, crate::variant(node)).ok_or("The original drawing is unavailable. Nothing was changed.")?;
    let index = doc.index();
    let children = index.children(id);
    if children.len() != old.shapes.len() || children.iter().zip(&old.shapes).any(|(child, (tag, attrs))| {
        !index.children(child).is_empty() || !doc.element(child).is_some_and(|e| e.tag == *tag && e.attributes == *attrs && e.styles.is_empty())
    }) {
        return Err("This icon has customized shapes. Insert a separate icon to keep the edits.".into());
    }
    if library == old_lib && next.name == old_name {
        return variant_operations(doc, id, variant);
    }
    let mut fresh = svg_attributes(library, &next, variant, None);
    let paint = |lib| if lib == Library::Phosphor { "fill" } else { "stroke" };
    if let Some(color) = root.attributes.get(paint(old_lib)) {
        fresh.insert(paint(library).into(), color.clone());
    }
    if root.attributes.get("aria-label").is_some_and(|label| label != &old_name) {
        fresh.remove("aria-label");
    }
    let mut attributes: BTreeMap<String, Option<String>> = ["stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", VARIANT]
        .map(|key| (key.to_owned(), None)).into();
    attributes.extend(fresh.into_iter().map(|(k, v)| (k.into(), Some(v))));
    let mut ops = vec![Operation::NodePatch { id: id.to_owned(), patch: NodePatch::Element { tag: None, attributes, styles: Default::default() } }];
    ops.extend(children.iter().map(|child| Operation::NodeDelete { id: child.clone() }));
    ops.extend(shape_nodes(id, &next).map(|node| Operation::NodeInsert { node }));
    Ok(ops)
}

/// Why `icon` found nothing: the variant, or the name with the closest ones.
pub fn unavailable(library: Library, name: &str, variant: Variant) -> String {
    if !library.has(variant) {
        let ids: Vec<&str> = library.variants().iter().map(|v| v.id()).collect();
        return format!("{} has no {} variant; use {}. Nothing was changed.", library.label(), variant.id(), choices(&ids));
    }
    let hints: Vec<String> = search(name, Some(library), 8).into_iter().map(|m| m.name).collect();
    let hints = if hints.is_empty() { "searchIcons with a shorter query".to_owned() } else { hints.join(", ") };
    format!("No {} icon named \"{name}\". Nothing was inserted. Try: {hints}.", library.id())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub color: Option<String>,
    pub size: Option<f64>,
    pub stroke_width: Option<f64>,
}

/// One `node.patch` restyling icon `id`; `None` when the style asks for nothing.
pub fn style_operation(id: &str, style: &Style) -> Option<Operation> {
    let mut styles = sheet_model::PropsPatch::new();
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
