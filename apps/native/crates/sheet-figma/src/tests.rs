use std::collections::BTreeMap;
use std::io::{Cursor, Write};

use flate2::{Compression, write::DeflateEncoder};
use serde_json::json;
use sheet_model::{Document, Transaction};

use super::*;

#[test]
fn large_imports_warn_and_remain_editable_above_the_old_limit() {
    let children: Vec<_> = (0..25_001).map(|index| json!({
        "id":format!("1:{index}"), "type":"RECTANGLE", "name":"Cell", "size":{"x":10,"y":10}
    })).collect();
    let import = from_rest(&json!({"document":{
        "id":"0:0", "type":"DOCUMENT", "children":[{
            "id":"0:1", "type":"CANVAS", "name":"Library", "children":children
        }]
    }})).expect("large Figma response");
    let doc = Document::empty("large", "Large", 1.0);
    let plan = import.plan(&doc, Placement::Pages, &BTreeMap::new()).expect("large import");
    assert_eq!(plan.layer_count, 25_001);
    assert_eq!(plan.advisories.len(), 1);
    assert!(plan.advisories[0].contains("25001 nodes"));
    assert!(plan.warnings.contains(&plan.advisories[0]));
    // The report displays only its first 100 notes; keep capacity advice visible.
    assert!(plan.warnings.first().is_some_and(|warning| warning.contains("25001 nodes") && warning.contains("slower")));
    let applied = doc.apply(&Transaction::new("Import library", plan.operations)).expect("apply large import");
    assert_eq!(applied.document.nodes.len(), 25_001);
    assert_eq!(Document::parse(&applied.document.to_json()).expect("reopen import"), applied.document);
}

// Exercise the real document ceiling without cloning a styled page for every slot.
fn nearly_full_document(remaining: usize) -> Document {
    let mut doc = Document::empty("full", "Full", 1.0);
    let page = sheet_model::frames::page_node(sheet_model::frames::PageSpec {
        name: "Filler", order: 1.0, width: 10.0, height: 10.0, background: None, open: true,
    });
    let parent = page.id().to_owned();
    doc.roots.push(parent.clone());
    doc.nodes.insert(parent.clone(), page);
    for index in 1..sheet_model::MAX_NODES - remaining {
        let id = index.to_string();
        doc.nodes.insert(id.clone(), sheet_model::Node::Text(sheet_model::TextNode {
            id, parent_id: Some(parent.clone()), order: index as f64, text: String::new(),
        }));
    }
    doc
}

#[test]
fn import_limit_errors_report_existing_available_and_minimum_required_nodes() {
    let import = from_rest(&json!({"document":{
        "id":"1:1", "type":"TEXT", "name":"Label", "characters":"Hello", "size":{"x":10,"y":10}
    }})).expect("text response");
    let doc = nearly_full_document(1);
    let error = import.plan(&doc, Placement::Selection { page: None, origin: [0.0, 0.0] }, &BTreeMap::new())
        .err().expect("text needs an element and a text node");
    assert!(error.contains("at least 2 additional nodes"), "{error}");
    assert!(error.contains(&format!("{} existing nodes", sheet_model::MAX_NODES - 1)), "{error}");
    assert!(error.contains(&format!("{} total", sheet_model::MAX_NODES + 1)), "{error}");
    assert!(error.contains("only 1 node slots remain"), "{error}");
    assert!(error.contains("no layers were imported"), "{error}");
    assert_eq!(doc.nodes.len(), sheet_model::MAX_NODES - 1);
}

