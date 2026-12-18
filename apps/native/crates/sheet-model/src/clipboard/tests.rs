use super::*;
use crate::component_sync::LinkUsage;
use crate::frames::{FRAME_GAP, FrameSpec, IPHONE_18_PRO, PageSpec, frame_node, frame_node_with_device, page_node, px};
use crate::interactions::{Action, Interaction, Trigger};
use crate::{Transaction, html::Target, jsx::Import};

fn edit(doc: &Document, operations: Vec<Operation>) -> Document {
    doc.apply(&Transaction::new("Edit", operations)).expect("apply").document
}

fn plan(doc: &Document, roots: &[NodeId]) -> CopyPlan {
    let parent = doc.nodes[&roots[0]].parent_id().map(str::to_owned);
    Layers::standalone(doc, roots, None).expect("capture").plan_copy(doc, parent).expect("placement")
}

#[test]
fn duplicate_boards_clear_the_device_bezel_and_keep_the_arrangement() {
    let board = frame_node(FrameSpec { name: "Night Shift", parent: None, order: 1., left: 80., top: 80., width: 640., height: 360. });
    let device = IPHONE_18_PRO.device().expect("device");
    let phone = frame_node_with_device(
        FrameSpec { name: "Mobile", parent: None, order: 2., left: 800., top: 130., width: 201., height: 437. },
        Some(device),
    );
    let doc = edit(&Document::empty("d", "Show", 0.), vec![Operation::NodeInsert { node: board }, Operation::NodeInsert { node: phone }]);
    let copy = plan(&doc, &doc.roots);
    let placed = doc.apply(&Transaction::new("Duplicate", copy.operations)).expect("place");
    let left = 800. + 201. + 0.5 * device.outset + FRAME_GAP;
    let first = placed.document.element(&copy.roots[0]).expect("copy");
    let second = placed.document.element(&copy.roots[1]).expect("phone");
    assert_eq!(first.styles["left"], px(left));
    assert_eq!(first.styles["top"], "80px");
    assert_eq!(second.styles["left"], px(left + 720.));
    assert_eq!(second.styles["top"], "130px");
    assert_eq!(crate::frames::DeviceFrame::of(&placed.document.nodes[&copy.roots[1]]), Some(device));
    let undo = placed.document.apply(&placed.inverse).expect("undo");
    assert_eq!(undo.document, doc);
    assert_eq!(edit(&undo.document, undo.inverse.operations), placed.document);
}

#[test]
fn bounded_pages_wrap_boards_and_refuse_a_clipped_copy() {
    let page = page_node(PageSpec { name: "Lab", order: 1., width: 640., height: 720., background: None, open: false });
    let parent = Some(page.id().to_owned());
    let board = frame_node(FrameSpec { name: "Poster", parent: parent.clone(), order: 1., left: 0., top: 0., width: 640., height: 360. });
    let id = board.id().to_owned();
    let doc = edit(&Document::empty("d", "Lab", 0.), vec![Operation::NodeInsert { node: page }, Operation::NodeInsert { node: board }]);
    let copy = plan(&doc, std::slice::from_ref(&id));
    let after = edit(&doc, copy.operations);
    assert_eq!(after.element(&copy.roots[0]).expect("copy").styles["top"], "360px");
    assert!(Layers::capture(&after, &[id]).plan_copy(&after, parent).is_err());
}

#[test]
fn a_custom_board_at_unitless_zero_clears_its_source() {
    let doc = Document::empty("d", "Poster", 0.);
    let html = doc
        .import_html(
            "<main style='position:absolute;left:0;top:0;width:515px;height:326px;overflow:hidden'></main>",
            Target::Append { parent: None },
        )
        .expect("markup");
    let doc = edit(&doc, html.operations);
    let copy = plan(&doc, &html.roots);
    let after = edit(&doc, copy.operations);
    let styles = &after.element(&copy.roots[0]).expect("copy").styles;
    assert_eq!(styles["left"], px(515. + FRAME_GAP));
    assert_eq!(styles["top"], "0px");
}

