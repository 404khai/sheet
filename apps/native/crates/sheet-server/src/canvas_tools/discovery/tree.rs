use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use serde_json::{Value, json};
use sheet_model::{Document, Index, Instance, Node, Override, PropKind, PropValue};

use super::{Page, optional_id, search};
use crate::canvas_layout::{Boxes, Geometry};
use crate::canvas_tools::clip;
use crate::tools::{Ctx, Out, ToolError, load, str_arg};

pub(super) type Instances<'a> = HashMap<&'a str, &'a Instance>;

#[derive(Clone, Copy)]
pub(super) struct Row<'a> {
    pub(super) id: &'a str,
    depth: usize,
    slot: Option<&'a Instance>,
}

pub(super) fn single_text<'a>(doc: &'a Document, index: &Index, id: &str) -> Option<&'a sheet_model::TextNode> {
    match index.children(id) {
        [only] => match doc.nodes.get(only) {
            Some(Node::Text(t)) => Some(t),
            _ => None,
        },
        _ => None,
    }
}

fn rows<'a>(
    doc: &'a Document,
    index: &'a Index,
    roots: &'a [String],
    instances: &Instances<'a>,
    depth: usize,
    expand_instances: bool,
) -> Vec<Row<'a>> {
    let slots = if expand_instances { HashSet::new() } else { doc.live_slots() };
    let mut bound = HashSet::new();
    if !slots.is_empty() {
        for inst in doc.instances.values() {
            bound.extend(inst.bindings.keys().map(String::as_str));
        }
    }
    let mut stack: Vec<_> = roots.iter().rev().map(|id| Row { id, depth: 0, slot: None }).collect();
    let mut rows = Vec::new();
    while let Some(row) = stack.pop() {
        rows.push(row);
        let next = row.depth + 1;
        if next >= depth { continue; }
        if !expand_instances && row.slot.is_none() && let Some(&instance) = instances.get(row.id) {
            if !slots.is_empty() {
                let mut todo = vec![row.id];
                while let Some(id) = todo.pop() {
                    if slots.contains(id) {
                        stack.push(Row { id, depth: next, slot: Some(instance) });
                    } else {
                        todo.extend(index.children(id).iter().map(String::as_str).filter(|k| bound.contains(k)));
                    }
                }
            }
        } else if row.slot.is_some() || single_text(doc, index, row.id).is_none() {
            stack.extend(index.children(row.id).iter().rev().map(|id| Row { id, depth: next, slot: None }));
        }
    }
    rows
}

fn instance_line(doc: &Document, inst: &Instance, size: Option<[f32; 4]>, line: &mut String) -> Result<(), ToolError> {
    let name = doc.components.get(&inst.component_id).map_or("?", |c| c.name.as_str());
    write!(line, "<{name}")?;
    for (key, value) in doc.effective_props(inst)? {
        write!(line, " {key}=")?;
        match value {
            PropValue::Bool(v) => write!(line, "{v}")?,
            PropValue::Number(v) => write!(line, "{v}")?,
            PropValue::Text(v) => write!(line, "{}", json!(clip(&v, 30)))?,
        }
    }
    write!(line, "> #{}", inst.root_id)?;
    if let Some([_, _, w, h]) = size { write!(line, " {w}×{h}")?; }
    write!(line, " (instance) instanceId={}", inst.id)?;
    if !inst.overrides.is_empty() {
        write!(line, " [overrides:")?;
        for (id, value) in inst.overrides.iter().take(4) {
            write!(line, " #{id}")?;
            match value {
                Override::Text { text } => write!(line, " text={}", json!(clip(text, 60)))?,
                Override::Attributes { attributes, properties } => {
                    for (k, v) in attributes.iter().chain(properties).take(3) {
                        write!(line, " {k}={}", clip(v.as_deref().unwrap_or("(removed)"), 40))?;
                    }
                }
                Override::CustomProperties { properties } => {
                    for (k, v) in properties.iter().take(3) {
                        write!(line, " {k}={}", clip(v.as_deref().unwrap_or("(removed)"), 40))?;
                    }
                }
            }
        }
        if inst.overrides.len() > 4 { write!(line, " +{} more", inst.overrides.len() - 4)?; }
        line.push(']');
    }
    Ok(())
}

