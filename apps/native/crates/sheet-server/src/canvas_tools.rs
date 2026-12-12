//! The tools that make agents fast on the canvas: write HTML in one call, read what the person
//! selected, a compact outline instead of the whole document, the styles that actually apply,
//! a text change without a transaction, components with their props, and code out.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

use serde_json::{Value, json};
use sheet_db::now_ms;
use sheet_model::code::{Lang, Styling};
use sheet_model::html::Target;
use sheet_model::{Document, Node, NodeId, Operation, Override, PropKind, PropValue};

use crate::canvas_layout::Boxes;
use crate::tools::{Ctx, Out, ToolError, iso, load, opt_str, str_arg};

const MAX_OUTLINE_LINES: usize = 1_500;
const MAX_STYLE_NODES: usize = 20;

fn clip(s: &str, n: usize) -> Cow<'_, str> {
    match s.char_indices().nth(n) {
        Some((end, _)) => Cow::Owned(format!("{}…", &s[..end])),
        None => Cow::Borrowed(s),
    }
}

/// The instance `id` is the root of, as an agent reads it: component and prop values.
fn instance_json(doc: &Document, id: &str) -> Value {
    let Some(inst) = doc.instance_rooted_at(id) else { return Value::Null };
    let component = doc.components.get(&inst.component_id);
    json!({
        "instanceId": inst.id,
        "componentId": inst.component_id,
        "component": component.map(|c| c.name.clone()),
        "props": inst.props,
    })
}