#[test]
fn figma_file_and_clipboard_share_the_kiwi_mapper() {
    let canvas = design_canvas();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("canvas.fig", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&canvas).unwrap();
    zip.start_file("images/example", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"\x89PNG\r\n\x1a\n").unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let file = from_fig(&archive).expect("local file");
    assert_eq!(file.images().next().map(|(name, _)| name), Some("example"));

    let doc = Document::empty("design", "Design", 1.0);
    let plan = file
        .plan(&doc, Placement::Pages, &BTreeMap::new())
        .expect("file plan");
    let root = plan.roots[0].clone();
    let result = doc
        .apply(&Transaction::new("Figma file", plan.operations))
        .expect("file transaction");
    // An empty design takes the first Figma page as Page 1, with its layers at the origin.
    let pages = result.document.pages();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].name, "Screens");
    assert_eq!(result.document.visible_roots(&None), vec![root.clone()]);
    assert_eq!(result.document.layer_name(&root), "Landing");
    let frame = result.document.element(&root).expect("landing frame");
    assert_eq!(
        (frame.styles["left"].as_str(), frame.styles["top"].as_str()),
        ("0px", "0px")
    );

    // A design with layers keeps them and gets the Figma page as a new page.
    let plan = file
        .plan(&result.document, Placement::Pages, &BTreeMap::new())
        .expect("second file plan");
    let page = plan.roots[0].clone();
    let again = result
        .document
        .apply(&Transaction::new("Figma file", plan.operations))
        .expect("second file transaction");
    assert_eq!(again.document.pages()[1].name, "Screens");
    let frame = again.document.ordered_children(Some(&page))[0];
    assert_eq!(again.document.layer_name(frame.id()), "Landing");

    let clipboard = format!(
        "<span><!--(figma){}(/figma)--></span>",
        STANDARD.encode(&canvas)
    );
    assert!(is_clipboard(&clipboard));
    let paste = from_clipboard(&clipboard).expect("clipboard selection");
    let plan = paste
        .plan(
            &doc,
            Placement::Selection {
                page: None,
                origin: [50.0, 72.0],
            },
            &BTreeMap::new(),
        )
        .expect("paste plan");
    assert_eq!(plan.layer_count, 1);
    let root = plan.roots[0].clone();
    let tx = doc
        .apply(&Transaction::new("Paste Figma", plan.operations))
        .expect("paste transaction");
    assert_eq!(tx.document.pages().len(), 1);
    assert_eq!(tx.document.element(&root).unwrap().styles["left"], "50px");
    assert_eq!(tx.document.layer_name(&root), "Landing");
    assert!(
        tx.document
            .apply(&tx.inverse)
            .unwrap()
            .document
            .nodes
            .is_empty()
    );
}

#[test]
fn malformed_inputs_report_recovery() {
    let broken = from_clipboard("<!--(figma)nope(/figma)-->").err().unwrap();
    assert!(broken.contains("Figma"));
    assert!(from_fig(b"fig-kiwi").is_err());
    assert!(from_rest(&json!({"nodes": {"1:5":null}})).is_err());
    assert!(file_link("https://www.figma.com/design/ABcd19/Foo?node-id=1-4").is_ok());
    assert!(file_link("https://www.figma.com.fake/design/ABcd19").is_err());
    assert!(file_link("https://www.figma.com/design/ABcd19/Foo?node-id=..").is_err());
}

// Our own three-layer document using a schema embedded in the same binary wire
// format as a Figma canvas. Tags are intentionally distinct from the shipped schema.
fn design_canvas() -> Vec<u8> {
    canvas_with_stack_mode(None)
}

