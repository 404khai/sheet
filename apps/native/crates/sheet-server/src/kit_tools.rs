//! UI kits for agents: what a kit has, adding one, and placing its components from JSX.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sheet_kits::store::Store;
use sheet_kits::{Kit, Layer, Place};
use sheet_model::{Node, Operation, PropValue, Transaction};

use crate::canvas_tools::discovery::{flag, optional_id};
use crate::tools::{Call, Out, ToolError, opt_str, str_arg};

/// The most directory matches one answer carries.
const FOUND: usize = 12;

fn props(kit: &Kit, name: &str) -> Value {
    let atom = kit.item(name).and_then(|i| kit.atom_of(i));
    let of = |p: &sheet_kits::Prop| {
        let mut out = json!({ "default": p.default });
        if !p.options.is_empty() { out["options"] = json!(p.options) }
        (p.name.clone(), out)
    };
    atom.map_or(Value::Null, |a| a.props.iter().map(of).collect::<serde_json::Map<_, _>>().into())
}

fn missing(kit: &Kit, name: &str) -> ToolError {
    let close: Vec<&str> = kit.items.iter().map(|i| i.name.as_str()).filter(|n| n.contains(name) || name.contains(n)).take(8).collect();
    let hint = if close.is_empty() { "listUiKits with this kit names every component".to_owned() } else { format!("Close names: {}", close.join(", ")) };
    ToolError(format!("{} has no component `{name}`. {hint}.", kit.name))
}

