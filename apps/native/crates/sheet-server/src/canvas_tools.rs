//! The tools that make agents fast on the canvas: write HTML in one call, read what the person
//! selected, a compact outline instead of the whole document, the styles that actually apply,
//! a text change without a transaction, components with their props, and code out.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sheet_db::{Applied, Receipt, now_ms};
use sheet_model::code::{Lang, Styling};
use sheet_model::html::{CssScope, FramePositioning, Target};
use sheet_model::{Document, Node, NodeId, Operation, Transaction};

use crate::canvas_layout::Boxes;
use crate::tools::{Call, Ctx, Out, ToolError, iso, load, opt_str, str_arg};

pub(crate) mod discovery;
mod layer;
mod text_range;

pub(crate) fn check_fonts(args: &Value) -> Out {
    use sheet_render::fonts;
    let names = args["families"].as_array().filter(|a| (1..=16).contains(&a.len()))
        .ok_or("Pass 1 to 16 family names to check.")?;
    let weight = match args.get("weight") {
        None => 400,
        Some(v) => v.as_u64().filter(|w| (1..=1000).contains(w)).ok_or("Pass a weight from 1 to 1000.")? as u16,
    };
    let italic = match args.get("style") {
        None => false,
        Some(v) if v == "normal" => false,
        Some(v) if v == "italic" => true,
        _ => return Err(ToolError("Choose normal or italic.".into())),
    };
    let sample = match args.get("sample") {
        None => "Aa09",
        Some(v) => v.as_str().filter(|s| !s.trim().is_empty() && s.chars().count() <= 128)
            .ok_or("Pass up to 128 characters of sample text.")?,
    };
    let mut results = Vec::new();
    for value in names {
        let name = value.as_str().map(str::trim).filter(|s| !s.is_empty() && s.chars().count() <= 128 && !s.contains([',', '"', '\'', '\n']))
            .ok_or("Supply single family names, not CSS stacks.")?;
        let mut row = json!({"family":name, "available":false});
        if let Some(family) = fonts::family_info(name) {
            row["available"] = json!(true);
            row["bundled"] = json!(family.bundled);
            row["styles"] = json!(family.styles);
            if !family.axes.is_empty() { row["axes"] = json!(family.axes); }
            if !family.axes.contains_key("wght") { row["weights"] = json!(family.weights); }
        }
        row["embeddable"] = json!(!italic && fonts::WEB_FACES.iter().any(|face| {
            face.family.eq_ignore_ascii_case(name) && (face.weight.0..=face.weight.1).contains(&weight)
        }));
        row["rendered"] = Value::Array(fonts::sample(name, weight, italic, sample).into_iter().map(|f| {
            json!({"family":f.family,"weight":f.weight,"substituted":f.substituted})
        }).collect());
        results.push(row);
    }
    Ok(json!({"fonts":results}))
}

const MAX_STYLE_NODES: usize = 20;

fn clip(s: &str, n: usize) -> Cow<'_, str> {
    match s.char_indices().nth(n) {
        Some((end, _)) => Cow::Owned(format!("{}…", &s[..end])),
        None => Cow::Borrowed(s),
    }
}

/// The instance `id` is the root of, as an agent reads it: component and prop values.
fn instance_json(doc: &Document, id: &str, compact: bool) -> Value {
    let Some(inst) = doc.instance_rooted_at(id).or_else(|| doc.instances.values().find(|i| i.bindings.contains_key(id))) else { return Value::Null };
    let component = doc.components.get(&inst.component_id);
    if compact {
        return json!({"instanceId":inst.id, "componentId":inst.component_id, "component":component.map(|c| clip(&c.name, 60))});
    }
    json!({
        "instanceId": inst.id,
        "componentId": inst.component_id,
        "component": component.map(|c| c.name.clone()),
        "props": doc.effective_props(inst).unwrap_or_else(|_| inst.props.clone()),
        "source": component.and_then(|c| c.source()),
        "usage": inst.source,
    })
}

