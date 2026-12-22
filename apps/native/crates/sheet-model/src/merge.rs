//! Three-way merge of documents: base, Main (left) and a branch (right), field by field.
//!
//! Agreement wins, a one-sided change wins, objects recurse, and anything else is a conflict
//! that takes Main's value unless a resolution picks the branch. Order arrays are re-derived
//! from `order` fields afterwards, so two independent inserts never conflict.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::{Document, ParseError};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Node,
    Stylesheet,
    Rule,
    Component,
    Instance,
    Document,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Scope::Node => "node",
            Scope::Stylesheet => "stylesheet",
            Scope::Rule => "rule",
            Scope::Component => "component",
            Scope::Instance => "instance",
            Scope::Document => "document",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Main,
    Branch,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub id: String,
    pub scope: Scope,
    pub target_id: String,
    pub path: String,
    pub base: Option<Value>,
    pub main: Option<Value>,
    pub draft: Option<Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
}

#[derive(Debug)]
pub struct Merged {
    pub document: Document,
    pub conflicts: Vec<Conflict>,
    pub unresolved: Vec<String>,
    pub summary: Summary,
}

struct Ctx<'a> {
    conflicts: Vec<Conflict>,
    unresolved: Vec<String>,
    resolutions: &'a BTreeMap<String, Side>,
}

fn conflict_id(scope: Scope, target: &str, path: &str) -> String {
    format!("{}:{target}:{}", scope.name(), if path.is_empty() { "$" } else { path })
}

/// `None` is a missing value (absent key or deleted entry).
fn merge_value(base: Option<&Value>, left: Option<&Value>, right: Option<&Value>, scope: Scope, target: &str, path: &str, cx: &mut Ctx<'_>) -> Option<Value> {
    if left == right {
        return left.cloned();
    }
    if base == left {
        return right.cloned();
    }
    if base == right {
        return left.cloned();
    }
    if let (Some(Value::Object(l)), Some(Value::Object(r))) = (left, right)
        && matches!(base, None | Some(Value::Object(_)))
        && !matches!((scope, path), (Scope::Component, "program.source") | (Scope::Instance, "source"))
    {
        let empty = Map::new();
        let b = match base {
            Some(Value::Object(b)) => b,
            _ => &empty,
        };
        let keys: BTreeSet<&String> = b.keys().chain(l.keys()).chain(r.keys()).collect();
        let mut out = Map::new();
        for k in keys {
            let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
            if let Some(v) = merge_value(b.get(k), l.get(k), r.get(k), scope, target, &p, cx) {
                out.insert(k.clone(), v);
            }
        }
        return Some(Value::Object(out));
    }
    let id = conflict_id(scope, target, path);
    let resolution = cx.resolutions.get(&id).copied();
    cx.conflicts.push(Conflict { id: id.clone(), scope, target_id: target.to_owned(), path: path.to_owned(), base: base.cloned(), main: left.cloned(), draft: right.cloned() });
    if resolution.is_none() {
        cx.unresolved.push(id);
    }
    if resolution == Some(Side::Branch) { right.cloned() } else { left.cloned() }
}

