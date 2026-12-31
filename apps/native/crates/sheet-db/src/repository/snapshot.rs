//! A design as files. The file inventory is derived from the authored roots,
//! never from filesystem paths supplied by a document.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use sheet_model::{Document, Node, assets};

use super::{Result, error, safe_key};

pub(super) const MAX_BYTES: u64 = 512 * 1024 * 1024;

/// The version that new design folders have. A folder keeps the one it has until
/// [`crate::Db::upgrade_project`], because an older Sheet can't open a newer one.
///
/// 1. Each image has a file named after its ID.
/// 2. Each distinct image has a file named after its contents. A layer's ID is only its key.
pub(super) const FORMAT: u32 = 2;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Header {
    pub format: u32,
    pub model: String,
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub metadata: sheet_model::Metadata,
    /// Image ID to [`image_entry`].
    pub assets: BTreeMap<String, String>,
}

#[derive(Clone)]
pub struct Snapshot {
    pub document: Document,
    pub assets: BTreeMap<String, (String, Arc<[u8]>)>,
    /// The image files it was read from.
    pub(super) images: BTreeSet<String>,
    /// The version of its files.
    pub(super) format: u32,
}

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn json(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(error)?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub(super) const CONFLICT: &str = "A merge left conflicts in this design’s files.";

pub(super) fn conflicted(bytes: &[u8]) -> bool {
    bytes.split(|&b| b == b'\n').any(|line| line.starts_with(b"<<<<<<<"))
}

pub(super) fn parse<T: serde::de::DeserializeOwned>(path: &str, bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|e| if conflicted(bytes) { error(CONFLICT) } else { error(format!("Invalid {path} ({e}). Resolve the file in Git and retry.")) })
}

/// The layers of a frame's file, and those that say their ID, as all do in version 1. Layers of
/// both versions can be in one file after a merge.
pub(super) fn parse_frame(path: &str, bytes: &[u8]) -> Result<(BTreeMap<String, Node>, BTreeSet<String>)> {
    let invalid = || error(format!("Invalid or duplicate layer in {path}."));
    let (nodes, named) = match serde_json::from_slice::<BTreeMap<String, Node>>(bytes) {
        Ok(nodes) => {
            let named = nodes.keys().cloned().collect();
            (nodes, named)
        }
        Err(_) => {
            #[derive(Deserialize)]
            struct Id {
                id: Option<serde::de::IgnoredAny>,
            }
            let layers: BTreeMap<String, Box<RawValue>> = parse(path, bytes)?;
            let mut named = BTreeSet::new();
            let layer = |(id, raw): (String, Box<RawValue>)| {
                let failed = |e: serde_json::Error| error(format!("Invalid layer {id} in {path} ({e}). Resolve the file in Git and retry."));
                let node = if serde_json::from_str::<Id>(raw.get()).map_err(failed)?.id.is_some() {
                    named.insert(id.clone());
                    serde_json::from_str(raw.get())
                } else {
                    // Not through a map, which would drop a declaration that is there twice.
                    let rest = raw.get().strip_prefix('{').ok_or_else(invalid)?;
                    serde_json::from_str(&format!("{{\"id\":{},{rest}", serde_json::Value::from(id.as_str())))
                };
                let node: Node = node.map_err(failed)?;
                Ok((id, node))
            };
            (layers.into_iter().map(layer).collect::<Result<_>>()?, named)
        }
    };
    if nodes.iter().any(|(id, node)| node.id() != id) { Err(invalid()) } else { Ok((nodes, named)) }
}

/// `named` tells which layers say their ID.
pub(super) fn frame_json(nodes: &BTreeMap<&String, &Node>, named: impl Fn(&str) -> bool) -> Result<Vec<u8>> {
    if nodes.keys().all(|id| named(id)) {
        return json(nodes);
    }
    let layer = |(id, node): (&&String, &&Node)| {
        let mut layer = serde_json::to_value(node).map_err(error)?;
        if !named(id) {
            layer.as_object_mut().and_then(|fields| fields.shift_remove("id"));
        }
        Ok(((*id).clone(), layer))
    };
    json(&nodes.iter().map(layer).collect::<Result<BTreeMap<_, _>>>()?)
}

pub(super) fn file_key(id: &str) -> String {
    if safe_key(id) && id.bytes().all(|b| !b.is_ascii_uppercase()) { format!("root-{id}") } else { format!("id-{:x}", Sha256::digest(id)) }
}