/// Rejects malformed selection arguments whether or not an editor is open.
pub(crate) fn check_selection_args(args: &Value) -> Result<bool, ToolError> {
    let strict = discovery::flag(args, "strict")?;
    if !strict {
        return Ok(false);
    }
    str_arg(args, "designId")?;
    Ok(true)
}

pub(crate) fn selection_guard(args: &Value, focus: &sheet_db::EditorFocus) -> Option<Out> {
    match check_selection_args(args) {
        Ok(true) => {}
        Ok(false) => return None,
        Err(error) => return Some(Err(error)),
    }
    let design = opt_str(args, "designId").unwrap_or_default();
    if design == focus.design_id {
        return None;
    }
    Some(Ok(json!({"open":true,"status":"mismatch","reason":"design","selection":[]})))
}

fn declaration_json(d: &sheet_css::cascade::Declaration) -> Value {
    use sheet_css::cascade::Origin;
    let mut source = match &d.origin {
        Origin::Inline => json!({"kind":"inline"}),
        Origin::Attribute => json!({"kind":"attribute"}),
        Origin::Rule { sheet, rule, selector } => json!({"kind":"rule","stylesheetId":sheet,"ruleId":rule,"selector":selector}),
        Origin::Template { instance, template } => json!({"kind":"template","instanceId":instance,"templateId":template}),
        Origin::Override { instance } => json!({"kind":"override","instanceId":instance}),
    };
    source["nodeId"] = json!(d.node);
    source["property"] = json!(d.property);
    source["value"] = json!(d.value);
    if d.important { source["important"] = json!(true); }
    source
}

