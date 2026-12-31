//! Undo takes back an agent's edit like the person's own, newest first, and never writes over
//! an edit it hasn't shown.

use std::collections::BTreeMap;

use sheet_db::{Applied, Db};
use sheet_model::{Document, ElementNode, Namespace, Node, Operation, TextNode, Transaction, ops::NodePatch};

use super::{Editor, tests::editor};
use crate::App;

const BROWSER: &str = "guest:Browser";

fn title(value: &str) -> Operation {
    Operation::NodePatch { id: "title".into(), patch: NodePatch::Text { text: value.into() } }
}

fn page(name: &str) -> Operation {
    Operation::PageSetName { name: Some(name.into()) }
}

fn style(id: &str, key: &str, value: &str) -> Operation {
    Operation::NodePatch { id: id.into(), patch: NodePatch::Element {
        tag: None, attributes: Default::default(), styles: [(key.to_owned(), Some(value.to_owned()))].into(),
    } }
}

fn layer(id: &str, parent: Option<&str>) -> Operation {
    Operation::NodeInsert { node: Node::Element(ElementNode {
        id: id.into(), parent_id: parent.map(str::to_owned), order: 1.0, namespace: Namespace::Html,
        tag: "div".into(), attributes: Default::default(), styles: Default::default(),
    }) }
}

/// A saved write the editor has not read yet.
fn write(db: &Db, design: &str, author: &str, operations: Vec<Operation>) {
    let revision = db.revision(design).expect("read").expect("design");
    let saved = db.apply(design, revision, &Transaction::new("Outside", operations), author).expect("write");
    assert!(matches!(saved, Applied::Applied { .. }));
}

fn own(ed: &mut Editor, db: &Db, operations: Vec<Operation>) {
    let revision = ed.revision();
    ed.transact(db, Transaction::new("Own", operations));
    assert!(ed.revision() > revision, "{:?}", ed.status);
}

/// A design with a `card` holding a "Spring" `title`, made in one step.
fn poster() -> (Db, Editor, String) {
    let (db, mut ed) = editor();
    let text = Node::Text(TextNode { id: "title".into(), parent_id: Some("card".into()), order: 1.0, text: "Spring".into() });
    own(&mut ed, &db, vec![layer("card", None), Operation::NodeInsert { node: text }]);
    let id = ed.design.id.clone();
    (db, ed, id)
}

fn words(doc: &Document) -> &str {
    match doc.nodes.get("title") { Some(Node::Text(text)) => &text.text, _ => "" }
}

/// The saved title, which the canvas must agree with.
fn saved(db: &Db, ed: &Editor) -> String {
    let doc = db.get(&ed.design.id).expect("read").document;
    assert_eq!(doc.nodes, ed.doc.nodes, "the canvas shows what is saved");
    words(&doc).to_owned()
}

fn superseded(ed: &Editor) -> bool {
    ed.status.as_deref().is_some_and(|s| s.contains("superseded"))
}

#[test]
fn an_agents_edit_undoes_and_redoes_like_your_own() {
    let (db, mut ed, id) = poster();
    own(&mut ed, &db, vec![title("Autumn")]);
    write(&db, &id, "Claude", vec![title("Winter")]);
    ed.reload(&db);
    let mut seen = Vec::new();
    for undo in [true, true, false, false, true, true] {
        if undo { ed.undo(&db) } else { ed.redo(&db) }
        assert!(!superseded(&ed));
        seen.push(saved(&db, &ed));
    }
    assert_eq!(seen, ["Autumn", "Spring", "Autumn", "Winter", "Autumn", "Spring"]);
}

