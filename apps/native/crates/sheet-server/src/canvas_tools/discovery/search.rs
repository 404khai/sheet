use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};
use sheet_css::cascade::{Inspection, split_important};
use sheet_css::color::{ColorValue, parse_color};
use sheet_model::{Document, Index, Node, PageId};

use super::tree::{Instances, Row, single_text};
use super::{frame_id, optional_id};
use crate::canvas_layout::Boxes;
use crate::canvas_tools::clip;
use crate::tools::ToolError;

/// Lowercases per character and folds final sigma, so both sides of a search agree.
/// Each folded byte records the byte offset of the character it came from.
fn fold(value: &str) -> (String, Vec<usize>) {
    let mut folded = String::with_capacity(value.len());
    let mut origin = Vec::with_capacity(value.len());
    for (pos, ch) in value.char_indices() {
        for c in ch.to_lowercase() {
            let c = if c == 'ς' { 'σ' } else { c };
            folded.push(c);
            origin.extend(std::iter::repeat_n(pos, c.len_utf8()));
        }
    }
    (folded, origin)
}

fn snippet(value: &str, needle: &str) -> Option<String> {
    let (folded, origin) = fold(value);
    let original = origin[folded.find(needle)?];
    let start = value[..original].char_indices().rev().nth(31).map_or(0, |(pos, _)| pos);
    let head = if start > 0 { "…" } else { "" };
    Some(format!("{head}{}", clip(&value[start..], 100.max(needle.chars().count() + 32))))
}

fn color(value: &str) -> Option<String> {
    match parse_color(value)? {
        ColorValue::Rgba(c) => Some(c.to_hex()),
        ColorValue::Current => None,
    }
}

fn style_match(id: &str, style: &Inspection, property: Option<&str>, query: &str, rgb: Option<&str>) -> Option<Value> {
    let extra = style.declared.iter().filter(|(k, _)| !style.effective.contains_key(*k));
    for (name, value) in style.effective.iter().chain(extra) {
        if property.is_some_and(|p| p != name) { continue; }
        let (value, _) = split_important(value);
        if value.eq_ignore_ascii_case(query) || rgb.is_some_and(|c| color(&value).as_deref() == Some(c)) {
            let mut hit = json!({"field":"style","property":name,"value":clip(&value, 100)});
            if let Some(source) = style.sources.get(name) {
                let raw = &source.declaration;
                if raw.value != value { hit["authored"] = json!(clip(&raw.value, 100)); }
                if raw.node.as_deref() != Some(id) { hit["sourceId"] = json!(raw.node); }
            }
            return Some(hit);
        }
    }
    None
}

fn token_match(doc: &Document, id: &str, style: Option<&Inspection>, property: Option<&str>, token: &str) -> Option<Value> {
    let uses = |raw: &str| raw.split("var(").skip(1)
        .any(|v| v.split([',', ')']).next().is_some_and(|s| s.trim() == token));
    for (name, source) in style.into_iter().flat_map(|style| &style.sources) {
        let d = &source.declaration;
        if d.node.as_deref() == Some(id) && property.is_none_or(|p| p == name) && uses(&d.value) {
            return Some(json!({"field":"token","property":name,"value":token,"authored":clip(&d.value, 100)}));
        }
    }
    doc.element(id)?.styles.iter().find_map(|(name, raw)| {
        (property.is_none_or(|p| p == name.as_str()) && uses(raw))
            .then(|| json!({"field":"token","property":name.as_str(),"value":token,"authored":clip(raw, 100)}))
    })
}