#[test]
fn loose_objects_are_nudged_and_flow_children_append_in_paint_order() {
    let doc = Document::empty("d", "Shapes", 0.);
    let html = doc.import_html(
        "<div style='width:90px;height:80px;background:red'></div><section style='display:flex'><b style='position:relative;left:2px'>One</b><i>Two</i></section>",
        Target::Append { parent: None },
    ).expect("markup");
    let doc = edit(&doc, html.operations);
    let shape = plan(&doc, &html.roots[..1]);
    let after = edit(&doc, shape.operations);
    let loose = after.element(&shape.roots[0]).expect("loose");
    assert_eq!((&loose.styles["left"][..], &loose.styles["top"][..]), ("96px", "96px"));
    let row = &html.roots[1];
    let index = doc.index();
    let siblings = index.children(row);
    let flow = plan(&doc, siblings);
    let after = edit(&doc, flow.operations);
    assert_eq!(after.index().children(row), [siblings, &flow.roots].concat());
    assert_eq!(after.element(&flow.roots[0]).expect("first").styles["left"], "2px");
    assert!(!after.element(&flow.roots[1]).expect("second").styles.contains_key("position"));
}

#[test]
fn nested_instance_copy_keeps_slots_overrides_and_internal_links_not_the_usage() {
    let mut doc = Document::empty("d", "Cards", 0.);
    for (symbol, code) in [
        ("Panel", "function Panel({label,children}) {return <article><b>{label}</b><footer>{children}</footer></article>}"),
        ("Card", "function Card({title='Launch'}) {return <div><Panel label={title}><i>Live</i></Panel></div>}"),
    ] {
        let source = Import { symbol: symbol.into(), code: code.into(), path: Some(format!("{symbol}.tsx")), ..Default::default() };
        doc = edit(&doc, doc.import_component(&source).expect("define").operations);
    }
    let html = doc.import_html("<Card title='Today'/>", Target::Append { parent: None }).expect("markup");
    doc = edit(&doc, html.operations);
    let root = &html.roots[0];
    let index = doc.index();
    let panel = &index.children(root)[0];
    let slot = &index.children(panel)[1];
    let item = &index.children(slot)[0];
    let nested = doc.instance_rooted_at(panel).expect("panel");
    let usage = LinkUsage {
        instance_id: doc.instance_rooted_at(root).expect("card").id.clone(),
        owner: "App".into(),
        path: "App.tsx".into(),
        code: "function App() {return <Card title='Today'/>}".into(),
        ..Default::default()
    };
    let links = vec![Interaction { id: "go".into(), trigger: Trigger::Click, action: Action::ScrollTo { target: item.clone() } }];
    let mut operations = doc.link_usage(&usage).expect("link");
    operations.extend(doc.plan_text_edit(&index.children(item)[0], "On air".into()).expect("slot"));
    operations.push(Operation::InstanceSetOverride {
        instance_id: nested.id.clone(),
        id: panel.clone(),
        value: Override::Attributes {
            attributes: [(interactions::ATTRIBUTE.into(), Some(serde_json::to_string(&links).expect("serialize")))].into(),
            properties: [("color".into(), Some("tomato".into()))].into(),
        },
    });
    let original = edit(&doc, operations);
    let copy = plan(&original, &html.roots);
    let placed = original.apply(&Transaction::new("Copy", copy.operations)).expect("copy");
    let after = &placed.document;
    let card = after.instance_rooted_at(&copy.roots[0]).expect("card copy");
    let child = after.instance_rooted_at(&copy.mapping[panel]).expect("panel copy");
    assert_ne!(child.id, nested.id);
    assert_eq!(child.component_id, nested.component_id);
    assert_eq!(card.props, original.instances[&usage.instance_id].props);
    assert!(card.source.is_none() && after.instances[&usage.instance_id].source.is_some());
    assert_eq!(after.element(&child.root_id).expect("panel").styles["color"], "tomato");
    assert!(after.node_html(&card.root_id).contains("On air"));
    assert!(matches!(&after.interactions(&child.root_id)[0].action, Action::ScrollTo { target } if target == &copy.mapping[item]));
    assert_eq!(after.interactions(panel), links);
    assert_eq!(edit(after, placed.inverse.operations), original);
}