#[test]
fn replaying_an_agents_edit_says_so_and_where() {
    let (db, mut ed, id) = poster();
    own(&mut ed, &db, vec![title("Autumn")]);
    write(&db, &id, "Claude", vec![title("Winter")]);
    ed.reload(&db);
    ed.undo(&db);
    assert_eq!(ed.status.as_deref(), Some("Agent edit undone"), "the page in view needs no name");
    ed.undo(&db);
    assert_eq!(ed.status, None, "your own edit needs no message");
    ed.redo(&db);
    assert_eq!((saved(&db, &ed).as_str(), ed.status.as_deref()), ("Autumn", None));
    ed.redo(&db);
    assert_eq!((saved(&db, &ed).as_str(), ed.status.as_deref()), ("Winter", Some("Agent edit redone")));

    let errors = sheet_model::frames::page_node(sheet_model::frames::PageSpec {
        name: "Error states", order: 2., width: 400., height: 300., background: None, open: true,
    });
    let errors_id = errors.id().to_owned();
    write(&db, &id, "Claude", vec![Operation::NodeInsert { node: errors }]);
    write(&db, &id, "Claude", vec![layer("late", Some(&errors_id))]);
    write(&db, &id, "Claude", vec![title("Snow")]);
    write(&db, &id, "Claude", vec![title("Ice"), style("late", "color", "red")]);
    ed.reload(&db);
    for (said, why) in [
        ("Agent edit undone", "it was on both pages"),
        ("Agent edit undone", "the page in view"),
        ("Agent edit undone · Error states", "another page"),
    ] {
        ed.undo(&db);
        assert_eq!(ed.status.as_deref(), Some(said), "{why}");
        assert!(matches!(crate::widgets::Notice::of(said), crate::widgets::Notice::Success));
    }
    ed.undo(&db);
    assert!(!ed.doc.nodes.contains_key(&errors_id));
    assert_eq!(ed.status.as_deref(), Some("Agent edit undone · Error states"), "the page went with it");
    for said in [
        "Agent edit redone · Error states", "Agent edit redone · Error states", "Agent edit redone", "Agent edit redone",
    ] {
        ed.redo(&db);
        assert_eq!(ed.status.as_deref(), Some(said));
        assert!(matches!(crate::widgets::Notice::of(said), crate::widgets::Notice::Success));
    }
    ed.set_page(Some(errors_id));
    ed.undo(&db);
    ed.undo(&db);
    assert_eq!(ed.status.as_deref(), Some("Agent edit undone · Page 1"));
    ed.undo(&db);
    assert_eq!(ed.status.as_deref(), Some("Agent edit undone"), "it is the page in view now");
}

#[test]
fn a_design_only_an_agent_edited_undoes() {
    let (db, mut ed) = editor();
    let id = ed.design.id.clone();
    write(&db, &id, "Codex", vec![layer("card", None)]);
    ed.reload(&db);
    ed.undo(&db);
    assert!(ed.doc.nodes.is_empty());
    ed.redo(&db);
    assert!(ed.doc.nodes.contains_key("card"));
}

#[test]
fn edits_that_arrive_together_undo_one_at_a_time() {
    let (db, mut ed, id) = poster();
    for value in ["One", "Two", "Three"] { write(&db, &id, "Claude", vec![title(value)]); }
    ed.reload(&db);
    for value in ["Two", "One", "Spring"] {
        ed.undo(&db);
        assert_eq!(saved(&db, &ed), value);
    }
}

#[test]
fn undo_that_finds_an_unseen_edit_elsewhere_takes_back_what_was_shown() {
    let (db, mut ed, id) = poster();
    own(&mut ed, &db, vec![title("Autumn")]);
    write(&db, &id, "Claude", vec![page("Agent")]);
    ed.undo(&db);
    assert_eq!((saved(&db, &ed).as_str(), ed.doc.metadata.page_one_name.as_deref()), ("Spring", Some("Agent")));
    ed.undo(&db);
    assert_eq!((saved(&db, &ed).as_str(), ed.doc.metadata.page_one_name.as_deref()), ("Spring", None));
    ed.redo(&db);
    ed.redo(&db);
    assert_eq!((saved(&db, &ed).as_str(), ed.doc.metadata.page_one_name.as_deref()), ("Autumn", Some("Agent")));
}

#[test]
fn undo_never_writes_over_an_unseen_edit_and_keeps_its_step() {
    let (db, mut ed, id) = poster();
    own(&mut ed, &db, vec![title("Autumn")]);
    write(&db, &id, "Claude", vec![title("Winter")]);
    ed.undo(&db);
    assert_eq!(saved(&db, &ed), "Winter");
    assert!(ed.status.as_deref().is_some_and(|s| s.contains("newer version was kept")), "{:?}", ed.status);
    ed.undo(&db);
    assert_eq!(saved(&db, &ed), "Autumn");
    ed.undo(&db);
    assert_eq!(saved(&db, &ed), "Spring");
}

