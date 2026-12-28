//! Reads a large document on every core. One pass finds where each node's JSON
//! starts and ends, then threads read the nodes themselves, which is most of it.

use std::collections::HashMap;
use std::sync::Arc;

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;

use crate::{Component, Document, Instance, Metadata, Node, NodeId, Shared, StyleSheet};

/// How much JSON is worth a thread.
const WORTH_SPLITTING: usize = 256 * 1024;

/// [`Document`] with its nodes still JSON.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Outline<'a> {
    model: String,
    schema_version: u32,
    id: String,
    name: String,
    #[serde(borrow)]
    nodes: RawNodes<'a>,
    roots: Vec<NodeId>,
    #[serde(default)]
    stylesheets: Shared<std::collections::BTreeMap<String, StyleSheet>>,
    #[serde(default)]
    stylesheet_order: Vec<String>,
    #[serde(default)]
    components: Shared<std::collections::BTreeMap<String, Component>>,
    #[serde(default)]
    instances: Shared<std::collections::BTreeMap<String, Instance>>,
    #[serde(default)]
    metadata: Metadata,
}

struct RawNodes<'a>(Vec<(NodeId, &'a RawValue)>);

impl<'de: 'a, 'a> Deserialize<'de> for RawNodes<'a> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = RawNodes<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a map of nodes")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut nodes = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    nodes.push(entry);
                }
                Ok(RawNodes(nodes))
            }
        }
        from.deserialize_map(Entries)
    }
}

/// `None` for a small document, one thread, or anything that does not read: the
/// plain reader then says exactly what is wrong and where.
pub(crate) fn in_parts(json: &str) -> Option<Document> {
    let threads = crate::cores::threads(json.len(), WORTH_SPLITTING);
    if threads < 2 { None } else { read(json, threads) }
}

pub(crate) fn read(json: &str, threads: usize) -> Option<Document> {
    let outline: Outline = serde_json::from_str(json).ok()?;
    let raw = outline.nodes.0;
    let parts = crate::cores::split(&raw, threads, |run| {
        run.iter().map(|(_, node)| serde_json::from_str::<Node>(node.get()).ok().map(Arc::new)).collect::<Option<Vec<_>>>()
    }).into_iter().collect::<Option<Vec<_>>>()?;
    // In file order, so the last of two nodes with one id stays, as in a plain read.
    let mut nodes = HashMap::with_capacity(raw.len());
    nodes.extend(raw.into_iter().map(|(id, _)| id).zip(parts.into_iter().flatten()));
    Some(Document {
        model: outline.model,
        schema_version: outline.schema_version,
        id: outline.id,
        name: outline.name,
        nodes: nodes.into(),
        roots: outline.roots,
        stylesheets: outline.stylesheets,
        stylesheet_order: outline.stylesheet_order,
        components: outline.components,
        instances: outline.instances,
        metadata: outline.metadata,
    })
}