fn outline_line(doc: &Document, index: &Index, instances: &Instances<'_>, geometry: Option<&Geometry>, row: &Row<'_>, depth: usize) -> Out {
    let id = row.id;
    let mut line = "  ".repeat(row.depth);
    let size = geometry.and_then(|g| g.rect(id));
    if let Some(inst) = row.slot {
        write!(line, "[slot] #{id}")?;
        let name = inst.bindings.get(id).and_then(|template| doc.components.get(&inst.component_id)?.props.iter().find_map(|p| {
            matches!(&p.kind, PropKind::Slot { target } if target == template).then_some(&p.name)
        }));
        if let Some(name) = name { write!(line, " {name}")?; }
    } else if let Some(inst) = instances.get(id) {
        instance_line(doc, inst, size, &mut line)?;
    } else if let Some(Node::Element(e)) = doc.nodes.get(id) {
        write!(line, "<{}", e.tag)?;
        if let Some(classes) = e.attributes.get("class") {
            for class in classes.split_whitespace() { write!(line, ".{class}")?; }
        }
        line.push('>');
        if let Some(name) = e.attributes.get(sheet_model::NAME_ATTRIBUTE).or_else(|| e.attributes.get(sheet_model::PAGE_ATTRIBUTE)) {
            write!(line, " \"{name}\"")?;
        }
        write!(line, " #{id}")?;
        if let Some([_, _, w, h]) = size { write!(line, " {w}×{h}")?; }
        if let Some(flow) = geometry.and_then(|g| g.flows.get(id)) { line.push_str(flow); }
        if let Some(t) = single_text(doc, index, id) {
            write!(line, " \"{}\"", clip(t.text.trim(), 60))?;
        } else if row.depth + 1 >= depth && !index.children(id).is_empty() {
            write!(line, " (+{} children)", index.children(id).len())?;
        }
    } else if let Some(Node::Text(t)) = doc.nodes.get(id) {
        write!(line, "\"{}\" #{id}", clip(t.text.trim(), 60))?;
    }
    if let Some(owner) = doc.hidden_by(id) { write!(line, " [hidden by #{owner}]")?; }
    if let Some(owner) = doc.locked_by(id) { write!(line, " [locked by #{owner}]")?; }
    if line.contains(['\r', '\n']) { line = line.replace(['\r', '\n'], " "); }
    Ok(Value::String(line))
}

impl Ctx<'_> {
    pub fn get_tree_summary(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let draft = optional_id(args, "draftId")?;
        let (doc, revision) = load(self.db, design, draft)?;
        let page = Page::new(args, ("getTreeSummary", revision))?;
        let query = optional_id(args, "query")?;
        let depth = match args.get("depth") {
            None if query.is_some() => usize::MAX,
            None => 8,
            Some(value) => value.as_u64().filter(|d| (1..=40).contains(d)).ok_or("Choose `depth` from 1 to 40.")? as usize,
        };
        let root = optional_id(args, "rootId")?;
        let (scope, roots, page_id) = if let Some(root) = root {
            if args.get("pageId").is_some() { return Err(ToolError("Choose either `rootId` or `pageId`.".into())); }
            if !doc.nodes.contains_key(root) {
                return Err(ToolError(format!("Node \"{root}\" is missing. Check getTreeSummary or listPages.")));
            }
            (json!({"rootId":root}), vec![root.to_owned()], sheet_render::page_of(&doc, root))
        } else if query.is_some() && args.get("pageId").is_none() {
            let mut roots = doc.visible_roots(&None);
            roots.extend(doc.pages().into_iter().filter_map(|p| p.id));
            (json!("design"), roots, None)
        } else {
            let id = if args["pageId"].is_null() { None } else { Some(str_arg(args, "pageId")?.to_owned()) };
            if id.as_ref().is_some_and(|id| !doc.is_page_node(id)) {
                return Err(ToolError("Unknown `pageId`. Check listPages or pass null for Page 1.".into()));
            }
            (json!({"pageId":id}), doc.visible_roots(&id), id)
        };
        let index = doc.index();
        let instances: Instances<'_> = doc.instances.values().map(|i| (i.root_id.as_str(), i)).collect();
        let rows = rows(&doc, &index, &roots, &instances, depth, query.is_some());
        let mut boxes = Boxes::new(&doc, self.db, self.pages);
        let mut result = json!({"revision":revision,"scope":scope});
        if let Some(draft) = draft { result["draftId"] = json!(draft); }
        if let Some(query) = query {
            let hits = search::find(&doc, &index, &instances, &rows, &mut boxes, args, query)?;
            result["matches"] = json!([]);
            return page.collect(result, "matches", &hits, |(id, hit)| {
                Ok((*id, search::describe(&doc, &instances, id, hit)))
            });
        }
        if args.get("field").is_some() || args.get("property").is_some() {
            return Err(ToolError("Pass `query` to search by field or property.".into()));
        }
        let geometry = (!roots.is_empty()).then(|| boxes.page(&page_id).as_ref());
        let pages: Vec<Value> = doc.pages().into_iter().map(|p| json!({"pageId":p.id,"name":p.name})).collect();
        result["outline"] = json!("");
        if serde_json::to_vec(&pages)?.len() <= page.bytes / 3 {
            result["pages"] = Value::Array(pages);
        } else {
            result["pages"] = json!([]);
            result["pagesTruncated"] = json!(true);
        }
        page.collect(result, "outline", &rows, |r| Ok((r.id, outline_line(&doc, &index, &instances, geometry, r, depth)?)))
    }
}