#[test]
fn redo_never_writes_over_an_agents_edit() {
    for seen in [true, false] {
        let (db, mut ed, id) = poster();
        own(&mut ed, &db, vec![title("Autumn")]);
        ed.undo(&db);
        write(&db, &id, "Claude", vec![title("Winter")]);
        if seen { ed.reload(&db); }
        ed.redo(&db);
        assert_eq!(saved(&db, &ed), "Winter");
        ed.redo(&db);
        assert_eq!(saved(&db, &ed), "Winter");
        ed.undo(&db);
        assert_eq!(saved(&db, &ed), "Spring", "the agent's edit is still the one to undo");
    }
}

#[test]
fn an_unrelated_agent_edit_keeps_redo() {
    let (db, mut ed, id) = poster();
    own(&mut ed, &db, vec![title("Autumn")]);
    ed.undo(&db);
    write(&db, &id, "Claude", vec![page("Agent")]);
    ed.reload(&db);
    ed.redo(&db);
    assert_eq!(saved(&db, &ed), "Autumn");
}

#[test]
fn undoing_an_agents_delete_brings_older_steps_back() {
    let (db, mut ed, id) = poster();
    own(&mut ed, &db, vec![title("Autumn")]);
    write(&db, &id, "Claude", vec![Operation::NodeDelete { id: "card".into() }]);
    // Unseen, so the first press only finds it.
    ed.undo(&db);
    assert!(ed.doc.nodes.is_empty());
    ed.undo(&db);
    assert_eq!(saved(&db, &ed), "Autumn");
    ed.undo(&db);
    assert_eq!(saved(&db, &ed), "Spring");
}

#[test]
fn a_browsers_edit_is_not_an_undo_step_and_is_never_replaced() {
    let (db, mut ed, id) = poster();
    write(&db, &id, "Claude", vec![title("One")]);
    write(&db, &id, BROWSER, vec![title("Two")]);
    write(&db, &id, "Claude", vec![page("Agent")]);
    ed.reload(&db);
    ed.undo(&db);
    assert_eq!((saved(&db, &ed).as_str(), ed.doc.metadata.page_one_name.as_deref()), ("Two", None));
    ed.undo(&db);
    assert_eq!(saved(&db, &ed), "Two");
    assert!(superseded(&ed));
}

#[test]
fn an_agents_edit_that_must_stay_is_not_replaced_by_an_older_step() {
    let (db, mut ed, id) = poster();
    own(&mut ed, &db, vec![page("Mine")]);
    own(&mut ed, &db, vec![title("Autumn")]);
    write(&db, &id, "Claude", vec![title("Winter"), style("card", "color", "red")]);
    ed.reload(&db);
    let stage = |color: &str| Operation::PageSetStage { page_id: None, color: Some(color.into()) };
    own(&mut ed, &db, vec![stage("#123456")]);
    // The agent's step can't put the colour back, so its title stays too.
    write(&db, &id, BROWSER, vec![style("card", "color", "blue")]);
    ed.reload(&db);
    ed.undo(&db);
    assert_eq!(ed.doc.stage_color(&None), None);
    for _ in 0..2 {
        ed.undo(&db);
        assert!(superseded(&ed));
        assert_eq!(saved(&db, &ed), "Winter");
    }
    ed.undo(&db);
    assert_eq!(ed.doc.metadata.page_one_name, None, "a step on something else still undoes");
    assert_eq!(saved(&db, &ed), "Winter");
}

#[test]
fn a_change_outside_the_log_makes_no_step() {
    let (db, mut ed, id) = poster();
    own(&mut ed, &db, vec![page("Mine")]);
    let steps = ed.undo.len();
    // A branch switch, restored commit or changed project file, alone and beside an agent's edit.
    let replace = |value: &str| {
        let mut doc = db.get(&id).expect("read").document;
        let result = doc.apply(&Transaction::new("Files", vec![title(value)])).expect("edit");
        doc = result.document;
        db.save(&id, &doc, db.revision(&id).expect("read").expect("design")).expect("save");
    };
    replace("Main");
    ed.reload(&db);
    write(&db, &id, "Claude", vec![title("Agent")]);
    replace("Branch");
    ed.reload(&db);
    assert_eq!(ed.undo.len(), steps);
    ed.undo(&db);
    assert_eq!((saved(&db, &ed).as_str(), ed.doc.metadata.page_one_name.as_deref()), ("Branch", None));
}