fn canvas_with_stack_mode(stack_mode: Option<u8>) -> Vec<u8> {
    let mut schema = vec![7];
    definition(
        &mut schema,
        "GUID",
        1,
        &[("sessionID", -4, 0, 1), ("localID", -4, 0, 2)],
    );
    definition(
        &mut schema,
        "ParentIndex",
        1,
        &[("guid", 0, 0, 1), ("position", -6, 0, 2)],
    );
    definition(
        &mut schema,
        "NodeType",
        0,
        &[
            ("DOCUMENT", 0, 0, 0),
            ("CANVAS", 0, 0, 1),
            ("FRAME", 0, 0, 2),
        ],
    );
    definition(
        &mut schema,
        "Vector",
        1,
        &[("x", -5, 0, 1), ("y", -5, 0, 2)],
    );
    definition(
        &mut schema,
        "Node",
        2,
        &[
            ("guid", 0, 0, 6),
            ("type", 2, 0, 7),
            ("name", -6, 0, 8),
            ("parentIndex", 1, 0, 9),
            ("size", 3, 0, 10),
            ("stackMode", 6, 0, 11),
        ],
    );
    definition(&mut schema, "Message", 2, &[("nodeChanges", 4, 1, 1)]);
    definition(
        &mut schema,
        "StackMode",
        0,
        &[
            ("NONE", 0, 0, 0),
            ("HORIZONTAL", 0, 0, 1),
            ("VERTICAL", 0, 0, 2),
            ("GRID", 0, 0, 3),
        ],
    );

    let mut message = vec![1, 3]; // nodeChanges array, three records
    for (index, name) in ["Document", "Screens", "Landing"].iter().enumerate() {
        let index = index as u8;
        message.extend([6, 0, index, 7, index, 8]); // guid, type, name tag
        c_string(&mut message, name);
        if index > 0 {
            message.extend([9, 0, index - 1]); // parentIndex → GUID, position
            c_string(&mut message, "!");
        }
        if index == 2 {
            message.push(10); // vector size as two Kiwi floats
            message.extend(180.0f32.to_bits().rotate_right(23).to_le_bytes());
            message.extend(120.0f32.to_bits().rotate_right(23).to_le_bytes());
            if let Some(mode) = stack_mode {
                message.extend([11, mode]);
            }
        }
        message.push(0);
    }
    message.push(0);
    let mut canvas = b"fig-kiwi".to_vec();
    canvas.extend(106u32.to_le_bytes());
    for chunk in [schema, message] {
        let mut deflate = DeflateEncoder::new(Vec::new(), Compression::default());
        deflate.write_all(&chunk).unwrap();
        let compressed = deflate.finish().unwrap();
        canvas.extend((compressed.len() as u32).to_le_bytes());
        canvas.extend(compressed);
    }
    canvas
}

fn definition(out: &mut Vec<u8>, name: &str, kind: u8, fields: &[(&str, i8, u8, u8)]) {
    c_string(out, name);
    out.extend([kind, fields.len() as u8]);
    for (name, ty, array, tag) in fields {
        c_string(out, name);
        out.extend([((ty << 1) ^ (ty >> 7)) as u8, *array, *tag]);
    }
}

fn c_string(out: &mut Vec<u8>, text: &str) {
    out.extend(text.as_bytes());
    out.push(0);
}

#[test]
fn figma_component_masters_can_be_reused_after_import() {
    let document = Document::empty("components", "Components", 1.0);
    let import = from_rest(&json!({"nodes":{"1:1": {"document":{
        "id":"1:1","type":"COMPONENT","name":"Status Pill","size":{"x":100,"y":40},"children":[
            {"id":"1:2","type":"TEXT","name":"Label","characters":"Open","size":{"x":55,"y":20}}
        ]
    }}, "2:1": {"document": {
        "id":"2:1", "type":"INSTANCE", "name":"Closed pill", "componentId":"1:1", "size":{"x":110,"y":40}, "children":[
            {"id":"I2:1;1:2","type":"TEXT","name":"Label","characters":"Closed","size":{"x":55,"y":20}}
        ]
    }}}}))
    .unwrap();
    let plan = import
        .plan(&document, Placement::Pages, &BTreeMap::new())
        .unwrap();
    let tx = document
        .apply(&Transaction::new("Figma components", plan.operations))
        .unwrap();
    let component = tx.document.components.values().next().unwrap();
    assert_eq!(component.name, "Status Pill");
    assert_eq!(tx.document.template_members().len(), 3);
    assert_eq!(tx.document.instances.len(), 2);
    let instance = tx
        .document
        .instances
        .values()
        .find(|instance| tx.document.layer_name(&instance.root_id) == "Closed pill")
        .unwrap();
    assert_eq!(instance.props["label"].as_text(), Some("Closed"));
    assert_eq!(
        tx.document.element(&instance.root_id).unwrap().styles["width"],
        "110px"
    );
    let undone = tx.document.apply(&tx.inverse).unwrap().document;
    assert!(undone.nodes.is_empty() && undone.components.is_empty());
}

