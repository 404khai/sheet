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

fn zip_of(entries: &[(&str, &str)]) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, body) in entries {
        writer.start_file(*name, options).expect("entry");
        writer.write_all(body.as_bytes()).expect("write");
    }
    writer.finish().expect("finish").into_inner()
}

fn gradient_page(linear: &str, radial: &str, angular: &str) -> Vec<u8> {
    let page = format!(
        r#"{{"_class":"page","do_objectID":"PAGE","name":"Gradients","layers":[
          {{"_class":"shapeGroup","name":"Linear","frame":{{"x":0,"y":0,"width":100,"height":50}},"layers":[{{"_class":"rectangle","frame":{{"x":0,"y":0,"width":100,"height":50}}}}],"style":{{"fills":[{{"isEnabled":true,"fillType":1,"gradient":{linear}}}]}}}},
          {{"_class":"shapeGroup","name":"Radial","frame":{{"x":0,"y":60,"width":100,"height":50}},"layers":[{{"_class":"rectangle","frame":{{"x":0,"y":0,"width":100,"height":50}}}}],"style":{{"fills":[{{"isEnabled":true,"fillType":1,"gradient":{radial}}}]}}}},
          {{"_class":"shapeGroup","name":"Angular","frame":{{"x":0,"y":120,"width":100,"height":50}},"layers":[{{"_class":"rectangle","frame":{{"x":0,"y":0,"width":100,"height":50}}}}],"style":{{"fills":[{{"isEnabled":true,"fillType":1,"gradient":{angular}}}]}}}}
        ]}}"#
    );
    zip_of(&[
        ("document.json", r#"{"pages":[{"_ref":"pages/PAGE"}]}"#),
        ("pages/PAGE.json", &page),
    ])
}

#[test]
fn gradient_fills_become_css_gradients() {
    let linear = r#"{"gradientType":0,"from":"{0, 0}","to":"{1, 0}","stops":[{"position":0,"color":{"red":1,"green":0,"blue":0,"alpha":1}},{"position":1,"color":{"red":0,"green":0,"blue":1,"alpha":1}}]}"#;
    let radial = r#"{"gradientType":1,"from":"{0.5, 0.5}","to":"{1, 1}","stops":[{"position":0,"color":{"red":1,"green":1,"blue":1,"alpha":1}},{"position":1,"color":{"red":0,"green":0,"blue":0,"alpha":1}}]}"#;
    let angular = r#"{"gradientType":2,"from":"{0.5, 0.5}","to":"{1, 0.5}","stops":[{"position":0,"color":{"red":1,"green":0,"blue":0,"alpha":1}},{"position":1,"color":{"red":0,"green":1,"blue":0,"alpha":1}}]}"#;
    let bytes = gradient_page(linear, radial, angular);
    let import = from_sketch(&bytes).expect("archive");
    let doc = Document::empty("design", "Design", 1.0);
    let plan = import.plan(&doc, Placement::Pages).expect("plan");
    assert!(
        !plan.warnings.iter().any(|warning| warning.contains("gradient fill omitted")),
        "gradients should import without warnings: {:?}",
        plan.warnings
    );
    let applied = doc.apply(&Transaction::new("Gradients", plan.operations)).expect("apply");
    let roots = &plan.roots;
    let ids: Vec<String> = roots
        .iter()
        .flat_map(|root| {
            let mut ids = vec![root.clone()];
            ids.extend(applied.document.ordered_children(Some(root)).iter().map(|node| node.id().to_owned()));
            ids
        })
        .collect();
    let style = |name: &str| {
        let id = ids
            .iter()
            .find(|id| applied.document.layer_name(id) == name)
            .unwrap_or_else(|| panic!("{name} layer"));
        applied.document.element(id).expect("element").styles.clone()
    };
    assert_eq!(
        style("Linear").get("background-image").map(String::as_str),
        Some("linear-gradient(90deg, #ff0000 0%, #0000ff 100%)")
    );
    assert_eq!(
        style("Radial").get("background-image").map(String::as_str),
        Some("radial-gradient(ellipse 55.902% 111.803% at 50% 50%, #ffffff 0%, #000000 100%)")
    );
    assert_eq!(
        style("Angular").get("background-image").map(String::as_str),
        Some("conic-gradient(from 90deg at 50% 50%, #ff0000 0%, #00ff00 100%)")
    );
}

#[test]
fn inset_linear_gradient_handles_remap_stops() {
    let linear = r#"{"gradientType":0,"from":"{0.25, 0.5}","to":"{0.75, 0.5}","stops":[{"position":0,"color":{"red":1,"green":0,"blue":0,"alpha":1}},{"position":1,"color":{"red":0,"green":0,"blue":1,"alpha":1}}]}"#;
    let radial = r#"{"gradientType":1,"from":"{0.5, 0.5}","to":"{1, 0.5}","elipseLength":0.5,"stops":[{"position":0,"color":{"red":1,"green":1,"blue":1,"alpha":1}},{"position":1,"color":{"red":0,"green":0,"blue":0,"alpha":1}}]}"#;
    let angular = r#"{"gradientType":2,"from":"{0.5, 0.5}","to":"{1, 0.5}","stops":[{"position":0,"color":{"red":1,"green":0,"blue":0,"alpha":1}},{"position":1,"color":{"red":0,"green":1,"blue":0,"alpha":1}}]}"#;
    let bytes = gradient_page(linear, radial, angular);
    let import = from_sketch(&bytes).expect("archive");
    let doc = Document::empty("design", "Design", 1.0);
    let plan = import.plan(&doc, Placement::Pages).expect("plan");
    let applied = doc.apply(&Transaction::new("Gradients", plan.operations)).expect("apply");
    let ids: Vec<String> = plan
        .roots
        .iter()
        .flat_map(|root| {
            let mut ids = vec![root.clone()];
            ids.extend(applied.document.ordered_children(Some(root)).iter().map(|node| node.id().to_owned()));
            ids
        })
        .collect();
    let style = |name: &str| {
        let id = ids.iter().find(|id| applied.document.layer_name(id) == name).expect("layer");
        applied.document.element(id).expect("element").styles.get("background-image").cloned()
    };
    assert_eq!(
        style("Linear").as_deref(),
        Some("linear-gradient(90deg, #ff0000 25%, #0000ff 75%)")
    );
    assert_eq!(
        style("Radial").as_deref(),
        Some("radial-gradient(ellipse 50% 50% at 50% 50%, #ffffff 0%, #000000 100%)")
    );
}
