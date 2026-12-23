//! A design as files. The file inventory is derived from the authored roots,
//! never from filesystem paths supplied by a document.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sheet_model::{Document, Node, assets};

use super::{Result, error, safe_key};

pub(super) const MAX_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Header {
    format: u32,
    model: String,
    schema_version: u32,
    id: String,
    name: String,
    metadata: sheet_model::Metadata,
    assets: BTreeMap<String, String>,
}

#[derive(Clone)]
pub struct Snapshot {
    pub document: Document,
    pub assets: BTreeMap<String, (String, Vec<u8>)>,
}

fn json(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut tree = serde_json::to_value(value).map_err(error)?;
    tree.sort_all_objects();
    let mut bytes = serde_json::to_vec_pretty(&tree).map_err(error)?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub(super) const CONFLICT: &str = "A merge left conflicts in this design’s files.";

fn parse<T: serde::de::DeserializeOwned>(path: &str, bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|e| if bytes.split(|&b| b == b'\n').any(|line| line.starts_with(b"<<<<<<< ")) { error(CONFLICT) } else { error(format!("Invalid {path} ({e}). Resolve the file in Git and retry.")) })
}

fn file_key(id: &str) -> String {
    if safe_key(id) && id.bytes().all(|b| !b.is_ascii_uppercase()) { format!("root-{id}") } else { format!("id-{:x}", Sha256::digest(id)) }
}

fn roots(doc: &Document) -> impl Iterator<Item = &String> {
    doc.roots.iter().chain(doc.components.values().flat_map(|c| &c.template_root_ids))
}

impl Snapshot {
    /// Files the design does not list belong to the user and stay out.
    pub(super) fn from_files(dir: &Path, mut files: BTreeMap<String, Vec<u8>>) -> Result<Self> {
        let (document, types) = read_document(dir, &mut files)?;
        let mut assets = BTreeMap::new();
        for id in assets::references(&document) {
            let mime = types.get(&*id).ok_or_else(|| error(format!("document.json does not list image {id}. Add it under assets.")))?;
            let path = asset_path(&id)?;
            let bytes = files.remove(&path).ok_or_else(|| missing(&path, dir))?;
            assets.insert(id.to_string(), (mime.clone(), bytes));
        }
        Ok(Self { document, assets })
    }
}

fn missing(key: &str, dir: &Path) -> crate::DbError {
    error(format!("Missing {key} in {}. Check out the complete design.", dir.display()))
}

/// Takes a design's JSON files out of `files`. Returns the document and the
/// media type of each image it lists; other files stay in `files`.
pub(super) fn read_document(dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) -> Result<(Document, BTreeMap<String, String>)> {
    let mut take = |key: &str| files.remove(key).ok_or_else(|| missing(key, dir));
    let header: Header = parse("document.json", &take("document.json")?)?;
    if header.format != 1 || !safe_key(&header.id) || !header.id.starts_with("design_") {
        return Err(error("Unrecognized design folder or file version. Check the folder name and update Sheet."));
    }
    let mut doc = Document::empty(header.id, header.name, 0.);
    doc.schema_version = header.schema_version;
    doc.model = header.model;
    doc.metadata = header.metadata;
    doc.stylesheets = parse("styles.json", &take("styles.json")?)?;
    doc.components = parse("components.json", &take("components.json")?)?;
    doc.instances = parse("instances.json", &take("instances.json")?)?;
    if header.assets.iter().any(|(id, mime)| !safe_key(id) || !mime.starts_with("image/")) {
        return Err(error("Invalid image entry in document.json."));
    }
    let frames: Vec<_> = files.keys().filter(|f| f.starts_with("frames/") && f.ends_with(".json")).cloned().collect();
    for file in frames {
        let Some(bytes) = files.remove(&file) else { continue };
        let nodes: BTreeMap<String, Node> = parse(&file, &bytes)?;
        if !nodes.keys().any(|id| file == format!("frames/{}.json", file_key(id))) {
            return Err(error(format!("Missing root in {file}.")));
        }
        for (id, node) in nodes {
            if node.id() != id || doc.nodes.insert(id, node).is_some() {
                return Err(error(format!("Invalid or duplicate layer in {file}.")));
            }
        }
    }
    doc.sync_orders();
    validate(&doc)?;
    Ok((doc, header.assets))
}

/// Every JSON file of a design. Images are written separately, at `asset_path`.
pub(super) fn write_document(doc: &Document, assets: BTreeMap<String, String>, mut emit: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<()> {
    let mut metadata = doc.metadata.clone();
    // The editor's save clock and migration diagnostics are local.
    metadata.created_at = 0.;
    metadata.updated_at = 0.;
    metadata.migrated_from = None;
    metadata.migration_warnings = None;
    let header = Header {
        format: 1,
        model: doc.model.clone(),
        schema_version: doc.schema_version,
        id: doc.id.clone(),
        name: doc.name.clone(),
        metadata,
        assets,
    };
    emit("document.json", &json(&header)?)?;
    emit("styles.json", &json(&doc.stylesheets)?)?;
    emit("components.json", &json(&doc.components)?)?;
    emit("instances.json", &json(&doc.instances)?)?;
    let index = doc.index();
    let mut written = BTreeSet::new();
    for root in roots(doc) {
        // Group the children of added pages independently too.
        let page = doc.is_page_node(root);
        let frames = std::iter::once(root).chain(index.children(root).iter().filter(|_| page));
        for frame in frames {
            let mut nodes = BTreeMap::new();
            let mut stack = vec![frame];
            while let Some(id) = stack.pop() {
                let node = doc.nodes.get(id).ok_or_else(|| error(format!("Missing layer {id}.")))?;
                if !written.insert(id) {
                    return Err(error(format!("Repeated layer {id}.")));
                }
                nodes.insert(id, node);
                if !page || frame != root {
                    stack.extend(index.children(id));
                }
            }
            emit(&format!("frames/{}.json", file_key(frame)), &json(&nodes)?)?;
        }
    }
    if written.len() != doc.nodes.len() {
        return Err(error("Unreachable layers. Repair the design before writing it."));
    }
    Ok(())
}

pub(super) fn asset_path(id: &str) -> Result<String> {
    if !safe_key(id) {
        return Err(error("Invalid asset identifier."));
    }
    Ok(format!("assets/{}", file_key(id)))
}

pub(super) fn validate(doc: &Document) -> Result<()> {
    // Validate parent chains before model code traverses them. Detached cycles
    // are unreachable from a root and must not enter the library.
    if doc.nodes.len() > sheet_model::MAX_NODES {
        return Err(error("Too many layers in the design."));
    }
    let index = doc.index();
    let mut seen = BTreeSet::new();
    let mut stack: Vec<_> = roots(doc).map(|id| (id, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        if depth > 512 || !seen.insert(id) || !doc.nodes.contains_key(id) {
            return Err(error("Invalid layer hierarchy or nesting beyond 512 levels."));
        }
        stack.extend(index.children(id).iter().map(|child| (child, depth + 1)));
    }
    if seen.len() != doc.nodes.len() {
        return Err(error("The design contains a cyclic or disconnected layer."));
    }
    if doc.stylesheets.iter().any(|(key, s)| key != &s.id || s.rules.iter().any(|(k, r)| k != &r.id))
        || doc.components.iter().any(|(key, c)| key != &c.id)
        || doc.instances.iter().any(|(key, i)| key != &i.id || !doc.components.contains_key(&i.component_id) || !doc.nodes.contains_key(&i.root_id))
    {
        return Err(error("Invalid stylesheet, component or instance binding."));
    }
    doc.validate_tree().map_err(error)
}