#[test]
#[ignore = "downloads a Figma-authored fixture on demand; see the native README"]
fn figma_clipboard_reference_fixture() {
    let path = std::env::var("SHEET_TEST_FIGMA_CLIPBOARD")
        .expect("path to frame-with-r-g-b-rect.clipboard.html");
    let html = std::fs::read_to_string(path).expect("read the pinned clipboard fixture");
    let import = from_clipboard(&html).expect("decode Figma's clipboard payload");
    let doc = Document::empty("fixture", "Clipboard Fixture", 1.0);
    let plan = import
        .plan(
            &doc,
            Placement::Selection {
                page: None,
                origin: [0.0; 2],
            },
            &BTreeMap::new(),
        )
        .expect("plan Figma paste");
    let root = plan.roots[0].clone();
    let applied = doc
        .apply(&Transaction::new("Paste Figma fixture", plan.operations))
        .unwrap();
    assert_eq!(applied.document.ordered_children(Some(&root)).len(), 3);
    assert_eq!(applied.document.ordered_children(None).len(), 1);
    let html = applied.document.portable_node_html(&root);
    assert!(
        html.contains("#FF0000") && html.contains("#0000FF"),
        "{html}"
    );
}

#[test]
#[ignore = "downloads a Figma-authored fixture on demand; see the native README"]
fn figma_clipboard_component_reference_fixture() {
    let path = std::env::var("SHEET_TEST_FIGMA_COMPONENT")
        .expect("path to component-component-instance-blue.clipboard.html");
    let html = std::fs::read_to_string(path).expect("read the pinned component fixture");
    let import = from_clipboard(&html).expect("decode Figma's component clipboard payload");
    let doc = Document::empty("fixture", "Component fixture", 1.0);
    let plan = import
        .plan(
            &doc,
            Placement::Selection {
                page: None,
                origin: [0.0; 2],
            },
            &BTreeMap::new(),
        )
        .unwrap();
    let applied = doc
        .apply(&Transaction::new(
            "Paste component fixture",
            plan.operations,
        ))
        .unwrap();
    assert_eq!(applied.document.components.len(), 1, "{:?}", plan.warnings);
    assert_eq!(applied.document.instances.len(), 1, "{:?}", plan.warnings);
    assert_eq!(applied.document.ordered_roots().len(), 1);
}

#[test]
fn auto_layout_that_stays_fixed_is_reported() {
    let doc = Document::empty("layout", "Layout", 1.0);
    let plan = |import: FigmaImport| {
        import
            .plan(&doc, Placement::Pages, &BTreeMap::new())
            .expect("layout plan")
    };
    let nested = |mode: &str| {
        from_rest(&json!({"nodes":{"1:1":{"document":{
            "id":"1:1","type":"FRAME","name":"Screen","size":{"x":320,"y":240},"layoutMode":mode,
            "children":[{"id":"1:2","type":"RECTANGLE","name":"Card","size":{"x":100,"y":40}}]
        }}}}))
        .expect("layout response")
    };
    let hint = |plan: &ImportPlan| plan.warnings.iter().any(|w| w.starts_with("No Auto Layout"));
    let grid = "grid imported with fixed positions";

    let fixed = plan(nested("NONE"));
    assert_eq!(fixed.flex_count, 0);
    assert!(hint(&fixed), "{:?}", fixed.warnings);

    let flex = plan(nested("VERTICAL"));
    assert_eq!(flex.flex_count, 1);
    assert!(flex.warnings.is_empty(), "{:?}", flex.warnings);

    let rest_grid = plan(nested("GRID"));
    assert_eq!(rest_grid.warnings, [format!("Screen: {grid}")]);

    // A single layer has nothing to lay out.
    let lone = plan(from_fig(&design_canvas()).expect("plain canvas"));
    assert!(lone.warnings.is_empty(), "{:?}", lone.warnings);

    let file_flex = plan(from_fig(&canvas_with_stack_mode(Some(1))).expect("flex canvas"));
    assert_eq!(file_flex.flex_count, 1);
    assert!(file_flex.warnings.is_empty(), "{:?}", file_flex.warnings);

    let file_grid = plan(from_fig(&canvas_with_stack_mode(Some(3))).expect("grid canvas"));
    assert_eq!(file_grid.flex_count, 0);
    assert_eq!(file_grid.warnings, [format!("Landing: {grid}")]);
}