#[test]
fn a_full_history_drops_its_oldest_steps_and_undoes_the_one_shown() {
    let (db, mut ed, id) = poster();
    for i in 0..199 { own(&mut ed, &db, vec![title(&format!("{i}"))]); }
    assert_eq!(ed.undo.len(), 200);
    for i in 0..3 { write(&db, &id, "Claude", vec![style("card", "width", &format!("{i}px"))]); }
    ed.undo(&db);
    assert_eq!(saved(&db, &ed), "197");
    assert_eq!(ed.undo.len(), 200);
    for _ in 0..3 { ed.undo(&db); }
    assert!(!ed.doc.element("card").expect("card").styles.contains_key("width"));
    ed.undo(&db);
    assert_eq!(saved(&db, &ed), "196");
    for i in 0..205 { write(&db, &id, "Claude", vec![style("card", "width", &format!("{i}px"))]); }
    ed.reload(&db);
    assert_eq!(ed.undo.len(), 200);
}

#[test]
fn a_preview_never_ends_up_in_an_agents_step() {
    let (db, mut ed, id) = poster();
    own(&mut ed, &db, vec![style("card", "color", "red")]);
    ed.select(Some("card".into()));
    let color = |value: &str| BTreeMap::from([("color".to_owned(), Some(value.to_owned()))]);
    ed.preview_styles(color("green"));
    assert_eq!(ed.doc.element("card").expect("card").styles["color"], "green");
    write(&db, &id, "Claude", vec![style("card", "color", "blue")]);
    ed.reload(&db);
    ed.gesture = super::Gesture::Idle;
    ed.undo(&db);
    assert_eq!(ed.doc.element("card").expect("card").styles["color"], "red");
}

#[test]
fn a_preview_that_matches_an_agents_edit_does_not_let_redo_replace_it() {
    let (db, mut ed, id) = poster();
    own(&mut ed, &db, vec![style("card", "color", "red")]);
    ed.undo(&db);
    ed.select(Some("card".into()));
    ed.preview_styles(BTreeMap::from([("color".to_owned(), Some("blue".to_owned()))]));
    write(&db, &id, "Claude", vec![style("card", "color", "blue")]);
    ed.reload(&db);
    ed.gesture = super::Gesture::Idle;
    ed.redo(&db);
    assert_eq!(ed.doc.element("card").expect("card").styles["color"], "blue");
    assert!(superseded(&ed));
}

/// Every kind of edit an agent sends comes back exactly, through the layout worker too.
#[test]
fn agent_edits_of_every_kind_round_trip() {
    let dir = tempfile::tempdir().expect("catalog");
    let path = dir.path().join("sheet.db");
    let mut app = App::init_at(path.clone(), true);
    app.create();
    let (wake, ready) = std::sync::mpsc::channel();
    app.external_edits.on_ready(move || { let _ = wake.send(()); });
    let id = app.editor().expect("editor").design.id.clone();
    let agent = Db::open_worker(&path).expect("agent");
    let html = |html: &str| {
        let doc = agent.current_design(&id).expect("read").1;
        doc.import_html(html, sheet_model::html::Target::Append { parent: None }).expect("import").operations
    };
    let current = || agent.get(&id).expect("read").document;
    let edits: Vec<Box<dyn Fn() -> Vec<Operation>>> = vec![
        Box::new(|| html("<style>.a{color:red}@media (max-width:300px){.a{color:blue}}</style><main class='a'><p>One</p><p>Two</p></main>")),
        Box::new(|| {
            let doc = current();
            let sheet = doc.ordered_stylesheets().first().expect("stylesheet").id.clone();
            let rule = doc.stylesheets[&sheet].rules.values().next().expect("rule").id.clone();
            vec![Operation::RuleDelete { stylesheet_id: sheet, id: rule }]
        }),
        Box::new(|| vec![layer("frame", None), style("frame", "width", "33.3px")]),
        Box::new(|| {
            let main = current().roots.iter().find(|root| *root != "frame").cloned().expect("main");
            vec![Operation::NodeMove { id: main, parent_id: Some("frame".into()), order: 0.1 }]
        }),
        Box::new(|| serde_json::from_value(serde_json::json!([
            {"type": "component.define", "component": {"id": "card", "name": "Card", "templateRootIds": ["face"]}, "template": [
                {"kind": "element", "id": "face", "parentId": null, "order": 1, "namespace": "html", "tag": "div", "attributes": {}, "styles": {}}]},
            {"type": "instance.create", "componentId": "card", "parentId": "frame", "order": 3},
        ])).expect("operations")),
        Box::new(|| vec![Operation::NodeDelete { id: "frame".into() }]),
        Box::new(|| vec![page("Agent"), Operation::PageSetStage { page_id: None, color: Some("#123456".into()) }]),
    ];
    let before = current();
    for (i, edit) in edits.iter().enumerate() {
        write(&agent, &id, "Claude", edit());
        let at = i as f64 + 1.;
        let mut tx = rune::Tx { clock: at, ..Default::default() };
        crate::poll(&mut app, at, &mut tx);
        ready.recv_timeout(std::time::Duration::from_secs(5)).expect("layout worker");
        crate::poll(&mut app, at + 0.5, &mut tx);
        assert_eq!(app.editor().expect("editor").undo.len(), i + 1);
    }
    let after = current();
    let content = |doc: &Document| (doc.nodes.clone(), doc.roots.clone(), doc.stylesheets.clone(), doc.stylesheet_order.clone(), (doc.components.clone(), doc.instances.clone()), doc.metadata.page_one_name.clone(), doc.metadata.stage_colors.clone());
    app.with_editor(|ed, db| {
        for _ in &edits { ed.undo(db); }
        assert!(content(&ed.doc) == content(&before), "{:?}", ed.status);
        for _ in &edits { ed.redo(db); }
        assert!(content(&ed.doc) == content(&after), "{:?}", ed.status);
        for _ in &edits { ed.undo(db); }
        assert!(content(&ed.doc) == content(&before), "{:?}", ed.status);
    });
}

