use std::collections::BTreeMap;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sheet_model::Document;

use crate::tools::{Out, ToolError, str_arg};

pub(super) fn layer_state(doc: &Document, id: &str, result: &mut Value) {
    if let Some(owner) = doc.locked_by(id) { result["lockedBy"] = json!(owner); }
    if let Some(owner) = doc.hidden_by(id) { result["hiddenBy"] = json!(owner); }
    let node = doc.nodes.get(id);
    if let Some((library, name)) = sheet_icons::info(node) {
        result["icon"] = json!({"library":library.id(), "name":name, "variant":sheet_icons::variant(node).id()});
        if let Some(width) = doc.element(id).and_then(|e| e.styles.get("stroke-width").or_else(|| e.attributes.get("stroke-width"))) {
            result["icon"]["strokeWidth"] = json!(width);
        }
    }
}

mod search;
mod tree;
#[cfg(test)]
mod tests;

pub(crate) fn flag(args: &Value, key: &str) -> Result<bool, ToolError> {
    match args.get(key) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        _ => Err(ToolError(format!("Pass `{key}` as true or false."))),
    }
}

pub(crate) fn optional_id<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, ToolError> {
    args.get(key).map(|_| str_arg(args, key)).transpose()
}

pub(crate) fn paging_requested(args: &Value) -> bool {
    ["limit", "maxBytes", "cursor"].iter().any(|key| args.get(key).is_some())
}

pub(crate) struct Page {
    limit: usize,
    bytes: usize,
    start: usize,
    identity: [u8; 32],
}

fn stale_cursor() -> ToolError {
    ToolError("Invalid cursor or changed revision, scope or query. Refresh by repeating the request without `cursor`.".into())
}

impl Page {
    pub(super) fn new(args: &Value, target: impl serde::Serialize) -> Result<Self, ToolError> {
        let number = |key: &str, default, min, max| {
            let Some(value) = args.get(key) else { return Ok(default) };
            value.as_u64().filter(|n| (min..=max).contains(n)).map(|n| n as usize)
                .ok_or_else(|| ToolError(format!("Pass `{key}` as an integer from {min} to {max}.")))
        };
        let filters: BTreeMap<_, _> = args.as_object().into_iter().flatten()
            .filter(|(k, _)| !matches!(k.as_str(), "cursor" | "limit" | "maxBytes")).collect();
        let mut page = Self {
            limit: number("limit", 50, 1, 1500)?,
            bytes: number("maxBytes", 8192, 512, 1_048_576)?,
            start: 0,
            identity: Sha256::digest(serde_json::to_vec(&(target, filters))?).into(),
        };
        if let Some(cursor) = args.get("cursor") {
            let cursor = cursor.as_str().ok_or_else(stale_cursor)?;
            let offset = cursor.split_once('.').and_then(|(s, _)| s.parse().ok()).ok_or_else(stale_cursor)?;
            if offset == 0 || cursor != page.cursor(offset) { return Err(stale_cursor()); }
            page.start = offset;
        }
        Ok(page)
    }

    fn cursor(&self, offset: usize) -> String {
        let hash = Sha256::new().chain_update(self.identity).chain_update((offset as u64).to_be_bytes()).finalize();
        format!("{offset}.{}", &format!("{hash:x}")[..24])
    }