fn roots(doc: &Document) -> impl Iterator<Item = &String> {
    doc.roots.iter().chain(doc.components.values().flat_map(|c| &c.template_root_ids))
}

impl Snapshot {
    /// Files the design does not list belong to the user and stay out. `lost` finds the
    /// contents of a file that is not in `files`.
    pub(super) fn from_files(dir: &Path, mut files: BTreeMap<String, Vec<u8>>, lost: impl Fn(&str) -> Result<Option<Vec<u8>>>) -> Result<Self> {
        // One budget for the files that are there and the ones found in the history.
        let mut left = MAX_BYTES.saturating_sub(files.values().map(|bytes| bytes.len() as u64).sum());
        let (document, entries, format) = read_document(dir, &mut files)?;
        let mut assets = BTreeMap::new();
        let mut checked: BTreeMap<String, Arc<[u8]>> = BTreeMap::new();
        for id in assets::references(&document) {
            let entry = entries.get(&*id).ok_or_else(|| unlisted(&id))?;
            let path = asset_path(&id, entry)?;
            let bytes = match checked.get(&path) {
                Some(bytes) => bytes,
                None => {
                    let bytes = match (files.remove(&path), image_digest(entry)) {
                        (Some(bytes), _) => Some(bytes),
                        (None, Some(digest)) => {
                            let found = lost(digest)?;
                            left = left.checked_sub(found.as_ref().map_or(0, Vec::len) as u64).ok_or_else(|| error("Design exceeds 512 MiB."))?;
                            found
                        }
                        (None, None) => None,
                    };
                    let bytes = image_bytes(&path, entry, bytes.ok_or_else(|| missing(&path, dir))?)?;
                    checked.entry(path).or_insert(bytes.into())
                }
            };
            assets.insert(id.to_string(), (media_type(entry).to_owned(), bytes.clone()));
        }
        Ok(Self { document, assets, images: checked.into_keys().collect(), format })
    }
}

pub(super) fn unlisted(id: &str) -> crate::DbError {
    error(format!("document.json does not list image {id}. Add it under assets."))
}

fn missing(key: &str, dir: &Path) -> crate::DbError {
    error(format!("Missing {key} in {}. Check out the complete design.", dir.display()))
}

/// Takes a design's JSON files out of `files`. Returns the document, the
/// entry of each image it lists and the version; other files stay in `files`.
pub(super) fn read_document(dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) -> Result<(Document, BTreeMap<String, String>, u32)> {
    let mut take = |key: &str| files.remove(key).ok_or_else(|| missing(key, dir));
    let header: Header = parse("document.json", &take("document.json")?)?;
    if !(1..=FORMAT).contains(&header.format) || !safe_key(&header.id) || !header.id.starts_with("design_") {
        return Err(error("Unrecognized design folder or file version. Check the folder name and update Sheet."));
    }
    let mut doc = Document::empty(header.id, header.name, 0.);
    doc.schema_version = header.schema_version;
    doc.model = header.model;
    doc.metadata = header.metadata;
    doc.stylesheets = parse("styles.json", &take("styles.json")?)?;
    doc.components = parse("components.json", &take("components.json")?)?;
    doc.instances = parse("instances.json", &take("instances.json")?)?;
    doc.adopt_legacy_declaration_order();
    if header.assets.iter().any(|(id, entry)| asset_path(id, entry).is_err() || !entry.starts_with("image/")) {
        return Err(error("Invalid image entry in document.json."));
    }
    let frames: Vec<_> = files.keys().filter(|f| f.starts_with("frames/") && f.ends_with(".json")).cloned().collect();
    for file in frames {
        let Some(bytes) = files.remove(&file) else { continue };
        let (nodes, _) = parse_frame(&file, &bytes)?;
        if !nodes.keys().any(|id| file == format!("frames/{}.json", file_key(id))) {
            return Err(error(format!("Missing root in {file}.")));
        }
        for (id, node) in nodes {
            if doc.nodes.insert(id, node).is_some() {
                return Err(error(format!("Invalid or duplicate layer in {file}.")));
            }
        }
    }
    doc.sync_orders();
    validate(&doc)?;
    Ok((doc, header.assets, header.format))
}