#[test]
fn component_auto_layout_missing_from_instances_is_reported_once() {
    let doc = Document::empty("instances", "Instances", 1.0);
    let import = from_rest(&json!({"nodes":{
        "1:1":{"document":{
            "id":"1:1","type":"COMPONENT","name":"Row","size":{"x":100,"y":40},"layoutMode":"HORIZONTAL",
            "children":[{"id":"1:2","type":"RECTANGLE","name":"Cell","size":{"x":20,"y":20}}]
        }},
        "2:1":{"document":{"id":"2:1","type":"INSTANCE","name":"Row one","componentId":"1:1","size":{"x":100,"y":40}}},
        "2:2":{"document":{"id":"2:2","type":"INSTANCE","name":"Row two","componentId":"1:1","size":{"x":100,"y":40}}}
    }}))
    .expect("instances response");
    let plan = import
        .plan(&doc, Placement::Pages, &BTreeMap::new())
        .expect("instances plan");
    let layout: Vec<_> = plan
        .warnings
        .iter()
        .filter(|w| w.contains("Auto Layout"))
        .collect();
    assert_eq!(
        layout,
        ["Row one: Auto Layout from its component imported with fixed positions"]
    );
}

/// A visible instance with its own layer, and a component kept off the canvas.
fn instance_of_hidden_component(component: serde_json::Value) -> FigmaImport {
    let mut import = from_rest(&json!({"nodes":{
        "1:1":{"document":component},
        "2:1":{"document":{
            "id":"2:1","type":"INSTANCE","name":"Row one","componentId":"1:1","size":{"x":100,"y":40},
            "children":[{"id":"I2:1;1:2","type":"RECTANGLE","name":"Cell","size":{"x":20,"y":20}}]
        }}
    }}))
    .expect("instance response");
    for node in import.graph.nodes.values_mut() {
        node.internal_only = node.node_type == grafta_model::NodeType::Component;
    }
    import
}

#[test]
fn instances_with_their_own_layers_report_component_auto_layout() {
    let doc = Document::empty("instances", "Instances", 1.0);
    let plan = instance_of_hidden_component(json!({
        "id":"1:1","type":"COMPONENT","name":"Row","size":{"x":100,"y":40},"layoutMode":"HORIZONTAL",
        "children":[{"id":"1:2","type":"RECTANGLE","name":"Cell","size":{"x":20,"y":20}}]
    }))
    .plan(&doc, Placement::Pages, &BTreeMap::new())
    .expect("instance plan");
    let expected = "Row one: Auto Layout from its component imported with fixed positions";
    assert!(plan.warnings.iter().any(|w| w == expected), "{:?}", plan.warnings);
}

#[test]
fn auto_layout_inside_a_component_template_counts_as_found() {
    let doc = Document::empty("template", "Template", 1.0);
    let plan = instance_of_hidden_component(json!({
        "id":"1:1","type":"COMPONENT","name":"Row","size":{"x":100,"y":40},
        "children":[{"id":"1:2","type":"FRAME","name":"Cell","size":{"x":20,"y":20},"layoutMode":"VERTICAL"}]
    }))
    .plan(&doc, Placement::Pages, &BTreeMap::new())
    .expect("template plan");
    assert_eq!(plan.flex_count, 0);
    assert!(
        !plan.warnings.iter().any(|w| w.starts_with("No Auto Layout")),
        "{:?}",
        plan.warnings
    );
}

