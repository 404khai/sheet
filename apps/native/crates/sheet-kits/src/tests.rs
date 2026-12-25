use sheet_model::{Document, Node, PropValue, Transaction};

use crate::{Layer, Place, plan, shadcn, stage};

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
