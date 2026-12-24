//! Response budgets for the reads that can return a whole design.

use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::{Value, json};
use sheet_model::Document;

use crate::tools::ToolError;

const FIELDS: [&str; 6] = ["nodes", "roots", "stylesheets", "components", "instances", "metadata"];

/// A document cut down to the parts a caller named.
pub(crate) struct Fields<'a> {
    pub doc: &'a Document,
    pub names: Vec<&'static str>,
}

impl<'a> Fields<'a> {
    pub fn from_args(doc: &'a Document, args: &Value) -> Result<Option<Self>, ToolError> {
        let Some(value) = args.get("fields") else { return Ok(None) };
        let names = value.as_array().filter(|names| !names.is_empty()).and_then(|names| {
            names.iter().map(|name| FIELDS.into_iter().find(|f| name == f)).collect::<Option<Vec<_>>>()
        });
        let mut names = names.ok_or_else(|| ToolError(format!("Pass `fields` as a list of: {}.", FIELDS.join(", "))))?;
        names.sort_unstable();
        names.dedup();
        Ok(Some(Self { doc, names }))
    }
}

impl Serialize for Fields<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let doc = self.doc;
        let mut map = serializer.serialize_map(None)?;
        for &name in &self.names {
            match name {
                "nodes" => map.serialize_entry(name, &doc.nodes)?,
                "roots" => map.serialize_entry(name, &doc.roots)?,
                "stylesheets" => {
                    map.serialize_entry(name, &doc.stylesheets)?;
                    map.serialize_entry("stylesheetOrder", &doc.stylesheet_order)?;
                }
                "components" => map.serialize_entry(name, &doc.components)?,
                "instances" => map.serialize_entry(name, &doc.instances)?,
                _ => map.serialize_entry(name, &doc.metadata)?,
            }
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

/// What a read over its budget returns instead: how big it was, and the layers to scope it to.
pub(crate) fn too_large(doc: &Document, revision: i64, args: &Value, bytes: usize, max: usize, hint: &str) -> Result<Value, ToolError> {
    let index = doc.index();
    let ids = match args.get("rootId").and_then(Value::as_str) {
        Some(root) => index.children(root).to_vec(),
        None => doc.ordered_roots(),
    };
    let mut layers: Vec<_> = ids.iter().filter(|id| doc.element(id).is_some()).take(20)
        .map(|id| json!({ "id": id, "name": doc.layer_name(id), "layers": 1 + doc.descendants(&index, id).len() })).collect();
    let mut result = json!({
        "status": "tooLarge", "designId": args["designId"], "revision": revision,
        "bytes": bytes, "maxBytes": max, "hint": hint,
    });
    loop {
        result["layers"] = json!(layers);
        if layers.is_empty() || serde_json::to_vec(&result)?.len() <= max { return Ok(result); }
        layers.pop();
    }
}
