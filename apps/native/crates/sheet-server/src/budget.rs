//! Response budgets and zero-copy projections for heavy MCP reads.

use std::collections::HashSet;
use std::io;

use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::{Value, json};
use sheet_model::{Document, Index, Metadata};

use crate::tools::{CONTENT_KEY, Out, ToolError};

const FIELDS: [&str; 6] = ["nodes", "roots", "stylesheets", "components", "instances", "metadata"];

/// Parses and deduplicates the `fields` argument for `getWebDocument`.
pub(crate) fn parse_fields(args: &Value) -> Result<Option<Vec<&'static str>>, ToolError> {
    let Some(value) = args.get("fields") else { return Ok(None) };
    let names = value.as_array().filter(|names| !names.is_empty()).and_then(|names| {
        names.iter().map(|name| FIELDS.into_iter().find(|f| name == f)).collect::<Option<Vec<_>>>()
    });
    let mut names = names.ok_or_else(|| ToolError(format!("Pass `fields` as a list of: {}.", FIELDS.join(", "))))?;
    names.sort_unstable();
    names.dedup();
    Ok(Some(names))
}

/// Collects `root` and all of its descendants as borrowed `&str` references without cloning IDs.
pub(crate) fn subtree_ids<'a>(index: &'a Index, root: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(next) = stack.pop() {
        out.push(next);
        stack.extend(index.children(next).iter().rev().map(String::as_str));
    }
    out
}

/// Counts `id` plus all of its descendants without allocating a `Vec<NodeId>`.
fn subtree_count<'a>(index: &'a Index, id: &'a str, stack: &mut Vec<&'a str>) -> usize {
    stack.clear();
    stack.push(id);
    let mut count = 0;
    while let Some(next) = stack.pop() {
        count += 1;
        stack.extend(index.children(next).iter().map(String::as_str));
    }
    count
}

struct SubtreeNodes<'a> {
    doc: &'a Document,
    ids: &'a [&'a str],
}

impl Serialize for SubtreeNodes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.ids.len()))?;
        for &id in self.ids {
            if let Some(node) = self.doc.nodes.get(id) {
                map.serialize_entry(id, node)?;
            }
        }
        map.end()
    }
}

struct FilteredLayerStates<'a> {
    meta: &'a Metadata,
    ids: &'a HashSet<&'a str>,
}

impl Serialize for FilteredLayerStates<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        for (id, state) in &self.meta.layer_states {
            if self.ids.contains(id.as_str()) {
                map.serialize_entry(id, state)?;
            }
        }
        map.end()
    }
}

struct ScopedMetadata<'a> {
    meta: &'a Metadata,
    ids: Option<&'a HashSet<&'a str>>,
}

impl Serialize for ScopedMetadata<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let m = self.meta;
        let Some(ids) = self.ids else {
            return m.serialize(serializer);
        };
        if m.layer_states.is_empty() {
            return m.serialize(serializer);
        }
        let has_layer_states = m.layer_states.keys().any(|id| ids.contains(id.as_str()));
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("createdAt", &m.created_at)?;
        map.serialize_entry("updatedAt", &m.updated_at)?;
        if let Some(v) = &m.migrated_from { map.serialize_entry("migratedFrom", v)?; }
        if let Some(v) = &m.migration_warnings { map.serialize_entry("migrationWarnings", v)?; }
        if let Some(v) = &m.page { map.serialize_entry("page", v)?; }
        if let Some(v) = &m.page_one_name { map.serialize_entry("pageOneName", v)?; }
        if let Some(v) = &m.stage_colors { map.serialize_entry("stageColors", v)?; }
        if has_layer_states {
            map.serialize_entry("layerStates", &FilteredLayerStates { meta: m, ids })?;
        }
        map.end()
    }
}

/// Zero-copy serializer for a full, `rootId`-scoped, and/or `fields`-projected `Document`.
pub(crate) struct ScopedDocument<'a> {
    doc: &'a Document,
    root: Option<&'a str>,
    fields: Option<&'a [&'static str]>,
    subtree: Option<Vec<&'a str>>,
    subtree_set: Option<HashSet<&'a str>>,
}

