//! Every kind of step against every kind of outside edit: undo takes back its own edit and
//! nothing of the other's, or it says it was superseded.

use serde_json::{Value, json};
use sheet_model::{Document, Transaction};

use super::{Step, rebase};

type Edit = (&'static str, fn(&Document) -> Option<Value>);

/// The live copy of template layer `template` in `instance`.
fn copy(doc: &Document, instance: &str, template: &str) -> Option<String> {
    doc.instances.get(instance)?.bindings.iter().find(|(_, t)| *t == template).map(|(id, _)| id.clone())
}

fn element(id: &str, parent: Value, tag: &str) -> Value {
    json!({"kind": "element", "id": id, "parentId": parent, "order": 1, "namespace": "html", "tag": tag, "attributes": {}, "styles": {}})
}

fn text(id: &str, parent: &str, value: &str) -> Value {
    json!({"kind": "text", "id": id, "parentId": parent, "order": 2, "text": value})
}

fn insert(node: Value) -> Value { json!({"type": "node.insert", "node": node}) }

fn style(id: &str, key: &str, value: &str) -> Value {
    json!({"type": "node.patch", "id": id, "patch": {"kind": "element", "styles": {key: value}}})
}

fn words(id: &str, value: &str) -> Value {
    json!({"type": "node.patch", "id": id, "patch": {"kind": "text", "text": value}})
}

fn props(slot: bool) -> Value {
    let mut props = vec![json!({"name": "size", "kind": "string", "default": "sm"}), json!({"name": "label", "kind": "text", "target": "words"})];
    if slot { props.push(json!({"name": "icon", "kind": "slot", "target": "dot"})); }
    Value::Array(props)
}

fn apply(doc: &Document, operations: Value) -> Option<(Document, Transaction)> {
    let operations = if operations.is_array() { operations } else { json!([operations]) };
    let result = doc.apply(&Transaction::new("Edit", serde_json::from_value(operations).expect("operations"))).ok()?;
    Some((result.document, result.inverse))
}

/// A card with a title, and a chip component with two instances.
fn design() -> Document {
    let chip = json!({"id": "c", "name": "Chip", "templateRootIds": ["t"], "props": props(false)});
    apply(&Document::empty("d", "D", 0.), json!([
        insert(element("card", Value::Null, "div")), insert(text("title", "card", "Spring")), insert(element("box", Value::Null, "div")),
        {"type": "component.define", "component": chip, "template": [
            element("t", Value::Null, "div"), element("dot", json!("t"), "span"), element("mark", json!("dot"), "b"), text("words", "t", "Go")]},
        {"type": "instance.create", "id": "one", "rootId": "one-root", "componentId": "c", "parentId": "card", "order": 3},
        {"type": "instance.create", "id": "two", "rootId": "two-root", "componentId": "c", "parentId": "box", "order": 1},
        {"type": "stylesheet.insert", "stylesheet": {"id": "s", "name": "S", "order": 1, "rules": {"r": {"id": "r", "selector": ".a", "order": 1, "declarations": {"color": "red"}, "conditions": []}}, "ruleOrder": ["r"]}},
    ])).expect("design").0
}

fn edits() -> Vec<Edit> {
    vec![
        ("title text", |_| Some(words("title", "Autumn"))),
        ("card width", |_| Some(style("card", "width", "9px"))),
        ("card colour", |_| Some(style("card", "color", "blue"))),
        ("insert layer", |_| Some(insert(element("new", json!("card"), "div")))),
        ("insert in new layer", |doc| doc.nodes.contains_key("new").then(|| insert(element("newer", json!("new"), "div")))),
        ("move card", |_| Some(json!({"type": "node.move", "id": "card", "parentId": "box", "order": 5}))),
        ("move box", |_| Some(json!({"type": "node.move", "id": "box", "parentId": "card", "order": 5}))),
        ("delete title", |_| Some(json!({"type": "node.delete", "id": "title"}))),
        ("delete card", |_| Some(json!({"type": "node.delete", "id": "card"}))),
        ("page name", |_| Some(json!({"type": "page.setName", "name": "Home"}))),
        ("rule patch", |_| Some(json!({"type": "rule.patch", "stylesheetId": "s", "id": "r", "patch": {"declarations": {"color": "blue"}}}))),
        ("rule delete", |_| Some(json!({"type": "rule.delete", "stylesheetId": "s", "id": "r"}))),
        ("template style", |_| Some(style("dot", "color", "blue"))),
        ("template text", |_| Some(words("words", "Stop"))),
        ("template insert", |_| Some(insert(element("extra", json!("dot"), "i")))),
        ("template insert text", |_| Some(insert(text("more", "t", "More")))),
        ("template move", |_| Some(json!({"type": "node.move", "id": "mark", "parentId": "t", "order": 9}))),
        ("template delete", |_| Some(json!({"type": "node.delete", "id": "dot"}))),
        ("template delete inner", |_| Some(json!({"type": "node.delete", "id": "mark"}))),
        ("component slot", |_| Some(json!({"type": "component.setProps", "id": "c", "props": props(true)}))),
        ("component fewer props", |_| Some(json!({"type": "component.setProps", "id": "c", "props": []}))),
        ("component rename", |_| Some(json!({"type": "component.rename", "id": "c", "name": "Pill"}))),
        ("define another", |_| Some(json!({"type": "component.define", "component": {"id": "k", "name": "K", "templateRootIds": ["kt"]}, "template": [element("kt", Value::Null, "div")]}))),
        ("use another", |doc| doc.components.contains_key("k").then(|| json!({"type": "instance.create", "id": "kk", "rootId": "kk-root", "componentId": "k", "parentId": "box", "order": 8}))),
        ("create instance", |_| Some(json!({"type": "instance.create", "id": "three", "rootId": "three-root", "componentId": "c", "parentId": "box", "order": 4}))),
        ("new instance size", |doc| doc.instances.contains_key("three").then(|| json!({"type": "instance.setProps", "instanceId": "three", "props": {"size": "lg"}}))),
        ("delete new instance", |doc| doc.instances.contains_key("three").then(|| json!({"type": "instance.delete", "id": "three"}))),
        ("delete instance", |_| Some(json!({"type": "instance.delete", "id": "one"}))),
        ("instance size", |_| Some(json!({"type": "instance.setProps", "instanceId": "one", "props": {"size": "lg"}}))),
        ("instance label", |_| Some(json!({"type": "instance.setProps", "instanceId": "one", "props": {"label": "Hi"}}))),
        ("override dot", |doc| Some(json!({"type": "instance.setOverride", "instanceId": "one", "id": copy(doc, "one", "dot")?,
            "override": {"kind": "attributes", "attributes": {"title": "x"}}}))),
        ("override inner", |doc| Some(json!({"type": "instance.setOverride", "instanceId": "one", "id": copy(doc, "one", "mark")?,
            "override": {"kind": "attributes", "attributes": {"title": "x"}}}))),
        ("override inserted", |doc| Some(json!({"type": "instance.setOverride", "instanceId": "one", "id": copy(doc, "one", "extra")?,
            "override": {"kind": "attributes", "attributes": {"title": "x"}}}))),
        ("override inserted text", |doc| Some(json!({"type": "instance.setOverride", "instanceId": "one", "id": copy(doc, "one", "more")?,
            "override": {"kind": "text", "text": "Mine"}}))),
        ("slot content", |doc| {
            let slot = copy(doc, "one", "dot")?;
            doc.components["c"].props.iter().any(|p| p.name == "icon").then(|| insert(element("mine", json!(slot), "i")))
        }),
    ]
}

fn same(a: &Document, b: &Document) -> bool {
    let rest = |doc: &Document| {
        let mut doc = doc.clone();
        doc.metadata.updated_at = 0.;
        doc
    };
    rest(a) == rest(b)
}

/// Undoes what `rebase` kept. `None` when a step was superseded or no longer applies.
fn undone(steps: Vec<Transaction>, before: &Document, after: &Document, agent: bool) -> Option<Document> {
    let mut stack: Vec<_> = steps.into_iter().map(|tx| if agent { Step::Agent(tx) } else { Step::Edit(tx, None) }).collect();
    rebase(&mut stack, before, after);
    let mut doc = after.clone();
    for step in stack.iter().rev() { doc = doc.apply(step.transaction()?).ok()?.document; }
    Some(doc)
}

#[test]
fn undo_takes_back_only_its_own_edit() {
    let base = design();
    let (mut lost, mut kept, mut refused) = (Vec::new(), 0, Vec::new());
    for (mine, edit) in edits() {
        let Some((edited, inverse)) = edit(&base).and_then(|op| apply(&base, op)) else { continue };
        assert!(same(&edited.apply(&inverse).expect("undo").document, &base), "{mine} undoes");
        for (theirs, outside) in edits() {
            let Some(op) = outside(&edited) else { continue };
            let Some((after, _)) = apply(&edited, op.clone()) else { continue };
            if same(&after, &edited) { continue; }
            let alone = apply(&base, op).map(|(doc, _)| doc);
            match undone(vec![inverse.clone()], &edited, &after, true) {
                None => if alone.is_some_and(|alone| after.apply(&inverse).is_ok_and(|r| same(&r.document, &alone))) { refused.push(format!("{mine} / {theirs}")) },
                Some(doc) if alone.as_ref().is_some_and(|alone| same(&doc, alone)) => kept += 1,
                Some(_) => lost.push(format!("{mine} / {theirs}{}", if alone.is_none() { " (needs the undone edit)" } else { "" })),
            }
        }
    }
    assert!(lost.is_empty(), "undo lost an outside edit: {lost:#?}");
    assert!(kept > 600, "only {kept} undone; needlessly superseded: {refused:#?}");
}

#[test]
fn an_unrelated_edit_never_supersedes_stacked_steps() {
    let base = design();
    let mut bad = Vec::new();
    for (first, edit) in edits() {
        let Some((one, undo_one)) = edit(&base).and_then(|op| apply(&base, op)) else { continue };
        for (second, edit) in edits() {
            let Some((two, undo_two)) = edit(&one).and_then(|op| apply(&one, op)) else { continue };
            let other = json!({"type": "page.setStage", "color": "#123456"});
            let (after, _) = apply(&two, other.clone()).expect("unrelated");
            let expected = apply(&base, other).expect("unrelated").0;
            for agent in [true, false] {
                if !undone(vec![undo_one.clone(), undo_two.clone()], &two, &after, agent).is_some_and(|doc| same(&doc, &expected)) { bad.push(format!("{} {first} / {second}", if agent { "agent" } else { "own" })); }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