impl Ctx<'_> {
    pub fn write_html(&self, args: &Value) -> Out {
        let html = str_arg(args, "html")?;
        let design = str_arg(args, "designId")?;
        let draft = opt_str(args, "draftId");
        let (doc, read_at) = load(self.db, design, draft)?;
        let target = match (opt_str(args, "replaceId"), opt_str(args, "parentId"), opt_str(args, "pageId")) {
            (Some(id), _, _) => Target::Replace { id },
            (None, Some(p), _) => Target::Append { parent: Some(p) },
            (None, None, Some(page)) if doc.is_page_node(page) => Target::Append { parent: Some(page) },
            (None, None, Some(page)) => return Err(ToolError(format!("`{page}` is not a page of this design; call listPages for page ids. Nothing was written."))),
            (None, None, None) => Target::Append { parent: None },
        };
        let plan = doc.import_html(html, target).map_err(ToolError)?;
        let label = opt_str(args, "label").unwrap_or("Write HTML");
        let (revision, changed) = self.apply_ops(design, draft, read_at, label, plan.operations)?;
        Ok(json!({
            "applied": true, "revision": revision, "rootIds": plan.roots,
            "nodes": plan.node_count, "rules": plan.rule_count, "changedNodes": changed.len(),
            "warnings": plan.warnings,
        }))
    }

    pub fn get_selection(&self, args: &Value) -> Out {
        self.selection_at(args, self.db.editor_focus()?.as_ref())
    }

    pub(crate) fn selection_at(&self, args: &Value, selected: Option<&(sheet_db::EditorFocus, i64)>) -> Out {
        let Some((focus, at)) = selected else {
            return Ok(json!({ "open": false, "note": "No active editor. Open a design in Sheet or pass a designId to other tools." }));
        };
        let mut note = None;
        if let Some(asked) = opt_str(args, "designId")
            && asked != focus.design_id
        {
            note = Some(format!("The person has design {} open, not {asked}; this is their selection there.", focus.design_id));
        }
        let draft = &focus.draft_id;
        let (revision, doc) = match self.db.live_document(&focus.design_id, draft.as_deref()) {
            Ok(current) => current,
            Err(sheet_db::DbError::NotFound { .. }) => return Ok(json!({ "open": false, "note": "The selected design or draft is no longer available. Reopen it in Sheet." })),
            Err(e) => return Err(e.into()),
        };
        let mut boxes = Boxes::new(&doc, self.db, self.pages);
        let nodes: Vec<Value> = focus
            .selection
            .iter()
            .filter(|id| doc.nodes.contains_key(*id))
            .map(|id| {
                let node = &doc.nodes[id];
                json!({
                    "id": id,
                    "name": doc.layer_name(id),
                    "kind": if matches!(node, Node::Text(_)) { "text" } else { "element" },
                    "tag": node.as_element().map(|e| e.tag.clone()),
                    "parentId": node.parent_id(),
                    "box": boxes.rect(id),
                    "instance": instance_json(&doc, id),
                    "html": clip(&doc.portable_node_html(id), 4_000),
                })
            })
            .collect();
        let name = &doc.name;
        let secs = (now_ms() - at).max(0) / 1000;
        Ok(json!({
            "open": true, "designId": focus.design_id, "name": name, "draftId": draft, "pageId": focus.page_id,
            "revision": revision, "selection": nodes, "updatedAt": iso(*at), "secondsAgo": secs, "note": note,
        }))
    }

    pub fn get_tree_summary(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design, opt_str(args, "draftId"))?;
        let depth = args.get("depth").and_then(Value::as_u64).unwrap_or(8).clamp(1, 40) as usize;
        let roots = match opt_str(args, "rootId") {
            Some(r) if doc.nodes.contains_key(r) => vec![r.to_owned()],
            Some(r) => return Err(ToolError(format!("Node \"{r}\" is not in this design; omit rootId for Page 1, or pass a pageId or frame id."))),
            None => doc.visible_roots(&None),
        };
        let index = doc.index();
        let mut boxes = Boxes::new(&doc, self.db, self.pages);
        let page = opt_str(args, "rootId").and_then(|root| sheet_render::page_of(&doc, root));
        let geometry = (!roots.is_empty()).then(|| boxes.page(&page));
        let slots = doc.live_slots();
        let mut instances = HashMap::with_capacity(doc.instances.len());
        let mut bound = HashSet::new();
        for inst in doc.instances.values() {
            instances.entry(inst.root_id.as_str()).or_insert(inst);
            if !slots.is_empty() {
                bound.extend(inst.bindings.keys().map(String::as_str));
            }
        }
        // Borrow ids from the document index and write directly to the final
        // buffer. A wide tree need not allocate one string per child or line.
        let mut outline = String::new();
        let mut lines = 0;
        let mut truncated = false;
        let mut stack: Vec<_> = roots.iter().rev().map(|r| (r.as_str(), 0usize)).collect();
        while let Some((id, d)) = stack.pop() {
            if lines >= MAX_OUTLINE_LINES {
                truncated = true;
                break;
            }
            let Some(node) = doc.nodes.get(id) else { continue };
            if lines != 0 { outline.push('\n'); }
            lines += 1;
            write!(outline, "{:width$}", "", width = d * 2)?;
            let Node::Element(e) = node else {
                if let Node::Text(t) = node {
                    write!(outline, "\"{}\" #{id}", clip(t.text.trim(), 60))?;
                }
                continue;
            };
            let size = geometry.and_then(|g| g.rect(id));
            if let Some(inst) = instances.get(id) {
                let cname = doc.components.get(&inst.component_id).map_or("?", |c| c.name.as_str());
                write!(outline, "<{cname}")?;
                for (key, value) in &inst.props {
                    match value {
                        PropValue::Bool(b) => write!(outline, " {key}={b}")?,
                        PropValue::Text(s) => write!(outline, " {key}=\"{}\"", clip(s, 30))?,
                    }
                }
                write!(outline, "> #{id}")?;
                if let Some([_, _, w, h]) = size { write!(outline, " {w}×{h}")?; }
                outline.push_str(" (instance)");
                // Only slot content is the instance's own.
                if d + 1 < depth && !slots.is_empty() {
                    let mut todo = vec![id];
                    let mut slot_kids = Vec::new();
                    while let Some(n) = todo.pop() {
                        for k in index.children(n) {
                            if slots.contains(k) {
                                slot_kids.push(k.as_str());
                            } else if bound.contains(k.as_str()) {
                                todo.push(k);
                            }
                        }
                    }
                    for slot in slot_kids.into_iter().rev() {
                        write!(outline, "\n{:width$}[slot] #{slot}", "", width = (d + 1) * 2)?;
                        lines += 1;
                        stack.extend(index.children(slot).iter().rev().map(|k| (k.as_str(), d + 2)));
                    }
                }
                continue;
            }
            write!(outline, "<{}", e.tag)?;
            if let Some(classes) = e.attributes.get("class") {
                outline.push('.');
                for (i, class) in classes.split_whitespace().enumerate() {
                    if i != 0 { outline.push('.'); }
                    outline.push_str(class);
                }
            }
            outline.push('>');
            if let Some(name) = e.attributes.get(sheet_model::NAME_ATTRIBUTE).or_else(|| e.attributes.get(sheet_model::PAGE_ATTRIBUTE)) {
                write!(outline, " \"{name}\"")?;
            }
            write!(outline, " #{id}")?;
            if let Some([_, _, w, h]) = size { write!(outline, " {w}×{h}")?; }
            outline.push_str(match (e.styles.get("display").map(String::as_str), e.styles.get("flex-direction").map(String::as_str)) {
                (Some("flex" | "inline-flex"), Some("column")) => " flex-col",
                (Some("flex" | "inline-flex"), _) => " flex-row",
                (Some("grid"), _) => " grid",
                _ => "",
            });
            let kids = index.children(id);
            if let [only] = kids && let Some(Node::Text(t)) = doc.nodes.get(only) {
                write!(outline, " \"{}\"", clip(t.text.trim(), 60))?;
            } else if d + 1 < depth {
                stack.extend(kids.iter().rev().map(|k| (k.as_str(), d + 1)));
            } else if !kids.is_empty() {
                write!(outline, " (+{} children)", kids.len())?;
            }
        }
        let pages: Vec<Value> = doc.pages().into_iter().map(|p| json!({ "pageId": p.id, "name": p.name })).collect();
        let mut result = json!({ "revision": revision, "truncated": truncated, "pages": pages });
        result["outline"] = Value::String(outline);
        Ok(result)
    }

    pub fn get_computed_styles(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design, opt_str(args, "draftId"))?;
        let ids: Vec<String> = args.get("nodeIds").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        if ids.is_empty() || ids.len() > MAX_STYLE_NODES {
            return Err(ToolError(format!("Pass nodeIds: 1 to {MAX_STYLE_NODES} element ids. Nothing was read.")));
        }
        let mut by_page: BTreeMap<Option<NodeId>, HashSet<NodeId>> = BTreeMap::new();
        for id in &ids {
            if doc.element(id).is_none() {
                return Err(ToolError(format!("\"{id}\" is not an element of this design; text takes its parent's styles. Nothing was read.")));
            }
            by_page.entry(sheet_render::page_of(&doc, id)).or_default().insert(id.clone());
        }
        let mut boxes = Boxes::new(&doc, self.db, self.pages);
        let mut out = serde_json::Map::new();
        for (page, set) in by_page {
            let viewport = sheet_render::page_box(&doc, &page);
            let laid = boxes.page(&page);
            let matched = sheet_css::StyledTree::matched_declarations(&doc, &page, sheet_css::Env { viewport }, &set, &laid.sizes);
            for id in set {
                out.insert(id.clone(), json!({ "styles": matched.get(&id), "box": laid.rect(&id), "inline": doc.element(&id).map(|e| &e.styles) }));
            }
        }
        Ok(json!({ "revision": revision, "nodes": out }))
    }

    pub fn set_text(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let draft = opt_str(args, "draftId");
        let node = str_arg(args, "nodeId")?;
        let text = args.get("text").and_then(Value::as_str).ok_or_else(|| ToolError("`text` is required (a string). Nothing was changed.".into()))?;
        let (doc, read_at) = load(self.db, design, draft)?;
        // The text node: the node itself, or an element's only text child.
        let target = match doc.nodes.get(node) {
            Some(Node::Text(_)) => node.to_owned(),
            Some(Node::Element(_)) => {
                let index = doc.index();
                match index.children(node) {
                    [only] if matches!(doc.nodes.get(only), Some(Node::Text(_))) => only.clone(),
                    _ => return Err(ToolError(format!("\"{node}\" holds more than one text or other layers; pass the text node's id (getTreeSummary shows it). Nothing was changed."))),
                }
            }
            None => return Err(ToolError(format!("\"{node}\" is not in this design. Nothing was changed."))),
        };
        let op = match doc.bound_index().get(&target).cloned() {
            None => Operation::NodePatch { id: target.clone(), patch: sheet_model::ops::NodePatch::Text { text: text.to_owned() } },
            Some(b) => {
                // A text prop says it best; else the instance overrides that text.
                let inst = &doc.instances[&b.instance];
                let prop = doc.components.get(&inst.component_id).and_then(|c| c.props.iter().find(|p| matches!(&p.kind, PropKind::Text { target } if *target == b.template)));
                match prop {
                    Some(p) => Operation::InstanceSetProps { instance_id: b.instance.clone(), props: BTreeMap::from([(p.name.clone(), Some(PropValue::Text(text.to_owned())))]) },
                    None => Operation::InstanceSetOverride { instance_id: b.instance.clone(), id: target.clone(), value: Override::Text { text: text.to_owned() } },
                }
            }
        };
        let (revision, changed) = self.apply_ops(design, draft, read_at, "Set text", vec![op])?;
        Ok(json!({ "applied": true, "revision": revision, "textNodeId": target, "changedNodeIds": changed }))
    }

    pub fn list_components(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design, opt_str(args, "draftId"))?;
        let components: Vec<Value> = doc
            .components
            .values()
            .map(|c| {
                let uses = doc.instances.values().filter(|i| i.component_id == c.id).count();
                let root = c.template_root_ids.first().cloned().unwrap_or_default();
                json!({
                    "id": c.id, "name": c.name, "tag": sheet_model::code::pascal(&c.name), "description": c.description,
                    "props": c.props, "instances": uses, "templateRootId": root,
                    "html": clip(&doc.node_html(&root), 3_000),
                })
            })
            .collect();
        Ok(json!({ "revision": revision, "components": components }))
    }

    pub fn export_code(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design, opt_str(args, "draftId"))?;
        let styling = match opt_str(args, "format").unwrap_or("react") {
            "react" => Styling::Inline,
            "tailwind" => Styling::Tailwind,
            other => return Err(ToolError(format!("`format` must be react or tailwind, not \"{other}\". Nothing was exported."))),
        };
        let lang = match opt_str(args, "language").unwrap_or("tsx") {
            "tsx" => Lang::Tsx,
            "jsx" => Lang::Jsx,
            other => return Err(ToolError(format!("`language` must be tsx or jsx, not \"{other}\". Nothing was exported."))),
        };
        if let Some(raw) = opt_str(args, "path") {
            let path = std::path::PathBuf::from(raw);
            if !path.is_absolute() || !path.parent().is_some_and(std::path::Path::is_dir) {
                return Err(ToolError(format!("`path` must be absolute, in a folder that exists, not \"{raw}\". Nothing was exported.")));
            }
            let code = crate::web_export::code(self.db, &doc, opt_str(args, "rootId"), styling, Some(lang)).map_err(ToolError)?;
            std::fs::write(&path, &code).map_err(|e| ToolError(format!("Could not write {} ({e}). The design is unchanged; pass a path you can write to.", path.display())))?;
            return Ok(json!({ "revision": revision, "path": path.display().to_string(), "bytes": code.len() }));
        }
        let code = crate::web_export::code(self.db, &doc, opt_str(args, "rootId"), styling, Some(lang)).map_err(ToolError)?;
        Ok(json!({ "revision": revision, "code": code }))
    }
}