impl Call<'_> {
    fn kit_store(&self) -> Result<Store, ToolError> {
        Ok(Store::beside(self.db.database_path().ok_or("This library is not saved to disk, so it has no UI kits.")?))
    }

    pub(crate) fn list_ui_kits(&self, args: &Value) -> Out {
        // An in-memory library still has the built-in kit.
        let store = self.kit_store().ok();
        let get = |id: &str| match &store {
            Some(store) => store.get(id).map_err(ToolError),
            None if id == sheet_kits::DEFAULT => Ok(sheet_kits::shadcn().clone()),
            None => Err(ToolError(format!("There is no UI kit called {id}."))),
        };
        if let Some(query) = opt_str(args, "find") {
            let query = query.trim_start_matches('@').to_lowercase();
            let list = sheet_kits::registry::directory().map_err(ToolError)?;
            let mut hits: Vec<_> = list.iter().filter(|l| l.name.to_lowercase().contains(&query) || l.description.to_lowercase().contains(&query)).collect();
            hits.sort_by_key(|l| !l.name.to_lowercase().contains(&query));
            let total = hits.len();
            let found: Vec<_> = hits.into_iter().take(FOUND).map(|l| json!({ "registry": l.name, "description": l.description, "homepage": l.homepage })).collect();
            return Ok(json!({ "found": found, "total": total, "nextStep": "Call addUiKit with a `registry` name when the person wants that kit." }));
        }
        let Some(id) = optional_id(args, "kit")? else {
            let mut kits = vec![get(sheet_kits::DEFAULT)?];
            for id in store.iter().flat_map(Store::ids) { kits.extend(get(&id)) }
            return Ok(json!({ "kits": kits.iter().map(|k| json!({ "kit": k.id, "name": k.name, "homepage": k.homepage, "components": k.items.len() })).collect::<Vec<_>>() }));
        };
        let kit = get(id)?;
        let Some(name) = optional_id(args, "component")? else {
            let mut groups: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
            for item in &kit.items {
                let mut line = json!({ "component": item.name });
                let props = props(&kit, &item.name);
                let variants: serde_json::Map<_, _> = props.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.get("options")?.clone()))).filter(|(_, o)| o.as_array().is_some_and(|o| o.iter().any(|o| !o.is_boolean()))).collect();
                if !variants.is_empty() { line["variants"] = variants.into() }
                groups.entry(&item.group).or_default().push(line);
            }
            return Ok(json!({ "kit": kit.id, "name": kit.name, "groups": groups, "notDrawable": kit.skipped.iter().map(|s| &s.name).collect::<Vec<_>>() }));
        };
        let item = kit.item(name).ok_or_else(|| missing(&kit, name))?;
        let sources = match &store { Some(store) => store.sources(id).ok(), None => sheet_kits::store::shadcn_sources().cloned() };
        // Another kit's code would import parts this one does not have.
        let example = sources.as_ref().and_then(|s| s.example(name));
        Ok(json!({
            "kit": kit.id, "component": item.name, "title": item.title, "exports": item.exports, "props": props(&kit, name),
            "examples": item.examples.iter().map(|e| &e.name).collect::<Vec<_>>(), "exampleCode": example,
        }))
    }

    pub(crate) fn add_ui_kit(&self, args: &Value) -> Out {
        let kit = self.kit_store()?.add(str_arg(args, "registry")?, true, &|_| true).map_err(|e| ToolError(format!("{e} Nothing was added.")))?;
        Ok(json!({ "kit": kit.id, "name": kit.name, "components": kit.items.iter().map(|i| &i.name).collect::<Vec<_>>(),
            "notDrawable": kit.skipped }))
    }

    pub(crate) fn insert_ui_kit(&self, args: &Value) -> Out {
        let id = optional_id(args, "kit")?.unwrap_or(sheet_kits::DEFAULT);
        let (code, component) = (opt_str(args, "code"), opt_str(args, "component"));
        let (parent, page) = (opt_str(args, "parentId"), opt_str(args, "pageId"));
        let open = args.get("open").is_some() && flag(args, "open")?;
        let preview = match args.get("preview") {
            None => false,
            Some(v) if v == "frame" || v == "final" => true,
            _ => return Err(ToolError("Choose preview `frame` or `final`, or omit it. Nothing was inserted.".into())),
        };
        let num = |k: &str| args.get(k).and_then(Value::as_f64);
        let (left, top, width) = (num("left"), num("top"), num("width").filter(|w| *w >= 1.0 && *w <= 8192.0));
        let example = opt_str(args, "example");
        let picked: BTreeMap<String, PropValue> = match args.get("props") {
            None => BTreeMap::new(),
            Some(v) => serde_json::from_value(v.clone()).map_err(|_| "`props` maps names to text, numbers or booleans. Nothing was inserted.")?,
        };
        let mut result = self.edit(args, ("insertUiKit", id, code, component, example, &args["props"], parent, (page, open, left, top, width)), |doc| {
            if let Some(page) = page && !doc.is_page_node(page) {
                return Err(ToolError(format!("`{page}` is not a page of this design; call listPages for page ids. Nothing was inserted.")));
            }
            if let Some(parent) = parent && (!doc.nodes.contains_key(parent) || !doc.accepts_children(parent)) {
                return Err(ToolError(format!("`{parent}` cannot hold layers. Pass a frame, an element or an open slot. Nothing was inserted.")));
            }
            let store = self.kit_store();
            let mut kit = match &store {
                Ok(store) => store.get(id).map_err(ToolError)?,
                Err(_) if id == sheet_kits::DEFAULT => sheet_kits::shadcn().clone(),
                Err(e) => return Err(ToolError(e.0.clone())),
            };
            let free = parent.is_none_or(|p| doc.is_page_node(p));
            let layers = match (code, component) {
                (Some(code), None) => {
                    let sources = match &store { Ok(store) => store.sources(id).map_err(ToolError)?, Err(_) => sheet_kits::store::shadcn_sources().cloned().ok_or("shadcn/ui is missing from this build of Sheet.")? };
                    sheet_kits::engine::draw(&sources, &mut kit, code, width.unwrap_or(1280.0), open, free).map_err(|e| ToolError(format!("{e} Nothing was inserted.")))?
                }
                (None, Some(name)) => {
                    let item = kit.item(name).ok_or_else(|| missing(&kit, name))?;
                    if let Some(example) = example {
                        item.examples.iter().find(|e| e.name.eq_ignore_ascii_case(example)).map(|e| e.nodes.clone()).ok_or_else(|| ToolError(format!(
                            "{} has no example `{example}`. It has: {}. Nothing was inserted.", item.title, item.examples.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", "))))?
                    } else {
                        for (prop, value) in &picked {
                            let known = kit.atom_of(item).and_then(|a| a.props.iter().find(|p| p.name == *prop));
                            let ok = known.is_some_and(|p| if p.options.is_empty() { matches!(value, PropValue::Text(_)) } else { p.options.contains(value) });
                            if !ok {
                                return Err(ToolError(format!("{} does not take {prop}={}. Its props are {}. Nothing was inserted.", item.title, json!(value), props(&kit, name))));
                            }
                        }
                        let mut layers = kit.standard(item);
                        if !picked.is_empty() {
                            match layers.as_mut_slice() {
                                [Layer::Use { props, .. }] => props.extend(picked.clone()),
                                _ => layers = kit.atom_of(item).map(|a| vec![kit.instance(a, picked.clone())]).unwrap_or_default(),
                            }
                        }
                        layers
                    }
                }
                _ => return Err(ToolError("Pass `code` with the kit's JSX, or `component` for one component. Nothing was inserted.".into())),
            };
            let home = parent.or(page).map(str::to_owned);
            let at = free.then(|| {
                let (x, y) = doc.free_frame_spot(home.as_deref());
                (left.unwrap_or(x), top.unwrap_or(y))
            });
            let mut planned = sheet_kits::plan(doc, &kit, &layers, &Place { parent: home.clone(), order: doc.next_order(home.as_deref()), at }).map_err(ToolError)?;
            // An axis nobody chose stays open until the measured layers find room.
            if free { planned.unpin(left.is_none(), top.is_none()) }
            let mut named = serde_json::Map::new();
            let mut instances = Vec::new();
            for op in &planned.operations {
                match op {
                    Operation::NodeInsert { node: Node::Element(el) } if named.len() < 32 => {
                        if let Some(name) = el.attributes.get("data-name") { named.entry(name.clone()).or_insert_with(|| json!(el.id)); }
                    }
                    Operation::InstanceCreate { id: Some(id), component_id, root_id: Some(root), .. } if instances.len() < 32 => {
                        instances.push(json!({ "rootId": root, "instanceId": id, "component": component_id }));
                    }
                    _ => {}
                }
            }
            let mut result = json!({ "rootIds": planned.roots });
            if !named.is_empty() { result["namedIds"] = named.into() }
            if !instances.is_empty() { result["instances"] = instances.into() }
            let label = component.map_or_else(|| format!("Add {} components", kit.name), |c| format!("Add {c}"));
            let mut tx = Transaction::new(label, planned.operations);
            if free && (left.is_none() || top.is_none()) {
                crate::frame_placement::place_import(self.db, doc, &home, &mut tx, &planned.roots)?;
            }
            Ok((tx, result))
        })?;
        if preview && result["applied"] == true {
            self.screenshots.attach_frame(self.db, args, &mut result);
        }
        Ok(result)
    }
}