fn style_hits(
    doc: &Document,
    rows: &[Row<'_>],
    boxes: &mut Boxes<'_>,
    query: &str,
    property: Option<&str>,
    tokens: bool,
) -> HashMap<String, Value> {
    let mut pages: BTreeMap<PageId, HashSet<String>> = BTreeMap::new();
    for row in rows {
        if doc.element(row.id).is_some() {
            pages.entry(sheet_render::page_of(doc, row.id)).or_default().insert(row.id.to_owned());
        }
    }
    let rgb = color(query);
    let token = format!("--{}", query.strip_prefix("--").unwrap_or(query));
    let mut hits = HashMap::new();
    for (page, ids) in pages {
        let env = sheet_css::Env { viewport: sheet_render::page_box(doc, &page) };
        let geometry = boxes.page(&page);
        let styles = sheet_css::StyledTree::inspect(doc, &page, env, &ids, &geometry.sizes, Default::default());
        let mut uninspected = ids;
        for (id, style) in styles {
            uninspected.remove(&id);
            let hit = if tokens {
                token_match(doc, &id, Some(&style), property, &token)
            } else {
                style_match(&id, &style, property, query, rgb.as_deref())
            };
            if let Some(hit) = hit { hits.insert(id, hit); }
        }
        if tokens {
            for id in uninspected {
                if let Some(hit) = token_match(doc, &id, None, property, &token) { hits.insert(id, hit); }
            }
        }
    }
    hits
}

pub(super) fn find<'a>(
    doc: &Document,
    index: &Index,
    instances: &Instances<'_>,
    rows: &[Row<'a>],
    boxes: &mut Boxes<'_>,
    args: &Value,
    query: &str,
) -> Result<Vec<(&'a str, Value)>, ToolError> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > 256 {
        return Err(ToolError("Pass a non-blank `query` of up to 256 characters.".into()));
    }
    let field = optional_id(args, "field")?;
    let property = optional_id(args, "property")?.map(str::to_ascii_lowercase);
    if matches!(field, Some("style" | "token")) {
        let mut hits = style_hits(doc, rows, boxes, query, property.as_deref(), field == Some("token"));
        return Ok(rows.iter().filter_map(|r| hits.remove(r.id).map(|hit| (r.id, hit))).collect());
    }
    if property.is_some() || !matches!(field, None | Some("name" | "text" | "component")) {
        return Err(ToolError("Choose field name, text, component, token or style. `property` narrows token/style matches.".into()));
    }
    let needle = fold(query).0;
    Ok(rows.iter().filter_map(|row| {
        let id = row.id;
        let node = doc.nodes.get(id)?;
        if field == Some("component") {
            let inst = instances.get(id)?;
            let component = doc.components.get(&inst.component_id)?;
            let name = snippet(&component.name, &needle)
                .or_else(|| (component.id == query).then(|| component.id.clone()))?;
            return Some((id, json!({"field":"component","value":name})));
        }
        if field != Some("text") && node.as_element().is_some()
            && let Some(name) = snippet(&doc.layer_name(id), &needle)
        {
            return Some((id, json!({"field":"name","value":name})));
        }
        if field == Some("name") { return None; }
        let text = match node {
            Node::Text(t) => t,
            Node::Element(_) => single_text(doc, index, id)?,
        };
        let value = snippet(&text.text, &needle)?;
        Some((id, json!({"field":"text","value":value,"textNodeId":text.id})))
    }).collect())
}

pub(super) fn describe(doc: &Document, instances: &Instances<'_>, id: &str, hit: &Value) -> Value {
    let node = &doc.nodes[id];
    let page = sheet_render::page_of(doc, id);
    let mut path = Vec::new();
    let mut at = Some(id);
    while let Some(ancestor) = at {
        path.push(clip(&doc.layer_name(ancestor), 60).into_owned());
        at = doc.nodes.get(ancestor).and_then(Node::parent_id);
    }
    if page.is_none() {
        let name = doc.metadata.page_one_name.as_deref().unwrap_or(sheet_model::pages::IMPLICIT_PAGE_NAME);
        path.push(clip(name, 60).into_owned());
    }
    path.reverse();
    let mut result = json!({
        "id":id, "name":clip(&doc.layer_name(id), 60), "kind":if node.as_element().is_some() { "element" } else { "text" },
        "pageId":page, "frameId":frame_id(doc, id), "parentId":node.parent_id(), "path":path, "match":hit,
    });
    super::layer_state(doc, id, &mut result);
    if let Some(inst) = instances.get(id).copied().or_else(|| doc.instances.values().find(|i| i.bindings.contains_key(id))) {
        result["instanceId"] = json!(inst.id);
        result["componentId"] = json!(inst.component_id);
        if !inst.overrides.is_empty() { result["overrides"] = json!(inst.overrides.len()); }
    }
    result
}