impl Call<'_> {
    pub(crate) fn edit(&self, args: &Value, intent: impl serde::Serialize, plan: impl FnOnce(&Arc<Document>) -> Result<(Transaction, Value), ToolError>) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, read_at) = load(self.db, design)?;
        let key = opt_str(args, "idempotencyKey");
        let fingerprint = if let Some(key) = key {
            let hash: [u8; 32] = Sha256::digest(serde_json::to_vec(&intent)?).into();
            if let Some((revision, result)) = self.db.receipt(design, key, &hash)? {
                return self.duplicate(design, revision, result);
            }
            Some(hash)
        } else { None };
        if args["expectedRevision"].as_i64().is_some_and(|expected| expected != read_at) {
            return Ok(json!({ "applied": false, "reason": "stale", "revision": read_at }));
        }
        let (mut tx, mut result) = plan(&doc)?;
        if tx.operations.is_empty() {
            result["applied"] = json!(false);
            result["reason"] = json!("Nothing changed.");
            result["revision"] = json!(read_at);
            let (Some(key), Some(fingerprint)) = (key, fingerprint.as_ref()) else { return Ok(result) };
            return match self.db.record_noop(design, read_at, key, Receipt { fingerprint, result: &result })? {
                None => Ok(result),
                Some(Applied::Stale { revision }) => Ok(json!({ "applied": false, "reason": "stale", "revision": revision })),
                Some(_) => {
                    let missing = || ToolError("Could not recover the original receipt. Read the design before retrying.".into());
                    let (revision, result) = self.db.receipt(design, key, fingerprint)?.ok_or_else(missing)?;
                    self.duplicate(design, revision, result)
                }
            };
        }
        if let Some(key) = key { tx.id = key.to_owned(); }
        let receipt = fingerprint.as_ref().map(|fingerprint| Receipt { fingerprint, result: &result });
        match self.apply_target(design, read_at, &tx, receipt)?.0 {
            Applied::Applied { revision, changed, .. } => {
                result["applied"] = json!(true);
                result["revision"] = json!(revision);
                if result.get("rootIds").is_some() {
                    result["changedNodes"] = json!(changed.len());
                } else {
                    result["changedNodeIds"] = json!(changed);
                }
                Ok(result)
            }
            Applied::Stale { revision } => Ok(json!({ "applied": false, "reason": "stale", "revision": revision })),
            Applied::Duplicate { revision } => {
                let missing = || ToolError("Could not recover the original receipt. Read the design before retrying.".into());
                let (_, result) = self.db.receipt(design, &tx.id, &fingerprint.ok_or_else(missing)?)?.ok_or_else(missing)?;
                self.duplicate(design, revision, result)
            }
        }
    }

    pub fn write_html(&self, args: &Value) -> Out {
        let html = str_arg(args, "html")?;
        let preview = match args.get("preview") {
            None => false,
            Some(v) if v == "frame" || v == "final" => true,
            _ => return Err(ToolError("Choose preview `frame` or `final`, or omit it. Nothing was imported.".into())),
        };
        let replace = opt_str(args, "replaceId");
        let parent = opt_str(args, "parentId");
        let page = opt_str(args, "pageId");
        let preset = discovery::optional_id(args, "preset")?;
        if preset.is_some() && (parent.is_some() || replace.is_some()) {
            return Err(ToolError("A preset creates a new frame. Omit parentId and replaceId. Nothing was imported.".into()));
        }
        let name = discovery::optional_id(args, "name")?;
        let bar = args.get("statusBar").map(|v| {
            v.as_object().map(|settings| settings.iter().collect::<BTreeMap<_, _>>())
                .ok_or("Pass statusBar as an object, or omit it. Nothing was imported.")
        }).transpose()?;
        if preset.is_none() && (name.is_some() || bar.is_some()) {
            return Err(ToolError("Use name and statusBar only with a new preset frame. Nothing was imported.".into()));
        }
        let label = match args.get("label") {
            Some(_) => str_arg(args, "label")?,
            None => "Write HTML",
        };
        let scope = match args.get("cssScope") {
            None => CssScope::Global,
            Some(v) if v == "local" => CssScope::Local,
            Some(v) if v == "global" => CssScope::Global,
            _ => return Err(ToolError("Choose cssScope `local` or `global`. Nothing was imported.".into())),
        };
        // Rendering is a response option. Keep it out of both the edit fingerprint
        // and the stored receipt, so retrying a committed write never stores a PNG.
        let intent = ("writeHtml", html, replace, parent, page, label, scope == CssScope::Local);
        let build = |doc: &Arc<Document>| {
            if let Some(page) = page && !doc.is_page_node(page) {
                return Err(ToolError(format!("`{page}` is not a page of this design; call listPages for page ids. Nothing was written.")));
            }
            // Plan against the frame without persisting an empty intermediate revision.
            // Import validation, components and local CSS see the same parent as a
            // separate createFrame followed by writeHtml.
            let frame = if preset.is_some() { Some(self.plan_frame(doc, args)?) } else { None };
            let staged;
            let (doc, parent) = if let Some((node, _)) = &frame {
                staged = doc.apply(&Transaction::new(label, vec![Operation::NodeInsert { node: node.clone() }]))?.document;
                (&staged, Some(node.id()))
            } else {
                (doc.as_ref(), parent)
            };
            let target = match replace {
                Some(id) => Target::Replace { id },
                None => Target::Append { parent: parent.or(page) },
            };
            let placement = if replace.is_none() && parent.is_none_or(|id| doc.is_page_node(id)) {
                FramePositioning::DeferToLayout
            } else {
                FramePositioning::Estimate
            };
            let plan = doc.plan_html(html, target, scope, Some(sheet_icons::inline_icon), placement).map_err(ToolError)?;
            if frame.is_some() && plan.roots.is_empty() {
                return Err(ToolError("Give the new frame content to import. Nothing was inserted.".into()));
            }
            if preview {
                let container = parent.or_else(|| replace.and_then(|id| doc.nodes.get(id)?.parent_id()));
                let inside_frame = container.is_some_and(|id| !doc.is_page_node(id));
                if plan.roots.is_empty() || (!inside_frame && plan.roots.len() > 1) {
                    return Err(ToolError("Preview needs one frame. Wrap the content in a frame or omit preview and use getWebScreenshot. Nothing was imported.".into()));
                }
            }
            let mut result = json!({
                "rootIds": plan.roots, "nodes": plan.node_count, "rules": plan.rule_count, "warnings": plan.warnings,
            });
            let mut instances = Vec::new();
            let mut count = 0;
            let mut named = serde_json::Map::new();
            let mut stylesheets = Vec::new();
            for op in &plan.operations {
                match op {
                    Operation::InstanceCreate { id: Some(id), component_id, root_id: Some(root), .. } => {
                        count += 1;
                        if instances.len() < 32 {
                            instances.push(json!({"rootId":root, "instanceId":id, "componentId":component_id}));
                        }
                    }
                    Operation::NodeInsert { node: Node::Element(el) } if named.len() < 32 => {
                        if let Some(name) = el.attributes.get("data-name").map(|s| s.trim()).filter(|n| !n.is_empty()) {
                            named.entry(name.to_owned()).or_insert_with(|| json!(el.id));
                        }
                    }
                    Operation::StylesheetInsert { stylesheet } => {
                        stylesheets.push(json!(stylesheet.id));
                    }
                    _ => {}
                }
            }
            let mut unrendered = std::collections::BTreeSet::new();
            let mut note = |names: &mut dyn Iterator<Item = &str>| {
                unrendered.extend(names.filter(|k| sheet_css::style::unrendered_property(k)).map(|k| k.to_ascii_lowercase()));
            };
            for op in &plan.operations {
                match op {
                    Operation::NodeInsert { node: Node::Element(el) } => note(&mut el.styles.keys().map(AsRef::as_ref)),
                    Operation::InstanceCreate { slots, .. } => {
                        for node in slots.values().flatten() {
                            if let Node::Element(el) = node {
                                note(&mut el.styles.keys().map(AsRef::as_ref));
                            }
                        }
                    }
                    Operation::InstanceSetOverride {
                        value: sheet_model::Override::Attributes { properties, .. } | sheet_model::Override::CustomProperties { properties },
                        ..
                    } => {
                        note(&mut properties.iter().filter(|(_, v)| v.is_some()).map(|(k, _)| k.as_str()));
                    }
                    Operation::StylesheetInsert { stylesheet } => stylesheet.rules.values().for_each(|rule| note(&mut rule.declarations.keys().map(AsRef::as_ref))),
                    Operation::RuleInsert { rule, .. } => note(&mut rule.declarations.keys().map(AsRef::as_ref)),
                    _ => {}
                }
            }
            if !unrendered.is_empty() {
                let names = unrendered.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
                let warning = format!("{names} kept in the design and its exports, but the canvas does not draw them yet. Check the screenshot, or reach the same look with flex, grid or supported properties.");
                if let Some(list) = result["warnings"].as_array_mut() {
                    list.push(json!(warning));
                }
            }
            if !named.is_empty() {
                result["namedIds"] = Value::Object(named);
            }
            if !stylesheets.is_empty() {
                result["stylesheetIds"] = Value::Array(stylesheets);
            }
            if count > 0 {
                result["instanceCount"] = json!(count);
                result["instances"] = Value::Array(instances);
            }
            let mut tx = Transaction::new(label, plan.operations);
            if placement == FramePositioning::DeferToLayout && !plan.roots.is_empty() {
                let page = parent.or(page).map(str::to_owned);
                crate::frame_placement::place_import(self.db, doc, &page, &mut tx, &plan.roots)?;
            }
            if let Some((node, info)) = frame {
                result["frameId"] = json!(node.id());
                if let Some(device) = info.get("device") { result["device"] = device.clone(); }
                result["nodes"] = json!(plan.node_count + 1);
                tx.operations.insert(0, Operation::NodeInsert { node });
            }
            Ok((tx, result))
        };
        // Keep existing receipt fingerprints byte-for-byte compatible.
        let mut result = match preset {
            Some(preset) => self.edit(args, (intent, preset, name, bar), build)?,
            None => self.edit(args, intent, build)?,
        };
        if preview && result["applied"] == true {
            self.screenshots.attach_frame(self.db, args, &mut result);
        }
        Ok(result)
    }

    pub fn set_text(&self, args: &Value) -> Out {
        let node = str_arg(args, "nodeId")?;
        let text = args.get("text").and_then(Value::as_str).ok_or_else(|| ToolError("`text` is required (a string). Nothing was changed.".into()))?;
        self.edit(args, ("setText", node, text), |doc| {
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
            let ops = if matches!(doc.nodes.get(&target), Some(Node::Text(t)) if t.text == text) {
                Vec::new()
            } else {
                doc.plan_text_edit(&target, text.to_owned())?
            };
            let mut result = json!({ "textNodeId": target });
            match ops.first() {
                Some(Operation::InstanceSetProps { instance_id, props }) => {
                    result["edit"] = json!("prop");
                    result["instanceId"] = json!(instance_id);
                    result["prop"] = json!(props.keys().next());
                    let cleared: Vec<_> = doc.text_bindings(&doc.instances[instance_id])
                        .filter(|b| b.overridden && props.contains_key(b.prop)).map(|b| b.node_id).collect();
                    if !cleared.is_empty() { result["clearedOverrideIds"] = json!(cleared); }
                }
                Some(Operation::InstanceSetOverride { instance_id, .. }) => {
                    result["edit"] = json!("override");
                    result["instanceId"] = json!(instance_id);
                }
                Some(_) => result["edit"] = json!("text"),
                None => {}
            }
            Ok((Transaction::new("Set text", ops), result))
        })
    }
}