fn json(operations: serde_json::Value) -> Vec<Operation> {
    serde_json::from_value(operations).expect("operations")
}

/// A `Chip` component with a `size` prop and a label, and one instance of it, `chip`, on a
/// second page.
fn chips(db: &Db, ed: &mut Editor) -> String {
    let id = ed.design.id.clone();
    let page = sheet_model::frames::page_node(sheet_model::frames::PageSpec {
        name: "Chips", order: 2., width: 400., height: 300., background: None, open: true,
    });
    let page_id = page.id().to_owned();
    own(ed, db, vec![Operation::NodeInsert { node: page }]);
    own(ed, db, json(serde_json::json!([
        {"type": "component.define", "component": {"id": "c", "name": "Chip", "templateRootIds": ["t"],
            "props": [{"name": "size", "kind": "string", "default": "sm"}]}, "template": [
            {"kind": "element", "id": "t", "parentId": null, "order": 1, "namespace": "html", "tag": "div", "attributes": {}, "styles": {}},
            {"kind": "element", "id": "dot", "parentId": "t", "order": 1, "namespace": "html", "tag": "span", "attributes": {}, "styles": {}},
            {"kind": "element", "id": "mark", "parentId": "dot", "order": 1, "namespace": "html", "tag": "b", "attributes": {}, "styles": {}}]},
        {"type": "instance.create", "id": "chip", "rootId": "chip-root", "componentId": "c", "parentId": page_id, "order": 1},
    ])));
    id
}

fn size(value: &str) -> Vec<Operation> {
    json(serde_json::json!([{"type": "instance.setProps", "instanceId": "chip", "props": {"size": value}}]))
}

#[test]
fn restoring_a_component_never_replaces_a_browsers_instance_edit() {
    let edits = [
        ("a template layer deleted", serde_json::json!([{"type": "node.delete", "id": "dot"}])),
        ("a template layer made a slot", serde_json::json!([{"type": "component.setProps", "id": "c", "props": [
            {"name": "size", "kind": "string", "default": "sm"}, {"name": "icon", "kind": "slot", "target": "dot"}]}])),
    ];
    for (what, edit) in edits {
        for browser in [true, false] {
            let (db, mut ed) = editor();
            let id = chips(&db, &mut ed);
            write(&db, &id, "Claude", json(edit.clone()));
            if browser { write(&db, &id, BROWSER, size("lg")); } else { write(&db, &id, BROWSER, vec![page("Theirs")]); }
            ed.reload(&db);
            ed.undo(&db);
            assert_eq!(ed.doc.instances["chip"].props.contains_key("size"), browser, "{what}");
            assert_eq!(superseded(&ed), browser, "{what}: an unrelated edit leaves it undoable");
        }
    }
}

