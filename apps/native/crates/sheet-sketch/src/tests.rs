use sheet_model::{Document, Node, Transaction};

use super::*;

const FIXTURE: &[u8] = include_bytes!("../fixtures/sample.sketch");

#[test]
fn sketch_fixture_imports_frames_rectangles_text_and_fills() {
    let import = from_named("sample.sketch", FIXTURE).expect("fixture");
    assert_eq!(import.name(), Some("sample"));
    let doc = Document::empty("design", "Design", 1.0);
    let plan = import.plan(&doc, Placement::Pages).expect("plan");
    assert_eq!(plan.layer_count, 8);
    assert!(
        plan.warnings.iter().any(|warning| warning.contains("Gradient: gradient fill omitted")),
        "{:?}",
        plan.warnings
    );
    assert!(
        plan.warnings.iter().any(|warning| warning.contains("Photo: bitmap image omitted")),
        "{:?}",
        plan.warnings
    );
    assert!(
        !plan.warnings.iter().any(|warning| warning.contains("Header")),
        "plain groups should import without warnings: {:?}",
        plan.warnings
    );

    let applied = doc
        .apply(&Transaction::new("Sketch file", plan.operations))
        .expect("apply");
    let pages = applied.document.pages();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].name, "Screens");

    let root = plan.roots[0].clone();
    assert_eq!(applied.document.layer_name(&root), "Card");
    let frame = applied.document.element(&root).expect("card frame");
    assert_eq!(frame.styles["left"], "0px");
    assert_eq!(frame.styles["top"], "0px");
    assert_eq!(frame.styles["width"], "320px");
    assert_eq!(frame.styles["height"], "200px");
    assert_eq!(frame.styles["background-color"], "#f8fafc");
    assert_eq!(frame.styles["overflow"], "hidden");

    let children = applied.document.ordered_children(Some(&root));
    let names: Vec<_> = children
        .iter()
        .map(|node| applied.document.layer_name(node.id()))
        .collect();
    assert_eq!(names, ["Background", "Header", "Title", "Accent", "Badge", "Gradient"]);
    let child = |name: &str| {
        children
            .iter()
            .find(|node| applied.document.layer_name(node.id()) == name)
            .unwrap_or_else(|| panic!("{name} child"))
            .id()
            .to_owned()
    };

    let background = applied.document.element(&child("Background")).expect("background");
    assert_eq!(background.styles["background-color"], "#1e293b");
    assert_eq!(background.styles["border-radius"], "16px");
    assert_eq!(background.styles["width"], "320px");

    let header = child("Header");
    let header_fill = applied.document.ordered_children(Some(&header));
    assert_eq!(header_fill.len(), 1);
    assert_eq!(applied.document.layer_name(header_fill[0].id()), "Header Fill");
    let fill = applied.document.element(header_fill[0].id()).expect("header fill");
    assert_eq!(fill.styles["background-color"], "#0f172a");
    assert_eq!(fill.styles["width"], "320px");

    let title = child("Title");
    let title_element = applied.document.element(&title).expect("title");
    assert_eq!(title_element.styles["left"], "24px");
    assert_eq!(title_element.styles["top"], "90px");
    assert_eq!(title_element.styles["font-family"], "\"Arial\", sans-serif");
    assert_eq!(title_element.styles["font-weight"], "700");
    assert_eq!(title_element.styles["font-size"], "24px");
    assert_eq!(title_element.styles["font-style"], "normal");
    assert_eq!(title_element.styles["color"], "#ffffff");
    let text_nodes = applied.document.ordered_children(Some(&title));
    assert_eq!(text_nodes.len(), 1);
    match text_nodes[0] {
        Node::Text(text) => assert_eq!(text.text, "Hello Sketch"),
        other => panic!("expected text node, got {}", other.id()),
    }

    let badge = applied.document.element(&child("Badge")).expect("badge");
    assert_eq!(badge.styles["border-radius"], "50%");
    assert_eq!(badge.styles["background-color"], "#f43f5e");

    let gradient = applied.document.element(&child("Gradient")).expect("gradient");
    assert!(!gradient.styles.contains_key("background-color"));
    assert!(!gradient.styles.contains_key("background-image"));

    // A second import into a used design keeps the existing pages and adds the Sketch page.
    let plan = import.plan(&applied.document, Placement::Pages).expect("second plan");
    let page_root = plan.roots[0].clone();
    let again = applied
        .document
        .apply(&Transaction::new("Sketch page", plan.operations))
        .expect("second apply");
    assert_eq!(again.document.pages().len(), 2);
    assert_eq!(again.document.pages()[1].name, "Screens");
    let page_children = again.document.ordered_children(Some(&page_root));
    assert_eq!(page_children.len(), 1);
    assert_eq!(again.document.layer_name(page_children[0].id()), "Card");

    // Selection placement moves the artboard's top-left corner to the requested origin.
    let plan = import
        .plan(&doc, Placement::Selection { page: None, origin: [10.0, 20.0] })
        .expect("selection plan");
    let selected = doc
        .apply(&Transaction::new("Sketch selection", plan.operations))
        .expect("selection apply");
    let frame = selected.document.element(&plan.roots[0]).expect("selected frame");
    assert_eq!(frame.styles["left"], "10px");
    assert_eq!(frame.styles["top"], "20px");
}

#[test]
fn malformed_archives_fail_with_an_actionable_message() {
    let error = match from_sketch(b"not a zip archive") {
        Ok(_) => panic!("garbage should not decode"),
        Err(error) => error,
    };
    assert!(error.contains(".sketch archive"), "{error}");
}