impl<'a> ScopedDocument<'a> {
    pub fn new(doc: &'a Document, index: Option<&'a Index>, root: Option<&'a str>, fields: Option<&'a [&'static str]>) -> Self {
        let need_nodes = fields.is_none_or(|f| f.contains(&"nodes"));
        let need_meta = fields.is_none_or(|f| f.contains(&"metadata")) && !doc.metadata.layer_states.is_empty();
        let subtree = match (root, index) {
            (Some(r), Some(idx)) if need_nodes || need_meta => Some(subtree_ids(idx, r)),
            _ => None,
        };
        let subtree_set = if need_meta {
            subtree.as_ref().map(|ids| ids.iter().copied().collect())
        } else {
            None
        };
        Self { doc, root, fields, subtree, subtree_set }
    }

    pub fn estimated_bytes(&self) -> usize {
        let nodes = match (&self.subtree, self.fields) {
            (Some(ids), _) => ids.len(),
            (None, None) => self.doc.nodes.len(),
            (None, Some(f)) if f.contains(&"nodes") => self.doc.nodes.len(),
            (None, Some(_)) => 0,
        };
        (nodes * 256 + 1024).min(1_048_576)
    }
}

impl Serialize for ScopedDocument<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let doc = self.doc;
        let mut map = serializer.serialize_map(None)?;
        if let Some(fields) = self.fields {
            for &name in fields {
                match name {
                    "nodes" => match &self.subtree {
                        Some(ids) => map.serialize_entry("nodes", &SubtreeNodes { doc, ids })?,
                        None => map.serialize_entry("nodes", &doc.nodes)?,
                    },
                    "roots" => match self.root {
                        Some(r) => map.serialize_entry("roots", &[r])?,
                        None => map.serialize_entry("roots", &doc.roots)?,
                    },
                    "stylesheets" => {
                        map.serialize_entry("stylesheets", &doc.stylesheets)?;
                        map.serialize_entry("stylesheetOrder", &doc.stylesheet_order)?;
                    }
                    "components" => map.serialize_entry("components", &doc.components)?,
                    "instances" => map.serialize_entry("instances", &doc.instances)?,
                    _ => map.serialize_entry("metadata", &ScopedMetadata { meta: &doc.metadata, ids: self.subtree_set.as_ref() })?,
                }
            }
        } else {
            map.serialize_entry("model", &doc.model)?;
            map.serialize_entry("schemaVersion", &doc.schema_version)?;
            map.serialize_entry("id", &doc.id)?;
            map.serialize_entry("name", &doc.name)?;
            match &self.subtree {
                Some(ids) => map.serialize_entry("nodes", &SubtreeNodes { doc, ids })?,
                None => map.serialize_entry("nodes", &doc.nodes)?,
            }
            match self.root {
                Some(r) => map.serialize_entry("roots", &[r])?,
                None => map.serialize_entry("roots", &doc.roots)?,
            }
            map.serialize_entry("stylesheets", &doc.stylesheets)?;
            map.serialize_entry("stylesheetOrder", &doc.stylesheet_order)?;
            map.serialize_entry("components", &doc.components)?;
            map.serialize_entry("instances", &doc.instances)?;
            map.serialize_entry("metadata", &ScopedMetadata { meta: &doc.metadata, ids: self.subtree_set.as_ref() })?;
        }
        map.end()
    }
}

/// The `maxBytes` of a read that returns everything or nothing.
pub(crate) fn limit(args: &Value) -> Result<Option<usize>, ToolError> {
    let Some(value) = args.get("maxBytes") else { return Ok(None) };
    value.as_u64().filter(|n| (512..=1_048_576).contains(n)).map(|n| Some(n as usize))
        .ok_or_else(|| ToolError("Pass `maxBytes` as an integer from 512 to 1048576.".into()))
}

struct BoundedWriter {
    buf: Vec<u8>,
    max: usize,
    total: usize,
}

impl io::Write for BoundedWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.total += data.len();
        if self.total <= self.max {
            self.buf.extend_from_slice(data);
        } else {
            self.buf.clear();
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Serializes `value` directly into an MCP text block without building an intermediate `Value`
/// tree. When `max` is set, caps buffer memory to `max` bytes and returns `Err(total_bytes)`
/// if the serialized JSON exceeds `max`.
pub(crate) fn serialize_bounded(value: &impl Serialize, max: Option<usize>, capacity: usize) -> Result<Result<Value, usize>, ToolError> {
    let text = match max {
        Some(limit) => {
            let mut writer = BoundedWriter { buf: Vec::with_capacity(capacity.min(limit)), max: limit, total: 0 };
            serde_json::to_writer(&mut writer, value)?;
            if writer.total > limit {
                return Ok(Err(writer.total));
            }
            String::from_utf8(writer.buf).map_err(|e| ToolError(e.to_string()))?
        }
        None => {
            let mut buf = Vec::with_capacity(capacity);
            serde_json::to_writer(&mut buf, value)?;
            String::from_utf8(buf).map_err(|e| ToolError(e.to_string()))?
        }
    };
    let mut out = json!({ CONTENT_KEY: [{ "type": "text" }] });
    out[CONTENT_KEY][0]["text"] = Value::String(text);
    Ok(Ok(out))
}

/// Exact UTF-8 byte length of `serde_json::to_string(&json!({ "revision": revision, key: value }))`
/// without allocating a second copy of `value`.
pub(crate) fn reply_json_bytes(key: &str, revision: i64, value: &str) -> usize {
    let escaped: usize = value.bytes().map(|b| match b {
        b'"' | b'\\' | b'\n' | b'\r' | b'\t' | 0x08 | 0x0c => 2,
        0..=0x1f => 6,
        _ => 1,
    }).sum();
    // {"<key>":"<escaped>","revision":<revision>}
    let rev_len = revision.to_string().len();
    2 + key.len() + 3 + escaped + 13 + rev_len + 1
}

/// What a read over its budget returns instead: how big it was, and the layers to scope it to.
pub(crate) fn too_large(doc: &Document, revision: i64, args: &Value, bytes: usize, max: usize, hint: &str) -> Out {
    let index = doc.index();
    let ids = match args.get("rootId").and_then(Value::as_str) {
        Some(root) => index.children(root).to_vec(),
        None => doc.ordered_roots(),
    };
    let mut stack = Vec::new();
    let mut layers = Vec::new();
    let base = json!({
        "status": "tooLarge", "designId": args["designId"], "revision": revision,
        "bytes": bytes, "maxBytes": max, "hint": hint, "layers": [],
    });
    let mut used = serde_json::to_vec(&base)?.len();
    for id in ids.iter().filter(|id| doc.element(id).is_some()).take(20) {
        let entry = json!({
            "id": id,
            "name": doc.layer_name(id),
            "layers": subtree_count(&index, id, &mut stack),
        });
        let added = serde_json::to_vec(&entry)?.len() + usize::from(!layers.is_empty());
        if used + added > max { break; }
        used += added;
        layers.push(entry);
    }
    let mut result = base;
    result["layers"] = Value::Array(layers);
    Ok(result)
}