impl Ctx<'_> {
    pub fn get_selection(&self, args: &Value) -> Out {
        check_selection_args(args)?;
        let selected = self.db.editor_focus()?;
        if let Some((focus, _)) = &selected && let Some(reply) = selection_guard(args, focus) {
            return reply;
        }
        self.selection_at(args, selected.as_ref())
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
        let (revision, doc) = match self.db.live_document(&focus.design_id) {
            Ok(current) => current,
            Err(sheet_db::DbError::NotFound { .. }) => return Ok(json!({ "open": false, "note": "The selected design is no longer available. Reopen it in Sheet." })),
            Err(e) => return Err(e.into()),
        };
        let compact = discovery::flag(args, "compact")?;
        let mut boxes = Boxes::new(&doc, self.db, self.pages);
        let mut describe = |id: &str| {
            let node = &doc.nodes[id];
            let mut row = json!({
                "id": id,
                "name": doc.layer_name(id),
                "kind": if matches!(node, Node::Text(_)) { "text" } else { "element" },
                "tag": node.as_element().map(|e| &e.tag),
                "parentId": node.parent_id(),
                "box": boxes.rect(id),
                "instance": instance_json(&doc, id, compact),
            });
            discovery::layer_state(&doc, id, &mut row);
            if compact {
                row["frameId"] = json!(discovery::frame_id(&doc, id));
            } else {
                if doc.hidden_by(id).is_none() { row["html"] = json!(clip(&doc.portable_node_html(id), 4_000)); }
            }
            row
        };
        let ids: Vec<_> = focus.selection.iter().filter(|id| doc.nodes.contains_key(id)).collect();
        let secs = (now_ms() - at).max(0) / 1000;
        let blank = note.is_none() && focus.page_id.is_none() && focus.selection.is_empty()
            && crate::tools::is_blank(&doc, revision);
        if compact {
            let page = discovery::Page::new(args, ("getSelection", &focus.design_id, &focus.page_id, revision, &ids))?;
            let mut result = json!({
                "open":true, "designId":focus.design_id, "name":clip(&doc.name, 60),
                "pageId":focus.page_id, "revision":revision, "secondsAgo":secs, "selection":[],
            });
            if blank { result["blank"] = json!(true); }
            if let Some(note) = note { result["note"] = json!(note); }
            return page.collect(result, "selection", &ids, |&id| Ok((id.as_str(), describe(id))));
        }
        if discovery::paging_requested(args) {
            return Err(ToolError("Pass `compact:true` to page the selection without HTML.".into()));
        }
        let nodes: Vec<_> = ids.into_iter().map(|id| describe(id)).collect();
        let mut result = json!({
            "open": true, "designId": focus.design_id, "name": doc.name, "pageId": focus.page_id,
            "revision": revision, "selection": nodes, "updatedAt": iso(*at), "secondsAgo": secs, "note": note,
        });
        if blank { result["blank"] = json!(true); }
        Ok(result)
    }

    pub fn get_computed_styles(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design)?;
        let partial = discovery::flag(args, "partial")?;
        let ids = args["nodeIds"].as_array().filter(|a| (1..=MAX_STYLE_NODES).contains(&a.len()))
            .ok_or_else(|| ToolError(format!("Pass nodeIds: 1 to {MAX_STYLE_NODES} element ids. Nothing was read.")))?
            .iter().map(|id| id.as_str().filter(|s| !s.is_empty()).ok_or("Each nodeId must be a non-empty string."))
            .collect::<Result<Vec<_>, _>>()?;
        self.computed_styles(&doc, revision, &ids, partial, args["includeSources"] == true)
    }

    /// Styles of `ids` in a document the caller already loaded, so a larger reply
    /// can report them beside other facts from the same revision.
    pub(crate) fn computed_styles(&self, doc: &Arc<Document>, revision: i64, ids: &[&str], partial: bool, include_sources: bool) -> Out {
        let mut by_page: BTreeMap<Option<NodeId>, HashSet<NodeId>> = BTreeMap::new();
        let mut out = serde_json::Map::new();
        let mut errors = serde_json::Map::new();
        for &id in ids {
            if doc.element(id).is_none() {
                if partial {
                    let error = match doc.nodes.get(id) {
                        Some(Node::Text(t)) => json!({"reason":"text","parentId":t.parent_id}),
                        _ => json!({"reason":"notFound"}),
                    };
                    out.insert(id.to_owned(), Value::Null);
                    errors.insert(id.to_owned(), error);
                    continue;
                }
                return Err(ToolError(format!("\"{id}\" is not an element of this design; text takes its parent's styles. Nothing was read.")));
            }
            by_page.entry(sheet_render::page_of(doc, id)).or_default().insert(id.to_owned());
        }
        let mut boxes = Boxes::new(doc, self.db, self.pages);
        for (page, set) in by_page {
            let laid = boxes.style_boxes(&page, &set);
            let mut matched = laid.inspect(doc, &page, &set);
            for id in set {
                let inspection = matched.remove(&id).unwrap_or_default();
                let mut node = json!({ "styles": inspection.declared, "effective": inspection.effective,
                    "box": laid.rect(&id), "inline": doc.element(&id).map(|e| &e.styles) });
                discovery::layer_state(doc, &id, &mut node);
                let fonts = sheet_render::fonts::for_element(doc, &id, &inspection);
                if !fonts.is_empty() && (include_sources || fonts.iter().any(|f| f.substituted)) {
                    node["renderedFonts"] = Value::Array(fonts.iter().map(|f| {
                        json!({ "family": f.family, "weight": f.weight, "substituted": f.substituted })
                    }).collect());
                }
                if include_sources {
                    let sources: serde_json::Map<_, _> = inspection.sources.into_iter().map(|(property, source)| {
                        let mut origin = declaration_json(&source.declaration);
                        if source.declaration.node.as_ref() != Some(&id) { origin["inherited"] = json!(true); }
                        if !source.variables.is_empty() { origin["variables"] = Value::Array(source.variables.iter().map(declaration_json).collect()); }
                        (property, origin)
                    }).collect();
                    node["sources"] = Value::Object(sources);
                }
                out.insert(id, node);
            }
        }
        let mut result = json!({ "revision": revision, "nodes": out });
        if partial { result["errors"] = Value::Object(errors); }
        Ok(result)
    }

    pub fn list_components(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design)?;
        let components: Vec<Value> = doc
            .components
            .values()
            .map(|c| {
                let uses = doc.instances.values().filter(|i| i.component_id == c.id && doc.template_owner(&i.root_id).is_none()).count();
                let root = c.template_root_ids.first().cloned().unwrap_or_default();
                json!({
                    "id": c.id, "name": c.name, "tag": sheet_model::code::pascal(&c.name), "description": c.description,
                    "props": c.props, "instances": uses, "templateRootId": root, "source": c.source(),
                    "html": clip(&doc.node_html(&root), 3_000),
                })
            })
            .collect();
        Ok(json!({ "revision": revision, "components": components }))
    }

    pub fn export_code(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design)?;
        let raw_format = opt_str(args, "format").unwrap_or("react");
        let raw_lang = opt_str(args, "language");
        if raw_format == "expo" {
            if args.get("language").is_some() && raw_lang != Some("tsx") {
                return Err("Expo exports React Native TypeScript. Omit language or choose tsx.".into());
            }
            crate::web_export::Options::from_args(args, "expo")?;
            let root = args.get("rootId").map(|_| str_arg(args, "rootId")).transpose()?;
            let path = args.get("path").map(|_| crate::tools::export_path(str_arg(args, "path")?)).transpose()?;
            if path.as_ref().is_some_and(|p| p.symlink_metadata().is_ok()) {
                return Err("That file already exists. Choose a new path for the React Native module.".into());
            }
            let images = crate::tools::design_images(self.db, &doc);
            let source = sheet_render::workers::background(|| crate::mobile::source(&doc, root, &images))?;
            let mut result = json!({ "revision":revision, "filename":"App.tsx", "bytes":source.code.len(), "expo":source.report });
            if let Some(path) = path {
                crate::tools::write_design_export(&path, source.code.as_bytes(), false)?;
                result["path"] = json!(path.display().to_string());
            } else if source.code.len() > 2 * 1024 * 1024 {
                return Err("This React Native module is too large to return inline. Supply an absolute path for the TSX file.".into());
            } else {
                result["code"] = Value::String(source.code);
            }
            return Ok(result);
        }
        let (styling, target) = match (raw_format, raw_lang) {
            ("three", None | Some("tsx")) => (Styling::Inline, crate::web_export::Target::Three),
            ("three", _) => return Err("Omit language for a Three.js TypeScript module.".into()),
            ("effect-ui", None | Some("effect-ui" | "tsx")) => (Styling::Inline, crate::web_export::Target::EffectUi),
            ("effect-ui", Some(other)) => {
                return Err(ToolError(format!(
                    "`language` must be effect-ui or omitted when format is effect-ui, not \"{other}\". Nothing was exported."
                )));
            }
            ("tailwind", Some("effect-ui")) => (Styling::Tailwind, crate::web_export::Target::EffectUi),
            ("react", Some("effect-ui")) => (Styling::Inline, crate::web_export::Target::EffectUi),
            ("react", None | Some("tsx")) => (Styling::Inline, crate::web_export::Target::React(Lang::Tsx)),
            ("react", Some("jsx")) => (Styling::Inline, crate::web_export::Target::React(Lang::Jsx)),
            ("tailwind", None | Some("tsx")) => (Styling::Tailwind, crate::web_export::Target::React(Lang::Tsx)),
            ("tailwind", Some("jsx")) => (Styling::Tailwind, crate::web_export::Target::React(Lang::Jsx)),
            ("react" | "tailwind", Some(other)) => {
                return Err(ToolError(format!(
                    "`language` must be tsx, jsx or effect-ui, not \"{other}\". Nothing was exported."
                )));
            }
            (other, _) => {
                return Err(ToolError(format!(
                    "`format` must be react, tailwind, effect-ui, three or expo, not \"{other}\". Nothing was exported."
                )));
            }
        };
        let root = opt_str(args, "rootId");
        let mut result = json!({ "revision": revision });
        let target_path = opt_str(args, "path").map(crate::tools::export_path).transpose()?;
        let format_tag = match target { crate::web_export::Target::EffectUi => "effect-ui", crate::web_export::Target::Three => "three", _ => "jsx" };
        let options = crate::web_export::Options::from_args(args, format_tag).map_err(ToolError)?;
        let export = crate::web_export::export(self.db, &doc, root, styling, target, options).map_err(ToolError)?;
        export.annotate(&mut result);
        if let Some(path) = target_path {
            std::fs::write(&path, &export.code).map_err(|e| ToolError(format!("Could not write {} ({e}). The design is unchanged; pass a path you can write to.", path.display())))?;
            result["path"] = json!(path.display().to_string());
            result["bytes"] = json!(export.code.len());
        } else {
            result["code"] = Value::String(export.code);
        }
        Ok(result)
    }
}
