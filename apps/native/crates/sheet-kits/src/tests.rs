use sheet_model::{Document, Node, PropValue, Transaction};

use crate::store::{Sources, Store};
use crate::{Kit, Layer, Place, plan, shadcn, stage};

fn text(value: &str) -> PropValue {
    PropValue::Text(value.into())
}

#[test]
fn every_component_and_variant_can_be_placed() {
    let kit = shadcn();
    assert!(kit.items.len() >= 60 && kit.skipped.is_empty(), "{} components, skipped {:?}", kit.items.len(), kit.skipped);
    for item in &kit.items {
        let place = |what: &str, layers: &[Layer]| {
            let doc = stage(kit, layers, false).unwrap_or_else(|e| panic!("{} / {what}: {e}", item.name));
            assert!(!doc.roots.is_empty(), "{} / {what} drew nothing", item.name);
        };
        place("standard", &kit.standard(item));
        for example in &item.examples {
            place(&example.name, &example.nodes);
        }
        for prop in kit.atom_of(item).into_iter().flat_map(|a| &a.props) {
            for option in &prop.options {
                place(&format!("{}={option:?}", prop.name), &kit.variant(item, &prop.name, option));
            }
        }
    }
}

#[test]
fn a_second_button_reuses_the_component_and_undo_removes_both() {
    let kit = shadcn();
    let button = kit.item("button").expect("button");
    let blank = Document::empty("d", "Kit", 0.0);
    let mut doc = blank.clone();
    let mut undo = Vec::new();
    for variant in ["default", "outline"] {
        let planned = plan(&doc, kit, &kit.variant(button, "variant", &text(variant)), &Place { at: Some((10.0, 20.0)), ..Place::default() }).expect("plan");
        let done = doc.apply(&Transaction::new("Add Button", planned.operations)).expect("apply");
        doc = done.document;
        undo.push(done.inverse);
    }
    assert_eq!(doc.components.len(), 1);
    assert_eq!(doc.instances.len(), 2);
    for inverse in undo.iter().rev() {
        doc = doc.apply(inverse).expect("undo").document;
    }
    assert_eq!(doc.nodes, blank.nodes);
    assert!(doc.components.is_empty() && doc.instances.is_empty());
}

#[test]
fn responsive_classes_settle_for_a_wide_screen() {
    let kit = shadcn();
    let doc = stage(kit, &kit.standard(kit.item("dialog").expect("dialog")), false).expect("stage");
    let style = |name: &str, property: &str| doc.nodes.values().find_map(|n| match n {
        Node::Element(e) if e.attributes.get("data-name").is_some_and(|n| n == name) => e.styles.get(property).cloned(),
        _ => None,
    });
    assert_eq!(style("Dialog Footer", "flex-direction").as_deref(), Some("row"));
    assert_eq!(style("Dialog Header", "text-align").as_deref(), Some("left"));
}

#[test]
fn a_kit_and_its_source_are_saved_and_removed_as_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::beside(&dir.path().join("sheet.db"));
    let sources = |n: usize| Sources { id: "acme".into(), items: vec![serde_json::json!({ "name": n })], ..Sources::default() };
    let kit = |n: usize| Kit { id: "acme".into(), name: format!("Acme {n}"), description: "x".repeat(n * 4000), ..Kit::default() };
    std::thread::scope(|scope| {
        for n in 0..4 {
            let (store, kit, sources) = (&store, kit(n), sources(n));
            scope.spawn(move || for _ in 0..10 { store.save(&kit, &sources).expect("save") });
        }
    });
    let kept = store.get("acme").expect("kit");
    let source = store.sources("acme").expect("source");
    assert_eq!(kept.name, format!("Acme {}", source.items[0]["name"]), "the two parts are from one save");
    assert_eq!(std::fs::read_dir(dir.path().join("ui-kits")).expect("folder").count(), 1, "nothing half-written stays");
    assert_eq!(Kit::unpack(&store.packed("acme").expect("packed")), Some(kept));

    assert!(store.remove(crate::DEFAULT).is_err());
    assert!(store.remove("../sheet").is_err());
    store.remove("acme").expect("remove");
    assert!(store.ids().is_empty() && store.get("acme").is_err() && store.sources("acme").is_err());
}

#[test]
fn a_damaged_kit_says_so() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::beside(&dir.path().join("sheet.db"));
    std::fs::create_dir(dir.path().join("ui-kits")).expect("folder");
    for bytes in [&b""[..], b"short", &[255; 40]] {
        std::fs::write(dir.path().join("ui-kits/bad.kit"), bytes).expect("write");
        assert!(store.get("bad").expect_err("damaged").contains("damaged"));
        assert!(store.sources("bad").is_err());
    }
}

#[test]
fn a_kit_file_cannot_place_what_runs() {
    let layers: Vec<Layer> = serde_json::from_value(serde_json::json!([{ "t": "el", "tag": "div", "attrs": { "onClick": "alert(1)", "title": "ok" }, "children": [
        { "t": "el", "tag": "SCRIPT", "children": [{ "t": "text", "text": "alert(1)" }] }, { "t": "text", "text": "Hi" },
    ] }])).expect("layers");
    let doc = stage(shadcn(), &layers, false).expect("stage");
    let text = format!("{:?}", doc.nodes);
    assert!(text.contains("ok") && text.contains("Hi") && !text.contains("alert"), "{text}");
}