#[test]
fn an_agents_instance_edit_names_its_page() {
    let edits = [
        serde_json::json!([{"type": "instance.create", "id": "new", "rootId": "new-root", "componentId": "c", "parentId": "PAGE", "order": 2}]),
        serde_json::json!([{"type": "instance.setProps", "instanceId": "chip", "props": {"size": "lg"}}]),
        serde_json::json!([{"type": "instance.delete", "id": "chip"}]),
    ];
    for edit in edits {
        let (db, mut ed) = editor();
        let id = chips(&db, &mut ed);
        let page = ed.doc.pages()[1].id.clone().expect("second page");
        let edit = serde_json::from_str(&edit.to_string().replace("PAGE", &page)).expect("edit");
        write(&db, &id, "Claude", json(edit));
        ed.reload(&db);
        ed.undo(&db);
        assert_eq!(ed.status.as_deref(), Some("Agent edit undone · Chips"));
        ed.redo(&db);
        assert_eq!(ed.status.as_deref(), Some("Agent edit redone · Chips"));
    }
}

#[test]
fn an_agents_new_instance_stays_undoable_after_you_delete_it() {
    let (db, mut ed) = editor();
    let id = chips(&db, &mut ed);
    let page_id = ed.doc.pages()[1].id.clone().expect("second page");
    write(&db, &id, "Claude", json(serde_json::json!([
        {"type": "instance.create", "id": "new", "rootId": "new-root", "componentId": "c", "parentId": page_id, "order": 2}])));
    ed.reload(&db);
    own(&mut ed, &db, json(serde_json::json!([{"type": "instance.delete", "id": "new"}])));
    write(&db, &id, BROWSER, vec![page("Theirs")]);
    ed.reload(&db);
    ed.undo(&db);
    assert!(ed.doc.instances.contains_key("new"));
    ed.undo(&db);
    assert!(!superseded(&ed) && !ed.doc.instances.contains_key("new"));
}

#[test]
fn undoing_an_agents_template_layer_keeps_a_browsers_override_on_its_copy() {
    for browser in [true, false] {
        let (db, mut ed) = editor();
        let id = chips(&db, &mut ed);
        write(&db, &id, "Claude", json(serde_json::json!([{"type": "node.insert", "node": {"kind": "element", "id": "extra",
            "parentId": "t", "order": 2, "namespace": "html", "tag": "i", "attributes": {}, "styles": {}}}])));
        ed.reload(&db);
        let copy = ed.doc.instances["chip"].bindings.iter().find(|(_, t)| *t == "extra").expect("copy").0.clone();
        write(&db, &id, BROWSER, if browser { json(serde_json::json!([{"type": "instance.setOverride", "instanceId": "chip", "id": copy,
            "override": {"kind": "attributes", "attributes": {"title": "Mine"}}}])) } else { vec![page("Theirs")] });
        ed.reload(&db);
        ed.undo(&db);
        assert_eq!(superseded(&ed), browser);
        assert_eq!(ed.doc.nodes.contains_key(&copy), browser);
        assert_eq!(ed.doc.instances["chip"].overrides.contains_key(&copy), browser);
    }
}

#[test]
fn chat_undo_is_one_reversible_edit_and_refuses_a_later_revision() {
    let (db, mut ed, id) = poster();
    let from = ed.revision();
    write(&db, &id, "Claude", vec![title("Summer")]);
    write(&db, &id, "Claude", vec![title("Autumn")]);
    ed.reload(&db);
    let to = ed.revision();
    assert!(ed.undo_chat(&db, from, to));
    assert_eq!(saved(&db, &ed), "Spring");
    ed.redo(&db);
    assert_eq!(saved(&db, &ed), "Autumn");
    assert!(!ed.undo_chat(&db, from, to));
    let from = ed.revision();
    write(&db, &id, "Claude", vec![title("Winter")]);
    ed.reload(&db);
    let to = ed.revision();
    write(&db, &id, "Codex", vec![title("Next year")]);
    assert!(!ed.undo_chat(&db, from, to));
    assert_eq!(saved(&db, &ed), "Next year");
}

#[test]
fn chat_undo_refuses_an_older_agent_step_after_a_missing_revision() {
    let (db,mut ed,id)=poster();
    write(&db,&id,"Claude",vec![title("First")]);
    ed.reload(&db);
    let mut doc=(*ed.doc).clone();
    doc.metadata.page_one_name=Some("Imported".into());
    let from=db.save(&id,&doc,ed.revision()).expect("unlogged revision");
    write(&db,&id,"Claude",vec![title("Last")]);
    ed.reload(&db);
    assert!(!ed.undo_chat(&db,from,from+1));
    assert_eq!(saved(&db,&ed),"Last");
}