    pub(super) fn collect<'a, T>(
        &self,
        mut result: Value,
        key: &str,
        rows: &'a [T],
        mut render: impl FnMut(&'a T) -> Result<(&'a str, Value), ToolError>,
    ) -> Out {
        if self.start > 0 && self.start >= rows.len() { return Err(stale_cursor()); }
        let mut end = self.start;
        result["total"] = json!(rows.len());
        result["truncated"] = json!(true);
        result["nextCursor"] = json!(self.cursor(rows.len()));
        let mut used = serde_json::to_vec(&result)?.len();
        let too_small = || ToolError("The result header or a layer ID does not fit. Increase `maxBytes` and retry.".into());
        if used > self.bytes { return Err(too_small()); }
        for row in rows.iter().skip(self.start).take(self.limit) {
            let (id, mut value) = render(row)?;
            let size = |v: &Value| -> Result<usize, ToolError> {
                let comma = usize::from(end > self.start);
                let bytes = serde_json::to_vec(v)?.len();
                Ok(match key {
                    "outline" => bytes - 2 + 2 * comma,
                    "nodes" => bytes + serde_json::to_vec(id)?.len() + 1 + comma,
                    _ => bytes + comma,
                })
            };
            let mut added = size(&value)?;
            if used + added > self.bytes {
                if end > self.start { break; }
                value = match key {
                    "outline" => json!(format!("#{id} [oversized: expand with getWebDocument nodeIds]")),
                    "nodes" => json!({"oversized":true,"expand":"getWebDocument nodeIds"}),
                    _ => json!({"id":id,"oversized":true,"expand":"getWebDocument nodeIds"}),
                };
                added = size(&value)?;
                if used + added > self.bytes { return Err(too_small()); }
            }
            match &mut result[key] {
                Value::String(text) => {
                    if end > self.start { text.push('\n'); }
                    text.push_str(value.as_str().unwrap_or_default());
                }
                Value::Array(list) => list.push(value),
                Value::Object(nodes) => { nodes.insert(id.to_owned(), value); }
                _ => unreachable!(),
            }
            used += added;
            end += 1;
        }
        result["truncated"] = json!(end < rows.len());
        result["nextCursor"] = json!((end < rows.len()).then(|| self.cursor(end)));
        Ok(result)
    }
}

/// The exact nodes, or the paged subtree root, a `nodesOnly` read names, once they exist.
pub(crate) enum NodeTargets<'a> {
    Exact(Vec<&'a str>),
    Subtree(&'a str, Page),
}

pub(crate) fn node_targets<'a>(doc: &Document, revision: i64, args: &'a Value) -> Result<NodeTargets<'a>, ToolError> {
    let root = optional_id(args, "rootId")?;
    if let Some(ids) = args.get("nodeIds") {
        let ids = ids.as_array().filter(|a| (1..=20).contains(&a.len()))
            .ok_or("Pass 1 to 20 nodeIds for an exact read.")?;
        let mut exact = Vec::with_capacity(ids.len());
        for id in ids {
            let id = id.as_str().ok_or("Each nodeId must be a string.")?;
            if !doc.nodes.contains_key(id) { return Err(ToolError(format!("Node \"{id}\" is missing. Check getTreeSummary."))); }
            exact.push(id);
        }
        return Ok(NodeTargets::Exact(exact));
    }
    let Some(root) = root else {
        let frames: Vec<_> = doc.ordered_roots().into_iter().take(8).collect();
        let hint = if frames.is_empty() { String::new() } else { format!(" Top-level ids: {}.", frames.join(", ")) };
        return Err(ToolError(format!("Pass `rootId` with `nodesOnly`, or request exact `nodeIds`.{hint}")));
    };
    let page = Page::new(args, ("getWebDocument", revision))?;
    if !doc.nodes.contains_key(root) { return Err(ToolError(format!("Node \"{root}\" is missing. Check getTreeSummary."))); }
    Ok(NodeTargets::Subtree(root, page))
}

pub(crate) fn read_nodes(doc: &Document, revision: i64, args: &Value) -> Out {
    let mut result = json!({
        "status":"ready", "projection":"nodes", "designId":args["designId"],
        "revision":revision, "nodes":{},
    });
    let (root, page) = match node_targets(doc, revision, args)? {
        NodeTargets::Exact(ids) => {
            for id in ids { result["nodes"][id] = json!(&doc.nodes[id]); }
            return Ok(result);
        }
        NodeTargets::Subtree(root, page) => (root, page),
    };
    let index = doc.index();
    let mut ids = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if ids.len() >= doc.nodes.len() { return Err(ToolError("This subtree contains a cycle. Check the parent links.".into())); }
        ids.push(id);
        stack.extend(index.children(id).iter().rev().map(String::as_str));
    }
    result["rootId"] = json!(root);
    page.collect(result, "nodes", &ids, |&id| Ok((id, json!(&doc.nodes[id]))))
}

pub(super) fn frame_id<'a>(doc: &'a Document, id: &'a str) -> Option<&'a str> {
    let mut at = id;
    for _ in 0..doc.nodes.len() {
        if doc.is_page_node(at) { return None; }
        match doc.nodes.get(at)?.parent_id() {
            Some(parent) if !doc.is_page_node(parent) => at = parent,
            _ => return Some(at),
        }
    }
    None
}