#[test]
fn a_component_that_does_not_fit_leaves_the_auto_layout_hint() {
    let import = instance_of_hidden_component(json!({
        "id":"1:1","type":"COMPONENT","name":"Row","size":{"x":100,"y":40},
        "children":[
            {"id":"1:2","type":"FRAME","name":"Cell","size":{"x":20,"y":20},"layoutMode":"GRID"},
            {"id":"1:3","type":"RECTANGLE","name":"Last","size":{"x":20,"y":20}}
        ]
    }));
    // Room for the instance, the component and its grid, but not the last layer.
    let doc = nearly_full_document(4);
    let plan = import
        .plan(&doc, Placement::Pages, &BTreeMap::new())
        .expect("full plan");
    assert!(plan.warnings.iter().any(|w| w.contains("could not fit")), "{:?}", plan.warnings);
    assert!(plan.warnings[0].starts_with("No Auto Layout"), "{:?}", plan.warnings);
}

#[test]
fn auto_layout_in_a_component_the_library_rejects_does_not_count() {
    // One free slot for two components: only the kept one decides the hint.
    let mut doc = Document::empty("library", "Library", 1.0);
    for index in 1..sheet_model::components::MAX_COMPONENTS {
        let id = format!("component-{index}");
        let component = serde_json::from_value(json!({
            "id":id, "name":"Filler", "templateRootIds":[], "props":[]
        }))
        .expect("filler component");
        doc.components.insert(id, component);
    }
    let hint = |modes: [&str; 2]| {
        let mut nodes = serde_json::Map::new();
        for (index, mode) in modes.iter().enumerate() {
            let (component, instance) = (format!("1:{index}"), format!("2:{index}"));
            nodes.insert(component.clone(), json!({"document":{
                "id":component,"type":"COMPONENT","name":format!("Row {index}"),"size":{"x":100,"y":40},
                "children":[{"id":format!("3:{index}"),"type":"FRAME","name":"Cell","size":{"x":20,"y":20},"layoutMode":mode}]
            }}));
            nodes.insert(instance.clone(), json!({"document":{
                "id":instance,"type":"INSTANCE","name":"Copy","componentId":component,"size":{"x":100,"y":40},
                "children":[{"id":format!("4:{index}"),"type":"RECTANGLE","name":"Cell","size":{"x":20,"y":20}}]
            }}));
        }
        let mut import = from_rest(&json!({"nodes":nodes})).expect("library response");
        for node in import.graph.nodes.values_mut() {
            node.internal_only = node.node_type == grafta_model::NodeType::Component;
        }
        let plan = import
            .plan(&doc, Placement::Pages, &BTreeMap::new())
            .expect("library plan");
        let rejected = plan.warnings.iter().filter(|w| w.contains("library is full")).count();
        assert_eq!(rejected, 1, "{:?}", plan.warnings);
        plan.warnings[0].starts_with("No Auto Layout")
    };
    assert_ne!(hint(["VERTICAL", "NONE"]), hint(["NONE", "VERTICAL"]));
}

#[test]
fn nested_remote_reference_survives_outer_instance_replacement() {
    let doc = Document::empty("refs", "Refs", 0.);
    let import = from_rest(&json!({
        "components":{"42:9":{"key":"published-icon","name":"Bookmark"}},
        "document":{"id":"1:1","type":"COMPONENT","name":"Row","size":{"x":100,"y":40},
            "children":[{"id":"1:2","type":"INSTANCE","componentId":"42:9",
                "name":"Leading icon","size":{"x":20,"y":20}}]}
    })).unwrap();
    let plan = import.plan(&doc, Placement::Pages, &BTreeMap::new()).unwrap();
    let mut tx = Transaction::new("Import from Figma", plan.operations);
    tx.figma = Some(Box::new(plan.sources));
    let tx: Transaction = serde_json::from_str(&serde_json::to_string(&tx).unwrap()).unwrap();
    let after = doc.apply(&tx).unwrap().document;
    let sources = tx.figma.unwrap();
    let (root, _) = sources.references.iter().find(|(_, key)| sources.masters[*key].guid == "42:9").unwrap();
    assert!(after.template_owner(root).is_some());
    let symbol = &sources.masters[&sources.references[root]];
    assert_eq!(symbol.name, "Bookmark");
    assert_eq!(symbol.key.as_deref(), Some("published-icon"));
}
