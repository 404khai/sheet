//! Portable checkpoints. The file inventory is derived from the authored roots,
//! never from filesystem paths supplied by a document.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sheet_model::{Document, Node, assets};

use super::{Result, error, io, safe_key};
use crate::Db;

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

fn parse<T: serde::de::DeserializeOwned>(path: &str, bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|e| error(format!("Invalid {path} ({e}). Resolve the file in Git and retry.")))
}

fn file_key(id: &str) -> String {
    if safe_key(id) && id.bytes().all(|b| !b.is_ascii_uppercase()) { format!("root-{id}") } else { format!("id-{:x}", Sha256::digest(id)) }
}

fn roots(doc: &Document) -> impl Iterator<Item = &String> {
    doc.roots.iter().chain(doc.components.values().flat_map(|c| &c.template_root_ids))
}

impl Snapshot {
    pub(super) fn collect(db: &Db, document: Document) -> Result<Self> {
        validate(&document)?;
        let mut assets = BTreeMap::new();
        let mut left = MAX_BYTES;
        for id in assets::references(&document) {
            let data = db.asset_bytes(&id)?.ok_or_else(|| error(format!("Missing asset {id}. Restore it before writing the design.")))?;
            left = left.checked_sub(data.1.len() as u64).ok_or_else(too_large)?;
            assets.insert(id.into(), data);
        }
        Ok(Self { document, assets })
    }

    fn files(&self, mut emit: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<()> {
        let doc = &self.document;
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
            assets: self.assets.iter().map(|(id, (mime, _))| (id.clone(), mime.clone())).collect(),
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
        for (id, (_, bytes)) in &self.assets {
            if !safe_key(id) {
                return Err(error("Invalid asset identifier."));
            }
            emit(&format!("assets/{}", file_key(id)), bytes)?;
        }
        Ok(())
    }

    pub(super) fn write(&self, dir: &Path) -> Result<()> {
        let mut left = MAX_BYTES;
        self.files(|path, bytes| {
            left = left.checked_sub(bytes.len() as u64).ok_or_else(too_large)?;
            let file = dir.join(path);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).map_err(io)?;
            }
            fs::write(&file, bytes).map_err(io)
        })
    }

    /// Reject unexpected files, symlinks and malformed topology before importing
    /// or replacing a directory. Never follow a link into the user's filesystem.
    pub(super) fn read(dir: &Path) -> Result<(Self, String)> {
        let mut files = BTreeMap::new();
        let digest = scan(dir, Some(&mut files))?;
        Ok((Self::from_files(dir, files)?, digest))
    }

    pub(super) fn from_files(dir: &Path, mut files: BTreeMap<String, Vec<u8>>) -> Result<Self> {
        let mut take = |key: &str| files.remove(key).ok_or_else(|| error(format!("Missing {key} in {}. Check out the complete design.", dir.display())));
        let header: Header = parse("document.json", &take("document.json")?)?;
        if header.format != 1 || !safe_key(&header.id) || !header.id.starts_with("design_") || dir.file_name() != Some(header.id.as_ref()) {
            return Err(error("Unrecognized design folder or checkpoint version. Check the folder name and update Sheet."));
        }
        let mut doc = Document::empty(header.id, header.name, 0.);
        doc.schema_version = header.schema_version;
        doc.model = header.model;
        doc.metadata = header.metadata;
        doc.stylesheets = parse("styles.json", &take("styles.json")?)?;
        doc.components = parse("components.json", &take("components.json")?)?;
        doc.instances = parse("instances.json", &take("instances.json")?)?;
        let mut assets = BTreeMap::new();
        for (id, mime) in header.assets {
            if !safe_key(&id) || !mime.starts_with("image/") {
                return Err(error("Invalid image entry in document.json."));
            }
            let bytes = take(&format!("assets/{}", file_key(&id)))?;
            assets.insert(id, (mime, bytes));
        }
        for (file, bytes) in files {
            if !file.starts_with("frames/") || !file.ends_with(".json") {
                return Err(error(format!("Unexpected file {file}. Move it outside the design folder first.")));
            }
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
        if assets::references(&doc) != assets.keys().map(|id| id.as_str().into()).collect() {
            return Err(error("The referenced assets differ from document.json. Include every required image."));
        }
        Ok(Self { document: doc, assets })
    }
}

fn validate(doc: &Document) -> Result<()> {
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

fn too_large() -> crate::DbError {
    error("The design exceeds 512 MiB. Reduce its assets before sharing with Git.")
}

pub(super) fn fingerprint(dir: &Path) -> Result<String> {
    scan(dir, None)
}

pub(super) fn hash_entry(hash: &mut Sha256, path: &str, size: u64) {
    hash.update((path.len() as u64).to_le_bytes());
    hash.update(path);
    hash.update(size.to_le_bytes());
}

/// Status checks stream assets through the digest. Only an actual import
/// needs to keep their bytes for the SQLite transaction.
fn scan(dir: &Path, mut contents: Option<&mut BTreeMap<String, Vec<u8>>>) -> Result<String> {
    let mut files = BTreeMap::new();
    let mut left = MAX_BYTES;
    let mut folders = vec![String::new()];
    if !dir.symlink_metadata().map_err(io)?.is_dir() {
        return Err(error("Select a real design directory, without symbolic links."));
    }
    while let Some(prefix) = folders.pop() {
        for entry in fs::read_dir(dir.join(&prefix)).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name().into_string().map_err(|_| error("Non-UTF-8 path inside the design."))?;
            let key = format!("{prefix}{name}");
            let kind = entry.file_type().map_err(io)?;
            if kind.is_dir() && matches!(key.as_str(), "frames" | "assets") {
                folders.push(format!("{key}/"));
            } else if kind.is_file() && files.len() < sheet_model::MAX_NODES * 2 + 4 {
                let size = entry.metadata().map_err(io)?.len();
                left = left.checked_sub(size).ok_or_else(too_large)?;
                files.insert(key, size);
            } else {
                return Err(error(format!("Unexpected path {key}. Remove links and unrelated folders from the design.")));
            }
        }
    }
    let mut hash = Sha256::new();
    for (path, size) in files {
        let mut input = fs::File::open(dir.join(&path)).map_err(io)?.take(size + 1);
        hash_entry(&mut hash, &path, size);
        let read = if let Some(data) = &mut contents {
            let mut bytes = Vec::with_capacity(size as usize);
            let read = input.read_to_end(&mut bytes).map_err(io)?;
            hash.update(&bytes);
            data.insert(path, bytes);
            read as u64
        } else {
            std::io::copy(&mut input, &mut hash).map_err(io)?
        };
        if read != size {
            return Err(error("The checkout changed while reading. Refresh History and retry."));
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}