fn obj(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn merge_collection(scope: Scope, base: &Map<String, Value>, left: &Map<String, Value>, right: &Map<String, Value>, cx: &mut Ctx<'_>) -> Map<String, Value> {
    let ids: BTreeSet<&String> = base.keys().chain(left.keys()).chain(right.keys()).collect();
    let mut out = Map::new();
    for id in ids {
        if let Some(v) = merge_value(base.get(id), left.get(id), right.get(id), scope, id, "", cx) {
            out.insert(id.clone(), v);
        }
    }
    out
}

/// A layer follows the parent it was placed in. When one side adds a layer inside a subtree the
/// other side deleted, the field merge keeps the new layer (the deleting side never changed it)
/// but its parent is gone, a shape `validate_tree` refuses. Walk the tree from the roots and keep
/// only what hangs off a branch that survived: the deletion wins, as it already does for every
/// other layer of the deleted subtree, so a delete-versus-add pair merges instead of failing.
fn prune_orphans(nodes: Map<String, Value>) -> Map<String, Value> {
    let parent = |id: &str| nodes.get(id)?.get("parentId")?.as_str().map(str::to_owned);
    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    let mut queue: Vec<String> = Vec::new();
    for id in nodes.keys() {
        match parent(id) {
            Some(parent) => children.entry(parent).or_default().push(id.clone()),
            None => queue.push(id.clone()),
        }
    }
    let is_text = |id: &str| nodes.get(id).and_then(|n| n.get("kind")).and_then(Value::as_str) == Some("text");
    let mut kept = HashSet::new();
    while let Some(id) = queue.pop() {
        // A parent cycle is reachable from no root, so it leaves the document here too.
        if !kept.insert(id.clone()) || is_text(&id) {
            continue;
        }
        queue.extend(children.remove(&id).unwrap_or_default());
    }
    nodes.into_iter().filter(|(id, _)| kept.contains(id.as_str())).collect()
}

fn strip_sheets(sheets: &Map<String, Value>) -> Map<String, Value> {
    sheets
        .iter()
        .map(|(id, s)| {
            let mut s = obj(s);
            s.remove("rules");
            s.remove("ruleOrder");
            (id.clone(), Value::Object(s))
        })
        .collect()
}

fn rules_of(doc: &Value, sheet: &str) -> Map<String, Value> {
    doc.pointer(&format!("/stylesheets/{}/rules", sheet.replace('~', "~0").replace('/', "~1"))).map(obj).unwrap_or_default()
}

/// Reconciles local import rules with the layers that carry their markers after a merge:
/// - Restores a base rule deleted when one side replaced its last carrier if the other side kept
///   or copied a carrier (while leaving deliberate deletions beside a live carrier deleted).
/// - Prunes a base rule that survived because each side still carried a different root, once the
///   merged document no longer has any layer carrying its marker.
fn reconcile_scoped_rules(document: &mut Document, base: &Document, sides: [&Document; 2]) {
    let markers = |doc: &Document| -> HashSet<String> { doc.nodes.values().flat_map(crate::html::scope_markers).map(str::to_owned).collect() };
    let live = markers(document);
    let base_markers = markers(base);
    let gone: HashSet<&str> = base_markers.iter().filter(|m| !live.contains(m.as_str())).map(String::as_str).collect();
    let carried = sides.map(markers);
    for (id, sheet) in &base.stylesheets {
        let Some(merged) = document.stylesheets.get_mut(id) else { continue };
        for (key, rule) in &sheet.rules {
            if let Some(current) = merged.rules.get(key) {
                if !gone.is_empty()
                    && crate::html::needs_marker(&current.selector, &gone)
                    && !live.iter().any(|marker| current.selector.contains(marker.as_str()))
                {
                    merged.rules.remove(key);
                }
                continue;
            }
            if live.is_empty() {
                continue;
            }
            let found = sides.map(|side| side.stylesheets.get(id).and_then(|s| s.rules.get(key)));
            let mut named = live.iter().filter(|marker| rule.selector.contains(marker.as_str())).peekable();
            let left_with_layers = named.peek().is_some()
                && named.all(|marker| found.iter().zip(&carried).all(|(rule, carried)| rule.is_some() || !carried.contains(marker)));
            if left_with_layers && found.contains(&Some(rule)) {
                merged.rules.insert(key.clone(), rule.clone());
            }
        }
    }
}

/// Nodes added, removed and changed from `a` to `b`.
pub fn summary(a: &Document, b: &Document) -> Summary {
    let mut s = Summary::default();
    for (id, node) in b.nodes.iter() {
        match a.nodes.get(id) {
            None => s.added += 1,
            Some(old) if old != node || a.layer_state(id) != b.layer_state(id) => s.changed += 1,
            Some(_) => {}
        }
    }
    s.removed = a.nodes.keys().filter(|id| !b.nodes.contains_key(*id)).count();
    s
}

pub fn merge(base: &Document, main: &Document, branch: &Document, resolutions: &BTreeMap<String, Side>) -> Result<Merged, ParseError> {
    let to = |d: &Document| serde_json::to_value(d).unwrap_or(Value::Null);
    let (b, mut l, mut r) = (to(base), to(main), to(branch));
    let mut cx = Ctx { conflicts: Vec::new(), unresolved: Vec::new(), resolutions };

    if !base.instances.is_empty() {
        let left = main.bound_index();
        let right = branch.bound_index();
        for (id, binding) in base.bound_index() {
            if left.get(&id) != Some(&binding) || right.get(&id) != Some(&binding) {
                continue;
            }
            for side in [&mut l, &mut r] {
                if let Some(layer) = side["nodes"].get_mut(&id) {
                    for property in ["tag", "text", "attributes", "styles"] {
                        if let Some(value) = b["nodes"][&id].get(property) {
                            layer[property] = value.clone();
                        }
                    }
                }
            }
        }
    }
    let nodes = prune_orphans(merge_collection(Scope::Node, &obj(&b["nodes"]), &obj(&l["nodes"]), &obj(&r["nodes"]), &mut cx));
    let mut sheets = merge_collection(Scope::Stylesheet, &strip_sheets(&obj(&b["stylesheets"])), &strip_sheets(&obj(&l["stylesheets"])), &strip_sheets(&obj(&r["stylesheets"])), &mut cx);
    let ids: Vec<String> = sheets.keys().cloned().collect();
    for id in ids {
        let rules = merge_collection(Scope::Rule, &rules_of(&b, &id), &rules_of(&l, &id), &rules_of(&r, &id), &mut cx);
        if let Some(Value::Object(sheet)) = sheets.get_mut(&id) {
            sheet.insert("rules".into(), Value::Object(rules));
            sheet.insert("ruleOrder".into(), Value::Array(Vec::new()));
        }
    }
    let components = merge_collection(Scope::Component, &obj(&b["components"]), &obj(&l["components"]), &obj(&r["components"]), &mut cx);
    let mut instances = merge_collection(Scope::Instance, &obj(&b["instances"]), &obj(&l["instances"]), &obj(&r["instances"]), &mut cx);
    let name = merge_value(Some(&b["name"]), Some(&l["name"]), Some(&r["name"]), Scope::Document, main.id.as_str(), "name", &mut cx).unwrap_or(l["name"].clone());

    // Derived instance state follows the nodes: drop bindings to merged-away nodes.
    for inst in instances.values_mut() {
        if let Some(Value::Object(bindings)) = inst.get_mut("bindings") {
            bindings.retain(|live, template| nodes.contains_key(live) && template.as_str().is_some_and(|t| nodes.contains_key(t)));
        }
    }
    instances.retain(|_, inst| inst.get("rootId").and_then(Value::as_str).is_none_or(|root| nodes.contains_key(root)));

    let mut doc_value = l.clone();
    // Merge authored page settings, leaving timestamps and migration records on Main.
    for field in ["page", "pageOneName", "stageColors"] {
        let path = format!("metadata.{field}");
        let [bv, lv, rv] = [&b, &l, &r].map(|doc| doc["metadata"].get(field));
        let value = merge_value(bv, lv, rv, Scope::Document, &main.id, &path, &mut cx);
        if let Some(fields) = doc_value["metadata"].as_object_mut() {
            match value {
                Some(v) => { fields.insert(field.to_owned(), v); }
                None => { fields.remove(field); }
            }
        }
    }
    // Missing layer-state entries and omitted false flags represent LayerState::default().
    // Normalize every mentioned layer across all three versions before merging so independent
    // lock/hide changes combine instead of conflicting on the whole entry, then prune defaults.
    {
        let mut ids = std::collections::BTreeSet::new();
        for doc in [&b, &l, &r] {
            if let Some(map) = doc["metadata"].get("layerStates").and_then(Value::as_object) {
                ids.extend(map.keys().cloned());
            }
        }
        let normalize = |doc: &Value| {
            let map = doc["metadata"].get("layerStates").and_then(Value::as_object);
            let mut out = Map::new();
            for id in &ids {
                let entry = map.and_then(|m| m.get(id)).and_then(Value::as_object);
                let locked = entry.and_then(|e| e.get("locked")).and_then(Value::as_bool).unwrap_or(false);
                let hidden = entry.and_then(|e| e.get("hidden")).and_then(Value::as_bool).unwrap_or(false);
                let mut norm = Map::new();
                norm.insert("locked".into(), Value::Bool(locked));
                norm.insert("hidden".into(), Value::Bool(hidden));
                out.insert(id.clone(), Value::Object(norm));
            }
            Value::Object(out)
        };
        let [bv, lv, rv] = [&b, &l, &r].map(normalize);
        let merged = merge_value(Some(&bv), Some(&lv), Some(&rv), Scope::Document, &main.id, "metadata.layerStates", &mut cx);
        if let Some(fields) = doc_value["metadata"].as_object_mut() {
            let mut pruned = Map::new();
            if let Some(Value::Object(map)) = merged {
                for (id, entry) in map {
                    let locked = entry.get("locked").and_then(Value::as_bool).unwrap_or(false);
                    let hidden = entry.get("hidden").and_then(Value::as_bool).unwrap_or(false);
                    if locked || hidden {
                        let mut out = Map::new();
                        if locked { out.insert("locked".into(), Value::Bool(true)); }
                        if hidden { out.insert("hidden".into(), Value::Bool(true)); }
                        pruned.insert(id, Value::Object(out));
                    }
                }
            }
            if pruned.is_empty() {
                fields.remove("layerStates");
            } else {
                fields.insert("layerStates".into(), Value::Object(pruned));
            }
        }
    }
    doc_value["name"] = name;
    doc_value["nodes"] = Value::Object(nodes);
    doc_value["stylesheets"] = Value::Object(sheets);
    doc_value["components"] = Value::Object(components);
    doc_value["instances"] = Value::Object(instances);
    let mut document: Document = serde_json::from_value(doc_value).map_err(ParseError::Json)?;
    document.metadata.layer_states.retain(|id, _| document.nodes.contains_key(id));
    reconcile_scoped_rules(&mut document, base, [main, branch]);
    document.sync_orders();
    document.validate_tree()?;
    let mut changed = std::collections::HashSet::new();
    let roots: Vec<_> = document.instances.values().filter(|i| document.enclosing_instance(i).is_none()).map(|i| i.id.clone()).collect();
    for id in roots {
        document.rerender_instance(&id, &mut changed).map_err(ParseError::Component)?;
    }
    let summary = summary(base, &document);
    Ok(Merged { document, conflicts: cx.conflicts, unresolved: cx.unresolved, summary })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{NodePatch, Operation};
    use crate::{ElementNode, Namespace, Node, Transaction};

    fn base() -> Document {
        let mut d = Document::empty("d", "Doc", 0.0);
        let mut styles = crate::Props::new();
        styles.insert("color".into(), "red".to_owned());
        d.nodes.insert("a".into(), Node::Element(ElementNode { id: "a".into(), parent_id: None, order: 1.0, namespace: Namespace::Html, tag: "div".into(), attributes: Default::default(), styles }));
        d.roots = vec!["a".into()];
        d
    }

    fn patch(d: &Document, k: &str, v: &str) -> Document {
        let mut styles = BTreeMap::new();
        styles.insert(k.to_owned(), Some(v.to_owned()));
        let tx = Transaction::new("p", vec![Operation::NodePatch { id: "a".into(), patch: NodePatch::Element { tag: None, attributes: BTreeMap::new(), styles } }]);
        match d.apply(&tx) {
            Ok(r) => r.document,
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn layer_state_flags_merge_when_one_side_clears_to_default() {
        let node = Node::Element(ElementNode {
            id: "a".into(), parent_id: None, order: 0.0, namespace: Namespace::Html,
            tag: "div".into(), attributes: Default::default(), styles: Default::default(),
        });
        let base = Document::empty("d", "D", 0.0)
            .apply(&Transaction::new("Add", vec![
                Operation::NodeInsert { node },
                Operation::LayerSetState { id: "a".into(), state: crate::LayerState { locked: false, hidden: true } },
            ]))
            .unwrap()
            .document;
        let main = base
            .apply(&Transaction::new("Show", vec![
                Operation::LayerSetState { id: "a".into(), state: crate::LayerState { locked: false, hidden: false } },
            ]))
            .unwrap()
            .document;
        let branch = base
            .apply(&Transaction::new("Lock", vec![
                Operation::LayerSetState { id: "a".into(), state: crate::LayerState { locked: true, hidden: true } },
            ]))
            .unwrap()
            .document;
        let merged = merge(&base, &main, &branch, &Default::default()).unwrap();
        assert!(merged.unresolved.is_empty());
        assert_eq!(merged.document.layer_state("a"), crate::LayerState { locked: true, hidden: false });
    }

    #[test]
    fn independent_fields_merge_and_same_field_conflicts() {
        let b = base();
        let main = patch(&b, "width", "10px");
        let branch = patch(&b, "height", "20px");
        let Ok(m) = merge(&b, &main, &branch, &BTreeMap::new()) else { panic!("merges") };
        assert!(m.conflicts.is_empty());
        let a = m.document.element("a").map(|e| e.styles.clone()).unwrap_or_default();
        assert_eq!((a.get("width").map(String::as_str), a.get("height").map(String::as_str)), (Some("10px"), Some("20px")));

        let main = patch(&b, "color", "blue");
        let branch = patch(&b, "color", "green");
        let Ok(m) = merge(&b, &main, &branch, &BTreeMap::new()) else { panic!("merges") };
        assert_eq!(m.unresolved, vec!["node:a:styles.color".to_owned()]);
        assert_eq!(m.document.element("a").and_then(|e| e.styles.get("color")).map(String::as_str), Some("blue"));

        let mut pick = BTreeMap::new();
        pick.insert("node:a:styles.color".to_owned(), Side::Branch);
        let Ok(m) = merge(&b, &main, &branch, &pick) else { panic!("merges") };
        assert!(m.unresolved.is_empty());
        assert_eq!(m.document.element("a").and_then(|e| e.styles.get("color")).map(String::as_str), Some("green"));
    }
}