/// Every JSON file of a design. Images are written separately, at `asset_path`.
pub(super) fn write_document(doc: &Document, format: u32, assets: BTreeMap<String, String>, mut emit: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<()> {
    let mut metadata = doc.metadata.clone();
    // The editor's save clock and migration diagnostics are local.
    metadata.created_at = 0.;
    metadata.updated_at = 0.;
    metadata.migrated_from = None;
    metadata.migration_warnings = None;
    let header = Header {
        format,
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
            emit(&format!("frames/{}.json", file_key(frame)), &frame_json(&nodes, |_| format == 1)?)?;
        }
    }
    if written.len() != doc.nodes.len() {
        return Err(error("Unreachable layers. Repair the design before writing it."));
    }
    Ok(())
}

const DIGEST: &str = ";sha256=";

/// How `document.json` lists an image: `image/png` in version 1, `image/png;sha256=…` since.
/// It is one string so that Git never puts together halves of two entries.
pub(super) fn image_entry(format: u32, media: &str, digest: &str) -> String {
    if format == 1 { media.to_owned() } else { format!("{media}{DIGEST}{digest}") }
}

pub(super) fn media_type(entry: &str) -> &str {
    entry.split_once(DIGEST).map_or(entry, |(media, _)| media)
}

pub(super) fn image_digest(entry: &str) -> Option<&str> {
    entry.split_once(DIGEST).map(|(_, digest)| digest)
}

/// Where image `id` is. The entry decides, not the folder's version: a merge of two versions
/// leaves entries of both.
pub(super) fn asset_path(id: &str, entry: &str) -> Result<String> {
    if !safe_key(id) {
        return Err(error("Invalid asset identifier."));
    }
    match image_digest(entry) {
        None => Ok(format!("assets/{}", file_key(id))),
        Some(digest) if digest.len() == 64 && digest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) => Ok(format!("assets/sha256-{digest}")),
        Some(_) => Err(error("Invalid image entry in document.json.")),
    }
}

/// What the file of an image has. Git can change the line endings of an SVG in a checkout, so a
/// name that has to match the contents needs one kind.
pub(super) fn file_bytes(format: u32, media: &str, bytes: Vec<u8>) -> Vec<u8> {
    if format == 1 || media != "image/svg+xml" || !bytes.contains(&b'\r') {
        return bytes;
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut bytes = bytes.into_iter().peekable();
    // Line breaks as XML reads them. No `\r` is left, so doing it again changes nothing.
    while let Some(byte) = bytes.next() {
        if byte != b'\r' {
            out.push(byte);
        } else if bytes.peek() != Some(&b'\n') {
            out.push(b'\n');
        }
    }
    out
}

/// Whether two images are one, whatever line endings a checkout gave them.
pub(super) fn same_image((media, bytes): (&str, &[u8]), (other, others): (&str, &[u8])) -> bool {
    media == other && (bytes == others || file_bytes(FORMAT, media, bytes.to_vec()) == file_bytes(FORMAT, other, others.to_vec()))
}

/// Whether `digest` names a file with these contents, which can be an SVG that Git changed.
pub(super) fn is_named(bytes: &[u8], name: &str) -> bool {
    digest(bytes) == name || digest(&file_bytes(FORMAT, "image/svg+xml", bytes.to_vec())) == name
}

pub(super) fn is_lfs_pointer(bytes: &[u8]) -> bool {
    bytes.starts_with(b"version https://git-lfs")
}

/// The image that `entry` lists, from the bytes of its file.
pub(super) fn image_bytes(path: &str, entry: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let Some(name) = image_digest(entry) else { return Ok(bytes) };
    let lfs = is_lfs_pointer(&bytes);
    let bytes = file_bytes(FORMAT, media_type(entry), bytes);
    if digest(&bytes) == name {
        Ok(bytes)
    } else if lfs {
        Err(error(format!("{path} is a Git LFS pointer. Run git lfs pull. Sheet can't read images in Git LFS from commits.")))
    } else {
        Err(error(format!("{path} is not the image its name says. Restore the file from the commit that added it, then replace the image in Sheet.")))
    }
}

pub(super) fn validate(doc: &Document) -> Result<()> {
    // Validate parent chains before model code traverses them. Detached cycles
    // are unreachable from a root and must not enter the library.
    if doc.nodes.len() > sheet_model::MAX_NODES {
        return Err(error("Too many layers in the design."));
    }
    let index = doc.index();
    let mut seen = BTreeSet::new();
    let mut stack: Vec<_> = roots(doc).collect();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) || !doc.nodes.contains_key(id) {
            return Err(error("Invalid layer hierarchy."));
        }
        stack.extend(index.children(id));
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
